//! Qué nombres importan los archivos de Python del proyecto y de qué módulo, para no dar por muerto un
//! import que otro archivo reexporta (`from .tipos import X` cuando `tipos.py` solo importa `X`).
//!
//! El módulo se identifica por el último segmento del especificador (`tipos` en `.tipos` o en
//! `app.tipos`), sin resolver rutas: dos módulos con el mismo nombre se confunden, lo que solo evita
//! avisos, nunca los inventa. Basta con los tokens de cada `from … import …`, sin parsear ni ligar,
//! y los archivos se reparten entre hilos: la puerta lo paga en cada edición de un archivo de Python.

use std::collections::HashSet;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::thread;

use crate::arena::Language;
use crate::lexer::lex_file;
use crate::syntax::SyntaxKind::{
    Comma, Dot, Ellipsis, EndOfFile, Ident, KwAs, KwFrom, KwImport, LParen,
};
use crate::syntax::Token;

pub(super) type Imports = HashSet<(String, String)>;

const MAX_THREADS: usize = 16;

/// Pares `(módulo, nombre)` de todos los `from módulo import nombre` de `files`.
pub(super) fn collect(files: &[PathBuf]) -> Imports {
    let threads = thread::available_parallelism()
        .map_or(1, NonZeroUsize::get)
        .clamp(1, MAX_THREADS);
    let chunk = files.len().div_ceil(threads).max(1);
    thread::scope(|scope| {
        let handles: Vec<_> = files
            .chunks(chunk)
            .map(|part| scope.spawn(move || part.iter().flat_map(|p| file_imports(p)).collect()))
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap_or_else(|_| Vec::new()))
            .collect()
    })
}

fn file_imports(path: &Path) -> Vec<(String, String)> {
    let Ok(source) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    if !source.contains("import") {
        return Vec::new();
    }
    let Ok(lexed) = lex_file(&source, Language::Python, path) else {
        return Vec::new();
    };
    let tokens: Vec<Token> = lexed
        .tokens
        .iter()
        .copied()
        .filter(|t| !t.kind.is_trivia())
        .collect();
    let mut out = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        if token.kind == KwFrom {
            from_import(&tokens, at + 1, &source, &mut out);
        }
    }
    out
}

/// `from <especificador> import a, b as c, (d, e)` a partir del token tras `from`.
fn from_import(tokens: &[Token], mut at: usize, source: &str, out: &mut Vec<(String, String)>) {
    let kind = |i: usize| tokens.get(i).map_or(EndOfFile, |t| t.kind);
    let text = |i: usize| tokens.get(i).map_or("", |t| t.text(source));
    let mut specifier = String::new();
    while matches!(kind(at), Dot | Ellipsis | Ident) {
        specifier.push_str(text(at));
        at += 1;
    }
    let Some(module) = last_segment(&specifier).filter(|_| kind(at) == KwImport) else {
        return;
    };
    at += 1;
    loop {
        match kind(at) {
            LParen | Comma => at += 1,
            Ident => {
                out.push((module.to_owned(), text(at).to_owned()));
                at += if kind(at + 1) == KwAs { 3 } else { 1 };
            }
            _ => break,
        }
    }
}

/// `tipos` de `.tipos`, `..app.tipos` o `app.tipos`; `None` para `.` (el propio paquete).
pub(super) fn last_segment(specifier: &str) -> Option<&str> {
    specifier
        .trim_start_matches('.')
        .rsplit('.')
        .next()
        .filter(|s| !s.is_empty())
}
