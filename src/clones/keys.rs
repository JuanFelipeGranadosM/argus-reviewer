//! Nombres de interfaz dentro de una unidad: la clave de un argumento con nombre (`timeout=`) y la de
//! un objeto (`{ timeout: t }`, también abreviada `{ timeout }`). Como un atributo, nombran algo del
//! otro lado de la llamada y no se α-renombran: dos funciones que envían claves distintas no hacen
//! lo mismo aunque el valor sea su propio parámetro.

use crate::arena::Language;
use crate::syntax::SyntaxKind::{self, *};
use crate::syntax::Token;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Role {
    Plain,
    /// Se conserva tal cual.
    Key,
    /// `{ x }` en JS/TS: la clave `x` se conserva y el valor `x` se trata como cualquier nombre.
    Shorthand,
}

/// El papel de cada token de `tokens` (solo significativos), en el mismo orden.
pub(super) fn roles(tokens: &[Token], language: Language) -> Vec<Role> {
    let python = language == Language::Python;
    let mut open: Vec<(SyntaxKind, bool)> = Vec::new();
    let mut out = Vec::with_capacity(tokens.len());
    for (i, token) in tokens.iter().enumerate() {
        let kind = |at: Option<usize>| at.and_then(|at| tokens.get(at)).map(|t| t.kind);
        let previous = kind(i.checked_sub(1));
        let next = kind(Some(i + 1));
        let inner = open.last().copied();
        let after_separator = matches!(previous, Some(LParen | LBrace | Comma));
        let role = match (token.kind, inner) {
            (Ident, Some((LParen, false))) if python && after_separator && next == Some(Eq) => {
                Role::Key
            }
            (Ident, Some((LBrace, _))) if !python && after_separator => match next {
                Some(Colon) => Role::Key,
                Some(Comma | RBrace) => Role::Shorthand,
                _ => Role::Plain,
            },
            _ => Role::Plain,
        };
        out.push(role);
        match token.kind {
            LParen => {
                let params = python && kind(i.checked_sub(2)) == Some(KwDef);
                open.push((LParen, params));
            }
            LBracket | LBrace => open.push((token.kind, false)),
            RParen | RBracket | RBrace => {
                open.pop();
            }
            _ => {}
        }
    }
    out
}
