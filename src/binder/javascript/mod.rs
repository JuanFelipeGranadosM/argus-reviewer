//! Reglas de ámbito de JavaScript y TypeScript: módulo, función (con `var` y parámetros), bloque (con
//! `let`, `const` y `class`) y los tipos de TypeScript, que comparten la tabla de nombres con los
//! valores. Los `NameExpr` del CST son usos; los nombres de propiedades, miembros y etiquetas son
//! tokens sueltos y no cuentan, salvo el atajo `{ a }`, las etiquetas JSX y los tipos.

mod decl;
mod module;
mod patterns;

use super::{tokens, Binder, PendingImport};
use crate::arena::ScopeKind;
use crate::cst::Node;
use crate::syntax::SyntaxKind::{self, *};

pub(super) fn bind_file(b: &mut Binder, root: Node) {
    statements(b, root);
}

/// Hijos de una lista de sentencias: aquí una `function` o `class` es una declaración.
fn statements(b: &mut Binder, node: Node) {
    for child in node.child_nodes() {
        match child.kind() {
            FunctionDef => decl::function(b, child, true),
            ClassDef => decl::class(b, child, true),
            _ => visit(b, child),
        }
    }
}

fn children(b: &mut Binder, node: Node) {
    for child in node.child_nodes() {
        visit(b, child);
    }
}

/// Contenedores de sentencias que no abren ámbito propio.
fn holds_statements(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        ExportDecl
            | AmbientDecl
            | LabeledStmt
            | IfStmt
            | ElseClause
            | WhileStmt
            | DoWhileStmt
            | WithStmt
            | SwitchCase
    )
}

fn visit(b: &mut Binder, node: Node) {
    match node.kind() {
        NameExpr => {
            if let Some(name) = tokens(node).find(|t| t.kind == Ident) {
                b.read(name.range);
            }
        }
        Block => {
            b.push_scope(ScopeKind::Block, node.range());
            statements(b, node);
            b.pop_scope();
        }
        ForStmt | SwitchStmt | CatchClause => decl::block_statement(b, node),
        VarDecl => decl::var_decl(b, node, false),
        FunctionDef => decl::function(b, node, false),
        ClassDef => decl::class(b, node, false),
        ArrowFunction | MethodDef => decl::function_like(b, node),
        InterfaceDecl | TypeAliasStmt | EnumDecl | ModuleDecl => decl::type_declaration(b, node),
        AmbientDecl => {
            let saved = b.context;
            b.context.ambient = true;
            statements(b, node);
            b.context = saved;
        }
        ImportDecl => module::import(b, node),
        ExportDecl => module::export(b, node),
        AssignExpr => patterns::assignment(b, node),
        UnaryExpr | PostfixExpr => patterns::update(b, node),
        Property => patterns::property(b, node),
        CallExpr => {
            module::require(b, node);
            children(b, node);
        }
        TypeExpr | TypeArgs => types(b, node),
        ReturnType => {
            for name in tokens(node).filter(|t| t.kind == Ident) {
                b.read(name.range);
            }
            children(b, node);
        }
        JsxElement => jsx(b, node),
        kind if holds_statements(kind) => statements(b, node),
        _ => children(b, node),
    }
}

/// Un tipo de TypeScript: todo identificador que no sigue a un `.` puede nombrar un tipo o un valor
/// (`typeof x`) declarado en el archivo. Contar de más solo puede ocultar un "sin uso", nunca crearlo.
fn types(b: &mut Binder, node: Node) {
    let mut previous = None;
    for token in node.leaves().filter(|t| !t.kind.is_trivia()) {
        if token.kind == Ident && previous != Some(Dot) {
            b.read(token.range);
        }
        previous = Some(token.kind);
    }
}

/// `<Lista.Item>` y `<Boton>` leen un componente; `<div>` es una etiqueta HTML. Con JSX, el runtime
/// clásico usa `React` aunque no aparezca en el texto.
fn jsx(b: &mut Binder, node: Node) {
    b.read_name("React", node.range());
    let mut previous = None;
    let parts: Vec<_> = tokens(node).collect();
    for (i, token) in parts.iter().enumerate() {
        let opens_tag = matches!(previous, Some(Lt | Slash));
        let dotted = parts.get(i + 1).is_some_and(|t| t.kind == Dot);
        let component = b
            .text(token.range)
            .starts_with(|c: char| c.is_ascii_uppercase());
        if token.kind == Ident && opens_tag && (component || dotted) {
            b.read(token.range);
        }
        previous = Some(token.kind);
    }
    children(b, node);
}
