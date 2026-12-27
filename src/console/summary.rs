//! El cierre de una auditoría: el veredicto y las reglas que más aparecen.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::time::Duration;

use super::frame::{clock, ends, row, rule, DIM, GREEN, INNER, RED, YELLOW};
use crate::reporters::{Report, Severity};

const TOP: usize = 8;
const NAME: usize = 28;
const COUNT: usize = 6;

/// El recuadro final, terminado en salto de línea.
pub fn summary(report: &Report, elapsed: Duration, color: bool) -> String {
    let totals = &report.summary;
    let nothing = totals.files_scanned == 0 && report.diagnostics.is_empty();
    let (verdict, code) = match (totals.blocking_issues, totals.warnings) {
        _ if nothing && totals.incremental.is_some() => ("[ -- ] Sin cambios que analizar", YELLOW),
        _ if nothing => ("[ -- ] Nada que analizar: ni Python ni JS/TS", YELLOW),
        (0, 0) => ("[ OK ] Sin problemas", GREEN),
        (0, _) => ("[ OK ] Sin errores, con avisos", YELLOW),
        _ => ("[ XX ] BLOQUEADO", RED),
    };
    let mut lines = vec![
        rule(),
        row(color, code, &ends(verdict, &clock(elapsed))),
        row(
            color,
            DIM,
            &format!(
                "{} archivos   {} errores   {} avisos   {} sugerencias",
                totals.files_scanned, totals.blocking_issues, totals.warnings, totals.suggestions
            ),
        ),
    ];
    if let Some(diff) = &totals.incremental {
        let previous = diff.preexisting_issues;
        let text = format!("{previous} problemas previos sin listar");
        lines.push(row(color, DIM, &text));
    }
    lines.push(rule());
    let rules = ranking(report);
    let most = rules.first().map_or(0, |(_, _, count)| *count);
    for (name, severity, count) in rules.iter().take(TOP) {
        let (level, code) = match severity {
            Severity::Error => ("error ", RED),
            Severity::Warning => ("aviso ", YELLOW),
            Severity::Suggestion => ("estilo", DIM),
        };
        let name = format!("{level} {name}");
        lines.push(row(color, code, &chart(&name, *count, most)));
    }
    let hidden = rules.len().saturating_sub(TOP);
    if hidden > 0 {
        let noun = if hidden == 1 { "regla" } else { "reglas" };
        lines.push(row(color, DIM, &format!("... y {hidden} {noun} más")));
    }
    if !rules.is_empty() {
        lines.push(rule());
    }
    lines.join("\n") + "\n"
}

/// Reglas con su nivel y sus apariciones, de más a menos; a igualdad, por nombre.
fn ranking(report: &Report) -> Vec<(&'static str, Severity, usize)> {
    let mut counts: BTreeMap<(&'static str, Severity), usize> = BTreeMap::new();
    for diagnostic in &report.diagnostics {
        *counts
            .entry((diagnostic.rule, diagnostic.severity))
            .or_default() += 1;
    }
    let mut rules: Vec<_> = counts.into_iter().map(|((r, s), n)| (r, s, n)).collect();
    rules.sort_by_key(|&(_, _, count)| Reverse(count));
    rules
}

/// Una barra proporcional a `most`, de una marca como mínimo.
fn chart(name: &str, count: usize, most: usize) -> String {
    let room = INNER - NAME - COUNT - 2;
    let marks = (count * room).checked_div(most).unwrap_or(0).max(1);
    format!("{name:<NAME$} {:<room$} {count:>COUNT$}", "#".repeat(marks))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reporters::{Diagnostic, Incremental};

    fn report(rules: &[(&'static str, Severity, usize)]) -> Report {
        let mut report = Report::default();
        for &(rule, severity, count) in rules {
            report.diagnostics.extend((0..count).map(|_| Diagnostic {
                id: "ARGUS-TEST-001",
                severity,
                rule,
                file: "a.py".into(),
                line_start: 1,
                line_end: 1,
                message: "m".into(),
                agent_action: None,
                metric: 0,
                items: Vec::new(),
            }));
        }
        report.finalize();
        report
    }

    #[test]
    fn the_summary_ranks_rules_and_stays_aligned() {
        let found = report(&[
            ("unused-import", Severity::Warning, 1),
            ("function-too-long", Severity::Error, 200),
            ("function-too-long", Severity::Warning, 7),
        ]);
        let text = summary(&found, Duration::from_secs(3), false);
        assert!(
            text.lines().all(|l| l.chars().count() == INNER + 4),
            "{text}"
        );
        assert!(text.contains("error  function-too-long"), "{text}");
        assert!(text.contains("aviso  function-too-long"), "{text}");
        assert!(text.contains("BLOQUEADO"));
        assert!(text.find("function-too-long") < text.find("unused-import"));
        assert!(!text.contains('\x1b'));
    }

    #[test]
    fn the_verdict_follows_the_blocking_issues() {
        let mut empty = report(&[]);
        empty.summary.files_scanned = 1;
        let clean = summary(&empty, Duration::ZERO, false);
        assert!(clean.contains("Sin problemas"), "{clean}");
        let warned = report(&[("unused-import", Severity::Warning, 2)]);
        assert!(summary(&warned, Duration::ZERO, false).contains("con avisos"));
    }

    #[test]
    fn a_scan_that_reads_nothing_is_not_ok() {
        let mut nothing = report(&[]);
        let text = summary(&nothing, Duration::ZERO, false);
        assert!(text.contains("Nada que analizar"), "{text}");
        assert!(!text.contains("OK"), "{text}");
        nothing.summary.incremental = Some(Incremental::default());
        let text = summary(&nothing, Duration::ZERO, false);
        assert!(text.contains("Sin cambios que analizar"), "{text}");
    }
}
