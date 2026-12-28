//! Código que cuesta explicar a otra persona: un `if` que solo elige entre `true` y `false`, las
//! pirámides de `if` y las líneas que juntan demasiados pasos. Son sugerencias y traen la reescritura; ante la duda, no dicen nada.

mod condition;
mod dense;
mod nested;
mod returns;

use super::{FileContext, Rule};
use crate::arena::Language;
use crate::cst::Node;
use crate::reporters::{Diagnostic, Severity};
use crate::syntax::SyntaxKind::{self, *};
use crate::syntax::TextRange;
use condition::Condition;

pub(super) const BOOLEAN_RETURN: Rule = Rule {
    id: "ARGUS-STYLE-003",
    name: "boolean-return",
    severity: Severity::Suggestion,
};

pub(super) const NESTED_IFS: Rule = Rule {
    id: "ARGUS-STYLE-004",
    name: "nested-ifs",
    severity: Severity::Suggestion,
};

pub(super) const DENSE_LINE: Rule = Rule {
    id: "ARGUS-STYLE-005",
    name: "dense-line",
    severity: Severity::Suggestion,
};

pub(super) fn check(ctx: &FileContext, out: &mut Vec<Diagnostic>) {
    let Some(semantic) = ctx.semantic.filter(|s| s.clean) else {
        return;
    };
    let root = semantic.cst.root();
    let pyramids = nested::check(ctx, root, out);
    returns::check(ctx, root, &pyramids, out);
    dense::check(ctx, root, out);
}

/// Un `if` sin `elif` ni `else if`.
struct If<'a> {
    condition: Condition<'a>,
    then: Node<'a>,
    otherwise: Option<Node<'a>>,
}

impl<'a> If<'a> {
    fn of(ctx: &FileContext<'a>, node: Node<'a>) -> Option<Self> {
        if node.kind() != IfStmt {
            return None;
        }
        let mut parts = node.child_nodes();
        let (test, then, rest) = (parts.next()?, parts.next()?, parts.next());
        let otherwise = match rest {
            None => None,
            Some(clause) if clause.kind() == ElseClause && parts.next().is_none() => {
                Some(clause.child_nodes().next()?)
            }
            Some(_) => return None,
        };
        if otherwise.is_some_and(|o| o.kind() == IfStmt) {
            return None;
        }
        Some(Self {
            condition: Condition::new(test, ctx.source, ctx.language),
            then,
            otherwise,
        })
    }
}

/// La única sentencia de una rama, con llaves o sin ellas.
fn only(branch: Node) -> Option<Node> {
    if branch.kind() != Block {
        return Some(branch);
    }
    let mut statements = branch.child_nodes();
    statements.next().filter(|_| statements.next().is_none())
}

/// Hasta el último token con texto: un bloque de Python acaba en un `Dedent` que está más abajo.
fn code_range(node: Node) -> TextRange {
    let range = node.range();
    let end = node
        .leaves()
        .filter(|t| !t.kind.is_trivia() && !t.range.is_empty() && t.kind != LogicalNewline)
        .last()
        .map_or(range.end, |t| t.range.end);
    TextRange::new(range.start, end)
}

fn has_comment(ctx: &FileContext, (first, last): (u32, u32)) -> bool {
    ctx.comments
        .iter()
        .any(|c| (first..=last).contains(&c.line))
}

/// Lo que cabe en una línea: 88 caracteres en Python y 100 en JS/TS, como en ARGUS-STYLE-002.
fn fits(ctx: &FileContext, node: Node, code: &str) -> bool {
    let start = node.range().start;
    let line_start = ctx.lines.line_start(ctx.lines.line(start)).unwrap_or(start);
    let indent = start.saturating_sub(line_start) as usize;
    let max = if ctx.language == Language::Python {
        88
    } else {
        100
    };
    !code.contains(['\n', '\r']) && indent + code.chars().count() <= max
}

const fn is_function(kind: SyntaxKind) -> bool {
    matches!(kind, FunctionDef | MethodDef | ArrowFunction)
}

const fn is_loop(kind: SyntaxKind) -> bool {
    matches!(kind, ForStmt | WhileStmt | DoWhileStmt)
}
