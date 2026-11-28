//! Hooks de agentes (D19): `argus hook claude <pre|stop|session|prompt|format>` traduce los eventos de
//! Claude Code a la puerta (`gate::check`), al modo incremental (`scan::diff_turn`), al mapa de
//! contexto, al cierre del estado de un turno interrumpido y al formateador del proyecto.
//!
//! Un hook nunca debe dejar al agente sin poder trabajar por un fallo de argus: el proceso sale
//! siempre con 0, los errores internos se avisan por stderr y la edición se permite, salvo que el
//! proyecto pida lo contrario con `[gate] fail_open = false`. `ARGUS_GATE=off` apaga todos los hooks.

pub mod claude;
mod config_guard;
mod event;
mod format;
mod message;
mod stop;
mod turn;

use std::env;
use std::path::{Path, PathBuf};

use crate::config::CONFIG_FILE;

/// Lo que el hook escribe: `stdout` es la respuesta JSON para el agente (ninguna = permitir sin
/// comentarios) y `warning`, un aviso para stderr.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Response {
    pub stdout: Option<String>,
    pub warning: Option<String>,
}

impl Response {
    fn allow() -> Self {
        Self::default()
    }

    fn reply(json: &serde_json::Value) -> Self {
        Self {
            stdout: Some(json.to_string()),
            warning: None,
        }
    }

    fn warn(message: impl Into<String>) -> Self {
        Self {
            stdout: None,
            warning: Some(message.into()),
        }
    }
}

/// `ARGUS_GATE=off` (también `0` o `false`) desactiva los hooks sin tocar la configuración.
fn switched_off() -> bool {
    env::var("ARGUS_GATE").is_ok_and(|value| {
        let value = value.trim();
        ["off", "0", "false"]
            .iter()
            .any(|off| value.eq_ignore_ascii_case(off))
    })
}

/// La carpeta de trabajo del repositorio git que contiene `start` (la primera con un `.git` válido),
/// buscando desde su ancestro más cercano que exista.
fn git_root(start: &Path) -> Option<PathBuf> {
    let existing = start.ancestors().find(|dir| dir.is_dir())?;
    existing
        .ancestors()
        .find(|dir| is_git_marker(&dir.join(".git")))
        .map(Path::to_path_buf)
}

/// Un `.git` de verdad: una carpeta con `HEAD` o el archivo de un worktree (`gitdir: <ruta>`) que
/// apunta a una carpeta existente. Un `.git` cualquiera no basta para cambiar la raíz del proyecto, y
/// con ella la configuración y el índice de clones.
fn is_git_marker(marker: &Path) -> bool {
    if marker.is_dir() {
        return marker.join("HEAD").is_file();
    }
    let Ok(text) = std::fs::read_to_string(marker) else {
        return false;
    };
    let Some(target) = text.trim().strip_prefix("gitdir:").map(str::trim) else {
        return false;
    };
    let target = Path::new(target);
    let target = if target.is_absolute() {
        target.to_path_buf()
    } else {
        marker.parent().unwrap_or(marker).join(target)
    };
    target.join("HEAD").is_file()
}

/// La ruta es un `.git` o está dentro de uno: el agente no debe crear marcadores de repositorio (que
/// moverían la raíz) ni tocar los ganchos y la configuración de git con `Write`/`Edit`.
fn inside_git_dir(path: &Path) -> bool {
    path.components()
        .any(|part| part.as_os_str().eq_ignore_ascii_case(".git"))
}

/// `target` es el `.argus.toml` de `root` o, fuera de git (`loose`), cualquier `.argus.toml`: un
/// marcador de proyecto escrito después puede hacer de su carpeta la raíz. En Windows y macOS el
/// sistema de archivos no distingue mayúsculas: `.ARGUS.TOML` es el mismo archivo aunque aún no exista.
fn is_config_file(target: &Path, root: &Path, loose: bool) -> bool {
    let insensitive = cfg!(any(windows, target_os = "macos"));
    let named = target.file_name().is_some_and(|name| {
        if insensitive {
            name.eq_ignore_ascii_case(CONFIG_FILE)
        } else {
            name == CONFIG_FILE
        }
    });
    named && (loose || target.parent() == Some(root))
}

/// Archivos que marcan la raíz de un proyecto fuera de git.
const PROJECT_MARKERS: &[&str] = &[
    CONFIG_FILE,
    "package.json",
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "tsconfig.json",
    "requirements.txt",
];

/// Fuera de git, archivos que la puerta recorre como mucho: sin repositorio no hay límite natural
/// del proyecto (la carpeta personal o `Documents`) y el hook debe responder dentro de su timeout.
pub(super) const LOOSE_MAX_FILES: usize = 2000;

/// La raíz de `start` fuera de git, sin llegar a la carpeta personal: el ancestro más cercano con un
/// `.argus.toml` (el proyecto que el usuario configuró) o, si no hay ninguno, el más lejano con un
/// marcador de proyecto ([`PROJECT_MARKERS`]). Un `package.json` o un `pyproject.toml` que el agente
/// escribe en una subcarpeta no mueve la raíz (ni con ella el índice de clones y la configuración),
/// uno suelto en una carpeta superior no anula el `.argus.toml` del proyecto, y uno en la carpeta
/// personal no la convierte en el proyecto. Escribir un `.argus.toml` que afloje la configuración
/// se deniega en cualquier carpeta ([`is_config_file`]).
fn marked_root(start: &Path) -> Option<PathBuf> {
    let start = crate::gate::canonicalize_lenient(start);
    let home = home_dir().map(|home| crate::gate::canonicalize_lenient(&home));
    let candidates: Vec<&Path> = start
        .ancestors()
        .take_while(|dir| home.as_deref().is_none_or(|home| !home.starts_with(dir)))
        .filter(|dir| dir.is_dir())
        .collect();
    let configured = candidates
        .iter()
        .find(|dir| dir.join(CONFIG_FILE).is_file());
    configured
        .or_else(|| {
            candidates
                .iter()
                .rev()
                .find(|dir| PROJECT_MARKERS.iter().any(|m| dir.join(m).is_file()))
        })
        .map(|dir| dir.to_path_buf())
}

fn home_dir() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    env::var_os(name)
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
}

/// Raíz de un archivo fuera de git: su proyecto marcado o, si no lo hay, su carpeta.
fn loose_root(file: &Path) -> PathBuf {
    let dir = file
        .ancestors()
        .skip(1)
        .find(|d| d.is_dir())
        .unwrap_or(file);
    marked_root(dir).unwrap_or_else(|| dir.to_path_buf())
}
