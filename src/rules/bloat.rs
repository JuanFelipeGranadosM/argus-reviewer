use super::{apply_levels, FileContext, Rule};
use crate::config::Config;
use crate::reporters::{AgentAction, Diagnostic, Severity};
use crate::syntax::LineIndex;

pub(super) const FILE_TOO_LONG: Rule = Rule {
    id: "ARGUS-BLOAT-001",
    name: "file-too-long",
    severity: Severity::Error,
};

pub(super) fn check(ctx: &FileContext, out: &mut Vec<Diagnostic>) {
    let code = ctx.code.file();
    let physical = ctx.lines.line_count();
    out.extend(file_too_long(
        ctx.file,
        (code, physical),
        ctx.budgets.max_file_lines,
        CODE_LINES,
    ));
}

/// Qué cuenta la medida, para el mensaje.
const CODE_LINES: &str = "líneas de código (sin blancas, comentarios, docstrings ni imports)";

/// ARGUS-BLOAT-001 de un archivo demasiado grande para analizarlo entero: contar sus líneas basta para
/// saber si pasa del presupuesto. Con los niveles de `[rules]` aplicados.
pub fn oversized_file(file: &str, source: &str, config: &Config) -> Vec<Diagnostic> {
    let lines = LineIndex::new(source).line_count();
    let max = config.budgets.max_file_lines;
    let mut out: Vec<Diagnostic> = file_too_long(file, (lines, lines), max, "líneas")
        .into_iter()
        .collect();
    apply_levels(config, &mut out);
    out
}

/// `lines` es la medida y las líneas físicas, que dan el rango del diagnóstico.
fn file_too_long(
    file: &str,
    (lines, physical): (u32, u32),
    max: u32,
    unit: &str,
) -> Option<Diagnostic> {
    if lines <= max {
        return None;
    }
    let action = AgentAction::new(
        "split_module",
        format!(
            "Dividir el archivo en módulos cohesivos de como máximo {max} líneas de código y actualizar los imports que lo referencian."
        ),
    );
    let message = format!("El archivo tiene {lines} {unit}; el presupuesto es {max}.");
    let diagnostic = FILE_TOO_LONG.diagnostic(file, (1, physical), message, Some(action));
    Some(diagnostic.with_metric(lines))
}
