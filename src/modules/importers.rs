//! Qué nombres importan los archivos de Python del proyecto y de qué módulo, para no dar por muerto un
//! import que otro archivo reexporta (`from .tipos import X` cuando `tipos.py` solo importa `X`).
//!
//! El módulo se identifica por el último segmento del especificador (`tipos` en `.tipos` o en
//! `app.tipos`), sin resolver rutas: dos módulos con el mismo nombre se confunden, lo que solo evita
//! avisos, nunca los inventa.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::arena::{FileRecord, Imported, Language, ProjectArena};
use crate::binder::bind;
use crate::lexer::lex_file;
use crate::parser::parse;

pub(super) type Imports = HashSet<(String, String)>;

/// Pares `(módulo, nombre)` de todos los `from módulo import nombre` de `files`.
pub(super) fn collect(files: &[PathBuf]) -> Imports {
    let mut out = Imports::new();
    for path in files {
        let mut arena = ProjectArena::default();
        if bind_path(&mut arena, path).is_none() {
            continue;
        }
        for edge in &arena.imports {
            let Some(module) = last_segment(&edge.specifier) else {
                continue;
            };
            for name in &edge.names {
                if let Imported::Named(id) = name.imported {
                    out.insert((module.to_owned(), arena.name(id).to_owned()));
                }
            }
        }
    }
    out
}

fn bind_path(arena: &mut ProjectArena, path: &Path) -> Option<()> {
    let source = std::fs::read_to_string(path).ok()?;
    let lexed = lex_file(&source, Language::Python, path).ok()?;
    let parsed = parse(&source, &lexed, Language::Python, path);
    let file = arena
        .add_file(FileRecord {
            path: path.to_path_buf(),
            language: Language::Python,
            text: String::new(),
        })
        .ok()?;
    bind(arena, file, &parsed.cst, &source, Language::Python).ok()
}

/// `tipos` de `.tipos`, `..app.tipos` o `app.tipos`; `None` para `.` (el propio paquete).
pub(super) fn last_segment(specifier: &str) -> Option<&str> {
    specifier
        .trim_start_matches('.')
        .rsplit('.')
        .next()
        .filter(|s| !s.is_empty())
}
