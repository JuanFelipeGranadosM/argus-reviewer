//! La puerta protege su propia configuración: una escritura del agente en el `.argus.toml` de la raíz
//! que apague la puerta, suba presupuestos, baje el nivel de una regla, añada exclusiones o quite
//! lenguajes se deniega, igual que una que deje el archivo inválido. Endurecer siempre se permite.

use std::path::Path;

use crate::config::{Budgets, Config};
use crate::rules;

/// Qué afloja `new` respecto a `old`, en frases cortas; vacío si no afloja nada.
pub(super) fn weakened(old: &Config, new: &Config) -> Vec<String> {
    let mut found = Vec::new();
    if old.gate.enabled && !new.gate.enabled {
        found.push("apaga la puerta ([gate] enabled = false)".to_owned());
    }
    if !old.gate.fail_open && new.gate.fail_open {
        found.push("activa [gate] fail_open".to_owned());
    }
    budgets(&old.budgets, &new.budgets, &mut found);
    for language in &old.general.languages {
        let kept = new
            .general
            .languages
            .iter()
            .any(|l| l.eq_ignore_ascii_case(language));
        if !kept {
            found.push(format!("deja de analizar {language}"));
        }
    }
    for pattern in new
        .general
        .exclude
        .iter()
        .filter(|p| !old.general.exclude.contains(p))
    {
        found.push(format!("excluye `{pattern}`"));
    }
    for id in rules::ids() {
        let (before, after) = (
            rules::effective_level(old, id),
            rules::effective_level(new, id),
        );
        if let (Some(before), Some(after)) = (before, after) {
            if after < before {
                found.push(format!("baja {id} de {before:?} a {after:?}").to_lowercase());
            }
        }
    }
    switches(old, new, &mut found);
    if new.overrides.iter().any(|o| !old.overrides.contains(o)) {
        found.push("añade o cambia [[overrides]]".to_owned());
    }
    found
}

fn budgets(old: &Budgets, new: &Budgets, found: &mut Vec<String>) {
    let pairs = [
        ("max_file_lines", old.max_file_lines, new.max_file_lines),
        (
            "max_function_lines",
            old.max_function_lines,
            new.max_function_lines,
        ),
        ("max_parameters", old.max_parameters, new.max_parameters),
        (
            "max_cyclomatic_complexity",
            old.max_cyclomatic_complexity,
            new.max_cyclomatic_complexity,
        ),
    ];
    for (name, before, after) in pairs {
        if after > before {
            found.push(format!("sube {name} de {before} a {after}"));
        }
    }
    if new.max_comment_to_code_ratio > old.max_comment_to_code_ratio {
        found.push("sube max_comment_to_code_ratio".to_owned());
    }
}

fn switches(old: &Config, new: &Config, found: &mut Vec<String>) {
    let pairs = [
        (
            "require_python_param_types",
            old.typing.require_python_param_types,
            new.typing.require_python_param_types,
        ),
        (
            "require_python_return_types",
            old.typing.require_python_return_types,
            new.typing.require_python_return_types,
        ),
        (
            "forbid_ts_explicit_any",
            old.typing.forbid_ts_explicit_any,
            new.typing.forbid_ts_explicit_any,
        ),
        (
            "forbid_empty_catch",
            old.security.forbid_empty_catch,
            new.security.forbid_empty_catch,
        ),
        (
            "forbid_interpolated_sql",
            old.security.forbid_interpolated_sql,
            new.security.forbid_interpolated_sql,
        ),
        (
            "forbid_dynamic_eval",
            old.security.forbid_dynamic_eval,
            new.security.forbid_dynamic_eval,
        ),
    ];
    for (name, before, after) in pairs {
        if before && !after {
            found.push(format!("desactiva {name}"));
        }
    }
}

/// Motivo para denegar el contenido `proposed` del `.argus.toml` en `path`, o `None` si no afloja
/// la configuración `current`.
pub(super) fn denial(current: &Config, proposed: &str, path: &Path) -> Option<String> {
    let new = match Config::parse(proposed, path) {
        Ok(new) => new,
        Err(err) => {
            return Some(format!(
                "Argus: la configuración propuesta no es válida ({err}). Corrígela y vuelve a escribirla."
            ))
        }
    };
    let found = weakened(current, &new);
    if found.is_empty() {
        return None;
    }
    Some(format!(
        "Argus: esta edición de .argus.toml afloja la puerta: {}. La configuración de Argus la decide el usuario; pídele que haga él el cambio o deja el archivo como está.",
        found.join("; ")
    ))
}
