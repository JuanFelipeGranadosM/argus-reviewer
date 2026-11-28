//! Los campos de un f-string. El lexer deja cada f-string en un solo token, así que el binder busca
//! los campos `{expr}` en su texto y lee los identificadores que no siguen a un `.`, y la huella de
//! clones lee todos sus tokens: `{count}` y `{not count}` no hacen lo mismo.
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

/// Qué es un token de un campo.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    /// Un identificador; `attribute` si sigue a un `.`.
    Name { attribute: bool },
    /// Una palabra clave (`not`, `if`, `None`...).
    Word,
    /// Un operador o un signo (`-`, `(`, `[`, `==`, la conversión `!r`).
    Sign,
    /// Una cadena o un número, con su clase.
    Literal(&'static str),
}

/// Un token de un campo: su rango (relativo al texto del f-string) y qué es.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Piece {
    pub from: usize,
    pub to: usize,
    pub part: Part,
}

/// Los tokens de los campos de un f-string y su esqueleto: el texto sin las expresiones de los
/// campos (el prefijo, las comillas, el texto literal y los formatos).
pub(crate) struct Fields {
    pub pieces: Vec<Piece>,
    pub skeleton: String,
}

/// Rangos (relativos a `text`) de los identificadores que leen los campos del f-string `text`.
pub(super) fn reads(text: &str) -> Vec<(usize, usize)> {
    fields(text)
        .pieces
        .into_iter()
        .filter(|p| p.part == Part::Name { attribute: false })
        .map(|p| (p.from, p.to))
        .collect()
}

/// Los campos del f-string `text`.
pub(crate) fn fields(text: &str) -> Fields {
    let bytes = text.as_bytes();
    let mut out = Fields {
        pieces: Vec::new(),
        skeleton: String::new(),
    };
    let Some(body) = bytes.iter().position(|&c| c == b'"' || c == b'\'') else {
        out.skeleton = text.to_owned();
        return out;
    };
    let raw = bytes
        .get(..body)
        .is_some_and(|p| p.iter().any(|c| c.eq_ignore_ascii_case(&b'r')));
    let mut stack: Vec<Mode> = Vec::new();
    let mut i = body;
    out.skeleton.push_str(text.get(..body).unwrap_or_default());
    while let Some(&c) = bytes.get(i) {
        let depth = stack.len();
        let next = match stack.last().copied() {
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
            Some(Mode::Expr(open)) => expression(text, i, c, open, &mut stack, &mut out.pieces),
        };
        let shown = match stack.last() {
            Some(Mode::Expr(_)) => stack.len() > depth,
            _ => true,
        };
        if shown {
            out.skeleton.push_str(text.get(i..next).unwrap_or_default());
        }
        i = next;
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
    out: &mut Vec<Piece>,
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
            return i + 1;
        }
        b':' if depth == 0 => {
            set(stack, Mode::Spec);
            return i + 1;
        }
        b'!' if depth == 0 && bytes.get(i + 1) != Some(&b'=') => {
            return push(out, (i, i + 2), Part::Sign)
        }
        b'\'' | b'"' => {
            let close = bytes
                .get(i + 1..)
                .and_then(|r| r.iter().position(|&b| b == c));
            let end = close.map_or(bytes.len(), |end| i + end + 2);
            return push(out, (i, end), Part::Literal("str"));
        }
        _ if is_start(c) => return identifier(text, i, out),
        b'0'..=b'9' => {
            let len = bytes.get(i..).map_or(1, |r| {
                r.iter().take_while(|&&b| is_part(b) || b == b'.').count()
            });
            return push(out, (i, i + len.max(1)), Part::Literal("num"));
        }
        _ if c.is_ascii_whitespace() => return i + 1,
        _ => {}
    }
    push(out, (i, i + 1), Part::Sign)
}

fn push(out: &mut Vec<Piece>, (from, to): (usize, usize), part: Part) -> usize {
    out.push(Piece { from, to, part });
    to
}

fn identifier(text: &str, i: usize, out: &mut Vec<Piece>) -> usize {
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
    let part = if KEYWORDS.contains(&word) {
        Part::Word
    } else {
        Part::Name { attribute }
    };
    if !word.is_empty() {
        out.push(Piece {
            from: i,
            to: end,
            part,
        });
    }
    end
}

fn is_start(c: u8) -> bool {
    c == b'_' || c.is_ascii_alphabetic() || c >= 0x80
}

fn is_part(c: u8) -> bool {
    is_start(c) || c.is_ascii_digit()
}
