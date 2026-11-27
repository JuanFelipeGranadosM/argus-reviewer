//! Patrones de desestructuración, que el parser deja como literales de objeto y array: en una
//! declaración declaran sus nombres; en una asignación los escriben.

use super::{children, tokens, visit, Binder};
use crate::arena::{ScopeId, SymbolFlags, SymbolKind};
use crate::cst::{Element, Node};
use crate::syntax::SyntaxKind::*;
use crate::syntax::TextRange;

#[derive(Copy, Clone)]
enum Target {
    Declare(ScopeId, SymbolKind, SymbolFlags),
    Write,
}

pub(super) fn declare(
    b: &mut Binder,
    node: Node,
    scope: ScopeId,
    kind: SymbolKind,
    flags: SymbolFlags,
) {
    bind(b, node, Target::Declare(scope, kind, flags));
}

/// Destino de una asignación o de un `for (x of xs)` sin declaración.
pub(super) fn assign(b: &mut Binder, node: Node) {
    bind(b, node, Target::Write);
}

fn name(b: &mut Binder, range: TextRange, target: Target) {
    match target {
        Target::Declare(scope, kind, flags) => {
            b.declare_in(scope, range, kind, flags);
        }
        Target::Write => b.write(range),
    }
}

fn bind(b: &mut Binder, node: Node, target: Target) {
    match node.kind() {
        NameExpr => {
            if let Some(token) = tokens(node).find(|t| t.kind == Ident) {
                name(b, token.range, target);
            }
        }
        ObjectExpr => {
            let rest = node.child_nodes().any(|n| n.kind() == SpreadElement);
            for part in node.child_nodes() {
                match part.kind() {
                    Property => object_property(b, part, target, rest),
                    _ => bind(b, part, target),
                }
            }
        }
        ArrayExpr | SpreadElement | ParenExpr => {
            node.child_nodes().for_each(|n| bind(b, n, target));
        }
        AssignExpr => {
            let mut parts = node.child_nodes();
            if let Some(left) = parts.next() {
                bind(b, left, target);
            }
            parts.for_each(|n| visit(b, n));
        }
        _ => visit(b, node),
    }
}

/// `{ a }`, `{ a = 1 }`, `{ k: patrón }` y `{ [clave]: patrón }`. Un nombre con un `...resto` al lado
/// se marca: sirve para quitarlo del resto aunque no se lea.
fn object_property(b: &mut Binder, node: Node, target: Target, rest: bool) {
    let mut after_colon = false;
    let mut shorthand = true;
    for part in node.children() {
        match part {
            Element::Token(t) if t.kind == Colon => {
                after_colon = true;
                shorthand = false;
            }
            Element::Node(n) if after_colon => bind(b, n, target),
            Element::Node(n) => visit(b, n),
            Element::Token(_) => {}
        }
    }
    let Some(token) = tokens(node).find(|t| t.kind == Ident).filter(|_| shorthand) else {
        return;
    };
    let target = match target {
        Target::Declare(scope, kind, flags) => Target::Declare(
            scope,
            kind,
            SymbolFlags {
                rest_sibling: rest,
                ..flags
            },
        ),
        Target::Write => Target::Write,
    };
    name(b, token.range, target);
}

pub(super) fn assignment(b: &mut Binder, node: Node) {
    let simple = tokens(node).next().is_some_and(|t| t.kind == Eq);
    let mut parts = node.child_nodes();
    if let Some(left) = parts.next() {
        match (simple, left.kind()) {
            (true, _) => bind(b, left, Target::Write),
            (false, NameExpr) => {
                if let Some(token) = tokens(left).find(|t| t.kind == Ident) {
                    b.read_write(token.range);
                }
            }
            _ => visit(b, left),
        }
    }
    parts.for_each(|n| visit(b, n));
}

/// `x++`, `--x`: leen y escriben.
pub(super) fn update(b: &mut Binder, node: Node) {
    let updates = tokens(node).any(|t| matches!(t.kind, PlusPlus | MinusMinus));
    let operand = node.child_nodes().next();
    match operand.filter(|n| updates && n.kind() == NameExpr) {
        Some(operand) => {
            if let Some(token) = tokens(operand).find(|t| t.kind == Ident) {
                b.read_write(token.range);
            }
        }
        None => children(b, node),
    }
}

/// Propiedad de un literal de objeto: el atajo `{ a }` lee `a`; `k: v` y los métodos solo leen sus
/// valores.
pub(super) fn property(b: &mut Binder, node: Node) {
    let shorthand = !tokens(node).any(|t| t.kind == Colon)
        && !node.child_nodes().any(|n| n.kind() == MethodDef);
    if shorthand {
        if let Some(token) = tokens(node).find(|t| t.kind == Ident) {
            b.read(token.range);
        }
    }
    children(b, node);
}
