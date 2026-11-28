//! De un especificador relativo al archivo que lo satisface, siguiendo las reglas de cada lenguaje.
//! Los especificadores absolutos (`os.path`, `react`, alias de `paths`) dependen del entorno
//! instalado y se tratan como externos: no se puede afirmar que falten.

use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Target {
    External,
    /// Relativo y sin ningún archivo que lo satisfaga.
    Missing,
    /// Archivo de código del que se pueden leer las exportaciones.
    Source(PathBuf),
    /// Paquete de Python: sus nombres son los de `init` (si lo hay) más sus submódulos.
    Package {
        dir: PathBuf,
        init: Option<PathBuf>,
    },
    /// Existe, pero no es código analizable (JSON, CSS, imágenes, extensiones nativas, paquetes npm).
    Opaque,
}

pub(super) const JS_EXTENSIONS: &[&str] = &[
    "ts", "tsx", "d.ts", "js", "jsx", "mjs", "cjs", "mts", "cts", "json",
];

/// Extensión de JavaScript que TypeScript permite escribir por la del fuente (`./a.js` -> `a.ts`).
const JS_TO_TS: &[(&str, &[&str])] = &[
    ("js", &["ts", "tsx", "d.ts"]),
    ("jsx", &["tsx"]),
    ("mjs", &["mts", "d.mts"]),
    ("cjs", &["cts", "d.cts"]),
];

/// Quita `.` y `..` sin tocar el disco: las rutas no se canonicalizan para no seguir enlaces.
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// `from .a.b import x` desde `file`: N puntos suben N-1 directorios desde el del archivo.
pub fn python(file: &Path, specifier: &str) -> Target {
    let dots = specifier.chars().take_while(|&c| c == '.').count();
    if dots == 0 {
        return Target::External;
    }
    let mut dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
    for _ in 1..dots {
        if !dir.pop() {
            return Target::Missing;
        }
    }
    let rest = specifier.get(dots..).unwrap_or_default();
    if rest.is_empty() {
        return package(&normalize(&dir));
    }
    let module = rest
        .split('.')
        .filter(|p| !p.is_empty())
        .fold(dir, |path, part| path.join(part));
    python_module(&normalize(&module))
}

/// El módulo `path` (sin extensión) en el orden de CPython: un paquete con `__init__`, `path.py`,
/// `path.pyi`, una extensión nativa y, por último, un paquete de espacio de nombres.
pub fn python_module(path: &Path) -> Target {
    let regular = ["__init__.py", "__init__.pyi"]
        .iter()
        .any(|init| path.join(init).is_file());
    if regular {
        return package(path);
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    for extension in ["py", "pyi"] {
        let candidate = path.with_file_name(format!("{name}.{extension}"));
        if !name.is_empty() && candidate.is_file() {
            return Target::Source(candidate);
        }
    }
    if native_extension(path) {
        Target::Opaque
    } else if path.is_dir() {
        package(path)
    } else {
        Target::Missing
    }
}

fn package(dir: &Path) -> Target {
    let init = ["__init__.py", "__init__.pyi"]
        .iter()
        .map(|name| dir.join(name))
        .find(|p| p.is_file());
    Target::Package {
        dir: dir.to_path_buf(),
        init,
    }
}

/// `nombre.cpython-312-x86_64-linux-gnu.so`, `nombre.pyd` y similares junto a `path`.
fn native_extension(path: &Path) -> bool {
    let (Some(dir), Some(stem)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return false;
    };
    let prefix = format!("{stem}.");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        name.starts_with(&prefix)
            && [".so", ".pyd", ".dylib"]
                .iter()
                .any(|ext| name.ends_with(ext))
    })
}

/// `./a`, `../b/c.js` o `.` desde `file`, como lo resuelven Node, TypeScript y los bundlers.
pub fn javascript(file: &Path, specifier: &str) -> Target {
    let relative = specifier == "."
        || specifier == ".."
        || specifier.starts_with("./")
        || specifier.starts_with("../");
    if !relative {
        return Target::External;
    }
    let clean = specifier.split(['?', '#']).next().unwrap_or_default();
    let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
    let base = normalize(&dir.join(clean));
    if base.is_file() {
        return js_file(base);
    }
    if let Some(found) = with_extensions(&base).or_else(|| ts_for_js(&base)) {
        return js_file(found);
    }
    if base.is_dir() {
        if base.join("package.json").is_file() {
            return Target::Opaque;
        }
        if let Some(index) = with_extensions(&base.join("index")) {
            return js_file(index);
        }
    }
    Target::Missing
}

fn with_extensions(base: &Path) -> Option<PathBuf> {
    let name = base.file_name()?.to_str()?;
    JS_EXTENSIONS
        .iter()
        .map(|ext| base.with_file_name(format!("{name}.{ext}")))
        .find(|p| p.is_file())
}

fn ts_for_js(base: &Path) -> Option<PathBuf> {
    let extension = base.extension()?.to_str()?;
    let (_, targets) = JS_TO_TS.iter().find(|(js, _)| *js == extension)?;
    let stem = base.file_stem()?.to_str()?;
    targets
        .iter()
        .map(|ext| base.with_file_name(format!("{stem}.{ext}")))
        .find(|p| p.is_file())
}

fn js_file(path: PathBuf) -> Target {
    let code = crate::arena::Language::from_path(&path).is_some();
    if code {
        Target::Source(path)
    } else {
        Target::Opaque
    }
}
