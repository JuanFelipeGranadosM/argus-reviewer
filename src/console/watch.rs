//! El panel de `argus watch` y, si no hay una terminal que lo admita, su registro línea a línea.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::frame::{ends, logo, row, rule, spinner, tail, CYAN, DIM, GREEN, INNER, RED, YELLOW};
use super::live::repaint;
use super::write;
use crate::reporters::{Report, Severity};
use crate::watch::{Event, Kind, Problem, Round};

const PROBLEMS: usize = 8;
const ACTIVITY: usize = 6;
const NAME: usize = 22;

/// Lo que se sabe de la vigilancia y cómo se dibuja.
pub struct Board {
    title: String,
    color: bool,
    /// Los archivos que se están revisando ahora mismo.
    reviewing: Option<Vec<String>>,
    checked: Option<Instant>,
    /// Errores, avisos, sugerencias y archivos cambiados de la última revisión.
    totals: [usize; 4],
    problems: Vec<(Severity, String)>,
    activity: VecDeque<(Instant, &'static str, String)>,
    failure: Option<String>,
    ticks: usize,
    drawn: usize,
}

impl Board {
    pub fn new(title: String, color: bool) -> Self {
        Self {
            title,
            color,
            reviewing: None,
            checked: None,
            totals: [0; 4],
            problems: Vec::new(),
            activity: VecDeque::new(),
            failure: None,
            ticks: 0,
            drawn: 0,
        }
    }

    pub fn reviewing(&mut self, files: Vec<String>) {
        self.reviewing = Some(files);
    }

    pub fn reviewed(&mut self, round: &Round) {
        let first = self.checked.is_none();
        self.finish(None);
        self.totals = totals(&round.report);
        let mut problems: Vec<_> = round
            .report
            .diagnostics
            .iter()
            .map(|d| (d.severity, place(d.rule, &d.file, d.line_start)))
            .collect();
        problems.sort_by_key(|(severity, _)| *severity);
        self.problems = problems;
        if round.rebased {
            self.note(CYAN, "= la base ha cambiado (commit o rama)".to_owned());
        }
        for event in round.events.iter().filter(|_| !first) {
            let (mark, code) = match event.kind {
                Kind::New => ("+ nuevo  ", RED),
                Kind::Worse => ("! empeora", YELLOW),
                Kind::Fixed => ("- resuelto", GREEN),
            };
            let Problem { rule, file, .. } = &event.problem;
            self.note(code, format!("{mark:<10} {rule} {file}"));
        }
    }

    pub fn failed(&mut self, message: &str) {
        self.finish(Some(message.lines().next().unwrap_or_default().to_owned()));
    }

    fn finish(&mut self, failure: Option<String>) {
        self.reviewing = None;
        self.checked = Some(Instant::now());
        self.failure = failure;
    }

    fn note(&mut self, code: &'static str, text: String) {
        self.activity.push_front((Instant::now(), code, text));
        self.activity.truncate(ACTIVITY);
    }

    /// Redibuja el panel en su sitio.
    pub fn draw(&mut self) {
        self.ticks += 1;
        let lines = self.lines();
        write(&repaint(self.drawn, &lines));
        self.drawn = lines.len();
    }

    fn lines(&self) -> Vec<String> {
        let paint = |code: &str, text: &str| row(self.color, code, text);
        let state = match &self.reviewing {
            Some(_) => "[~] revisando".to_owned(),
            None => format!("[{}] vigilando", spinner(self.ticks)),
        };
        let mut lines = logo(self.color);
        lines.push(rule());
        lines.push(paint(CYAN, &ends(&self.title, &state)));
        lines.push(paint(DIM, &self.detail()));
        lines.push(rule());
        let (code, verdict) = self.verdict();
        lines.push(paint(code, &verdict));
        lines.push(rule());
        for (severity, text) in self.problems.iter().take(PROBLEMS) {
            let (mark, code) = match severity {
                Severity::Error => ("error ", RED),
                Severity::Warning => ("aviso ", YELLOW),
                Severity::Suggestion => ("estilo", DIM),
            };
            lines.push(paint(code, &format!("{mark} {text}")));
        }
        let hidden = self.problems.len().saturating_sub(PROBLEMS);
        if hidden > 0 {
            lines.push(paint(DIM, &format!("... y {hidden} más: argus diff")));
        }
        if !self.problems.is_empty() {
            lines.push(rule());
        }
        for (when, code, text) in &self.activity {
            let ago = ago(when.elapsed());
            let text = format!("{ago:>11}  {}", head_and_tail(text, INNER - 13));
            lines.push(paint(code, &text));
        }
        if !self.activity.is_empty() {
            lines.push(rule());
        }
        lines.push("  Ctrl+C para salir".to_owned());
        lines
    }

    fn detail(&self) -> String {
        match (&self.reviewing, self.checked) {
            (Some(files), _) => match files.as_slice() {
                [] => "> todo lo pendiente".to_owned(),
                [file] => format!("> {}", tail(file, INNER - 2)),
                [file, rest @ ..] => {
                    let more = format!(" y {} más", rest.len());
                    let room = INNER - 2 - more.chars().count();
                    format!("> {}{more}", tail(file, room))
                }
            },
            (None, Some(at)) => {
                let [.., files] = self.totals;
                format!(
                    "{files} archivos cambiados   revisado {}",
                    ago(at.elapsed())
                )
            }
            (None, None) => String::new(),
        }
    }

    fn verdict(&self) -> (&'static str, String) {
        if let Some(failure) = &self.failure {
            return (YELLOW, format!("[ ?? ] {failure}"));
        }
        match self.totals {
            _ if self.checked.is_none() => (DIM, "[ .. ] Primera revisión".to_owned()),
            [0, 0, 0, 0] => (DIM, "[ -- ] Sin cambios de Python ni JS/TS".to_owned()),
            [0, 0, 0, _] => (GREEN, "[ OK ] Tus cambios no añaden problemas".to_owned()),
            [0, ..] => (YELLOW, format!("[ OK ] {}", counts(self.totals))),
            _ => (RED, format!("[ XX ] {}", counts(self.totals))),
        }
    }
}

/// Una revisión para un registro: cada novedad con su mensaje y el total.
pub fn log(round: &Round) -> String {
    let mut out = String::new();
    if round.rebased {
        out.push_str("= la base ha cambiado (commit o rama)\n");
    }
    for Event { kind, problem } in &round.events {
        let mark = match kind {
            Kind::New => "+ nuevo",
            Kind::Worse => "! empeora",
            Kind::Fixed => "- resuelto",
        };
        let Problem { id, file, line, .. } = problem;
        out.push_str(&format!("{mark} {id} {file}:{line} {}\n", problem.message));
    }
    let totals = totals(&round.report);
    let verdict = if totals.first() == Some(&0) {
        "OK"
    } else {
        "XX"
    };
    out.push_str(&format!("[ {verdict} ] {}", counts(totals)));
    out
}

fn totals(report: &Report) -> [usize; 4] {
    let summary = &report.summary;
    let changed = summary.incremental.as_ref().map_or(0, |i| i.files_changed);
    let (errors, warnings) = (summary.blocking_issues, summary.warnings);
    [errors, warnings, summary.suggestions, changed]
}

fn counts([errors, warnings, suggestions, _]: [usize; 4]) -> String {
    format!("{errors} errores   {warnings} avisos   {suggestions} sugerencias")
}

fn place(rule: &str, file: &str, line: u32) -> String {
    let at = format!("{file}:{line}");
    format!("{rule:<NAME$} {}", tail(&at, INNER - NAME - 8))
}

/// Conserva el principio (qué pasó) y el final (el archivo) de una novedad que no cabe.
fn head_and_tail(text: &str, width: usize) -> String {
    match text.rsplit_once(' ') {
        Some((head, file)) if text.chars().count() > width => {
            let room = width.saturating_sub(head.chars().count() + 1);
            format!("{head} {}", tail(file, room))
        }
        _ => text.to_owned(),
    }
}

fn ago(elapsed: Duration) -> String {
    match elapsed.as_secs() {
        0..=1 => "ahora".to_owned(),
        seconds @ 2..=59 => format!("hace {seconds} s"),
        seconds @ 60..=3599 => format!("hace {} min", seconds / 60),
        seconds => format!("hace {} h", seconds / 3600),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_board_stays_aligned_with_long_paths() {
        let mut board = Board::new(format!("argus watch {}", "carpeta/".repeat(20)), false);
        let file = format!("src/{}ñandú.ts", "carpeta/".repeat(20));
        board.problems = vec![(Severity::Error, place("function-too-long", &file, 12)); 11];
        board.totals = [11, 0, 0, 1];
        board.note(RED, format!("+ nuevo    function-too-long {file}"));
        board.reviewing(vec![file.clone(), file]);
        let lines = board.lines();
        let boxed: Vec<&String> = lines.iter().filter(|l| l.starts_with("| ")).collect();
        assert!(boxed.iter().all(|l| l.chars().count() == INNER + 4));
        let text = lines.join("\n");
        assert!(text.contains("... y 3 más: argus diff"), "{text}");
        assert!(text.contains("ñandú.ts y 1 más"), "{text}");
        assert!(text.contains("[ .. ] Primera revisión"), "{text}");
        board.failed("sin git\ndetalle");
        assert!(board.lines().join("\n").contains("[ ?? ] sin git"));
    }
}
