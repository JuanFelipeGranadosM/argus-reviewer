//! ARGUS-STYLE-004: pirámides de `if` que se aplanan saliendo antes.
//!
//! Cada nivel cuenta solo si se puede invertir sin cambiar lo que hace el código: su `else` es una única
//! salida (`return`, `throw`, `continue`...), o no tiene `else` y nada se ejecuta después de él en la
//! función o en la vuelta del bucle.

use super::{code_range, fits, is_function, is_loop, If, NESTED_IFS};
use crate::arena::Language;
use crate::cst::Node;
use crate::reporters::{AgentAction, Diagnostic};
use crate::rules::FileContext;
use crate::syntax::SyntaxKind::{
    Block, BreakStmt, ContinueStmt, IfStmt, RaiseStmt, ReturnStmt, ThrowStmt,
};
use crate::syntax::TextRange;

const MIN_LEVELS: usize = 3;

struct Level {
    line: u32,
    /// La salida temprana ya escrita; `None` si no cabe en una línea.
    guard: Option<String>,
}

/// Emite un diagnóstico por pirámide y devuelve lo que ocupa cada una.
pub(super) fn check(ctx: &FileContext, root: Node, out: &mut Vec<Diagnostic>) -> Vec<TextRange> {
    let mut pyramids: Vec<TextRange> = Vec::new();
    for owner in root.descendants() {
        let leave = match owner.kind() {
            kind if is_function(kind) => Some("return"),
            kind if is_loop(kind) => Some("continue"),
            _ => None,
        };
        for block in owner.child_nodes().filter(|n| n.kind() == Block) {
            let last = block.child_nodes().last().map(|n| n.range());
            for statement in block.child_nodes().filter(|n| n.kind() == IfStmt) {
                let range = statement.range();
                if pyramids.iter().any(|p| p.contains_range(range)) {
                    continue;
                }
                let leave = leave.filter(|_| last == Some(range));
                let levels = levels(ctx, statement, leave);
                if levels.len() >= MIN_LEVELS {
                    out.push(report(ctx, statement, &levels));
                    pyramids.push(range);
                }
            }
        }
    }
    pyramids
}

/// Los niveles invertibles desde `outer`; `leave` es la salida que vale cuando no hay `else`.
fn levels(ctx: &FileContext, outer: Node, leave: Option<&str>) -> Vec<Level> {
    let mut found = Vec::new();
    let mut current = Some(outer);
    while let Some(test) = current.and_then(|node| If::of(ctx, node)) {
        let Some(exit) = exit(ctx, &test, leave) else {
            break;
        };
        let node = current.unwrap_or(outer);
        let negated = test.condition.negated();
        let guard = match ctx.language {
            Language::Python => format!("if {negated}:` y dentro `{exit}"),
            Language::JavaScript | Language::TypeScript => format!("if ({negated}) {exit}"),
        };
        found.push(Level {
            line: ctx.lines.line(node.range().start),
            guard: Some(guard).filter(|g| fits(ctx, outer, g)),
        });
        current = match test.then.kind() {
            Block => test.then.child_nodes().last(),
            _ => Some(test.then),
        };
    }
    found
}

fn exit(ctx: &FileContext, test: &If, leave: Option<&str>) -> Option<String> {
    let Some(branch) = test.otherwise else {
        let semicolon = match ctx.language {
            Language::Python => "",
            Language::JavaScript | Language::TypeScript => ";",
        };
        return leave.map(|word| format!("{word}{semicolon}"));
    };
    let statement = super::only(branch)?;
    let leaves = matches!(
        statement.kind(),
        ReturnStmt | ThrowStmt | RaiseStmt | BreakStmt | ContinueStmt
    );
    leaves.then(|| code_range(statement).slice(ctx.source).to_owned())
}

fn report(ctx: &FileContext, outer: Node, levels: &[Level]) -> Diagnostic {
    let count = levels.len();
    let guards: Vec<String> = levels
        .iter()
        .map(|level| match &level.guard {
            Some(guard) => format!("línea {}, `{guard}`", level.line),
            None => format!("línea {}, invertir la condición y salir", level.line),
        })
        .collect();
    let instruction = format!(
        "Invertir cada condición y salir antes: {}. Cada salida va donde estaba su `if` y sustituye también a su `else`; lo de dentro queda sin anidar.",
        guards.join("; ")
    );
    let action = AgentAction::new("flatten_with_guards", instruction)
        .with_lines(levels.iter().map(|level| level.line).collect());
    let message = format!(
        "{count} `if` anidados que se leen mejor como salidas tempranas: el caso principal queda sin sangrar."
    );
    let span = ctx.line_span(code_range(outer));
    NESTED_IFS
        .diagnostic(ctx.file, span, message, Some(action))
        .with_metric(u32::try_from(count).unwrap_or(u32::MAX))
}
