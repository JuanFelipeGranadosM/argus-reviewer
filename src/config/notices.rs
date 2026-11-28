//! Lo que `.argus.toml` acepta pero no cambia nada: secciones y claves de la especificación que aún no
//! tienen regla, y secciones desconocidas. No es un error (el archivo sigue siendo válido), pero quien
//! las escribe cree que controlan algo; la CLI las avisa por stderr con la alternativa que sí funciona.

use super::Config;
use crate::rules;
use crate::similar::distance;

/// Secciones con efecto: el resto se ignora.
const SECTIONS: &[&str] = &[
    "general",
    "budgets",
    "typing",
    "security",
    "style",
    "gate",
    "rules",
    "overrides",
];

/// Claves aceptadas que aún no tienen regla, con su sección.
const INERT_KEYS: &[(&str, &str)] = &[
    ("general", "entrypoints"),
    ("typing", "check_unawaited_async"),
    ("typing", "infer_structural_shapes"),
];

/// Avisos para lo que `table` contiene sin efecto.
pub(super) fn inert(table: &toml::Table) -> Vec<String> {
    let mut found = Vec::new();
    for section in table.keys().filter(|k| !SECTIONS.contains(&k.as_str())) {
        found.push(match section.as_str() {
            "clones" => "[clones] aún no tiene efecto: ARGUS-DUP-001 se apaga con `[rules] \"ARGUS-DUP-001\" = \"off\"`".to_owned(),
            "refactor" => "[refactor] aún no tiene efecto".to_owned(),
            other => format!("la sección [{other}] no existe y se ignora"),
        });
    }
    for (section, key) in INERT_KEYS {
        let present = table
            .get(*section)
            .and_then(toml::Value::as_table)
            .is_some_and(|t| t.contains_key(*key));
        if present {
            found.push(format!("[{section}] {key} aún no tiene efecto"));
        }
    }
    found
}

/// El ID de la regla que `written` quiso nombrar en `[rules]`: el propio ID en otras mayúsculas o su
/// nombre corto (`duplicate-function`). `None` si no es ninguna.
pub(super) fn rule_id(written: &str) -> Option<&'static str> {
    rules::catalog()
        .find(|(id, name)| id.eq_ignore_ascii_case(written) || name.eq_ignore_ascii_case(written))
        .map(|(id, _)| id)
}

/// Sugerencia para un nombre de regla que no existe: el ID o nombre corto más parecido, si se parece.
pub(super) fn closest_rule(written: &str) -> Option<&'static str> {
    let written = written.to_ascii_lowercase();
    rules::catalog()
        .flat_map(|(id, name)| {
            [
                (distance(&written, &id.to_ascii_lowercase()), id),
                (distance(&written, name), id),
            ]
        })
        .filter(|(d, _)| *d <= 3)
        .min_by_key(|(d, _)| *d)
        .map(|(_, id)| id)
}

impl Config {
    /// Escribe por stderr los avisos de la configuración y la devuelve: solo la CLI lo llama, los hooks
    /// no ensucian la salida del agente.
    #[must_use]
    pub fn noticed(self) -> Self {
        for notice in &self.notices {
            eprintln!("argus: .argus.toml: {notice}");
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_are_found_by_id_or_short_name() {
        assert_eq!(rule_id("duplicate-function"), Some("ARGUS-DUP-001"));
        assert_eq!(rule_id("argus-dup-001"), Some("ARGUS-DUP-001"));
        assert_eq!(rule_id("nada"), None);
        assert_eq!(closest_rule("ARGUS-DUP-01"), Some("ARGUS-DUP-001"));
        assert_eq!(closest_rule("duplicate-functions"), Some("ARGUS-DUP-001"));
        assert_eq!(closest_rule("totalmente-otra-cosa"), None);
    }
}
