//! Archivos minificados o generados (D12): bundles copiados a `assets/`, `*.min.js`. No se analizan.
//!
//! Es conservador: ante la duda, el archivo se analiza. Solo se mide el código, sin cadenas ni
//! comentarios: las líneas que caen enteras dentro de un comentario de bloque, de una plantilla de
//! varias líneas (el GLSL de un bundle) o de una cadena triple de Python no son líneas de código, y de
//! las demás cuenta su texto fuera de cadenas y comentarios (un icono en base64 pasado a una llamada o
//! un comentario final largo no alargan la línea). Una línea larga solo cuenta si es minificada (sin
//! apenas espacios) y no se limita a enumerar datos (cadenas, números, una fila de una tabla de
//! tuplas, `NOMBRE = [...]`): un objeto escrito a mano con 300 claves no es un bundle.

use crate::arena::Language;

/// Bytes por línea por encima de los cuales una línea se considera minificada o generada: el código
/// escrito a mano ronda los 30-40.
const GENERATED_BYTES_PER_LINE: usize = 300;
const GENERATED_MIN_BYTES: usize = 4096;
const GENERATED_SHORT_LINES: usize = 3;
const GENERATED_LONG_LINES: usize = 3;
/// Porcentaje de los bytes de código que deben estar en líneas largas.
const GENERATED_LONG_SHARE: usize = 95;
/// Porcentaje máximo de espacios prescindibles (junto a un signo, no entre dos palabras) en el código
/// de una línea minificada. El minificado solo deja los que separan palabras (`return a`); el código
/// escrito a mano separa comas, operadores y llaves y pasa del 10 %.
const MINIFIED_MAX_SPACES: usize = 2;

/// Palabras que una línea de datos puede tener fuera de sus cadenas.
const LITERAL_WORDS: &[&str] = &[
    "True",
    "False",
    "None",
    "true",
    "false",
    "null",
    "undefined",
    "NaN",
    "Infinity",
];

/// La mayoría de sus líneas de código pasan de [`GENERATED_BYTES_PER_LINE`] bytes, fuera de las
/// largas apenas quedan [`GENERATED_SHORT_LINES`] (una cabecera) o, con al menos
/// [`GENERATED_LONG_LINES`] largas, casi todo el código está en ellas: el GLSL de las plantillas de un
/// bundle o una licencia `/*! ... */` a mitad de archivo dejan muchas líneas cortas que apenas pesan.
/// Se mide el código de cada línea, sin la sangría.
pub(crate) fn looks_generated(source: &str, language: Language) -> bool {
    if source.len() < GENERATED_MIN_BYTES {
        return false;
    }
    let mut scanner = Scanner::new(language);
    let (mut long, mut total, mut long_bytes, mut bytes) = (0usize, 0usize, 0usize, 0usize);
    for (index, line) in source.lines().enumerate() {
        let shebang = index == 0 && line.starts_with("#!");
        let outside = scanner.line(line);
        let Some(outside) = outside.filter(|_| !shebang) else {
            continue;
        };
        let code = outside.trim();
        let size = code.len();
        let is_long = size > GENERATED_BYTES_PER_LINE && minified(code) && !is_data(code);
        total += 1;
        bytes += size;
        long += usize::from(is_long);
        long_bytes += if is_long { size } else { 0 };
    }
    let dominant = long >= GENERATED_LONG_LINES && long_bytes * 100 >= bytes * GENERATED_LONG_SHARE;
    long > 0 && (long * 2 >= total || total - long <= GENERATED_SHORT_LINES || dominant)
}

/// Un comentario de bloque, una plantilla de JS/TS o una cadena triple de Python abiertos al final de
/// una línea. La plantilla sigue hasta la siguiente `` ` ``, sin mirar sus `${...}`: un error de
/// paridad dura hasta la siguiente línea con una `` ` ``, no hasta el final del archivo.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Code,
    Block,
    Template,
    Triple(u8),
}

struct Scanner {
    python: bool,
    mode: Mode,
}

impl Scanner {
    fn new(language: Language) -> Self {
        Self {
            python: language == Language::Python,
            mode: Mode::Code,
        }
    }

    /// El texto de la línea que es código, con cada cadena reducida a una comilla; `None` si la
    /// línea no tiene código (vacía, comentario o dentro de una cadena triple).
    fn line(&mut self, line: &str) -> Option<String> {
        let bytes = line.as_bytes();
        let mut outside = String::new();
        let mut i = 0;
        while let Some(&c) = bytes.get(i) {
            i = match self.mode {
                Mode::Code => match self.code(bytes, i, c, &mut outside) {
                    Some(next) => next,
                    None => break,
                },
                Mode::Block => close_at(bytes, i, b"*/").map_or(bytes.len(), |end| {
                    self.mode = Mode::Code;
                    end
                }),
                Mode::Triple(q) => close_at(bytes, i, &[q, q, q]).map_or(bytes.len(), |end| {
                    self.mode = Mode::Code;
                    end
                }),
                Mode::Template => close_at(bytes, i, b"`").map_or(bytes.len(), |end| {
                    self.mode = Mode::Code;
                    end
                }),
            };
        }
        (!outside.trim().is_empty()).then_some(outside)
    }

    /// Un byte de código; `None` si empieza un comentario de línea.
    fn code(&mut self, bytes: &[u8], i: usize, c: u8, outside: &mut String) -> Option<usize> {
        let next = bytes.get(i + 1).copied();
        let comment = if self.python {
            c == b'#'
        } else {
            c == b'/' && next == Some(b'/')
        };
        if comment {
            return None;
        }
        if !self.python && c == b'/' && next == Some(b'*') {
            self.mode = Mode::Block;
            return Some(i + 2);
        }
        if !self.python && c == b'/' && starts_regex(outside) {
            outside.push('"');
            return Some(skip_quoted(bytes, i + 1, b'/'));
        }
        let quote = c == b'"' || c == b'\'' || (c == b'`' && !self.python);
        if quote {
            outside.push('"');
            if self.python && bytes.get(i + 1..i + 3) == Some(&[c, c]) {
                self.mode = Mode::Triple(c);
                return Some(i + 3);
            }
            let end = skip_quoted(bytes, i + 1, c);
            let closed = end > i + 1 && bytes.get(end - 1) == Some(&c);
            if c == b'`' && !closed {
                self.mode = Mode::Template;
            }
            return Some(end);
        }
        outside.push(char::from(c));
        Some(i + 1)
    }
}

/// Tras el cierre `end` buscado desde `from`, si aparece en la línea.
fn close_at(bytes: &[u8], from: usize, end: &[u8]) -> Option<usize> {
    let rest = bytes.get(from..)?;
    rest.windows(end.len())
        .position(|w| w == end)
        .map(|at| from + at + end.len())
}

/// Tras una cadena (o una expresión regular, con `quote` = `/`) que cierra en la línea, o el final
/// de la línea. En una expresión regular, una `/` dentro de una clase `[...]` no la cierra.
fn skip_quoted(bytes: &[u8], mut i: usize, quote: u8) -> usize {
    let mut class = false;
    while let Some(&c) = bytes.get(i) {
        match c {
            b'\\' => i += 1,
            b'[' if quote == b'/' => class = true,
            b']' => class = false,
            _ if c == quote && !class => return i + 1,
            _ => {}
        }
        i += 1;
    }
    bytes.len()
}

/// Una `/` abre una expresión regular, no una división, tras un operador, un signo de apertura o una
/// palabra clave que va delante de una expresión (`return /x/`), o al empezar la línea.
fn starts_regex(before: &str) -> bool {
    let before = before.trim_end();
    let Some(last) = before.chars().last() else {
        return true;
    };
    if "(,=:[!&|?{};+-*%<>~^".contains(last) {
        return true;
    }
    let word = before
        .rsplit(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .next()
        .unwrap_or_default();
    matches!(
        word,
        "return" | "typeof" | "case" | "in" | "of" | "void" | "delete" | "throw" | "new" | "else"
    )
}

/// El código de la línea apenas tiene espacios prescindibles ([`MINIFIED_MAX_SPACES`]).
fn minified(code: &str) -> bool {
    let word =
        |c: Option<&u8>| c.is_some_and(|&c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$');
    let bytes = code.as_bytes();
    let optional = (0..bytes.len())
        .filter(|&i| bytes.get(i).is_some_and(u8::is_ascii_whitespace))
        .filter(|&i| !(word(i.checked_sub(1).and_then(|p| bytes.get(p))) && word(bytes.get(i + 1))))
        .count();
    optional * 100 <= code.len() * MINIFIED_MAX_SPACES
}

/// Fuera de sus cadenas, la línea solo tiene un nombre al que se asigna (`ALLOWED = `, `export const
/// X: string[] = `), puntuación de datos y literales: números, `True`, `null`... o el prefijo de una
/// cadena (`b"..."`, `rb'...'`).
fn is_data(outside: &str) -> bool {
    let rest = match outside.split_once('=') {
        Some((name, rest)) if is_name(name) && !rest.starts_with(['=', '>']) => rest,
        _ => outside,
    };
    let punctuation = rest
        .chars()
        .all(|c| c.is_alphanumeric() || c.is_whitespace() || "_[](){},:;.+-\"".contains(c));
    let words = rest
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
        .all(is_literal_word);
    punctuation && words
}

fn is_name(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_alphanumeric() || c.is_whitespace() || "_.:[]<>,|\"".contains(c))
}

fn is_literal_word(word: &str) -> bool {
    let prefix = word.len() <= 2 && word.chars().all(|c| "bBrRuUfF".contains(c));
    word.starts_with(|c: char| c.is_ascii_digit()) || prefix || LITERAL_WORDS.contains(&word)
}
