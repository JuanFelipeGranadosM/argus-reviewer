//! Ubicación del archivo propuesto dentro del proyecto, exista ya o no en el disco.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::scan::walk;

use super::GateError;

pub(super) struct Located {
    pub root: PathBuf,
    pub path: PathBuf,
    /// Ruta relativa a `root` con `/`, la misma que mostraría `argus scan`.
    pub display: String,
    /// El archivo cae bajo `root`: solo entonces se le aplican las exclusiones de la configuración.
    pub inside: bool,
}

/// Un `path` relativo se interpreta respecto a `root`. Ambos se canonicalizan para que coincidan con
/// las rutas del recorrido del proyecto; de un archivo nuevo se canonicaliza el ancestro que exista.
pub(super) fn locate(root: &Path, path: &Path) -> Result<Located, GateError> {
    let root = canonical(root).ok_or_else(|| GateError::RootNotFound(root.to_path_buf()))?;
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let path = canonicalize_lenient(&joined);
    let inside = path.starts_with(&root);
    let display = walk::display_path(&root, &path);
    Ok(Located {
        root,
        path,
        display,
        inside,
    })
}

/// `fs::canonicalize` de `path` o, si aún no existe, de su ancestro existente más cercano con el resto
/// de componentes añadido: resuelve `..` y enlaces también para un archivo nuevo. En Windows, a los
/// componentes que faltan se les quitan los puntos y espacios finales, como hace Win32 al crearlos
/// (`nuevo.py.` se crea como `nuevo.py`).
pub fn canonicalize_lenient(path: &Path) -> PathBuf {
    let mut missing: Vec<OsString> = Vec::new();
    let mut current = path;
    loop {
        if let Some(found) = canonical(current) {
            return missing
                .iter()
                .rev()
                .fold(found, |acc, part| acc.join(win32_name(part)));
        }
        match (current.parent(), current.file_name()) {
            (Some(parent), Some(name)) => {
                missing.push(name.to_os_string());
                current = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Sufijo NTFS del flujo de datos principal: `a.py::$DATA` escribe en `a.py`.
const MAIN_STREAM: &str = "::$data";

/// En Windows, `path` sin el sufijo `::$DATA` de sus componentes, que escriben el archivo real; `None`
/// si nombra cualquier otro flujo NTFS (`a.py:oculto`, `carpeta::$INDEX_ALLOCATION`). Fuera de
/// Windows, `:` es un carácter más del nombre.
pub fn main_stream(path: &Path) -> Option<PathBuf> {
    if !cfg!(windows) {
        return Some(path.to_path_buf());
    }
    let mut out = PathBuf::new();
    for component in path.components() {
        let Component::Normal(name) = component else {
            out.push(component);
            continue;
        };
        let Some(text) = name.to_str().filter(|text| text.contains(':')) else {
            out.push(name);
            continue;
        };
        let cut = text.len().checked_sub(MAIN_STREAM.len())?;
        let (stem, suffix) = (text.get(..cut)?, text.get(cut..)?);
        if !suffix.eq_ignore_ascii_case(MAIN_STREAM) || stem.contains(':') || stem.is_empty() {
            return None;
        }
        out.push(stem);
    }
    Some(out)
}

fn win32_name(name: &OsStr) -> &OsStr {
    if !cfg!(windows) {
        return name;
    }
    let Some(text) = name.to_str() else {
        return name;
    };
    let trimmed = text.trim_end_matches(['.', ' ']);
    if trimmed.is_empty() {
        name
    } else {
        OsStr::new(trimmed)
    }
}

/// `fs::canonicalize` sin el prefijo `\\?\` de Windows en las rutas de disco locales, para que los
/// mensajes muestren la ruta habitual.
fn canonical(path: &Path) -> Option<PathBuf> {
    let found = fs::canonicalize(path).ok()?;
    let plain = found
        .to_str()
        .and_then(|text| text.strip_prefix(r"\\?\"))
        .filter(|rest| rest.get(1..2) == Some(":"))
        .map(PathBuf::from);
    Some(plain.unwrap_or(found))
}
