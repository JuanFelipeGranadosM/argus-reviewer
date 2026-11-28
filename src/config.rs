//! Lectura de `.argus.toml`. Las secciones que aún no tienen reglas (`clones`, `refactor`) se aceptan
//! y se ignoran; dentro de las demás una clave desconocida es un error. En `typing` y `security` se
//! aceptan todas las claves de la especificación aunque alguna aún no tenga regla.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

mod notices;
mod overrides;

pub use overrides::{BudgetsPatch, Override};

pub const CONFIG_FILE: &str = ".argus.toml";

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("no se pudo leer {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path} no es válido: {source}")]
    Invalid {
        path: PathBuf,
        source: Box<toml::de::Error>,
    },
    #[error("{path}: `[rules]` nombra una regla que no existe: {id}{hint}")]
    UnknownRule {
        path: PathBuf,
        id: String,
        hint: String,
    },
    #[error("{path}: `[general] languages` admite python, javascript y typescript, no {language}")]
    UnknownLanguage { path: PathBuf, language: String },
}

/// Lenguajes que admite `[general] languages`.
const LANGUAGES: &[&str] = &["python", "javascript", "typescript"];

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub budgets: Budgets,
    pub typing: Typing,
    pub security: Security,
    pub style: Style,
    pub gate: Gate,
    /// Nivel de cada regla por ID (`"ARGUS-IDIOM-002" = "off"`): cada equipo apaga, suaviza o
    /// endurece las reglas que no encajan con su forma de programar.
    pub rules: BTreeMap<String, Level>,
    /// Lo que el archivo dice sin efecto ([`notices`]); la CLI lo avisa con [`Config::noticed`].
    #[serde(skip)]
    pub notices: Vec<String>,
    /// Presupuestos y niveles por ruta ([`overrides`]), en el orden del archivo.
    pub overrides: Vec<Override>,
}

/// Ordenados de más laxo a más estricto.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Off,
    Suggestion,
    Warning,
    Error,
}

/// Convención de nombres de funciones. `auto` la deduce de cada archivo (la consistencia dentro de un
/// módulo es lo que más importa, PEP 8); una convención explícita se exige en todo el proyecto.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Deserialize)]
pub enum Naming {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "snake_case")]
    SnakeCase,
    #[serde(rename = "camelCase")]
    CamelCase,
    #[serde(rename = "off")]
    Off,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Style {
    pub python_function_naming: Naming,
    pub js_function_naming: Naming,
}

/// Puerta previa a la escritura (`argus check`, hook `PreToolUse`): deniega la edición de un agente
/// que introduce o empeora un problema bloqueante.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Gate {
    /// Con `false`, la puerta permite toda edición sin analizarla.
    pub enabled: bool,
    /// Si argus falla (código 2), el hook permite la edición en lugar de denegarla.
    pub fail_open: bool,
}

impl Default for Gate {
    fn default() -> Self {
        Self {
            enabled: true,
            fail_open: true,
        }
    }
}

/// Siempre excluidos, se configure lo que se configure: analizar dependencias o artefactos de build
/// solo produce ruido. Las entradas ocultas (`.git`, `.venv`, ...) también se omiten siempre.
pub const BUILTIN_EXCLUDES: &[&str] = &[
    "node_modules",
    "venv",
    "site-packages",
    "dist",
    "build",
    "__pycache__",
    "target",
];

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct General {
    pub languages: Vec<String>,
    /// Exclusiones adicionales a [`BUILTIN_EXCLUDES`].
    pub exclude: Vec<String>,
    pub entrypoints: Vec<String>,
}

impl Default for General {
    fn default() -> Self {
        Self {
            languages: vec!["python".into(), "javascript".into(), "typescript".into()],
            exclude: Vec::new(),
            entrypoints: Vec::new(),
        }
    }
}

impl General {
    pub fn all_excludes(&self) -> Vec<String> {
        BUILTIN_EXCLUDES
            .iter()
            .map(|e| (*e).to_owned())
            .chain(self.exclude.iter().cloned())
            .collect()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Budgets {
    /// Líneas de código del archivo, sin blancas, comentarios, docstrings ni imports.
    pub max_file_lines: u32,
    /// Líneas de código propias de una función, sin blancas, comentarios ni docstring.
    pub max_function_lines: u32,
    pub max_parameters: u32,
    pub max_cyclomatic_complexity: u32,
    pub max_comment_to_code_ratio: f64,
}

impl Default for Budgets {
    fn default() -> Self {
        Self {
            max_file_lines: 320,
            max_function_lines: 60,
            max_parameters: 5,
            max_cyclomatic_complexity: 12,
            max_comment_to_code_ratio: 0.25,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Typing {
    pub require_python_param_types: bool,
    pub require_python_return_types: bool,
    pub forbid_ts_explicit_any: bool,
    pub check_unawaited_async: bool,
    pub infer_structural_shapes: bool,
}

impl Default for Typing {
    fn default() -> Self {
        Self {
            require_python_param_types: true,
            require_python_return_types: true,
            forbid_ts_explicit_any: true,
            check_unawaited_async: true,
            infer_structural_shapes: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Security {
    pub forbid_empty_catch: bool,
    pub forbid_interpolated_sql: bool,
    pub forbid_dynamic_eval: bool,
}

impl Default for Security {
    fn default() -> Self {
        Self {
            forbid_empty_catch: true,
            forbid_interpolated_sql: true,
            forbid_dynamic_eval: true,
        }
    }
}

impl Config {
    pub fn parse(text: &str, path: &Path) -> Result<Self, ConfigError> {
        let invalid = |source| ConfigError::Invalid {
            path: path.to_path_buf(),
            source: Box::new(source),
        };
        let table: toml::Table = toml::from_str(text).map_err(invalid)?;
        let mut config: Self = toml::from_str(text).map_err(invalid)?;
        config.notices = notices::inert(&table);
        if let Some(language) = config
            .general
            .languages
            .iter()
            .find(|l| !LANGUAGES.iter().any(|known| known.eq_ignore_ascii_case(l)))
        {
            return Err(ConfigError::UnknownLanguage {
                path: path.to_path_buf(),
                language: language.clone(),
            });
        }
        config.rules = rule_ids(std::mem::take(&mut config.rules), path)?;
        for entry in &mut config.overrides {
            entry.rules = rule_ids(std::mem::take(&mut entry.rules), path)?;
        }
        Ok(config)
    }

    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let text = fs::read_to_string(path).map_err(|source| ConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::parse(&text, path)
    }

    /// `explicit` tiene prioridad; si no, se usa `<root>/.argus.toml` cuando existe; si no, los valores por defecto.
    pub fn discover(root: &Path, explicit: Option<&Path>) -> Result<Self, ConfigError> {
        if let Some(path) = explicit {
            return Self::load(path);
        }
        let candidate = root.join(CONFIG_FILE);
        if root.is_dir() && candidate.is_file() {
            return Self::load(&candidate);
        }
        Ok(Self::default())
    }

    /// Como [`Config::discover`], pero busca el `.argus.toml` en `start` (o en su carpeta, si es un
    /// archivo) y en las carpetas superiores, hasta la raíz del repositorio git que la contiene y sin
    /// llegar a la carpeta personal: `argus scan src/lib` revisa con la configuración del proyecto.
    pub fn discover_upward(start: &Path, explicit: Option<&Path>) -> Result<Self, ConfigError> {
        if explicit.is_some() {
            return Self::discover(start, explicit);
        }
        let Ok(absolute) = std::path::absolute(start) else {
            return Self::discover(start, None);
        };
        let first = if absolute.is_file() {
            absolute.parent().unwrap_or(&absolute)
        } else {
            &absolute
        };
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
        for dir in first.ancestors() {
            if home.as_deref().is_some_and(|home| dir == Path::new(home)) {
                break;
            }
            let candidate = dir.join(CONFIG_FILE);
            if candidate.is_file() {
                return Self::load(&candidate);
            }
            if dir.join(".git").exists() {
                break;
            }
        }
        Ok(Self::default())
    }
}

/// Los niveles de `[rules]` con cada regla por su ID, aunque se escribiera con su nombre corto.
fn rule_ids(
    written: BTreeMap<String, Level>,
    path: &Path,
) -> Result<BTreeMap<String, Level>, ConfigError> {
    written
        .into_iter()
        .map(|(name, level)| match notices::rule_id(&name) {
            Some(id) => Ok((id.to_owned(), level)),
            None => Err(ConfigError::UnknownRule {
                path: path.to_path_buf(),
                hint: notices::closest_rule(&name)
                    .map(|id| format!(" (¿quisiste decir {id}?)"))
                    .unwrap_or_default(),
                id: name,
            }),
        })
        .collect()
}

#[cfg(test)]
mod tests;
