//! Texto compacto que recibe el agente cuando un hook lo frena: una línea por problema bloqueante con
//! la corrección escrita.

use crate::reporters::{Diagnostic, Report, Severity};

/// Problemas listados como máximo; el resto se resume en una línea.
const MAX_LISTED: usize = 12;

/// `ARGUS-XXX-NNN ruta:línea — mensaje. Haz: instrucción` por cada diagnóstico bloqueante de `report`
/// cuya regla no esté en `skip`. Vacío si no queda ninguno.
pub(super) fn blocking_lines(report: &Report, skip: &[&str]) -> Vec<String> {
    let blocking: Vec<&Diagnostic> = report
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error && !skip.contains(&d.id))
        .collect();
    let mut lines: Vec<String> = blocking.iter().take(MAX_LISTED).map(|d| line(d)).collect();
    if blocking.len() > MAX_LISTED {
        lines.push(format!(
            "… y {} problemas bloqueantes más.",
            blocking.len() - MAX_LISTED
        ));
    }
    lines
}

fn line(diagnostic: &Diagnostic) -> String {
    let message = one_line(&diagnostic.message);
    let message = message.trim_end_matches('.');
    let head = format!(
        "{} {}:{} — {message}.",
        diagnostic.id, diagnostic.file, diagnostic.line_start
    );
    match diagnostic.agent_action.as_ref() {
        Some(action) if !action.instruction.trim().is_empty() => {
            format!("{head} Haz: {}", one_line(&action.instruction))
        }
        _ => head,
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
