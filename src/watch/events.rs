//! La diferencia entre dos revisiones seguidas.

use std::collections::BTreeMap;

use crate::reporters::{Diagnostic, Report, Severity};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Problem {
    pub id: &'static str,
    pub rule: &'static str,
    pub severity: Severity,
    pub file: String,
    pub line: u32,
    pub message: String,
    metric: u32,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Kind {
    New,
    Worse,
    Fixed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Event {
    pub kind: Kind,
    pub problem: Problem,
}

/// Lo que identifica un problema aunque cambien su línea y su medida: la regla, el archivo y de qué
/// habla su mensaje.
type Key = (&'static str, String, String);

impl Problem {
    fn new(diagnostic: &Diagnostic) -> Self {
        Self {
            id: diagnostic.id,
            rule: diagnostic.rule,
            severity: diagnostic.severity,
            file: diagnostic.file.clone(),
            line: diagnostic.line_start,
            message: diagnostic.message.clone(),
            metric: diagnostic.metric,
        }
    }

    /// El primer nombre entre comillas invertidas. En una función anónima serían los operadores de su
    /// desglose de complejidad, que cambian en cada edición.
    fn key(&self) -> Key {
        let named = !self.message.contains("función anónima");
        let subject = self.message.split('`').nth(1).filter(|_| named);
        let subject = subject.unwrap_or_default().to_owned();
        (self.id, self.file.clone(), subject)
    }
}

/// Los problemas de un informe, los más graves primero.
pub(super) fn problems(report: &Report) -> Vec<Problem> {
    let mut problems: Vec<Problem> = report.diagnostics.iter().map(Problem::new).collect();
    problems.sort_by_key(|p| p.severity);
    problems
}

/// Qué aparece, qué empeora y qué se arregla de `before` a `after`. Los problemas con la misma
/// identidad (funciones homónimas) se emparejan primero por su medida y después por orden.
pub(super) fn compare(before: &[Problem], after: &[Problem]) -> Vec<Event> {
    let mut old: BTreeMap<Key, Vec<&Problem>> = BTreeMap::new();
    for problem in before {
        old.entry(problem.key()).or_default().push(problem);
    }
    let mut changed = Vec::new();
    for problem in after {
        let known = old.entry(problem.key()).or_default();
        match known.iter().position(|p| p.metric == problem.metric) {
            Some(at) => drop(known.remove(at)),
            None => changed.push(problem),
        }
    }
    let event = |kind, problem: &Problem| Event {
        kind,
        problem: problem.clone(),
    };
    let mut events = Vec::new();
    for problem in changed {
        let known = old.entry(problem.key()).or_default();
        if known.is_empty() {
            events.push(event(Kind::New, problem));
        } else if known.remove(0).metric < problem.metric {
            events.push(event(Kind::Worse, problem));
        }
    }
    let fixed = old.into_values().flatten();
    events.extend(fixed.map(|problem| event(Kind::Fixed, problem)));
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problem(name: &str, line: u32, metric: u32) -> Problem {
        Problem {
            id: "ARGUS-BLOAT-002",
            rule: "function-too-long",
            severity: Severity::Error,
            file: "a.js".into(),
            line,
            message: format!("`{name}` tiene {metric} líneas"),
            metric,
        }
    }

    fn kinds(before: &[Problem], after: &[Problem]) -> Vec<(Kind, u32)> {
        let events = compare(before, after);
        events.iter().map(|e| (e.kind, e.problem.line)).collect()
    }

    #[test]
    fn a_moved_or_smaller_problem_is_not_news() {
        let before = [problem("f", 1, 80)];
        assert_eq!(kinds(&before, &[problem("f", 30, 80)]), []);
        assert_eq!(kinds(&before, &[problem("f", 1, 70)]), []);
    }

    #[test]
    fn new_worse_and_fixed_problems_are_told_apart() {
        let before = [problem("f", 1, 80), problem("g", 90, 61)];
        let after = [problem("f", 1, 90), problem("h", 200, 70)];
        assert_eq!(
            kinds(&before, &after),
            [(Kind::Worse, 1), (Kind::New, 200), (Kind::Fixed, 90)]
        );
    }

    #[test]
    fn homonyms_pair_by_their_measure() {
        let before = [problem("f", 1, 80), problem("f", 100, 65)];
        assert_eq!(kinds(&before, &[problem("f", 1, 65)]), [(Kind::Fixed, 1)]);
    }
}
