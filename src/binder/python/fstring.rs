//! Nombres que lee un f-string. El lexer deja cada f-string en un solo token, así que el binder busca
//! los campos `{expr}` en su texto y lee los identificadores que no siguen a un `.`.
//!
//! Sobreaproxima a propósito (una clave `{d['k']}` no lee `k`, pero un nombre de más nunca hace
//! parecer muerto un símbolo vivo); lo que nunca hace es perder un nombre de un campo.

const KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "async", "await", "else", "for", "if", "in", "is", "lambda",
    "not", "or",
];

#[derive(Copy, Clone)]
enum Mode {
    /// Dentro de `{...}`, con la profundidad de paréntesis abiertos.
    Expr(u32),
    /// Especificación de formato tras `:`; un `{` abre un campo anidado.
    Spec,
}

/// Rangos (relativos a `text`) de los identificadores que leen los campos del f-string `text`.
pub(super) fn reads(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let Some(body) = bytes.iter().position(|&c| c == b'"' || c == b'\'') else {
        return Vec::new();
    };
    let raw = bytes
        .get(..body)
        .is_some_and(|p| p.iter().any(|c| c.eq_ignore_ascii_case(&b'r')));
    let mut out = Vec::new();
    let mut stack: Vec<Mode> = Vec::new();
    let mut i = body;
    while let Some(&c) = bytes.get(i) {
        i = match stack.last().copied() {
            None => literal(bytes, i, c, raw, &mut stack),
            Some(Mode::Spec) => {
                match c {
                    b'{' => stack.push(Mode::Expr(0)),
                    b'}' => {
                        stack.pop();
                    }
                    _ => {}
                }
                i + 1
            }
            Some(Mode::Expr(depth)) => expression(text, i, c, depth, &mut stack, &mut out),
        };
    }
    out
}

/// Texto literal fuera de los campos: `{{`, `}}` y `\N{NOMBRE}` no abren campos.
fn literal(bytes: &[u8], i: usize, c: u8, raw: bool, stack: &mut Vec<Mode>) -> usize {
    let next = bytes.get(i + 1).copied();
    match c {
        b'\\' if !raw && next == Some(b'N') && bytes.get(i + 2) == Some(&b'{') => bytes
            .get(i..)
            .and_then(|rest| rest.iter().position(|&b| b == b'}'))
            .map_or(bytes.len(), |end| i + end + 1),
        b'\\' if !raw => i + 2,
        b'{' if next == Some(b'{') => i + 2,
        b'}' if next == Some(b'}') => i + 2,
        b'{' => {
            stack.push(Mode::Expr(0));
            i + 1
        }
        _ => i + 1,
    }
}

fn expression(
    text: &str,
    i: usize,
    c: u8,
    depth: u32,
    stack: &mut Vec<Mode>,
    out: &mut Vec<(usize, usize)>,
) -> usize {
    let bytes = text.as_bytes();
    let set = |stack: &mut Vec<Mode>, mode| {
        if let Some(top) = stack.last_mut() {
            *top = mode;
        }
    };
    match c {
        b'(' | b'[' | b'{' => set(stack, Mode::Expr(depth + 1)),
        b')' | b']' => set(stack, Mode::Expr(depth.saturating_sub(1))),
        b'}' if depth > 0 => set(stack, Mode::Expr(depth - 1)),
        b'}' => {
            stack.pop();
        }
        b':' if depth == 0 => set(stack, Mode::Spec),
        b'!' if depth == 0 && bytes.get(i + 1) != Some(&b'=') => return i + 2,
        b'\'' | b'"' => {
            let close = bytes.get(i + 1..).and_then(|r| r.iter().position(|&b| b == c));
            return close.map_or(bytes.len(), |end| i + end + 2);
        }
        _ if is_start(c) => return identifier(text, i, out),
        b'0'..=b'9' => {
            let len = bytes
                .get(i..)
                .map_or(1, |r| r.iter().take_while(|&&b| is_part(b)).count());
            return i + len.max(1);
        }
        _ => {}
    }
    i + 1
}

fn identifier(text: &str, i: usize, out: &mut Vec<(usize, usize)>) -> usize {
    let bytes = text.as_bytes();
    let len = bytes
        .get(i..)
        .map_or(1, |r| r.iter().take_while(|&&b| is_part(b)).count());
    let end = i + len.max(1);
    let attribute = bytes
        .get(..i)
        .and_then(|before| before.iter().rev().find(|b| !b.is_ascii_whitespace()))
        == Some(&b'.');
    let word = text.get(i..end).unwrap_or_default();
    if !attribute && !word.is_empty() && !KEYWORDS.contains(&word) {
        out.push((i, end));
    }
    end
}

fn is_start(c: u8) -> bool {
    c == b'_' || c.is_ascii_alphabetic() || c >= 0x80
}

fn is_part(c: u8) -> bool {
    is_start(c) || c.is_ascii_digit()
}
