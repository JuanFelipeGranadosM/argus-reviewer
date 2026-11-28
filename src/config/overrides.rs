//! `[[overrides]]`: presupuestos y niveles de regla para una parte del proyecto. Así un proyecto que
//! adopta Argus aplica rigor a sus módulos nuevos y otra vara a los tests, los scripts o un archivo
//! registro heredado, sin apagar una regla en todo el proyecto ni excluir el archivo (un archivo
//! excluido pierde también las reglas de seguridad y de sintaxis).
//!
//! ```toml
//! [[overrides]]
//! paths = ["tests/**", "*.test.ts"]
//! budgets = { max_function_lines = 120 }
//! rules = { "ARGUS-DUP-001" = "warning" }
//! ```
//!
//! Las rutas son relativas a la raíz del proyecto. Un patrón sin `/` vale para cualquier componente
//! de la ruta (`tests`, `*.test.ts`); uno con `/` se ancla en la raíz y abarca también lo que hay dentro
//! de la carpeta que nombra (`src/nuevo`). `*` y `?` no cruzan `/`; `**` abarca cualquier número de
//! carpetas. Si varios coinciden, se aplican en orden y gana el último.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::{Budgets, Config, Level};

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Override {
    pub paths: Vec<String>,
    pub budgets: BudgetsPatch,
    pub rules: BTreeMap<String, Level>,
}

/// Los presupuestos que un override cambia; el resto, los de `[budgets]`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BudgetsPatch {
    pub max_file_lines: Option<u32>,
    pub max_function_lines: Option<u32>,
    pub max_parameters: Option<u32>,
    pub max_cyclomatic_complexity: Option<u32>,
    pub max_comment_to_code_ratio: Option<f64>,
}

impl Override {
    fn applies_to(&self, file: &str) -> bool {
        self.paths.iter().any(|pattern| matches_path(pattern, file))
    }
}

impl Config {
    /// Los presupuestos de `file` (ruta relativa a la raíz, con `/`).
    pub fn budgets_for(&self, file: &str) -> Budgets {
        let mut budgets = self.budgets.clone();
        for patch in self
            .overrides
            .iter()
            .filter(|o| o.applies_to(file))
            .map(|o| &o.budgets)
        {
            let pairs = [
                (&mut budgets.max_file_lines, patch.max_file_lines),
                (&mut budgets.max_function_lines, patch.max_function_lines),
                (&mut budgets.max_parameters, patch.max_parameters),
                (
                    &mut budgets.max_cyclomatic_complexity,
                    patch.max_cyclomatic_complexity,
                ),
            ];
            for (slot, value) in pairs {
                if let Some(value) = value {
                    *slot = value;
                }
            }
            if let Some(ratio) = patch.max_comment_to_code_ratio {
                budgets.max_comment_to_code_ratio = ratio;
            }
        }
        budgets
    }

    /// El nivel que fijan `[rules]` y los overrides de `file` para la regla `id`, si alguno lo fija.
    pub fn level_for(&self, file: &str, id: &str) -> Option<Level> {
        self.overrides
            .iter()
            .rev()
            .filter(|o| o.applies_to(file))
            .find_map(|o| o.rules.get(id).copied())
            .or_else(|| self.rules.get(id).copied())
    }
}

/// `pattern` abarca la ruta relativa `file`.
pub(super) fn matches_path(pattern: &str, file: &str) -> bool {
    let pattern = pattern.trim_start_matches("./").trim_end_matches('/');
    let parts: Vec<&str> = file.split('/').collect();
    if !pattern.contains('/') {
        return parts.iter().any(|part| matches_segment(pattern, part));
    }
    let globs: Vec<&str> = pattern.split('/').collect();
    (1..=parts.len()).any(|n| matches_segments(&globs, parts.get(..n).unwrap_or_default()))
}

fn matches_segments(globs: &[&str], parts: &[&str]) -> bool {
    match (globs.split_first(), parts.split_first()) {
        (None, None) => true,
        (Some((&"**", rest)), _) => {
            matches_segments(rest, parts)
                || parts
                    .split_first()
                    .is_some_and(|(_, tail)| matches_segments(globs, tail))
        }
        (Some((glob, rest)), Some((part, tail))) => {
            matches_segment(glob, part) && matches_segments(rest, tail)
        }
        _ => false,
    }
}

/// `*` y `?` dentro de un componente.
fn matches_segment(glob: &str, text: &str) -> bool {
    let glob: Vec<char> = glob.chars().collect();
    let text: Vec<char> = text.chars().collect();
    matches_chars(&glob, &text)
}

fn matches_chars(glob: &[char], text: &[char]) -> bool {
    match glob.split_first() {
        None => text.is_empty(),
        Some(('*', rest)) => {
            (0..=text.len()).any(|skip| matches_chars(rest, text.get(skip..).unwrap_or_default()))
        }
        Some((c, rest)) => text
            .split_first()
            .is_some_and(|(t, tail)| (*c == '?' || c == t) && matches_chars(rest, tail)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn path_patterns() {
        assert!(matches_path("tests", "server/tests/a.ts"));
        assert!(matches_path("*.test.ts", "src/a.test.ts"));
        assert!(!matches_path("*.test.ts", "src/a.ts"));
        assert!(matches_path("src/nuevo", "src/nuevo/x/a.ts"));
        assert!(matches_path("src/nuevo/**", "src/nuevo/a.ts"));
        assert!(matches_path("**/legacy/*.py", "a/b/legacy/m.py"));
        assert!(!matches_path("src/nuevo", "lib/src/nuevo/a.ts"));
        assert!(!matches_path("src/*.ts", "src/x/a.ts"));
        assert!(matches_path(
            "server/src/routes/api.ts",
            "server/src/routes/api.ts"
        ));
    }

    #[test]
    fn the_last_matching_override_wins_and_the_rest_keep_the_defaults() {
        let text = "[budgets]\nmax_parameters = 4\n[rules]\n\"ARGUS-DUP-001\" = \"off\"\n\
            [[overrides]]\npaths = [\"tests\"]\nbudgets = { max_function_lines = 120 }\n\
            rules = { \"duplicate-function\" = \"warning\" }\n\
            [[overrides]]\npaths = [\"tests/e2e\"]\nbudgets = { max_function_lines = 200 }\n";
        let config = Config::parse(text, Path::new("t")).unwrap_or_default();
        let unit = config.budgets_for("tests/a.test.ts");
        assert_eq!((unit.max_function_lines, unit.max_parameters), (120, 4));
        assert_eq!(config.budgets_for("tests/e2e/b.ts").max_function_lines, 200);
        assert_eq!(config.budgets_for("src/a.ts").max_function_lines, 60);
        assert_eq!(
            config.level_for("tests/a.ts", "ARGUS-DUP-001"),
            Some(Level::Warning)
        );
        assert_eq!(
            config.level_for("src/a.ts", "ARGUS-DUP-001"),
            Some(Level::Off)
        );
    }
}
