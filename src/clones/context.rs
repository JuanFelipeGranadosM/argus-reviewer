//! Lo que una unidad usa de su propio módulo: las sentencias del nivel superior que definen los nombres
//! que lee, y las que estas usan a su vez. Dos unidades con el mismo nombre y el mismo cuerpo en
//! archivos distintos solo son la implementación de un protocolo en cada módulo (`getregentry` con el
//! `Codec` de cada `encodings/cp*.py`) si eso que usan es distinto; si la copia se trae también sus
//! auxiliares y constantes, es un clon.
//!
//! Cada sentencia se compara normalizada como una unidad ([`super::fingerprint`]): sin docstring ni
//! anotaciones de cabecera, con sus nombres locales y las funciones y constantes del módulo
//! α-renombrados y con el texto de sus literales. Retocar o renombrar la auxiliar que se trae una
//! copia no la convierte en otro protocolo; cambiarle un literal, sí.

use std::collections::{BTreeMap, BTreeSet};

use super::fingerprint::{self, fnv1a};
use super::locals::{self, Definitions};
use super::strip;
use crate::arena::Language;
use crate::structure::Function;
use crate::syntax::SyntaxKind::{self, *};
use crate::syntax::Token;

/// Sentencias que se recorren como mucho al calcular el contexto de una unidad.
const MAX_VISITED: usize = 512;

/// Una sentencia del nivel superior: la huella de su texto y los nombres libres que lee.
struct Chunk<'a> {
    hash: u64,
    reads: BTreeSet<&'a str>,
}

/// Las sentencias del nivel superior de un archivo y cuáles definen cada nombre.
pub(super) struct Module<'a> {
    chunks: Vec<Chunk<'a>>,
    defined: BTreeMap<&'a str, Vec<usize>>,
}

/// Lo que hace falta para normalizar las sentencias de un archivo.
pub(super) struct File<'f, 'a> {
    pub tokens: &'a [Token],
    pub source: &'a str,
    pub language: Language,
    pub functions: &'f [Function],
    pub definitions: &'f Definitions<'a>,
}

impl<'a> Module<'a> {
    pub(super) fn new(file: &File<'_, 'a>) -> Self {
        let mut module = Self {
            chunks: Vec::new(),
            defined: BTreeMap::new(),
        };
        let (source, language) = (file.source, file.language);
        for range in statements(file.tokens, language) {
            let chunk = trimmed(file.tokens.get(range).unwrap_or_default());
            let name = defined_name(chunk, source, language);
            if let Some(name) = name {
                let at = module.chunks.len();
                module.defined.entry(name).or_default().push(at);
            }
            module.chunks.push(Chunk {
                hash: hash(file, chunk, name),
                reads: reads(chunk, source),
            });
        }
        module
    }

    /// Huella de las sentencias que definen `name`; 0 si ninguna.
    pub(super) fn definition(&self, name: &str) -> u64 {
        let hashes = self.defined.get(name).into_iter().flatten();
        let bytes: Vec<u8> = hashes
            .filter_map(|&at| self.chunks.get(at))
            .flat_map(|chunk| chunk.hash.to_le_bytes())
            .collect();
        if bytes.is_empty() {
            0
        } else {
            fnv1a(&bytes)
        }
    }

    /// Huella de las sentencias que alcanzan `names` (los nombres libres de una unidad) a través de
    /// lo que leen, sin importar su orden en el archivo.
    pub(super) fn context<'n>(&self, names: impl IntoIterator<Item = &'n str>) -> u64 {
        let mut pending: Vec<usize> = names
            .into_iter()
            .filter_map(|name| self.defined.get(name))
            .flatten()
            .copied()
            .collect();
        let mut seen = BTreeSet::new();
        while let Some(at) = pending.pop() {
            if seen.len() >= MAX_VISITED || !seen.insert(at) {
                continue;
            }
            let Some(chunk) = self.chunks.get(at) else {
                continue;
            };
            let next = chunk.reads.iter().filter_map(|name| self.defined.get(name));
            pending.extend(next.flatten());
        }
        let mut hashes: Vec<u64> = seen
            .iter()
            .filter_map(|&at| self.chunks.get(at).map(|c| c.hash))
            .collect();
        hashes.sort_unstable();
        let bytes: Vec<u8> = hashes.iter().flat_map(|h| h.to_le_bytes()).collect();
        fnv1a(&bytes)
    }
}

fn opens(kind: SyntaxKind) -> bool {
    matches!(kind, LParen | LBracket | LBrace | Indent)
}

fn closes(kind: SyntaxKind) -> bool {
    matches!(kind, RParen | RBracket | RBrace | Dedent)
}

/// Rangos de las sentencias del nivel superior: en Python, cada una empieza tras un `NEWLINE` o un
/// `DEDENT` de primer nivel; en JS/TS, tras un `;` o un `}` de primer nivel.
fn statements(tokens: &[Token], language: Language) -> Vec<std::ops::Range<usize>> {
    let python = language == Language::Python;
    let mut out = Vec::new();
    let mut depth = 0u32;
    let mut start = 0;
    for (at, token) in tokens.iter().enumerate() {
        if opens(token.kind) {
            depth += 1;
        } else if closes(token.kind) {
            depth = depth.saturating_sub(1);
        }
        let ends = if python {
            matches!(token.kind, LogicalNewline | Dedent)
        } else {
            matches!(token.kind, Semicolon | RBrace)
        };
        let next_is_block = tokens.get(at + 1).is_some_and(|t| t.kind == Indent);
        if depth == 0 && ends && !next_is_block {
            out.push(start..at + 1);
            start = at + 1;
        }
    }
    if start < tokens.len() {
        out.push(start..tokens.len());
    }
    out
}

/// `chunk` sin los `NEWLINE`/`INDENT`/`DEDENT` de sus bordes, que dependen de lo que lo rodea.
fn trimmed(mut chunk: &[Token]) -> &[Token] {
    let structure = |t: &Token| matches!(t.kind, LogicalNewline | Indent | Dedent);
    while let Some((_, rest)) = chunk.split_first().filter(|(t, _)| structure(t)) {
        chunk = rest;
    }
    while let Some((_, rest)) = chunk.split_last().filter(|(t, _)| structure(t)) {
        chunk = rest;
    }
    chunk
}

/// Posición del token que define la sentencia, tras sus decoradores y modificadores.
fn head(chunk: &[Token], source: &str) -> Option<usize> {
    let modifiers = ["export", "default", "declare", "async"];
    let mut decorator = false;
    let mut depth = 0u32;
    for (at, token) in chunk.iter().enumerate() {
        let kind = token.kind;
        if decorator {
            depth = match kind {
                LParen | LBracket | LBrace => depth + 1,
                RParen | RBracket | RBrace => depth.saturating_sub(1),
                _ => depth,
            };
            decorator = !(kind == LogicalNewline && depth == 0);
            continue;
        }
        if kind == At {
            decorator = true;
        } else if !(kind == KwExport || modifiers.contains(&token.text(source))) {
            return Some(at);
        }
    }
    None
}

/// El nombre que define una sentencia: el de `def`, `class`, `function`, `const`... o el destino de
/// una asignación simple (`TABLA = ...`, `tabla: dict = ...`).
fn defined_name<'a>(chunk: &[Token], source: &'a str, language: Language) -> Option<&'a str> {
    let rest = chunk.get(head(chunk, source)?..)?;
    let head = rest.first()?;
    let keyword = match head.kind {
        KwDef | KwClass => true,
        KwFunction | KwConst | KwVar => language != Language::Python,
        Ident => head.text(source) == "let" && language != Language::Python,
        _ => false,
    };
    if keyword {
        let name = rest.iter().skip(1).take(2).find(|t| t.kind == Ident)?;
        return Some(name.text(source));
    }
    let assigned = rest.get(1).is_some_and(|t| matches!(t.kind, Eq | Colon));
    (head.kind == Ident && assigned).then(|| head.text(source))
}

/// Huella de una sentencia normalizada: su forma y el texto de sus literales. Una función o un
/// método pierde antes su docstring y las anotaciones de su cabecera, como una unidad.
fn hash(file: &File, chunk: &[Token], name: Option<&str>) -> u64 {
    let (source, language) = (file.source, file.language);
    let defines = head(chunk, source).and_then(|at| chunk.get(at).map(|t| (at, t.kind)));
    let tokens = match defines {
        Some((at, KwDef | KwFunction)) => {
            let (decorators, rest) = chunk.split_at(at.min(chunk.len()));
            let mut tokens = decorators.to_vec();
            tokens.extend(strip::comparable(rest, language));
            tokens
        }
        _ => chunk.to_vec(),
    };
    let (start, end) = match (chunk.first(), chunk.last()) {
        (Some(first), Some(last)) => (first.range.start, last.range.end),
        _ => (0, 0),
    };
    let params = file
        .functions
        .iter()
        .filter(|f| start <= f.span.start && f.span.end <= end)
        .flat_map(|f| f.params.iter().map(|p| p.name.as_str()));
    let locals = locals::collect(&tokens, source, language, params);
    let names = fingerprint::Names {
        locals: &locals,
        module: &file.definitions.all,
        helpers: &file.definitions.helpers,
        unit: name,
        language,
    };
    let normalized = fingerprint::normalize(&tokens, source, &names);
    let bytes: Vec<u8> = [normalized.shape, normalized.exact]
        .iter()
        .flat_map(|h| h.to_le_bytes())
        .collect();
    fnv1a(&bytes)
}

/// Los nombres que lee una sentencia: identificadores que no son un atributo (`x.nombre`).
fn reads<'a>(chunk: &[Token], source: &'a str) -> BTreeSet<&'a str> {
    let mut out = BTreeSet::new();
    let mut previous = None;
    for token in chunk {
        if token.kind == Ident && !matches!(previous, Some(Dot | QuestionDot)) {
            out.insert(token.text(source));
        }
        previous = Some(token.kind);
    }
    out
}
