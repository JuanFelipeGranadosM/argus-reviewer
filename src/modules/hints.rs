//! Lo que probablemente se quiso escribir en un import roto: un archivo o carpeta vecina de nombre
//! parecido al que no existe, o un nombre parecido entre los que el módulo sí exporta.

use std::path::Path;

use super::resolve::{normalize, Target};
use super::ModuleIndex;
use crate::arena::Language;
use crate::similar::closest;

/// Carpetas que nunca son el destino de un import relativo escrito a mano.
const SKIPPED: &[&str] = &["node_modules", "__pycache__"];

/// `specifier` (que no lleva a ningún archivo de `file`) con su último segmento cambiado por el de
/// un archivo o carpeta vecina de nombre parecido.
pub(super) fn specifier(file: &Path, specifier: &str, language: Language) -> Option<String> {
    let dir = file.parent()?;
    match language {
        Language::Python => python(dir, specifier),
        Language::JavaScript | Language::TypeScript => javascript(dir, specifier),
    }
}

fn javascript(dir: &Path, specifier: &str) -> Option<String> {
    let clean = specifier.split(['?', '#']).next()?;
    let (head, last) = clean.rsplit_once('/')?;
    let (stem, extension) = match code_stem(last) {
        Some(stem) => (stem, last.get(stem.len()..).unwrap_or_default()),
        None => (last, ""),
    };
    let names = entries(&normalize(&dir.join(head)), |name, is_dir| {
        if is_dir {
            Some(name)
        } else {
            code_stem(name)
        }
    });
    let found = closest(stem, names.iter().map(String::as_str))?;
    Some(format!("{head}/{found}{extension}"))
}

/// El nombre sin su extensión de código (`util.d.ts` -> `util`), si la tiene.
fn code_stem(name: &str) -> Option<&str> {
    super::resolve::JS_EXTENSIONS
        .iter()
        .filter_map(|ext| name.strip_suffix(ext)?.strip_suffix('.'))
        .filter(|stem| !stem.is_empty())
        .min_by_key(|stem| stem.len())
}

fn python(dir: &Path, specifier: &str) -> Option<String> {
    let dots = specifier.chars().take_while(|&c| c == '.').count();
    let rest = specifier.get(dots..)?;
    let (head, last) = rest.rsplit_once('.').unwrap_or(("", rest));
    if dots == 0 || last.is_empty() {
        return None;
    }
    let mut folder = dir.to_path_buf();
    for _ in 1..dots {
        if !folder.pop() {
            return None;
        }
    }
    let folder = head
        .split('.')
        .filter(|p| !p.is_empty())
        .fold(folder, |path, part| path.join(part));
    let names = entries(&normalize(&folder), python_module);
    let found = closest(last, names.iter().map(String::as_str))?;
    Some(format!("{}{found}", specifier.strip_suffix(last)?))
}

fn python_module(name: &str, is_dir: bool) -> Option<&str> {
    if is_dir {
        Some(name)
    } else {
        name.strip_suffix(".py")
            .or_else(|| name.strip_suffix(".pyi"))
    }
}

/// Los nombres de `folder` que `keep` acepta, sin ocultos ni carpetas de dependencias, ordenados.
fn entries(folder: &Path, keep: impl Fn(&str, bool) -> Option<&str>) -> Vec<String> {
    let Ok(read) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = read
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let is_dir = entry.file_type().ok()?.is_dir();
            let hidden = name.starts_with('.') || SKIPPED.contains(&name.as_str());
            (!hidden).then(|| keep(&name, is_dir).map(str::to_owned))?
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Los nombres que se pueden importar de `target`, para buscar entre ellos el que falta.
pub(super) fn importable(target: &Target, index: &mut ModuleIndex) -> Vec<String> {
    let exported = |file: &Path, index: &mut ModuleIndex| -> Vec<String> {
        index
            .exports(file)
            .map(|e| e.names.iter().cloned().collect())
            .unwrap_or_default()
    };
    let mut names = match target {
        Target::Source(file) => exported(file, index),
        Target::Package { dir, init } => {
            let mut names = init
                .as_deref()
                .map(|f| exported(f, index))
                .unwrap_or_default();
            names.extend(entries(dir, python_module));
            names
        }
        Target::External | Target::Missing | Target::Opaque => Vec::new(),
    };
    names.sort();
    names.dedup();
    names
}
