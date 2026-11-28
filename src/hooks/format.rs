//! `PostToolUse` de `Write|Edit|MultiEdit`: pasa por el archivo recién escrito el formateador que el
//! propio proyecto declara. Argus no fija un estilo (D15): espacios, sangría y largo de línea son de
//! la herramienta del proyecto, y sin una declarada el hook no hace nada.
//!
//! Se declara así:
//! - Prettier: `prettier` en las dependencias de un `package.json` o un archivo de configuración de
//!   Prettier, entre la carpeta del archivo y la raíz, con el paquete instalado en un `node_modules`
//!   de ese tramo.
//! - Ruff o Black, para Python: `[tool.ruff]`/`ruff.toml` o `[tool.black]` en la raíz, con el
//!   ejecutable en el `.venv` de la raíz o en el `PATH`.
//!
//! El formateador corre con la raíz como carpeta de trabajo, así que lee su propia configuración y sus
//! exclusiones (`.prettierignore`). Un fallo (un error de sintaxis, un ejecutable que falta) nunca
//! bloquea: se avisa por stderr y el archivo queda como lo escribió el agente.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use super::event::HookEvent;
use super::{git_root, loose_root, Response};
use crate::config::Config;
use crate::gate::canonicalize_lenient;
use crate::scan::walk::{display_path, excluded_for_gate};

const PRETTIER_CONFIGS: &[&str] = &[
    ".prettierrc",
    ".prettierrc.json",
    ".prettierrc.json5",
    ".prettierrc.yaml",
    ".prettierrc.yml",
    ".prettierrc.toml",
    ".prettierrc.js",
    ".prettierrc.cjs",
    ".prettierrc.mjs",
    ".prettierrc.ts",
    "prettier.config.js",
    "prettier.config.cjs",
    "prettier.config.mjs",
    "prettier.config.ts",
];

const DEPENDENCY_FIELDS: &[&str] = &["dependencies", "devDependencies"];

const PYTHON_EXTENSIONS: &[&str] = &["py", "pyi"];

/// Un formateador listo para lanzar: el programa y los argumentos que van antes del archivo.
#[derive(Debug, PartialEq, Eq)]
struct Formatter {
    name: &'static str,
    program: PathBuf,
    args: Vec<String>,
}

pub(super) fn format(event: &HookEvent) -> Response {
    let Some(target) = event.target().map(|t| canonicalize_lenient(&t)) else {
        return Response::allow();
    };
    if !target.is_file() {
        return Response::allow();
    }
    let root = git_root(&target).unwrap_or_else(|| loose_root(&target));
    let Ok(config) = Config::discover(&root, None) else {
        return Response::allow();
    };
    let relative = display_path(&root, &target);
    if !config.gate.enabled || excluded_for_gate(&relative, &config.general.exclude) {
        return Response::allow();
    }
    let formatter = match formatter_for(&root, &target) {
        Found::Ready(formatter) => formatter,
        Found::None => return Response::allow(),
        Found::Missing(reason) => return Response::warn(format!("argus: {reason}")),
    };
    match run(&formatter, &root, &target) {
        Ok(()) => Response::allow(),
        Err(reason) => Response::warn(format!(
            "argus: {} no formateó {relative}: {reason}",
            formatter.name
        )),
    }
}

/// El formateador de un archivo, si el proyecto declara uno.
enum Found {
    Ready(Formatter),
    None,
    /// Declarado pero no instalado: sin aviso, quien adopta Argus creería que el formato se aplica.
    Missing(String),
}

fn formatter_for(root: &Path, file: &Path) -> Found {
    let python = file
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| PYTHON_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()));
    if python {
        return python_formatter(root).map_or(Found::None, Found::Ready);
    }
    prettier(root, file)
}

/// Prettier, si algún `package.json` o archivo de configuración entre la carpeta de `file` y `root`
/// lo declara y su paquete está instalado en ese tramo. `--ignore-unknown` deja en paz lo que no sabe
/// formatear.
fn prettier(root: &Path, file: &Path) -> Found {
    let dirs: Vec<&Path> = file
        .ancestors()
        .skip(1)
        .take_while(|dir| dir.starts_with(root))
        .collect();
    let declared = dirs.iter().any(|dir| {
        PRETTIER_CONFIGS.iter().any(|name| dir.join(name).is_file())
            || package_declares_prettier(&dir.join("package.json"))
    });
    if !declared {
        return Found::None;
    }
    let Some(script) = dirs.iter().find_map(|dir| prettier_bin(dir)) else {
        return Found::Missing(
            "el proyecto declara Prettier, pero no está instalado en node_modules: ejecuta `npm install` para que se formatee cada edición".to_owned(),
        );
    };
    Found::Ready(Formatter {
        name: "Prettier",
        program: PathBuf::from("node"),
        args: vec![
            script.to_string_lossy().into_owned(),
            "--write".to_owned(),
            "--ignore-unknown".to_owned(),
        ],
    })
}

fn package_declares_prettier(package: &Path) -> bool {
    let Some(json) = read_json(package) else {
        return false;
    };
    json.get("prettier").is_some()
        || DEPENDENCY_FIELDS.iter().any(|field| {
            json.get(field)
                .and_then(|deps| deps.get("prettier"))
                .is_some()
        })
}

/// El script de la CLI de Prettier instalado en `dir/node_modules`, según el `bin` de su paquete.
fn prettier_bin(dir: &Path) -> Option<PathBuf> {
    let package = dir.join("node_modules").join("prettier");
    let json = read_json(&package.join("package.json"))?;
    let bin = json.get("bin")?;
    let relative = bin
        .as_str()
        .or_else(|| bin.get("prettier").and_then(Value::as_str))?;
    let script = package.join(relative);
    script.is_file().then_some(script)
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

/// Ruff o Black, según lo que declare la raíz: Ruff primero, que es el que reemplaza a Black.
fn python_formatter(root: &Path) -> Option<Formatter> {
    let pyproject = fs::read_to_string(root.join("pyproject.toml")).unwrap_or_default();
    let ruff = ["ruff.toml", ".ruff.toml"]
        .iter()
        .any(|name| root.join(name).is_file())
        || pyproject.contains("[tool.ruff");
    let (name, program, args) = if ruff {
        (
            "Ruff",
            "ruff",
            vec!["format".to_owned(), "--quiet".to_owned()],
        )
    } else if pyproject.contains("[tool.black]") {
        ("Black", "black", vec!["--quiet".to_owned()])
    } else {
        return None;
    };
    Some(Formatter {
        name,
        program: venv_program(root, program).unwrap_or_else(|| PathBuf::from(program)),
        args,
    })
}

/// El ejecutable del entorno virtual del proyecto, que manda sobre el del `PATH`.
fn venv_program(root: &Path, program: &str) -> Option<PathBuf> {
    let (dir, file) = if cfg!(windows) {
        ("Scripts", format!("{program}.exe"))
    } else {
        ("bin", program.to_owned())
    };
    [".venv", "venv"]
        .iter()
        .map(|venv| root.join(venv).join(dir).join(&file))
        .find(|path| path.is_file())
}

fn run(formatter: &Formatter, root: &Path, file: &Path) -> Result<(), String> {
    let output = Command::new(&formatter.program)
        .args(&formatter.args)
        .arg(file)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| format!("no se pudo lanzar {}: {err}", formatter.program.display()))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let first = stderr.lines().find(|line| !line.trim().is_empty());
    Err(first.unwrap_or("salió con error").trim().to_owned())
}
