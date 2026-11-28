//! Exportaciones de los archivos a los que apunta un import, leídas bajo demanda y una sola vez por
//! análisis: un módulo que importan cien archivos se parsea una vez.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::arena::{FileId, FileRecord, Language, ProjectArena};
use crate::binder::bind;
use crate::lexer::lex_file;
use crate::parser::parse;

#[derive(Clone, Debug, Default)]
pub struct ModuleExports {
    pub names: HashSet<String>,
    /// No se puede afirmar que un nombre falte: exporta de formas que no se ven en el texto o el
    /// archivo tiene errores de sintaxis.
    pub opaque: bool,
}

impl ModuleExports {
    pub fn has(&self, name: &str) -> bool {
        self.opaque || self.names.contains(name)
    }
}

#[derive(Debug, Default)]
pub struct ModuleIndex {
    cache: HashMap<PathBuf, Option<ModuleExports>>,
    python_files: Vec<PathBuf>,
    importers: Option<super::importers::Imports>,
}

impl ModuleIndex {
    /// Índice de un proyecto cuyos archivos de Python son `python_files`: con ellos se sabe qué
    /// nombres importa cada módulo de los demás.
    pub fn new(python_files: Vec<PathBuf>) -> Self {
        Self {
            python_files,
            ..Self::default()
        }
    }

    /// Algún archivo del proyecto hace `from <…>module import name`. Se calcula la primera vez que
    /// hace falta, recorriendo todos los archivos de Python.
    pub fn imported_elsewhere(&mut self, module: &str, name: &str) -> bool {
        let files = &self.python_files;
        let importers = self
            .importers
            .get_or_insert_with(|| super::importers::collect(files));
        importers.contains(&(module.to_owned(), name.to_owned()))
    }

    /// `None` si el archivo no se puede leer ni analizar.
    pub fn exports(&mut self, path: &Path) -> Option<&ModuleExports> {
        if !self.cache.contains_key(path) {
            let loaded = load(path);
            self.cache.insert(path.to_path_buf(), loaded);
        }
        self.cache.get(path).and_then(Option::as_ref)
    }
}

fn load(path: &Path) -> Option<ModuleExports> {
    let source = std::fs::read_to_string(path).ok()?;
    exports_of_source(path, &source)
}

/// Exportaciones de `source` como si fuera el contenido de `path` (el modo incremental pasa la
/// versión base de un módulo cambiado).
pub fn exports_of_source(path: &Path, source: &str) -> Option<ModuleExports> {
    let language = Language::from_path(path)?;
    let lexed = lex_file(source, language, path).ok()?;
    let parsed = parse(source, &lexed, language, path);
    let mut arena = ProjectArena::default();
    let file = arena
        .add_file(FileRecord {
            path: path.to_path_buf(),
            language,
            text: String::new(),
        })
        .ok()?;
    bind(&mut arena, file, &parsed.cst, source, language).ok()?;
    let mut exports = exports_of(&arena, file, language);
    exports.opaque |= !parsed.errors.is_empty() || !lexed.errors.is_empty();
    Some(exports)
}

/// Un archivo de JS sin ninguna exportación visible es un script o CommonJS escrito de otra forma:
/// se trata como opaco en lugar de dar por ausente todo lo que se importe de él.
pub(super) fn exports_of(arena: &ProjectArena, file: FileId, language: Language) -> ModuleExports {
    let Some(semantics) = arena.semantics(file) else {
        return ModuleExports {
            opaque: true,
            ..ModuleExports::default()
        };
    };
    let names: HashSet<String> = semantics
        .exports
        .iter()
        .map(|&name| arena.name(name).to_owned())
        .collect();
    let script = language != Language::Python && names.is_empty();
    ModuleExports {
        opaque: semantics.opaque_exports || script,
        names,
    }
}
