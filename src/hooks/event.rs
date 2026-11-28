//! El evento JSON que Claude Code pasa a un hook por stdin y el contenido que tendría el archivo
//! tras la herramienta (`Write`, `Edit` o `MultiEdit`).

use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::gate::{apply_edit, apply_edits, Edit, GateError};

/// Los campos que usan los hooks; los demás se ignoran, y uno con un tipo inesperado cuenta como
/// ausente en lugar de invalidar el evento entero.
#[derive(Debug, Default)]
pub(super) struct HookEvent {
    pub cwd: Option<PathBuf>,
    pub session_id: Option<String>,
    pub tool_name: String,
    pub tool_input: ToolInput,
    pub stop_hook_active: bool,
    /// De `SessionStart`: `startup`, `resume`, `clear` o `compact`.
    pub source: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct ToolInput {
    pub file_path: Option<PathBuf>,
    pub content: Option<String>,
    pub old_string: Option<String>,
    pub new_string: Option<String>,
    pub replace_all: bool,
    pub edits: Vec<Edit>,
}

impl HookEvent {
    pub fn parse(input: &str) -> Result<Self, serde_json::Error> {
        let event: Value = serde_json::from_str(input)?;
        let tool = event.get("tool_input").unwrap_or(&Value::Null);
        let edits = tool
            .get("edits")
            .and_then(Value::as_array)
            .map(|edits| {
                edits
                    .iter()
                    .map(|edit| Edit {
                        old: text(edit, "old_string").unwrap_or_default(),
                        new: text(edit, "new_string").unwrap_or_default(),
                        replace_all: flag(edit, "replace_all"),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(Self {
            cwd: text(&event, "cwd").map(PathBuf::from),
            session_id: text(&event, "session_id"),
            tool_name: text(&event, "tool_name").unwrap_or_default(),
            stop_hook_active: flag(&event, "stop_hook_active"),
            source: text(&event, "source"),
            tool_input: ToolInput {
                file_path: text(tool, "file_path").map(PathBuf::from),
                content: text(tool, "content"),
                old_string: text(tool, "old_string"),
                new_string: text(tool, "new_string"),
                replace_all: flag(tool, "replace_all"),
                edits,
            },
        })
    }

    /// Carpeta de la sesión: `cwd` del evento o, si no viene, la del proceso.
    pub fn cwd(&self) -> PathBuf {
        self.cwd
            .clone()
            .or_else(|| env::current_dir().ok())
            .unwrap_or_default()
    }

    /// Archivo que la herramienta escribiría, absoluto (un `file_path` relativo lo es a `cwd`).
    pub fn target(&self) -> Option<PathBuf> {
        let path = self.tool_input.file_path.as_ref()?;
        Some(if path.is_absolute() {
            path.clone()
        } else {
            self.cwd().join(path)
        })
    }

    /// Contenido completo del archivo tras la herramienta; `None` si no es una herramienta que
    /// escriba y un error si la edición no se puede reconstruir sobre `current`.
    pub fn proposed(&self, current: &str) -> Option<Result<String, GateError>> {
        let input = &self.tool_input;
        match self.tool() {
            Tool::Write => input.content.clone().map(Ok),
            Tool::Edit => Some(apply_edit(
                current,
                input.old_string.as_deref()?,
                input.new_string.as_deref()?,
                input.replace_all,
            )),
            Tool::MultiEdit => Some(apply_edits(current, &input.edits)),
            Tool::Other => None,
        }
    }

    /// La herramienta reemplaza el archivo entero: no depende de su contenido actual.
    pub fn replaces_whole_file(&self) -> bool {
        matches!(self.tool(), Tool::Write)
    }

    /// Por `tool_name`; si no viene, por los campos presentes.
    fn tool(&self) -> Tool {
        let input = &self.tool_input;
        match self.tool_name.as_str() {
            "Write" => Tool::Write,
            "Edit" => Tool::Edit,
            "MultiEdit" => Tool::MultiEdit,
            "" if input.content.is_some() => Tool::Write,
            "" if !input.edits.is_empty() => Tool::MultiEdit,
            "" if input.old_string.is_some() => Tool::Edit,
            _ => Tool::Other,
        }
    }
}

enum Tool {
    Write,
    Edit,
    MultiEdit,
    Other,
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// El archivo del disco, o vacío si aún no existe. Los bytes que no son UTF-8 se sustituyen: un
/// `Edit` sobre el resto del texto sigue pudiendo reconstruirse.
pub(super) fn read_current(path: &Path) -> std::io::Result<String> {
    match fs::read(path) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(err) => Err(err),
    }
}
