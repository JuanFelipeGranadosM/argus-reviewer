//! Reglas de ámbito de Python: módulo, clase, función (`def` y `lambda`), comprensión y parámetros de
//! tipo de PEP 695. Los nombres que el CST guarda como `NameExpr` son usos; los que guarda como tokens
//! sueltos (nombre de la `def`, atributos, palabras clave de argumentos) solo cuentan donde declaran.

mod defs;
pub(crate) mod fstring;
mod targets;

use super::{tokens, Binder, PendingImport, Redirect};
use crate::arena::{SymbolFlags, SymbolKind};
use crate::cst::Node;
use crate::syntax::SyntaxKind::{self, *};

pub(super) fn bind_file(b: &mut Binder, root: Node) {
    children(b, root);
}

fn children(b: &mut Binder, node: Node) {
    for child in node.child_nodes() {
        visit(b, child);
    }
}

fn visit(b: &mut Binder, node: Node) {
    match node.kind() {
        NameExpr => {
            if let Some(name) = first(node, Ident) {
                b.read(name);
            }
        }
        Literal => formatted_strings(b, node),
        FunctionDef => defs::function(b, node),
        ClassDef => defs::class(b, node),
        LambdaExpr => defs::lambda(b, node),
        ListComp | SetComp | DictComp | GeneratorExp => defs::comprehension(b, node),
        TypeAliasStmt => defs::type_alias(b, node),
        AssignStmt | AugAssignStmt | AnnAssignStmt | DelStmt => targets::assignment(b, node),
        ForStmt => targets::for_stmt(b, node),
        WithItem => targets::with_item(b, node),
        ExceptClause => targets::except_clause(b, node),
        NamedExpr => targets::walrus(b, node),
        CaseClause => targets::case_clause(b, node),
        ImportStmt => targets::import(b, node),
        ImportFromStmt => targets::import_from(b, node),
        GlobalStmt | NonlocalStmt => {
            let redirect = if node.kind() == GlobalStmt {
                Redirect::Global
            } else {
                Redirect::Nonlocal
            };
            for name in tokens(node).filter(|t| t.kind == Ident) {
                b.redirect(name.range, redirect);
            }
        }
        _ => children(b, node),
    }
}

fn formatted_strings(b: &mut Binder, node: Node) {
    for token in tokens(node).filter(|t| t.kind == FString) {
        let start = token.range.start;
        for (from, to) in fstring::reads(b.text(token.range)) {
            let (Ok(from), Ok(to)) = (u32::try_from(from), u32::try_from(to)) else {
                continue;
            };
            b.read(crate::syntax::TextRange::new(start + from, start + to));
        }
    }
}

/// Primer token hijo directo de un tipo.
fn first(node: Node, kind: SyntaxKind) -> Option<crate::syntax::TextRange> {
    tokens(node).find(|t| t.kind == kind).map(|t| t.range)
}

/// El token `Ident` que sigue a un `as` hijo directo de `node`.
fn after_as(node: Node) -> Option<crate::syntax::TextRange> {
    let mut seen_as = false;
    for token in tokens(node) {
        if seen_as && token.kind == Ident {
            return Some(token.range);
        }
        seen_as = token.kind == KwAs;
    }
    None
}

fn declare_variable(b: &mut Binder, node: Node, flags: SymbolFlags) {
    if let Some(name) = first(node, Ident) {
        b.declare(name, SymbolKind::Variable, flags);
    }
}
