//! ARGUS-STYLE-005: líneas que juntan demasiados pasos para explicarlas de una vez.
//!
//! Solo mira lo que comparte línea: un ternario anidado o una cadena de callbacks repartidos en varias
//! líneas se leen paso a paso y no cuentan.

use std::collections::{BTreeMap, BTreeSet};

use super::{is_function, DENSE_LINE};
use crate::cst::Node;
use crate::reporters::{AgentAction, Diagnostic};
use crate::rules::{grouped, FileContext};
use crate::syntax::SyntaxKind::{
    self, AnnAssignStmt, AssignStmt, AugAssignStmt, CompFor, ConditionalExpr, DelStmt, ExprStmt,
    KwIf, LambdaExpr, ParenExpr, Question, RaiseStmt, ReturnStmt, ThrowStmt, VarDecl,
};

/// Dos sentencias cortas o dos callbacks en una línea los escribe cualquiera; tres ya no se siguen.
const MAX_STEPS: u32 = 2;

/// Lo que se cita de cada línea en el mensaje.
const SNIPPET_CHARS: usize = 60;

#[derive(Default)]
struct Steps {
    statements: u32,
    functions: u32,
    loops: u32,
}

pub(super) fn check(ctx: &FileContext, root: Node, out: &mut Vec<Diagnostic>) {
    let mut steps: BTreeMap<u32, Steps> = BTreeMap::new();
    let mut dense: BTreeSet<u32> = BTreeSet::new();
    for node in root.descendants() {
        let kind = node.kind();
        let line = ctx.lines.line(node.range().start);
        if is_simple_statement(kind) {
            steps.entry(line).or_default().statements += 1;
        } else if (is_function(kind) || kind == LambdaExpr) && !is_empty(ctx, node) {
            steps.entry(line).or_default().functions += 1;
        } else if kind == CompFor {
            steps.entry(line).or_default().loops += 1;
        } else if kind == ConditionalExpr {
            dense.extend(nested_ternary(ctx, node));
        }
    }
    let crowded = steps
        .iter()
        .filter(|(_, found)| found.statements.max(found.functions).max(found.loops) > MAX_STEPS);
    dense.extend(crowded.map(|(line, _)| *line));
    let found = dense
        .into_iter()
        .map(|line| (line, snippet(ctx, line)))
        .collect();
    let action = AgentAction::new(
        "split_steps",
        "Escribir un paso por línea, como se explicaría en voz alta: un ternario dentro de otro pasa a `if` con `return`; varias sentencias, una por línea; los callbacks encadenados, a variables intermedias o a funciones con un nombre que diga qué hacen.",
    );
    let nouns = (
        "línea que junta demasiados pasos",
        "líneas que juntan demasiados pasos",
    );
    grouped(ctx, &DENSE_LINE, found, nouns, action, out);
}

/// La línea de un ternario que tiene otro directamente en una de sus partes, si comparten línea.
fn nested_ternary(ctx: &FileContext, outer: Node) -> Option<u32> {
    let line = operator_line(ctx, outer)?;
    outer
        .child_nodes()
        .filter_map(|part| match part.kind() {
            ParenExpr => part.child_nodes().next(),
            _ => Some(part),
        })
        .any(|part| part.kind() == ConditionalExpr && operator_line(ctx, part) == Some(line))
        .then_some(line)
}

fn operator_line(ctx: &FileContext, ternary: Node) -> Option<u32> {
    let operator = ternary.token(Question).or_else(|| ternary.token(KwIf))?;
    Some(ctx.lines.line(operator.range.start))
}

const fn is_simple_statement(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        ExprStmt
            | VarDecl
            | AssignStmt
            | AugAssignStmt
            | AnnAssignStmt
            | ReturnStmt
            | ThrowStmt
            | RaiseStmt
            | DelStmt
    )
}

/// `() => {}` no hace nada que haya que seguir.
fn is_empty(ctx: &FileContext, function: Node) -> bool {
    function.text(ctx.source).ends_with("{}")
}

fn snippet(ctx: &FileContext, line: u32) -> String {
    let index = (line as usize).saturating_sub(1);
    let text = ctx.source.lines().nth(index).unwrap_or_default().trim();
    let mut shown: String = text.chars().take(SNIPPET_CHARS).collect();
    if shown.len() < text.len() {
        shown.push('…');
    }
    shown
}
