//! Recorrido determinista del proyecto con la biblioteca estándar.
//!
//! Dentro de un repositorio, lo que git ignora no se recorre: se lo pregunta a `git ls-files`, que
//! aplica `.gitignore` igual que git, sin una crate más. Tampoco se entra en una subcarpeta con su
//! propio `.git` (otro repositorio, un submódulo o un worktree de otra rama): su código no es el del
//! proyecto, y un clon contra él mandaría importar de otra rama.

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use super::ScanError;
use crate::arena::Language;

/// Archivo que identifica un entorno virtual de Python, se llame como se llame su carpeta.
const VENV_MARKER: &str = "pyvenv.cfg";

/// Entradas del recorrido por cada archivo pedido en [`collect_for_gate_limited`]: una carpeta personal o la
/// raíz del disco tienen cientos de miles de entradas sin código, y recorrerlas entero agota el timeout
/// del hook aunque luego solo se indexen unos pocos archivos.
const ENTRIES_PER_FILE: usize = 20;

/// Archivos de lenguajes reconocidos bajo `root`, ordenados. Omite enlaces simbólicos, entradas ocultas
/// (`.git`, `.venv`, ...), entornos virtuales, las que coinciden con `excludes` y las subcarpetas que
/// no se pueden leer: solo un fallo al leer `root` es un error.
pub(crate) fn collect(root: &Path, excludes: &[String]) -> Result<Vec<PathBuf>, ScanError> {
    walk(root, &scan_skip(excludes), None)
}

/// Como [`collect`], con el alcance de la puerta ([`excluded_for_gate`]): lo que la puerta revisa al
/// escribirlo es también lo que indexa y lo que revisa el `Stop`. `excludes` son las exclusiones del
/// proyecto, sin las integradas.
pub(crate) fn collect_for_gate(
    root: &Path,
    excludes: &[String],
) -> Result<Vec<PathBuf>, ScanError> {
    walk(root, &gate_skip(excludes), None)
}

/// Como [`collect_for_gate`], pero en anchura y parando al reunir `max` archivos, al sumar
/// [`BYTES_PER_FILE`] bytes por cada uno o al visitar [`ENTRIES_PER_FILE`] entradas por cada uno:
/// quedan los más cercanos a `root`. Fuera de un repositorio, la raíz puede ser una carpeta personal.
pub(crate) fn collect_for_gate_limited(
    root: &Path,
    excludes: &[String],
    max: usize,
) -> Result<Vec<PathBuf>, ScanError> {
    walk(root, &gate_skip(excludes), Some(max))
}

/// Qué entradas (ruta relativa y nombre) no se recorren.
type Skip<'a> = dyn Fn(&str, &str) -> bool + 'a;

fn scan_skip(excludes: &[String]) -> impl Fn(&str, &str) -> bool + '_ {
    move |relative, name| name.starts_with('.') || is_excluded(relative, name, excludes)
}

fn gate_skip(excludes: &[String]) -> impl Fn(&str, &str) -> bool + '_ {
    move |relative, name| name == ".git" || excluded_for_gate(relative, excludes)
}

/// Bytes de código por cada archivo pedido en [`collect_for_gate_limited`]: lo caro es lexear, y fuera de un
/// proyecto abundan los temporales y bundles de varios megabytes.
const BYTES_PER_FILE: u64 = 8 * 1024;

/// Archivos de más de este tamaño no entran en [`collect_for_gate_limited`]: la puerta tampoco los analizaría.
const LIMITED_MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

fn walk(root: &Path, skip: &Skip, max: Option<usize>) -> Result<Vec<PathBuf>, ScanError> {
    if root.is_file() {
        return Ok(vec![root.to_path_buf()]);
    }
    let mut files = Vec::new();
    let mut budget = max.map(|max| max.saturating_mul(ENTRIES_PER_FILE));
    let mut bytes =
        max.map(|max| BYTES_PER_FILE.saturating_mul(u64::try_from(max).unwrap_or(u64::MAX)));
    let ignored = git_ignored(root);
    let mut pending = VecDeque::from([root.to_path_buf()]);
    while let Some(dir) = pending.pop_front() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) if dir != root => continue,
            Err(source) => return Err(ScanError::Io { path: dir, source }),
        };
        if dir != root && (dir.join(VENV_MARKER).is_file() || dir.join(".git").exists()) {
            continue;
        }
        for entry in entries.flatten() {
            if let Some(left) = budget.as_mut() {
                *left = left.saturating_sub(1);
            }
            let full = max.is_some_and(|max| files.len() >= max);
            if full || budget == Some(0) {
                pending.clear();
                break;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let relative = display_path(root, &path);
            if file_type.is_symlink() || skip(&relative, &name) || ignored.contains(&relative) {
                continue;
            }
            if file_type.is_dir() {
                pending.push_back(path);
            } else if Language::from_path(&path).is_some() && fits(&entry, bytes.as_mut()) {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

/// Rutas relativas a `root` que git ignora, sin la `/` final de las carpetas. Vacío fuera de git, si
/// git falla o si lo ignorado es la propia `root`: quien pide recorrer una carpeta ignorada (una
/// copia en `target/`) quiere su contenido.
fn git_ignored(root: &Path) -> HashSet<String> {
    if !root.ancestors().any(|dir| dir.join(".git").exists()) {
        return HashSet::new();
    }
    let Ok(listed) = crate::git::ignored(root) else {
        return HashSet::new();
    };
    let ignored: HashSet<String> = listed
        .split('\0')
        .filter(|entry| !entry.is_empty())
        .map(|entry| entry.trim_end_matches('/').to_owned())
        .collect();
    if ignored.contains(".") {
        return HashSet::new();
    }
    ignored
}

/// Sin límite, todo archivo cabe. Con él, uno de hasta [`LIMITED_MAX_FILE_BYTES`] que quepa en lo que
/// queda de `left`, que se descuenta.
fn fits(entry: &fs::DirEntry, left: Option<&mut u64>) -> bool {
    let Some(left) = left else {
        return true;
    };
    let size = entry.metadata().map_or(0, |m| m.len());
    if size > LIMITED_MAX_FILE_BYTES || size > *left {
        return false;
    }
    *left -= size;
    true
}

/// Ruta relativa a `root` con `/` como separador, estable entre sistemas operativos. Fuera de `root`,
/// la ruta completa con `/` y sin el prefijo `\\?\` de Windows.
pub(crate) fn display_path(root: &Path, path: &Path) -> String {
    let Ok(relative) = path.strip_prefix(root) else {
        let text = path.to_string_lossy().replace('\\', "/");
        return text
            .strip_prefix("//?/")
            .map_or_else(|| text.clone(), str::to_owned);
    };
    let shown = if relative.as_os_str().is_empty() {
        Path::new(path.file_name().unwrap_or(path.as_os_str()))
    } else {
        relative
    };
    shown
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Si una ruta relativa (con `/`) quedaría fuera del recorrido de [`collect`]: algún componente oculto
/// o excluido.
pub(crate) fn excluded_path(relative: &str, excludes: &[String]) -> bool {
    let parts: Vec<&str> = relative.split('/').collect();
    (1..=parts.len()).any(|n| {
        let prefix = parts.get(..n).unwrap_or_default();
        let name = prefix.last().copied().unwrap_or_default();
        name.starts_with('.') || is_excluded(&prefix.join("/"), name, excludes)
    })
}

/// Carpetas que la puerta no revisa aunque se escriba en ellas: dependencias de terceros, cachés de
/// herramientas y salidas ocultas de compilación de los frameworks.
const GATE_SKIPS: &[&str] = &[
    "node_modules",
    "venv",
    ".venv",
    "site-packages",
    "__pycache__",
    ".tox",
    ".nox",
    ".cache",
    ".mypy_cache",
    ".pytest_cache",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".turbo",
    ".output",
    ".vercel",
    ".yarn",
];

/// Salidas de compilación que la puerta no revisa en la raíz del proyecto: más abajo (`src/build`,
/// `lib/target`) son carpetas de código con ese nombre.
const BUILD_OUTPUTS: &[&str] = &["dist", "build", "target"];

/// Si la puerta deja de revisar una ruta relativa (con `/`) en la que escribe el agente: las
/// exclusiones del proyecto (`excludes`, sin las integradas), [`GATE_SKIPS`] y [`BUILD_OUTPUTS`] en
/// la raíz. A diferencia de [`excluded_path`], las carpetas ocultas (`.github/scripts`) y las de
/// código llamadas como una salida sí se revisan: lo que hay en ellas lo escribe el agente a mano.
pub(crate) fn excluded_for_gate(relative: &str, excludes: &[String]) -> bool {
    let parts: Vec<&str> = relative.split('/').collect();
    let output = parts.len() > 1 && parts.first().is_some_and(|p| BUILD_OUTPUTS.contains(p));
    let skipped = parts.iter().any(|part| GATE_SKIPS.contains(part));
    output
        || skipped
        || (1..=parts.len()).any(|n| {
            let prefix = parts.get(..n).unwrap_or_default();
            let name = prefix.last().copied().unwrap_or_default();
            is_excluded(&prefix.join("/"), name, excludes)
        })
}

/// Patrones: `nombre` (cualquier componente), `*.sufijo` (nombre de archivo) o `ruta/relativa`.
fn is_excluded(relative: &str, name: &str, excludes: &[String]) -> bool {
    excludes.iter().any(|pattern| {
        let pattern = pattern.trim_end_matches('/');
        if pattern.contains('/') {
            relative == pattern || relative.starts_with(&format!("{pattern}/"))
        } else if let Some(suffix) = pattern.strip_prefix('*') {
            name.ends_with(suffix)
        } else {
            name == pattern
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclusion_patterns() {
        let excludes = [
            "node_modules".to_owned(),
            "*.generado.ts".to_owned(),
            "tests/fixtures".to_owned(),
        ];
        assert!(is_excluded("web/node_modules", "node_modules", &excludes));
        assert!(is_excluded(
            "src/api.generado.ts",
            "api.generado.ts",
            &excludes
        ));
        assert!(is_excluded("tests/fixtures/python", "python", &excludes));
        assert!(is_excluded("tests/fixtures", "fixtures", &excludes));
        assert!(!is_excluded(
            "tests/fixtures_extra",
            "fixtures_extra",
            &excludes
        ));
        assert!(!is_excluded("src/app.py", "app.py", &excludes));
    }

    #[test]
    fn display_paths_use_forward_slashes() {
        let root = Path::new("proyecto");
        assert_eq!(
            display_path(root, &root.join("src").join("app.py")),
            "src/app.py"
        );
        assert_eq!(
            display_path(Path::new("solo.py"), Path::new("solo.py")),
            "solo.py"
        );
    }

    #[test]
    fn the_limited_walk_keeps_the_closest_files_within_its_budget() {
        let root = std::env::temp_dir().join(format!("argus_walk_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let deep = root.join("a").join("b");
        fs::create_dir_all(&deep).unwrap();
        for i in 0..5 {
            fs::write(root.join(format!("r{i}.py")), "x = 1\n").unwrap();
            fs::write(deep.join(format!("d{i}.py")), "x = 1\n").unwrap();
        }
        let big = "x = 1\n".repeat(400_000);
        fs::write(root.join("grande.py"), big).unwrap();
        assert_eq!(collect(&root, &[]).unwrap().len(), 11);
        let limited = collect_for_gate_limited(&root, &[], 5).unwrap();
        let _ = fs::remove_dir_all(&root);
        let names: Vec<String> = limited
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["r0.py", "r1.py", "r2.py", "r3.py", "r4.py"]);
    }
}
