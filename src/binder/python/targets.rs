//! Lo que liga nombres sin abrir ámbito: asignaciones, `for`, `with ... as`, `except ... as`, `:=`,
//! patrones de `case`, `del` e imports.

use super::{after_as, children, declare_variable, first, visit, Binder, PendingImport};
use crate::arena::{Imported, SymbolFlags, SymbolKind};
use crate::cst::Node;
use crate::syntax::SyntaxKind::*;

const IGNORABLE: SymbolFlags = SymbolFlags {
    exported: false,
    unpacked: true,
    ambient: false,
    rest_sibling: false,
    reexport: false,
};

pub(super) fn assignment(b: &mut Binder, node: Node) {
    let nodes: Vec<Node> = node.child_nodes().collect();
    match node.kind() {
        AssignStmt => {
            let (value, targets) = nodes
                .split_last()
                .map_or((None, &[][..]), |(v, t)| (Some(*v), t));
            for &t in targets {
                target(b, t, false);
                exports(b, t, value);
            }
            if let Some(value) = value {
                visit(b, value);
            }
        }
        AugAssignStmt => {
            if let Some(&t) = nodes.first() {
                match first(t, Ident).filter(|_| t.kind() == NameExpr) {
                    Some(name) => b.read_write(name),
                    None => visit(b, t),
                }
                exports(b, t, nodes.get(1).copied());
            }
            nodes.iter().skip(1).for_each(|&n| visit(b, n));
        }
        AnnAssignStmt => {
            if let Some(&t) = nodes.first() {
                target(b, t, false);
            }
            nodes.iter().skip(1).for_each(|&n| visit(b, n));
        }
        _ => nodes.into_iter().for_each(|n| delete(b, n)),
    }
}

/// Destino de una asignación: un nombre se declara; un atributo o un índice solo se lee.
pub(super) fn target(b: &mut Binder, node: Node, unpacked: bool) {
    match node.kind() {
        NameExpr => {
            let flags = if unpacked {
                IGNORABLE
            } else {
                SymbolFlags::default()
            };
            declare_variable(b, node, flags);
        }
        TupleExpr | ListExpr | StarredExpr => {
            node.child_nodes().for_each(|n| target(b, n, true));
        }
        ParenExpr => node.child_nodes().for_each(|n| target(b, n, unpacked)),
        _ => visit(b, node),
    }
}

/// `del x` lee el nombre (falla si no existe) y lo desliga: cuenta como uso, como en pyflakes.
fn delete(b: &mut Binder, node: Node) {
    match node.kind() {
        NameExpr => {
            if let Some(name) = first(node, Ident) {
                b.read_write(name);
            }
        }
        TupleExpr | ListExpr | ParenExpr => node.child_nodes().for_each(|n| delete(b, n)),
        _ => visit(b, node),
    }
}

/// `__all__ = ["a", "b"]` en el módulo: cada cadena cuenta como uso del nombre que exporta.
fn exports(b: &mut Binder, target: Node, value: Option<Node>) {
    let named_all = target.kind() == NameExpr && target.text(b.source).trim() == "__all__";
    let Some(value) = value.filter(|_| named_all && b.stack.len() == 1) else {
        return;
    };
    for literal in value.descendants().filter(|n| n.kind() == Literal) {
        for token in super::tokens(literal).filter(|t| t.kind == String) {
            let name = b.text(token.range).trim_matches(|c| c == '"' || c == '\'');
            b.read_name(name, token.range);
        }
    }
}

pub(super) fn for_stmt(b: &mut Binder, node: Node) {
    let mut nodes = node.child_nodes();
    if let Some(t) = nodes.next() {
        target(b, t, true);
    }
    nodes.for_each(|n| visit(b, n));
}

pub(super) fn with_item(b: &mut Binder, node: Node) {
    let mut nodes = node.child_nodes();
    if let Some(context) = nodes.next() {
        visit(b, context);
    }
    if let Some(t) = nodes.next() {
        target(b, t, true);
    }
}

pub(super) fn except_clause(b: &mut Binder, node: Node) {
    if let Some(name) = after_as(node) {
        b.declare(name, SymbolKind::Variable, SymbolFlags::default());
    }
    children(b, node);
}

/// `(n := len(xs))` liga `n` en la función que contiene la comprensión, no en la comprensión.
pub(super) fn walrus(b: &mut Binder, node: Node) {
    let mut nodes = node.child_nodes();
    if let Some(name) = nodes.next().and_then(|n| first(n, Ident)) {
        let scope = b.nearest(|k| k != crate::arena::ScopeKind::Comprehension);
        b.declare_in(scope, name, SymbolKind::Variable, SymbolFlags::default());
    }
    nodes.for_each(|n| visit(b, n));
}

pub(super) fn case_clause(b: &mut Binder, node: Node) {
    for part in node.child_nodes() {
        match part.kind() {
            Guard | Block => children(b, part),
            _ => pattern(b, part),
        }
    }
    if let Some(name) = after_as(node) {
        b.declare(name, SymbolKind::Variable, SymbolFlags::default());
    }
}

/// Un nombre suelto en un patrón captura; `Color.ROJO`, la clase de `Punto(x=0)` y las claves de un
/// patrón de diccionario son valores que se leen.
fn pattern(b: &mut Binder, node: Node) {
    match node.kind() {
        NameExpr if node.text(b.source).trim() != "_" => {
            declare_variable(b, node, SymbolFlags::default());
        }
        NameExpr | Literal => {}
        CallExpr => {
            let mut nodes = node.child_nodes();
            if let Some(class) = nodes.next() {
                visit(b, class);
            }
            for args in nodes {
                for arg in args.child_nodes() {
                    match arg.kind() {
                        Arg => arg.child_nodes().for_each(|n| pattern(b, n)),
                        _ => pattern(b, arg),
                    }
                }
            }
        }
        DictExpr => {
            for entry in node.child_nodes() {
                let mut parts = entry.child_nodes();
                match (entry.kind(), parts.next()) {
                    (DictEntry, Some(key)) => {
                        visit(b, key);
                        parts.for_each(|n| pattern(b, n));
                    }
                    _ => pattern(b, entry),
                }
            }
        }
        AsPattern => {
            node.child_nodes().for_each(|n| pattern(b, n));
            if let Some(name) = after_as(node) {
                b.declare(name, SymbolKind::Variable, SymbolFlags::default());
            }
        }
        TupleExpr | ListExpr | ParenExpr | BinaryExpr | StarredExpr | DoubleStarredExpr => {
            node.child_nodes().for_each(|n| pattern(b, n));
        }
        _ => visit(b, node),
    }
}

/// `import a.b.c` liga `a`; `import a.b as c` liga `c`.
pub(super) fn import(b: &mut Binder, node: Node) {
    for alias in node.child_nodes().filter(|n| n.kind() == ImportAlias) {
        let Some(dotted) = alias.child_nodes().find(|n| n.kind() == DottedName) else {
            continue;
        };
        let specifier: std::string::String =
            super::tokens(dotted).map(|t| b.text(t.range)).collect();
        let renamed = after_as(alias);
        let Some(local) = renamed.or_else(|| first(dotted, Ident)) else {
            continue;
        };
        let flags = SymbolFlags {
            reexport: renamed.is_some_and(|r| b.text(r) == specifier),
            ..SymbolFlags::default()
        };
        let at = b.declare(local, SymbolKind::Import, flags);
        b.import(PendingImport {
            specifier,
            range: alias.range(),
            names: vec![(Imported::Module, at, local)],
            star: false,
        });
    }
}

/// `from .m import a as b, c` y `from m import *`. `from __future__` no liga nombres.
pub(super) fn import_from(b: &mut Binder, node: Node) {
    let mut specifier = std::string::String::new();
    for token in super::tokens(node).filter(|t| matches!(t.kind, Dot | Ellipsis)) {
        specifier.push_str(b.text(token.range));
    }
    if let Some(dotted) = node.child_nodes().find(|n| n.kind() == DottedName) {
        super::tokens(dotted).for_each(|t| specifier.push_str(b.text(t.range)));
    }
    let future = specifier == "__future__";
    let mut names = Vec::new();
    for alias in node.child_nodes().filter(|n| n.kind() == ImportAlias) {
        let Some(imported) = first(alias, Ident) else {
            continue;
        };
        let renamed = after_as(alias);
        let local = renamed.unwrap_or(imported);
        let flags = SymbolFlags {
            reexport: renamed.is_some_and(|r| b.text(r) == b.text(imported)),
            ..SymbolFlags::default()
        };
        let at = (!future)
            .then(|| b.declare(local, SymbolKind::Import, flags))
            .flatten();
        if let Some(name) = b.intern(b.text(imported)) {
            names.push((Imported::Named(name), at, alias.range()));
        }
    }
    let star = super::tokens(node).any(|t| t.kind == Star);
    b.import(PendingImport {
        specifier,
        range: node.range(),
        names,
        star,
    });
}
