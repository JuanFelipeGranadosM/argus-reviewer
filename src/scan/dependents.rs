//! Importadores sin cambios de los módulos que el cambio modifica, renombra o borra: quitar un export o
//! borrar un módulo rompe archivos que nadie tocó, y `argus diff` (con él, el `Stop`) debe verlo.
//!
//! Solo se analizan los archivos que nombran alguno de esos módulos, y de ellos solo cuentan los
//! imports rotos que el cambio explica: un import de un módulo borrado o un nombre que la versión base
//! del módulo sí exportaba. Lo que ya estaba roto en la base no se lista.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::{analyze_source, Clones, Outcome};
use crate::arena::Language;
use crate::clones::CloneIndex;
use crate::config::Config;
use crate::modules::resolve::{self, Target};
use crate::modules::{exports_of_source, ModuleExports, ModuleIndex};
use crate::reporters::Diagnostic;

const UNRESOLVED: &str = "ARGUS-IMPORT-001";
const MISSING: &str = "ARGUS-IMPORT-002";

/// Separador de un elemento de ARGUS-IMPORT-002 (`nombre` de `módulo`).
const OF: &str = "` de `";

/// Un módulo de la base que el cambio modificó, renombró o borró.
pub(super) struct Affected {
    /// Ruta en la base, con la forma de las del recorrido.
    path: PathBuf,
    /// Exportaciones de la versión base; `None` si ya no existe en esa ruta.
    exports: Option<ModuleExports>,
}

/// Un archivo sin cambios del proyecto que puede importar un módulo afectado.
pub(super) struct Candidate<'a> {
    pub path: &'a Path,
    pub display: String,
    pub language: Language,
}

/// Los módulos afectados: los modificados con su versión base (`modified`: ruta y texto) y los que ya
/// no existen (`removed`: rutas de la base relativas a `root`, con `/`).
pub(super) fn affected(
    root: &Path,
    modified: &[(&Path, Option<&String>)],
    removed: &[String],
) -> Vec<Affected> {
    let mut out: Vec<Affected> = modified
        .iter()
        .filter_map(|&(path, text)| {
            let exports = exports_of_source(path, text?)?;
            Some(Affected {
                path: path.to_path_buf(),
                exports: Some(exports),
            })
        })
        .collect();
    out.extend(removed.iter().map(|relative| {
        Affected {
            path: relative
                .split('/')
                .fold(root.to_path_buf(), |acc, part| acc.join(part)),
            exports: None,
        }
    }));
    out
}

/// ARGUS-IMPORT-001/002 de `candidates` que solo se explican por un módulo de `affected`.
pub(super) fn broken_importers(
    candidates: &[Candidate],
    affected: &[Affected],
    config: &Config,
    index: &mut ModuleIndex,
) -> Vec<Diagnostic> {
    let words: Vec<String> = affected
        .iter()
        .filter_map(|a| module_word(&a.path))
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    let by_path: BTreeMap<&Path, &Affected> =
        affected.iter().map(|a| (a.path.as_path(), a)).collect();
    let empty = CloneIndex::new();
    let mut out = Vec::new();
    for candidate in candidates {
        let Ok(source) = fs::read_to_string(candidate.path) else {
            continue;
        };
        if !words.iter().any(|word| source.contains(word.as_str())) {
            continue;
        }
        let mut dup = Clones::Ready(&empty);
        let (path, display, language) = (candidate.path, &candidate.display, candidate.language);
        let found = analyze_source(&source, path, display, language, config, index, &mut dup);
        let Outcome::Analyzed(found) = found else {
            continue;
        };
        out.extend(
            found
                .into_iter()
                .filter(|d| broken_by(d, path, language, &by_path)),
        );
    }
    out
}

fn broken_by(
    diagnostic: &Diagnostic,
    importer: &Path,
    language: Language,
    affected: &BTreeMap<&Path, &Affected>,
) -> bool {
    let removed = |target: &Path| {
        affected
            .values()
            .any(|a| a.exports.is_none() && satisfies(&a.path, target))
    };
    match diagnostic.id {
        UNRESOLVED => diagnostic.items.iter().any(|specifier| {
            lexical_target(importer, specifier, language).is_some_and(|t| removed(&t))
        }),
        MISSING => diagnostic.items.iter().any(|item| {
            let Some((name, specifier)) = item.split_once(OF) else {
                return false;
            };
            if submodule(importer, specifier, name, language).is_some_and(|t| removed(&t)) {
                return true;
            }
            let Target::Source(target) = resolve_target(importer, specifier, language) else {
                return false;
            };
            let base = affected
                .get(target.as_path())
                .and_then(|a| a.exports.as_ref());
            base.is_some_and(|exports| exports.has(name))
        }),
        _ => false,
    }
}

fn resolve_target(importer: &Path, specifier: &str, language: Language) -> Target {
    match language {
        Language::Python => resolve::python(importer, specifier),
        Language::JavaScript | Language::TypeScript => resolve::javascript(importer, specifier),
    }
}

/// Python: `from . import helpers` (o `from .sub import tools`) también importa el submódulo
/// `helpers` del paquete; borrarlo o renombrarlo rompe el import aunque el paquete no cambie.
fn submodule(importer: &Path, specifier: &str, name: &str, language: Language) -> Option<PathBuf> {
    if language != Language::Python {
        return None;
    }
    let joined = if specifier.ends_with('.') {
        format!("{specifier}{name}")
    } else {
        format!("{specifier}.{name}")
    };
    lexical_target(importer, &joined, language)
}

/// A qué ruta (sin extensión) apunta un especificador relativo, sin mirar el disco.
fn lexical_target(importer: &Path, specifier: &str, language: Language) -> Option<PathBuf> {
    let mut dir = importer.parent()?.to_path_buf();
    if language != Language::Python {
        let relative = specifier.starts_with("./") || specifier.starts_with("../");
        let clean = specifier.split(['?', '#']).next().unwrap_or_default();
        return relative.then(|| resolve::normalize(&dir.join(clean)));
    }
    let dots = specifier.chars().take_while(|&c| c == '.').count();
    if dots == 0 {
        return None;
    }
    for _ in 1..dots {
        dir.pop();
    }
    let rest = specifier.get(dots..).unwrap_or_default();
    let module = rest
        .split('.')
        .filter(|p| !p.is_empty())
        .fold(dir, |acc, part| acc.join(part));
    Some(resolve::normalize(&module))
}

/// El módulo `removed` satisfacía un import de `target`: es ese archivo, el mismo sin extensión (o con
/// otra, `./a.js` por `a.ts`) o el `index`/`__init__` de esa carpeta.
fn satisfies(removed: &Path, target: &Path) -> bool {
    let bare = removed.with_extension("");
    let index = matches!(stem(removed), Some("index" | "__init__"));
    removed == target
        || bare == target
        || bare == target.with_extension("")
        || (index && removed.parent() == Some(target))
}

fn stem(path: &Path) -> Option<&str> {
    path.file_name()?.to_str()?.split('.').next()
}

/// La palabra con la que un importador nombra el módulo: el nombre del archivo o, para un `index` o un
/// `__init__`, el de su carpeta.
fn module_word(path: &Path) -> Option<String> {
    let name = stem(path)?;
    if matches!(name, "index" | "__init__") {
        let dir = path.parent()?.file_name()?.to_str()?;
        return Some(dir.to_owned());
    }
    Some(name.to_owned()).filter(|n| !n.is_empty())
}
