//! Lo que una copia puede añadir sin cambiar lo que hace: en Python, el docstring inicial y las
//! anotaciones de tipo de la cabecera; en JS/TS, lo de [`super::script`]. Las anotaciones del cuerpo
//! (`valor: Pieza = ...`) se conservan: otro tipo declarado es otro código. Se quitan antes de la huella para que documentar o anotar una
//! copia (lo que piden ARGUS-TYPE-003 y compañía) no la esconda.

use crate::arena::Language;
use crate::syntax::SyntaxKind::{
    self, Arrow, Colon, Comma, DoubleStar, Eq, FString, Ident, Indent, LBrace, LBracket, LParen,
    LogicalNewline, RBrace, RBracket, RParen, Star, String,
};
use crate::syntax::Token;

/// Los tokens (solo significativos) de una unidad tal como entran en la huella.
pub(super) fn comparable(tokens: &[Token], language: Language) -> Vec<Token> {
    if language == Language::Python {
        python_unit(tokens)
    } else {
        super::script::unit(tokens)
    }
}

/// Los tokens de una unidad de Python sin las anotaciones de su cabecera ni su docstring.
fn python_unit(tokens: &[Token]) -> Vec<Token> {
    let body = header_end(tokens);
    let mut out: Vec<Token> = Vec::with_capacity(tokens.len());
    let mut depth = 0u32;
    let mut skipping: Option<u32> = None;
    for (at, token) in tokens.iter().enumerate().take(body) {
        let kind = token.kind;
        if let Some(level) = skipping {
            let closes = matches!(kind, RParen | RBracket | RBrace) && depth == level;
            let ends = matches!(kind, Comma | Eq) && depth == level;
            if closes || ends || (level == 0 && kind == Colon && depth == 0) {
                skipping = None;
            }
        }
        if skipping.is_none() && starts_annotation(tokens, at, depth) {
            skipping = Some(if kind == Arrow { 0 } else { depth });
        }
        depth = match kind {
            LParen | LBracket | LBrace => depth + 1,
            RParen | RBracket | RBrace => depth.saturating_sub(1),
            _ => depth,
        };
        if skipping.is_none() {
            out.push(*token);
        }
    }
    let rest = tokens.get(body..).unwrap_or_default();
    let skip = docstring(rest).unwrap_or(0..0);
    out.extend(
        rest.iter()
            .enumerate()
            .filter(|(at, _)| !skip.contains(at))
            .map(|(_, token)| *token),
    );
    out
}

/// `:` tras el nombre de un parámetro (dentro de los paréntesis de la cabecera) o `->` tras ellos.
fn starts_annotation(tokens: &[Token], at: usize, depth: u32) -> bool {
    let kind = |i: Option<usize>| i.and_then(|i| tokens.get(i)).map(|t| t.kind);
    match kind(Some(at)) {
        Some(Arrow) => depth == 0,
        Some(Colon) if depth == 1 => {
            let name = kind(at.checked_sub(1)) == Some(Ident);
            let before = kind(at.checked_sub(2));
            name && matches!(before, Some(LParen | Comma | Star | DoubleStar))
        }
        _ => false,
    }
}

/// Posición del primer token tras el `:` que cierra la cabecera (fuera de paréntesis).
fn header_end(tokens: &[Token]) -> usize {
    let mut depth = 0u32;
    for (at, token) in tokens.iter().enumerate() {
        match token.kind {
            LParen | LBracket | LBrace => depth += 1,
            RParen | RBracket | RBrace => depth = depth.saturating_sub(1),
            Colon if depth == 0 => return at + 1,
            _ => {}
        }
    }
    tokens.len()
}

fn is_string(kind: SyntaxKind) -> bool {
    matches!(kind, String | FString)
}

/// El rango de `body` que ocupa su docstring (la cadena de `NEWLINE INDENT "..." NEWLINE` y el
/// `NEWLINE` que la cierra), si empieza por uno.
fn docstring(body: &[Token]) -> Option<std::ops::Range<usize>> {
    let kinds: Vec<SyntaxKind> = body.iter().take(3).map(|t| t.kind).collect();
    let [LogicalNewline, Indent, first] = kinds.as_slice() else {
        return None;
    };
    if !is_string(*first) {
        return None;
    }
    let strings = body
        .iter()
        .skip(2)
        .take_while(|t| is_string(t.kind))
        .count();
    let after = 2 + strings;
    (body.get(after).map(|t| t.kind) == Some(LogicalNewline)).then_some(2..after + 1)
}
