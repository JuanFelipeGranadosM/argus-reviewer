//! ARGUS-STYLE-003: `if (c) return true; else return false;` devuelve lo que ya dice la condición.
//!
//! No se marca con comentarios dentro (explican cada rama y se perderían), si el resultado no cabe en
//! una línea ni al final de una serie de salidas tempranas, donde el último `if` sigue el patrón de los
//! anteriores.

use super::{code_range, fits, has_comment, only, If, BOOLEAN_RETURN};
use crate::cst::Node;
use crate::reporters::{AgentAction, Diagnostic};
use crate::rules::FileContext;
use crate::syntax::SyntaxKind::*;
use crate::syntax::TextRange;

pub(super) fn check(
    ctx: &FileContext,
    root: Node,
    pyramids: &[TextRange],
    out: &mut Vec<Diagnostic>,
) {
    for list in root
        .descendants()
        .filter(|n| matches!(n.kind(), Block | SwitchCase))
    {
        let mut previous = None;
        let mut statements = list.child_nodes().peekable();
        while let Some(statement) = statements.next() {
            let inside = pyramids.iter().any(|p| p.contains_range(statement.range()));
            if !inside {
                out.extend(simplify(
                    ctx,
                    statement,
                    previous,
                    statements.peek().copied(),
                ));
            }
            previous = Some(statement);
        }
    }
}

fn simplify(
    ctx: &FileContext,
    statement: Node,
    previous: Option<Node>,
    next: Option<Node>,
) -> Option<Diagnostic> {
    let test = If::of(ctx, statement)?;
    let when_true = returned(ctx, only(test.then)?)?;
    let last = match test.otherwise {
        Some(branch) => only(branch)?,
        None if previous.is_some_and(|p| is_boolean_guard(ctx, p)) => return None,
        None => next?,
    };
    if returned(ctx, last)? == when_true {
        return None;
    }
    let end = code_range(test.otherwise.unwrap_or(last)).end;
    let end = end.max(code_range(statement).end);
    let lines = ctx.line_span(TextRange::new(statement.range().start, end));
    let value = test.condition.as_value(!when_true)?;
    let semicolon = if last.token(Semicolon).is_some() {
        ";"
    } else {
        ""
    };
    let code = format!("return {value}{semicolon}");
    if has_comment(ctx, lines) || !fits(ctx, statement, &code) {
        return None;
    }
    let message = "El `if` solo elige entre verdadero y falso: la condición ya es la respuesta.";
    let (first, last) = lines;
    let instruction = format!("Sustituir las líneas {first}-{last} por `{code}`.");
    let action = AgentAction::new("return_condition", instruction);
    Some(BOOLEAN_RETURN.diagnostic(ctx.file, lines, message.to_owned(), Some(action)))
}

/// El booleano literal que devuelve `statement`.
fn returned(ctx: &FileContext, statement: Node) -> Option<bool> {
    if statement.kind() != ReturnStmt {
        return None;
    }
    let value = statement.child_nodes().next()?;
    match value.text(ctx.source) {
        "true" | "True" => Some(true),
        "false" | "False" => Some(false),
        _ => None,
    }
}

fn is_boolean_guard(ctx: &FileContext, statement: Node) -> bool {
    If::of(ctx, statement).is_some_and(|test| {
        let returns = only(test.then).and_then(|s| returned(ctx, s));
        test.otherwise.is_none() && returns.is_some()
    })
}
