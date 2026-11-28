use super::*;
use crate::reporters::Severity;

fn diag(id: &'static str, lines: (u32, u32), metric: u32) -> Diagnostic {
    Diagnostic {
        id,
        severity: Severity::Error,
        rule: "r",
        file: "m.py".into(),
        line_start: lines.0,
        line_end: lines.1,
        message: "m".into(),
        agent_action: None,
        metric,
        items: Vec::new(),
    }
}

fn function(name: &str, body: &[&str]) -> String {
    let lines: String = body.iter().map(|l| format!("    {l}\n")).collect();
    format!("def {name}(x):\n{lines}\n\n")
}

fn split_texts(
    base: &str,
    text: &str,
    current: Vec<Diagnostic>,
    old: &[Diagnostic],
) -> (Vec<Diagnostic>, usize) {
    let version = Version {
        path: Path::new("m.py"),
        display: "m.py",
        language: Language::Python,
        base: Some(base),
        text,
    };
    split(&version, current, old, &mut Nowhere)
}

#[test]
fn a_problem_is_previous_only_in_its_own_function() {
    let base = format!(
        "{}{}",
        function("a", &["return eval(x)"]),
        function("b", &["return len(x)"])
    );
    let old = [diag("ARGUS-SEC-002", (2, 2), 0)];
    let same = vec![diag("ARGUS-SEC-002", (2, 2), 0)];
    assert_eq!(split_texts(&base, &base, same, &old), (vec![], 1));
    let moved = format!(
        "{}{}",
        function("a", &["return int(x)"]),
        function("b", &["return eval(x)"])
    );
    let found = split_texts(&base, &moved, vec![diag("ARGUS-SEC-002", (6, 6), 0)], &old);
    assert_eq!(found.0.len(), 1);
}

#[test]
fn a_worse_metric_is_new_and_says_what_it_had() {
    let base = function("f", &["return x"]);
    let old = [diag("ARGUS-BLOAT-002", (1, 2), 80)];
    let same = vec![diag("ARGUS-BLOAT-002", (1, 2), 80)];
    assert_eq!(split_texts(&base, &base, same, &old).1, 1);
    let worse = vec![diag("ARGUS-BLOAT-002", (1, 2), 95)];
    let (fresh, _) = split_texts(&base, &base, worse, &old);
    assert!(fresh[0].message.contains("Ya existía con 80"), "{fresh:?}");
}

#[test]
fn a_renamed_function_keeps_its_problems_but_not_more() {
    let base = function("procesar", &["y = x + 1", "return y"]);
    let renamed = function("pedido", &["y = x + 1", "return y"]);
    let old = [diag("ARGUS-BLOAT-002", (1, 3), 100)];
    let shorter = vec![diag("ARGUS-BLOAT-002", (1, 3), 90)];
    assert_eq!(split_texts(&base, &renamed, shorter, &old), (vec![], 1));
    let longer = vec![diag("ARGUS-BLOAT-002", (1, 3), 110)];
    assert_eq!(split_texts(&base, &renamed, longer, &old).0.len(), 1);
    let other_rule = vec![diag("ARGUS-SEC-001", (2, 2), 0)];
    assert_eq!(split_texts(&base, &renamed, other_rule, &old).0.len(), 1);
}

#[test]
fn per_file_rules_pair_with_the_file_and_their_items() {
    let base = function("f", &["return x"]);
    let mut old = diag("ARGUS-IMPORT-001", (1, 1), 1);
    old.items = vec!["a".into()];
    let mut same = old.clone();
    same.line_start = 3;
    assert_eq!(split_texts(&base, &base, vec![same], &[old.clone()]).1, 1);
    let mut other = old.clone();
    other.items = vec!["b".into()];
    assert_eq!(split_texts(&base, &base, vec![other], &[old]).0.len(), 1);
}

#[test]
fn everything_is_new_without_a_base() {
    let text = function("f", &["return eval(x)"]);
    let current = vec![diag("ARGUS-SEC-002", (2, 2), 0)];
    assert_eq!(split_texts("", &text, current, &[]).0.len(), 1);
}

#[test]
fn identity_follows_names_texts_and_places() {
    let base = format!(
        "{}{}",
        function("a", &["return 1"]),
        function("b", &["return 2"])
    );
    let old = entities(&base, Path::new("m.py"), Language::Python);
    let swapped = format!(
        "{}{}",
        function("b", &["return 2"]),
        function("c", &["return 1"])
    );
    let new = entities(&swapped, Path::new("m.py"), Language::Python);
    let alignment = lines::align(&base, &swapped);
    assert_eq!(correspond(&old, &new, Some(&alignment)), [Some(1), Some(0)]);
}
