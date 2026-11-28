//! Construcciones que abren ámbito: `def`, `class`, `lambda`, comprensiones y `type X[T] = ...`.
//!
//! Lo que Python evalúa al definir (decoradores, valores por defecto, anotaciones, bases y el primer
//! iterable de una comprensión) se visita en el ámbito que contiene la definición, no en el nuevo.

use super::{children, first, targets, visit, Binder};
use crate::arena::{ScopeKind, SymbolFlags, SymbolKind};
use crate::cst::Node;
use crate::syntax::SyntaxKind::{self, *};

fn child<'a>(node: Node<'a>, kind: SyntaxKind) -> Option<Node<'a>> {
    node.child_nodes().find(|n| n.kind() == kind)
}

fn decorators(b: &mut Binder, node: Node) {
    for decorator in node.child_nodes().filter(|n| n.kind() == Decorator) {
        children(b, decorator);
    }
}

pub(super) fn function(b: &mut Binder, node: Node) {
    decorators(b, node);
    if let Some(name) = first(node, Ident) {
        b.declare(name, SymbolKind::Function, SymbolFlags::default());
    }
    let typed = open_type_params(b, node);
    let params = child(node, ParamList);
    if let Some(params) = params {
        param_defaults(b, params);
    }
    if let Some(returns) = child(node, ReturnType) {
        children(b, returns);
    }
    b.push_scope(ScopeKind::Function, node.range());
    if let Some(params) = params {
        declare_params(b, params);
    }
    if let Some(body) = child(node, Block) {
        children(b, body);
    }
    b.pop_scope();
    if typed {
        b.pop_scope();
    }
}

pub(super) fn class(b: &mut Binder, node: Node) {
    decorators(b, node);
    if let Some(name) = first(node, Ident) {
        b.declare(name, SymbolKind::Class, SymbolFlags::default());
    }
    let typed = open_type_params(b, node);
    if let Some(bases) = child(node, ArgList) {
        children(b, bases);
    }
    b.push_scope(ScopeKind::Class, node.range());
    if let Some(body) = child(node, Block) {
        children(b, body);
    }
    b.pop_scope();
    if typed {
        b.pop_scope();
    }
}

pub(super) fn lambda(b: &mut Binder, node: Node) {
    let params = child(node, ParamList);
    if let Some(params) = params {
        param_defaults(b, params);
    }
    b.push_scope(ScopeKind::Function, node.range());
    if let Some(params) = params {
        declare_params(b, params);
    }
    for body in node.child_nodes().filter(|n| n.kind() != ParamList) {
        visit(b, body);
    }
    b.pop_scope();
}

/// `[x for x in xs if p(x)]`: el primer iterable se evalúa fuera; los destinos, los `if`, los demás
/// iterables y el elemento, dentro del ámbito propio de la comprensión.
pub(super) fn comprehension(b: &mut Binder, node: Node) {
    let mut fors = node.child_nodes().filter(|n| n.kind() == CompFor);
    if let Some(iterable) = fors.next().and_then(|f| f.child_nodes().nth(1)) {
        visit(b, iterable);
    }
    b.push_scope(ScopeKind::Comprehension, node.range());
    let mut first_for = true;
    for part in node.child_nodes() {
        match part.kind() {
            CompFor => {
                let mut kids = part.child_nodes();
                if let Some(target) = kids.next() {
                    targets::target(b, target, true);
                }
                if !first_for {
                    kids.for_each(|n| visit(b, n));
                }
                first_for = false;
            }
            _ => visit(b, part),
        }
    }
    b.pop_scope();
}

/// `type Alias[T] = valor`: el valor se evalúa con los parámetros de tipo a la vista.
pub(super) fn type_alias(b: &mut Binder, node: Node) {
    let name = super::tokens(node).filter(|t| t.kind == Ident).nth(1);
    if let Some(name) = name {
        b.declare(name.range, SymbolKind::Type, SymbolFlags::default());
    }
    let typed = open_type_params(b, node);
    for value in node.child_nodes().filter(|n| n.kind() != TypeParamList) {
        visit(b, value);
    }
    if typed {
        b.pop_scope();
    }
}

/// Abre el ámbito de `[T, U: int]` si la definición lo tiene y declara sus parámetros.
fn open_type_params(b: &mut Binder, node: Node) -> bool {
    let Some(params) = child(node, TypeParamList) else {
        return false;
    };
    b.push_scope(ScopeKind::TypeParams, node.range());
    for param in params.child_nodes() {
        if let Some(name) = first(param, Ident) {
            b.declare(name, SymbolKind::TypeParameter, SymbolFlags::default());
        }
        children(b, param);
    }
    true
}

fn param_defaults(b: &mut Binder, params: Node) {
    for param in params.child_nodes() {
        children(b, param);
    }
}

fn declare_params(b: &mut Binder, params: Node) {
    for param in params.child_nodes() {
        if let Some(name) = first(param, Ident) {
            b.declare(name, SymbolKind::Parameter, SymbolFlags::default());
        }
    }
}
