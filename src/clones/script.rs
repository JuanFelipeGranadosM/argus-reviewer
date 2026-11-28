//! Lo que una copia de JS/TS puede cambiar sin cambiar lo que hace: los genéricos y las anotaciones
//! de tipo de la cabecera y la forma de la unidad (`function f(...) {`, `f(...) {` en una clase u
//! objeto y `(...) => {`). Sin ellas, las tres formas quedan en `(params) { cuerpo }` y una copia con la
//! firma tipada o sin tipar coincide con la original. Las anotaciones del cuerpo se conservan, como en
//! Python.

use crate::syntax::SyntaxKind::{
    self, Colon, Comma, Eq, FatArrow, Gt, Ident, KwFunction, LBrace, LBracket, LParen, Lt, RBrace,
    RBracket, RParen, RShift,
};
use crate::syntax::Token;

/// Qué se está quitando y dónde acaba.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Ends {
    /// `<T, U>` antes de los parámetros: hasta su `>`, incluido.
    Generics,
    /// Anotación de un parámetro: hasta `,`, `=` o `)` de su nivel.
    Param,
    /// Tipo de retorno: hasta el `{` o `=>` del cuerpo.
    Return,
}

struct Skip {
    ends: Ends,
    level: u32,
    angles: i32,
    skipped: usize,
}

impl Skip {
    /// Si `kind`, visto con profundidad `depth`, cierra lo que se quita; `kind` aún cuenta en el saldo
    /// de `<` y `>`.
    fn closes(&mut self, kind: SyntaxKind, depth: u32) -> bool {
        self.angles += angles(kind);
        let here = depth == self.level && self.angles <= 0;
        let closing = here && matches!(kind, RParen | RBracket | RBrace);
        let ends = match self.ends {
            Ends::Generics => here,
            Ends::Param => here && matches!(kind, Comma | Eq) || closing,
            Ends::Return => here && self.skipped > 0 && matches!(kind, LBrace | FatArrow),
        };
        self.skipped += 1;
        ends
    }
}

/// Los tokens (solo significativos) de una unidad de JS/TS sin tipos ni la marca de su forma.
pub(super) fn unit(tokens: &[Token]) -> Vec<Token> {
    let mut out = Vec::with_capacity(tokens.len());
    let mut depth = 0u32;
    let mut skip: Option<Skip> = None;
    let (mut header, mut opened) = (true, false);
    for (at, token) in tokens.iter().enumerate() {
        let kind = token.kind;
        let ended = skip.as_mut().map(|s| s.closes(kind, depth));
        let keep = match ended {
            Some(true) if skip.as_ref().is_some_and(|s| s.ends == Ends::Generics) => {
                skip = None;
                false
            }
            Some(true) => {
                skip = None;
                true
            }
            Some(false) => false,
            None => true,
        };
        if keep && skip.is_none() {
            let state = Header {
                header,
                opened,
                depth,
            };
            skip = starts(tokens, at, &state).map(|ends| Skip {
                ends,
                level: depth,
                angles: angles(kind).max(0),
                skipped: 0,
            });
        }
        let form = header && (kind == KwFunction || kind == FatArrow);
        if keep && skip.is_none() && !form {
            out.push(*token);
        }
        header &= !(opened && depth == 0 && kind == LBrace);
        opened |= kind == LParen;
        depth = match kind {
            LParen | LBracket | LBrace => depth + 1,
            RParen | RBracket | RBrace => depth.saturating_sub(1),
            _ => depth,
        };
    }
    bare_arrow_params(&mut out);
    out
}

/// `(x) =>` y `x =>` son la misma flecha (solo cambia la opción `arrowParens` del formateador): se
/// quitan los paréntesis de un parámetro único sin tipo.
fn bare_arrow_params(tokens: &mut Vec<Token>) {
    let wrapped: Vec<usize> = tokens
        .windows(4)
        .enumerate()
        .filter(|(_, w)| {
            let kinds: Vec<SyntaxKind> = w.iter().map(|t| t.kind).collect();
            kinds == [LParen, Ident, RParen, FatArrow]
        })
        .flat_map(|(at, _)| [at, at + 2])
        .collect();
    let mut at = 0;
    tokens.retain(|_| {
        let keep = !wrapped.contains(&at);
        at += 1;
        keep
    });
}

/// Dónde está el token que se examina: en la cabecera, si ya se abrieron los parámetros y a qué
/// profundidad de paréntesis.
struct Header {
    header: bool,
    opened: bool,
    depth: u32,
}

/// Lo que empieza en `at`: los genéricos de la cabecera o una anotación de parámetro o de retorno.
fn starts(tokens: &[Token], at: usize, state: &Header) -> Option<Ends> {
    let kind = |i: Option<usize>| i.and_then(|i| tokens.get(i)).map(|t| t.kind);
    let before = kind(at.checked_sub(1));
    match kind(Some(at))? {
        Lt if state.header && !state.opened && state.depth == 0 => Some(Ends::Generics),
        Colon if state.header => match state.depth {
            1 => Some(Ends::Param),
            0 if before == Some(RParen) => Some(Ends::Return),
            _ => None,
        },
        _ => None,
    }
}

/// Saldo de `<` y `>` de un token, para no cortar un tipo genérico en su `,`.
fn angles(kind: SyntaxKind) -> i32 {
    match kind {
        Lt => 1,
        Gt => -1,
        RShift => -2,
        _ => 0,
    }
}
