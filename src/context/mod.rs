//! `argus contexto`: el mapa compacto que el agente recibe antes de escribir. Para un archivo, sus
//! funciones con las métricas de presupuesto y sus exportaciones; para una carpeta, los archivos más
//! cerca del presupuesto y las funciones auxiliares exportadas que puede reutilizar.
//!
//! Las métricas y umbrales son los de las reglas BLOAT (`[budgets]` y las líneas propias de
//! [`crate::rules::function_lines`]): lo que el mapa marca como sobre presupuesto es lo que bloquea.
//! La salida es determinista y nunca pasa de `max_lines` líneas en formato humano (con un mínimo de
//! las líneas fijas de cabecera más la de omisión).

mod exports;
mod facts;
mod project;
mod render;

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

pub use self::render::{render_agent, render_human};
use crate::arena::Language;
use crate::config::{Budgets, Config};
use crate::lexer::{lex_file, SourceError};
use crate::scan::walk;
use crate::scan::ScanError;

/// Líneas que el formato humano dedica a la cabecera de un archivo (resumen y exportaciones).
const FILE_FIXED_LINES: usize = 2;

#[derive(Debug, thiserror::Error)]
pub enum ContextError {
    #[error("no existe la ruta {0}")]
    NotFound(PathBuf),
    #[error("{0}: extensión no soportada")]
    Unsupported(PathBuf),
    #[error("no se pudo leer {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path}: {source}")]
    Source { path: PathBuf, source: SourceError },
    #[error(transparent)]
    Scan(#[from] ScanError),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ContextMap {
    File(FileMap),
    Project(ProjectMap),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Budget {
    pub file_lines: u32,
    pub function_lines: u32,
    pub parameters: u32,
    pub complexity: u32,
}

impl From<&Budgets> for Budget {
    fn from(budgets: &Budgets) -> Self {
        Self {
            file_lines: budgets.max_file_lines,
            function_lines: budgets.max_function_lines,
            parameters: budgets.max_parameters,
            complexity: budgets.max_cyclomatic_complexity,
        }
    }
}

/// Una magnitud de una función que supera su presupuesto.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Excess {
    /// `lines`, `parameters` o `complexity`.
    pub metric: &'static str,
    pub value: u32,
    pub max: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FunctionInfo {
    /// `None` en funciones anónimas.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub line_start: u32,
    pub line_end: u32,
    pub params: Vec<String>,
    /// Líneas propias, sin el interior de las funciones anidadas (las que mide ARGUS-BLOAT-002).
    pub lines: u32,
    pub complexity: u32,
    pub exported: bool,
    /// Nombre con el que se exporta cuando no es el suyo (`export { a as b }`, `default`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exported_as: Option<String>,
    pub over_budget: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exceeds: Vec<Excess>,
}

/// Las funciones no anidadas en orden de aparición, más las anidadas que superan el presupuesto.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileMap {
    pub path: String,
    pub language: &'static str,
    pub lines: u32,
    pub budget: Budget,
    pub exports: Vec<String>,
    pub functions_over_budget: usize,
    pub functions: Vec<FunctionInfo>,
    /// Funciones que no caben en `max_lines`; se conservan antes las que superan el presupuesto y
    /// las exportadas.
    pub omitted_functions: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FilePressure {
    pub path: String,
    pub lines: u32,
    pub over_budget: bool,
    pub functions_over_budget: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Helper {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exported_as: Option<String>,
    pub params: Vec<String>,
    pub path: String,
    pub line: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProjectMap {
    pub path: String,
    pub files_analyzed: usize,
    pub budget: Budget,
    /// Archivos con al menos el 80 % del presupuesto de líneas o con funciones sobre presupuesto,
    /// de más a menos líneas.
    pub files: Vec<FilePressure>,
    /// Funciones exportadas de nivel de módulo fuera de los archivos de pruebas, por ruta y línea.
    pub helpers: Vec<Helper>,
    pub omitted_files: usize,
    pub omitted_helpers: usize,
}

/// `root` es la raíz del proyecto (las rutas se muestran relativas a ella); `target`, el archivo o
/// la carpeta que se describe.
pub fn context(
    root: &Path,
    target: &Path,
    config: &Config,
    max_lines: usize,
) -> Result<ContextMap, ContextError> {
    if !target.exists() {
        return Err(ContextError::NotFound(target.to_path_buf()));
    }
    if target.is_file() {
        file_map(root, target, config, max_lines).map(ContextMap::File)
    } else {
        project::project_map(root, target, config, max_lines).map(ContextMap::Project)
    }
}

fn file_map(
    root: &Path,
    target: &Path,
    config: &Config,
    max_lines: usize,
) -> Result<FileMap, ContextError> {
    let language = Language::from_path(target)
        .ok_or_else(|| ContextError::Unsupported(target.to_path_buf()))?;
    let source = fs::read_to_string(target).map_err(|source| ContextError::Io {
        path: target.to_path_buf(),
        source,
    })?;
    let lexed = lex_file(&source, language, target).map_err(|source| ContextError::Source {
        path: target.to_path_buf(),
        source,
    })?;
    let display = walk::display_path(root, target);
    let facts = facts::analyze(&display, &source, &lexed, language, config);
    let functions_over_budget = facts.functions.iter().filter(|f| f.over_budget).count();
    let keep = capacity(max_lines, FILE_FIXED_LINES, facts.functions.len());
    let omitted_functions = facts.functions.len().saturating_sub(keep);
    Ok(FileMap {
        path: display,
        language: language_name(language),
        lines: facts.lines,
        budget: Budget::from(&config.budgets),
        exports: facts.exports,
        functions_over_budget,
        functions: keep_priority(facts.functions, keep),
        omitted_functions,
    })
}

/// Las `keep` funciones más relevantes (sobre presupuesto, luego exportadas), en orden de aparición.
fn keep_priority(functions: Vec<FunctionInfo>, keep: usize) -> Vec<FunctionInfo> {
    if functions.len() <= keep {
        return functions;
    }
    let mut ranked: Vec<(usize, FunctionInfo)> = functions.into_iter().enumerate().collect();
    ranked.sort_by_key(|(index, f)| (!f.over_budget, !f.exported, *index));
    ranked.truncate(keep);
    ranked.sort_by_key(|(index, _)| *index);
    ranked.into_iter().map(|(_, f)| f).collect()
}

/// Entradas que caben en `max_lines` tras `fixed` líneas fijas, reservando la línea de omisión
/// cuando no caben todas.
pub(super) fn capacity(max_lines: usize, fixed: usize, entries: usize) -> usize {
    let room = max_lines.saturating_sub(fixed);
    if entries <= room {
        entries
    } else {
        room.saturating_sub(1)
    }
}

/// Un archivo está cerca del límite desde el 80 % de su presupuesto de líneas.
pub(super) fn near_budget(lines: u32, max: u32) -> bool {
    u64::from(lines) * 100 >= u64::from(max) * 80
}

pub(super) fn language_name(language: Language) -> &'static str {
    match language {
        Language::Python => "python",
        Language::JavaScript => "javascript",
        Language::TypeScript => "typescript",
    }
}
