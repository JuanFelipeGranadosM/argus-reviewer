//! Los fotogramas de la consola como texto. Solo ASCII en el dibujo, para que se vea igual en
//! cualquier terminal y tipografía.

use std::time::Duration;

use crate::progress::{Phase, Snapshot, Step};

/// Columnas entre los bordes `| ` y ` |`.
pub(super) const INNER: usize = 68;
const BAR: usize = 24;
const SPINNER: &[char] = &['|', '/', '-', '\\'];

pub(super) const RED: &str = "\x1b[31;1m";
pub(super) const GREEN: &str = "\x1b[32m";
pub(super) const YELLOW: &str = "\x1b[33;1m";
pub(super) const CYAN: &str = "\x1b[36;1m";
pub(super) const DIM: &str = "\x1b[2m";
const RESET: &str = "\x1b[0m";

const LOGO: &[&str] = &[
    r"    _    ____   ____ _   _ ____        .-------.",
    r"   / \  |  _ \ / ___| | | / ___|     .'  .---.  '.",
    r"  / _ \ | |_) | |  _| | | \___ \    <   ( (@) )   >",
    r" / ___ \|  _ <| |_| | |_| |___) |    '.  '---'  .'",
    r"/_/   \_\_| \_\\____|\___/|____/       '-------'",
];

pub(super) fn paint(color: bool, code: &str, text: &str) -> String {
    if color {
        format!("{code}{text}{RESET}")
    } else {
        text.to_owned()
    }
}

pub(super) fn logo(color: bool) -> Vec<String> {
    LOGO.iter().map(|line| paint(color, CYAN, line)).collect()
}

pub(super) fn rule() -> String {
    format!("+{}+", "-".repeat(INNER + 2))
}

/// Una fila entre bordes; `text` se recorta o se rellena hasta [`INNER`] antes de pintarlo.
pub(super) fn row(color: bool, code: &str, text: &str) -> String {
    let cut: String = text.chars().take(INNER).collect();
    format!("| {} |", paint(color, code, &format!("{cut:<INNER$}")))
}

/// `left` y `right` en los extremos de una fila.
pub(super) fn ends(left: &str, right: &str) -> String {
    let room = INNER.saturating_sub(right.chars().count() + 1);
    let left = tail(left, room);
    format!("{left:<room$} {right}")
}

/// El final de `text` si no cabe en `width`: en una ruta es lo que la distingue.
pub(super) fn tail(text: &str, width: usize) -> String {
    let count = text.chars().count();
    if count <= width {
        return text.to_owned();
    }
    let kept = width.saturating_sub(3);
    let end: String = text.chars().skip(count - kept).collect();
    format!("...{end}")
}

pub(super) fn clock(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    let tenths = elapsed.subsec_millis() / 100;
    format!("{:02}:{:02}.{tenths}", seconds / 60, seconds % 60)
}

/// `[#########>....]`, llena si `done` alcanza a `total`.
fn bar(done: usize, total: usize) -> String {
    let filled = (done.min(total) * BAR).checked_div(total).unwrap_or(0);
    let head = usize::from(filled < BAR);
    format!(
        "[{}{}{}]",
        "#".repeat(filled),
        ">".repeat(head),
        ".".repeat(BAR - filled - head)
    )
}

fn count(step: &Step) -> String {
    if step.total == 0 {
        return String::new();
    }
    let percent = step.done.min(step.total) * 100 / step.total;
    let (bar, done, total) = (bar(step.done, step.total), step.done, step.total);
    format!("{bar} {percent:>3}%  {done}/{total}")
}

pub(super) fn spinner(tick: usize) -> char {
    SPINNER.get(tick % SPINNER.len()).copied().unwrap_or('*')
}

/// El panel completo, una cadena por línea.
pub(super) fn panel(
    title: &str,
    plan: &[Phase],
    state: &Snapshot,
    (elapsed, tick): (Duration, usize),
    color: bool,
) -> Vec<String> {
    let mut lines = logo(color);
    lines.push(rule());
    lines.push(row(color, CYAN, &ends(title, &clock(elapsed))));
    lines.push(rule());
    for (at, phase) in plan.iter().enumerate() {
        let label = phase.label();
        let (mark, code, detail) = match state.steps.get(at) {
            None => (' ', DIM, String::new()),
            Some(step) if at + 1 < state.steps.len() => ('x', GREEN, finished(step)),
            Some(step) => (spinner(tick), CYAN, count(step)),
        };
        let text = format!("[{mark}] {label:<14} {detail}");
        lines.push(row(color, code, text.trim_end()));
    }
    lines.push(rule());
    let code = if state.errors > 0 { RED } else { GREEN };
    lines.push(row(color, code, &totals(state)));
    let current = tail(&state.current, INNER - 2);
    lines.push(row(color, DIM, &format!("> {current}")));
    lines.push(rule());
    lines
}

fn finished(step: &Step) -> String {
    match step.total {
        0 => "listo".to_owned(),
        1 => "1 archivo".to_owned(),
        total => format!("{total} archivos"),
    }
}

fn totals(state: &Snapshot) -> String {
    format!(
        "errores {}   avisos {}   sugerencias {}",
        state.errors, state.warnings, state.suggestions
    )
}

/// El avance en una sola línea.
pub(super) fn line(state: &Snapshot, tick: usize) -> String {
    let Some(step) = state.steps.last() else {
        return format!("[{}] argus", spinner(tick));
    };
    let (mark, label) = (spinner(tick), step.phase.label());
    format!("[{mark}] {label} {} errores {}", count(step), state.errors)
}

/// Una etapa que empieza, para un registro.
pub(super) fn plain(step: &Step) -> String {
    let label = step.phase.label();
    match step.total {
        0 => format!("argus: {label}\n"),
        _ => format!("argus: {label} ({})\n", finished(step)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> Snapshot {
        let step = |phase, done, total| Step { phase, done, total };
        Snapshot {
            steps: vec![step(Phase::Walk, 0, 0), step(Phase::Analyze, 50, 200)],
            current: format!("src/{}/ñandú.ts", "carpeta/".repeat(20)),
            errors: 3,
            warnings: 1,
            suggestions: 0,
        }
    }

    #[test]
    fn the_panel_is_aligned_and_shows_each_phase() {
        let now = (Duration::from_millis(61_250), 1);
        let lines = panel("scan .", Phase::SCAN, &state(), now, false);
        let boxed = lines.get(LOGO.len()..).unwrap_or_default();
        assert!(boxed.iter().all(|l| l.chars().count() == INNER + 4));
        let text = lines.join("\n");
        assert!(text.contains("01:01.2"), "{text}");
        assert!(text.contains("[x] Recorrer       listo"), "{text}");
        assert!(text.contains("[/] Analizar       [######>"), "{text}");
        assert!(text.contains(" 25%  50/200"), "{text}");
        assert!(text.contains("[ ] Buscar clones"), "{text}");
        assert!(text.contains("/ñandú.ts"), "{text}");
        assert!(!text.contains('\x1b'));
    }

    #[test]
    fn bars_never_overflow() {
        for (done, total) in [(0, 0), (0, 5), (5, 5), (9, 5), (1, 1000)] {
            assert_eq!(bar(done, total).len(), BAR + 2, "{done}/{total}");
        }
        assert!(!bar(5, 5).contains('>'));
    }
}
