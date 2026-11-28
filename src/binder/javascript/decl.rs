//! Declaraciones: `var`/`let`/`const`, funciones, flechas, métodos, clases, parámetros y las
//! declaraciones de tipos de TypeScript.

use super::{children, patterns, statements, tokens, types, visit, Binder};
use crate::arena::{ScopeKind, SymbolFlags, SymbolKind};
use crate::cst::Node;
use crate::syntax::SyntaxKind::*;
use crate::syntax::TextRange;

/// Nombres cuyo descarte es habitual: variables de bucle, el error de un `catch` y el nombre propio de
/// una función o clase usada como expresión.
const IGNORABLE: SymbolFlags = SymbolFlags {
    exported: false,
    unpacked: true,
    ambient: false,
    rest_sibling: false,
    reexport: false,
};

/// `var` se iza a la función; `let` y `const` se quedan en el bloque.
pub(super) fn var_decl(b: &mut Binder, node: Node, in_loop: bool) {
    let hoisted = tokens(node).next().is_some_and(|t| t.kind == KwVar);
    let scope = if hoisted {
        b.nearest(|k| matches!(k, ScopeKind::Function | ScopeKind::Module))
    } else {
        b.scope()
    };
    let flags = if in_loop {
        IGNORABLE
    } else {
        SymbolFlags::default()
    };
    for declarator in node.child_nodes() {
        let mut parts = declarator.child_nodes();
        if let Some(target) = parts.next() {
            patterns::declare(b, target, scope, SymbolKind::Variable, flags);
        }
        parts.for_each(|n| visit(b, n));
    }
}

/// `for`, `switch` y `catch` abren un bloque que incluye su cabecera.
pub(super) fn block_statement(b: &mut Binder, node: Node) {
    b.push_scope(ScopeKind::Block, node.range());
    let for_in = tokens(node).any(|t| t.kind == KwIn || b.text(t.range) == "of");
    for (i, part) in node.child_nodes().enumerate() {
        match (node.kind(), i, part.kind()) {
            (ForStmt, 0, VarDecl) => var_decl(b, part, true),
            (ForStmt, 0, _) if for_in => patterns::assign(b, part),
            (CatchClause, 0, kind) if kind != Block => {
                patterns::declare(b, part, b.scope(), SymbolKind::Variable, IGNORABLE);
            }
            (_, _, FunctionDef) => function(b, part, true),
            _ => visit(b, part),
        }
    }
    b.pop_scope();
}

/// Nombre de una `function` o `class`: el identificador que sigue a la palabra clave.
fn name_after(b: &Binder, node: Node, keyword: crate::syntax::SyntaxKind) -> Option<TextRange> {
    let mut seen = false;
    for token in tokens(node) {
        match token.kind {
            kind if kind == keyword => seen = true,
            Star => {}
            Ident if seen && b.text(token.range) != "implements" => return Some(token.range),
            _ if seen => return None,
            _ => {}
        }
    }
    None
}

/// Una declaración liga su nombre fuera; una expresión (`const f = function g() {}`), solo dentro.
pub(super) fn function(b: &mut Binder, node: Node, declaration: bool) {
    let name = name_after(b, node, KwFunction);
    if let Some(name) = name.filter(|_| declaration) {
        b.declare(name, SymbolKind::Function, SymbolFlags::default());
    }
    b.push_scope(ScopeKind::Function, node.range());
    if let Some(name) = name.filter(|_| !declaration) {
        b.declare(name, SymbolKind::Function, IGNORABLE);
    }
    signature_and_body(b, node);
    b.pop_scope();
}

/// Flechas y métodos: la clave calculada de un método (`[k]() {}`) se evalúa fuera.
pub(super) fn function_like(b: &mut Binder, node: Node) {
    if node.kind() == MethodDef {
        for key in node.child_nodes().filter(|n| !is_signature(n.kind())) {
            visit(b, key);
        }
    }
    b.push_scope(ScopeKind::Function, node.range());
    signature_and_body(b, node);
    b.pop_scope();
}

fn is_signature(kind: crate::syntax::SyntaxKind) -> bool {
    matches!(kind, TypeParamList | ParamList | Param | ReturnType | Block)
}

fn signature_and_body(b: &mut Binder, node: Node) {
    for part in node.child_nodes() {
        match part.kind() {
            TypeParamList => type_params(b, part),
            ParamList => part.child_nodes().for_each(|p| param(b, p)),
            Param => param(b, part),
            Block => statements(b, part),
            ReturnType => visit(b, part),
            Decorator if node.kind() == FunctionDef => visit(b, part),
            _ if node.kind() == ArrowFunction => visit(b, part),
            _ => {}
        }
    }
}

/// Un parámetro: decoradores y anotación se leen; el patrón declara; el valor por defecto se lee.
fn param(b: &mut Binder, node: Node) {
    let mut bound = false;
    for part in node.child_nodes() {
        match part.kind() {
            Decorator | Annotation => visit(b, part),
            _ if !bound => {
                patterns::declare(
                    b,
                    part,
                    b.scope(),
                    SymbolKind::Parameter,
                    SymbolFlags::default(),
                );
                bound = true;
            }
            _ => visit(b, part),
        }
    }
    if !bound {
        if let Some(name) = tokens(node).find(|t| t.kind == Ident) {
            b.declare(name.range, SymbolKind::Parameter, SymbolFlags::default());
        }
    }
}

/// `<T extends U = D>`: declara cada parámetro y lee sus restricciones.
fn type_params(b: &mut Binder, node: Node) {
    for param in node.child_nodes() {
        if let Some(name) = tokens(param).filter(|t| t.kind == Ident).last() {
            b.declare(
                name.range,
                SymbolKind::TypeParameter,
                SymbolFlags::default(),
            );
        }
        children(b, param);
    }
}

pub(super) fn class(b: &mut Binder, node: Node, declaration: bool) {
    let name = name_after(b, node, KwClass);
    if let Some(name) = name.filter(|_| declaration) {
        b.declare(name, SymbolKind::Class, SymbolFlags::default());
    }
    for decorator in node.child_nodes().filter(|n| n.kind() == Decorator) {
        visit(b, decorator);
    }
    b.push_scope(ScopeKind::Block, node.range());
    if let Some(name) = name.filter(|_| !declaration) {
        b.declare(name, SymbolKind::Class, IGNORABLE);
    }
    for part in node.child_nodes() {
        match part.kind() {
            Decorator => {}
            TypeParamList => type_params(b, part),
            _ => visit(b, part),
        }
    }
    b.pop_scope();
}

/// `interface`, `type`, `enum` y `namespace`: el nombre va a la tabla del ámbito como un tipo.
pub(super) fn type_declaration(b: &mut Binder, node: Node) {
    let name = tokens(node).filter(|t| t.kind == Ident).find(|t| {
        !matches!(
            b.text(t.range),
            "interface" | "type" | "namespace" | "module"
        )
    });
    let global = tokens(node).any(|t| b.text(t.range) == "global");
    if let Some(name) = name.filter(|_| !global) {
        b.declare(name.range, SymbolKind::Type, SymbolFlags::default());
    }
    let scope = if node.kind() == ModuleDecl {
        ScopeKind::Function
    } else {
        ScopeKind::Block
    };
    b.push_scope(scope, node.range());
    for part in node.child_nodes() {
        match part.kind() {
            TypeParamList => type_params(b, part),
            Block => statements(b, part),
            TypeExpr => types(b, part),
            Property => children(b, part),
            _ => visit(b, part),
        }
    }
    b.pop_scope();
}
