//! ARGUS-SYNTAX-001: errores de sintaxis del lexer y del parser.

use super::{FileContext, SYNTAX_ERROR};
use crate::reporters::{AgentAction, Diagnostic};
use crate::syntax::TextRange;

/// Los errores del lexer y, si no los hay, el primero del parser: tras un error de gramática la
/// recuperación suele encadenar otros que no aportan nada. Su métrica es cuántas líneas tienen un
/// error de recuperación: romper otra zona de un archivo que ya tenía uno es un problema nuevo.
pub(super) fn errors(ctx: &FileContext) -> Vec<Diagnostic> {
    let last = u32::try_from(ctx.source.len().saturating_sub(1)).unwrap_or(u32::MAX);
    let diagnostic = |range: TextRange, message: String| {
        let start = ctx.lines.line(range.start.min(last));
        let end = ctx.lines.line(range.end.saturating_sub(1)).max(start);
        let action = AgentAction::new(
            "fix_syntax",
            "Corregir el error de sintaxis; el resto del archivo se analizó con recuperación de errores.",
        );
        SYNTAX_ERROR.diagnostic(ctx.file, (start, end), message, Some(action))
    };
    let mut out: Vec<Diagnostic> = ctx
        .lexed
        .errors
        .iter()
        .map(|error| diagnostic(error.range, error.kind.to_string()))
        .collect();
    let errors = ctx
        .semantic
        .map(|s| s.parse_errors.as_slice())
        .unwrap_or_default();
    if let (true, Some(error)) = (out.is_empty(), errors.first()) {
        let mut lines: Vec<u32> = errors
            .iter()
            .map(|e| ctx.lines.line(e.range.start))
            .collect();
        lines.sort_unstable();
        lines.dedup();
        let count = u32::try_from(lines.len()).unwrap_or(u32::MAX);
        let message = format!("Error de sintaxis: {}", error.message);
        out.push(diagnostic(error.range, message).with_metric(count));
    }
    out
}
