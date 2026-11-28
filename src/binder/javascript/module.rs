//! `import`, `export`, `require(...)` e `import(...)`: declaran los nombres importados y anotan cada
//! módulo del que depende el archivo.

use super::{statements, tokens, visit, Binder, PendingImport};
use crate::arena::{Imported, SymbolFlags, SymbolKind};
use crate::cst::{Element, Node};
use crate::syntax::SyntaxKind::*;
use crate::syntax::TextRange;

/// Ruta de un literal de cadena, sin comillas.
fn module_path(b: &Binder, range: TextRange) -> std::string::String {
    b.text(range)
        .trim_matches(|c| c == '"' || c == '\'' || c == '`')
        .to_owned()
}

fn specifier_string(b: &Binder, node: Node) -> Option<std::string::String> {
    tokens(node)
        .find(|t| t.kind == String)
        .map(|t| module_path(b, t.range))
}

pub(super) fn import(b: &mut Binder, node: Node) {
    let mut names = Vec::new();
    let mut in_braces = false;
    for part in node.children() {
        match part {
            Element::Token(t) if t.kind == LBrace => in_braces = true,
            Element::Token(t) if t.kind == RBrace => in_braces = false,
            Element::Node(n) if n.kind() == ImportSpecifier => {
                if let Some(name) = imported_name(b, n, in_braces, true) {
                    names.push(name);
                }
            }
            Element::Node(n) => visit(b, n),
            Element::Token(_) => {}
        }
    }
    if let Some(specifier) = specifier_string(b, node) {
        b.import(PendingImport {
            specifier,
            range: node.range(),
            names,
            star: false,
        });
    }
}

/// Qué importa un especificador y, si `declare`, el símbolo local que liga: `x` (por defecto fuera de
/// llaves), `* as ns`, `{ a }`, `{ a as b }`, `{ type a }` o `{ "a-b" as c }`.
fn imported_name(
    b: &mut Binder,
    node: Node,
    in_braces: bool,
    declare: bool,
) -> Option<(Imported, Option<usize>, TextRange)> {
    let parts: Vec<_> = tokens(node).collect();
    let mut first = *parts.first()?;
    let typed = parts.len() > 1
        && b.text(first.range) == "type"
        && parts.get(1).is_some_and(|t| b.text(t.range) != "as");
    if typed {
        first = *parts.get(1)?;
    }
    let imported = if first.kind == Star {
        Imported::Namespace
    } else if !in_braces {
        Imported::Default
    } else {
        Imported::Named(b.intern(&module_path(b, first.range))?)
    };
    let local = parts
        .last()
        .filter(|t| t.kind != String && t.kind != Star)?;
    let at = if declare {
        b.declare(local.range, SymbolKind::Import, SymbolFlags::default())
    } else {
        None
    };
    Some((imported, at, node.range()))
}

/// Nombre con el que se exporta un especificador: el último token (`a`, `a as b`, `* as ns`).
fn exported_alias(b: &mut Binder, node: Node) {
    let alias = tokens(node)
        .filter(|t| t.kind != Star)
        .last()
        .map(|t| module_path(b, t.range));
    if let Some(alias) = alias {
        b.export_name(&alias);
    }
}

pub(super) fn export(b: &mut Binder, node: Node) {
    let reexport = tokens(node).any(|t| b.text(t.range) == "from");
    let braces = tokens(node).any(|t| t.kind == LBrace);
    if tokens(node).any(|t| t.kind == KwDefault) {
        b.export_name("default");
    }
    if tokens(node).any(|t| t.kind == Eq) {
        b.opaque_exports = true;
    }
    for specifier in node.child_nodes().filter(|n| n.kind() == ImportSpecifier) {
        exported_alias(b, specifier);
    }
    if reexport {
        let names = node
            .child_nodes()
            .filter(|n| n.kind() == ImportSpecifier)
            .filter_map(|n| imported_name(b, n, true, false))
            .collect();
        if let Some(specifier) = specifier_string(b, node) {
            let star = tokens(node).any(|t| t.kind == Star);
            match star_alias(b, node) {
                Some(alias) => b.export_name(&alias),
                None => b.opaque_exports |= star,
            }
            b.import(PendingImport {
                specifier,
                range: node.range(),
                names,
                star,
            });
        }
    } else if braces {
        for specifier in node.child_nodes().filter(|n| n.kind() == ImportSpecifier) {
            let local = tokens(specifier)
                .filter(|t| t.kind == Ident)
                .find(|t| b.text(t.range) != "type");
            if let Some(local) = local {
                b.read(local.range);
            }
        }
    } else {
        let saved = b.context;
        b.context.exported = true;
        statements(b, node);
        b.context = saved;
    }
}

/// `ns` de `export * as ns from`; sin `as`, el `*` reexporta nombres que solo se ven en el otro archivo.
fn star_alias(b: &Binder, node: Node) -> Option<std::string::String> {
    let mut parts = tokens(node).skip_while(|t| b.text(t.range) != "as");
    parts.next()?;
    parts.next().map(|t| module_path(b, t.range))
}

/// `require("./x")` e `import("./x")` con una ruta literal.
pub(super) fn require(b: &mut Binder, node: Node) {
    let mut parts = node.child_nodes();
    let callee = parts.next().filter(|c| {
        c.kind() == NameExpr
            && tokens(*c).any(|t| t.kind == KwImport || b.text(t.range) == "require")
    });
    let Some(_) = callee else {
        return;
    };
    let path = parts
        .next()
        .and_then(|args| args.child_nodes().next())
        .filter(|arg| arg.kind() == Literal)
        .and_then(|arg| specifier_string(b, arg));
    if let Some(specifier) = path {
        b.import(PendingImport {
            specifier,
            range: node.range(),
            names: Vec::new(),
            star: false,
        });
    }
}
