//! Mapa de una carpeta: presión de presupuesto por archivo e índice de auxiliares reutilizables.

use std::cmp::Reverse;
use std::fs;
use std::path::Path;

use super::facts::{self, FileFacts};
use super::{capacity, near_budget, Budget, ContextError, FilePressure, Helper, ProjectMap};
use crate::arena::Language;
use crate::config::Config;
use crate::lexer::lex_file;
use crate::scan::{language_enabled, looks_generated, walk};

/// Líneas fijas del formato humano: resumen y los dos encabezados de sección.
pub(super) const PROJECT_FIXED_LINES: usize = 3;

pub(super) fn project_map(
    root: &Path,
    target: &Path,
    config: &Config,
    max_lines: usize,
) -> Result<ProjectMap, ContextError> {
    let budget = Budget::from(&config.budgets);
    let mut map = ProjectMap {
        path: walk::display_path(root, target),
        files_analyzed: 0,
        budget,
        files: Vec::new(),
        helpers: Vec::new(),
        omitted_files: 0,
        omitted_helpers: 0,
    };
    for path in walk::collect(target, &config.general.all_excludes())? {
        let display = walk::display_path(root, &path);
        let Some(facts) = file_facts(&path, &display, config) else {
            continue;
        };
        map.files_analyzed += 1;
        add_file(&mut map, &display, facts);
    }
    map.files.sort_by(|a, b| {
        (Reverse(a.lines), Reverse(a.functions_over_budget), &a.path).cmp(&(
            Reverse(b.lines),
            Reverse(b.functions_over_budget),
            &b.path,
        ))
    });
    map.helpers
        .sort_by(|a, b| (&a.path, a.line, &a.name).cmp(&(&b.path, b.line, &b.name)));
    truncate(&mut map, max_lines);
    Ok(map)
}

/// Igual que `argus scan`: se omiten lenguajes desactivados, archivos generados y los ilegibles.
fn file_facts(path: &Path, display: &str, config: &Config) -> Option<FileFacts> {
    let language = Language::from_path(path)?;
    if !language_enabled(config, language) {
        return None;
    }
    let source = fs::read_to_string(path).ok()?;
    if looks_generated(&source, language) {
        return None;
    }
    let lexed = lex_file(&source, language, path).ok()?;
    Some(facts::analyze(display, &source, &lexed, language, config))
}

fn add_file(map: &mut ProjectMap, display: &str, facts: FileFacts) {
    let functions_over_budget = facts.functions.iter().filter(|f| f.over_budget).count();
    if near_budget(facts.lines, map.budget.file_lines) || functions_over_budget > 0 {
        map.files.push(FilePressure {
            path: display.to_owned(),
            lines: facts.lines,
            over_budget: facts.lines > map.budget.file_lines,
            functions_over_budget,
        });
    }
    if is_test_path(display) {
        return;
    }
    for function in facts.functions {
        let Some(name) = function.name.filter(|_| function.exported) else {
            continue;
        };
        map.helpers.push(Helper {
            name,
            exported_as: function.exported_as,
            params: function.params,
            path: display.to_owned(),
            line: function.line_start,
        });
    }
}

/// Reparte las líneas disponibles: los archivos ceden hasta la mitad a las auxiliares.
fn truncate(map: &mut ProjectMap, max_lines: usize) {
    let (files, helpers) = (map.files.len(), map.helpers.len());
    let room = capacity(max_lines, PROJECT_FIXED_LINES, files + helpers);
    if room >= files + helpers {
        return;
    }
    let keep_files = files.min((room / 2).max(room.saturating_sub(helpers)));
    let keep_helpers = helpers.min(room.saturating_sub(keep_files));
    map.omitted_files = files - keep_files;
    map.omitted_helpers = helpers - keep_helpers;
    map.files.truncate(keep_files);
    map.helpers.truncate(keep_helpers);
}

/// Archivos de pruebas: sus funciones no son auxiliares que reutilizar.
fn is_test_path(display: &str) -> bool {
    let mut parts = display.split('/');
    let name = parts.next_back().unwrap_or_default();
    let in_test_dir = parts.any(|dir| matches!(dir, "test" | "tests" | "__tests__" | "spec"));
    let stem = name.split('.').next().unwrap_or_default();
    in_test_dir
        || stem.starts_with("test_")
        || stem.ends_with("_test")
        || stem == "conftest"
        || name.contains(".test.")
        || name.contains(".spec.")
}
