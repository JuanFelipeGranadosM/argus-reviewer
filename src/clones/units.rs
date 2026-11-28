//! Las unidades de un archivo y sus huellas.

use std::collections::BTreeSet;

use super::{
    context, fingerprint, fnv1a, locals, strip, Unit, ANONYMOUS, MIN_LINES, MIN_TOKENS,
    TOKENS_PER_FILE_TOKEN,
};
use crate::arena::Language;
use crate::lexer::Lexed;
use crate::structure::{self, Function, Outline};
use crate::syntax::{LineIndex, SyntaxKind, TextRange, Token};

/// Huellas de las unidades de `source`; calcula el esqueleto. Si ya se tiene, usar [`units`].
pub fn fingerprints(source: &str, lexed: &Lexed, language: Language) -> Vec<Unit> {
    let outline = structure::outline(source, lexed, language);
    units(source, lexed, language, &outline, &LineIndex::new(source))
}

/// Huellas de las funciones de `outline` que superan los umbrales, en orden de aparición.
pub fn units(
    source: &str,
    lexed: &Lexed,
    language: Language,
    outline: &Outline,
    lines: &LineIndex,
) -> Vec<Unit> {
    let significant: Vec<Token> = lexed
        .tokens
        .iter()
        .copied()
        .filter(|t| !t.kind.is_trivia() && t.kind != SyntaxKind::EndOfFile)
        .collect();
    let definitions = locals::module_definitions(&significant, source, language);
    let statements = context::Module::new(&context::File {
        tokens: &significant,
        source,
        language,
        functions: &outline.functions,
        definitions: &definitions,
    });
    let file = FileTokens {
        source,
        language,
        lines,
        definitions: &definitions,
        statements,
    };
    let mut out: Vec<Unit> = Vec::new();
    let mut budget = significant.len().saturating_mul(TOKENS_PER_FILE_TOKEN);
    for (at, function) in outline.functions.iter().enumerate() {
        let line = lines.line(function.span.start);
        let end_line = lines.line(function.span.end.saturating_sub(1)).max(line);
        if end_line - line + 1 < MIN_LINES {
            continue;
        }
        let tokens = within(&significant, function.span);
        let Some(left) = budget.checked_sub(tokens.len()) else {
            break;
        };
        budget = left;
        let nested = outline.functions.get(at..).unwrap_or_default();
        let Some(unit) = file.unit(function, nested, tokens, (line, end_line)) else {
            continue;
        };
        let repeated = out
            .last()
            .is_some_and(|u| (u.line, u.end_line, u.hash) == (unit.line, unit.end_line, unit.hash));
        if !repeated {
            out.push(unit);
        }
    }
    out
}

/// Lo que comparten las unidades de un archivo.
struct FileTokens<'f, 'a> {
    source: &'a str,
    language: Language,
    lines: &'a LineIndex,
    definitions: &'f locals::Definitions<'a>,
    statements: context::Module<'a>,
}

impl FileTokens<'_, '_> {
    /// La unidad de `function` (sus tokens son `tokens`; `nested`, ella y las que siguen en el
    /// esqueleto), si es una función con cuerpo de bloque que supera [`MIN_TOKENS`].
    fn unit(
        &self,
        function: &Function,
        nested: &[Function],
        tokens: &[Token],
        (line, end_line): (u32, u32),
    ) -> Option<Unit> {
        let (source, language) = (self.source, self.language);
        if language != Language::Python && tokens.last().map(|t| t.kind) != Some(SyntaxKind::RBrace)
        {
            return None;
        }
        let method = is_method(function, tokens, source, language);
        let mut tokens = strip::comparable(tokens, language);
        if method && language == Language::Python {
            drop_unused_receiver(&mut tokens, source);
        }
        let tokens = &tokens;
        let params = nested
            .iter()
            .take_while(|f| f.span.start < function.span.end)
            .filter(|f| f.span.end <= function.span.end)
            .flat_map(|f| f.params.iter().map(|p| p.name.as_str()))
            .chain(function.name.as_deref());
        let locals = locals::collect(tokens, source, language, params);
        let names = fingerprint::Names {
            locals: &locals,
            module: &self.definitions.all,
            helpers: &self.definitions.helpers,
            unit: function.name.as_deref(),
            language,
        };
        let normalized = fingerprint::normalize(tokens, source, &names);
        if normalized.tokens < MIN_TOKENS {
            return None;
        }
        let context = if normalized.bound {
            self.statements.context(free_names(tokens, source, &locals))
        } else {
            0
        };
        Some(Unit {
            name: display_name(function),
            line,
            end_line,
            hash: normalized.hash,
            shape: self.shape(&normalized),
            body: normalized.shape,
            exact: normalized.exact,
            exported: exported(source, self.lines, line),
            bound: normalized.bound,
            context,
            method,
        })
    }
}

impl FileTokens<'_, '_> {
    /// La forma de una unidad con la definición normalizada de cada auxiliar que usa, en su orden: dos
    /// unidades que llaman a auxiliares distintas con otro nombre (`isort` y `ssort`) no tienen la misma
    /// forma. Sin auxiliares, es la huella.
    fn shape(&self, normalized: &fingerprint::Normalized) -> u64 {
        if normalized.helpers.is_empty() {
            return normalized.shape;
        }
        let definitions = normalized
            .helpers
            .iter()
            .map(|name| self.statements.definition(name));
        let bytes: Vec<u8> = std::iter::once(normalized.shape)
            .chain(definitions)
            .flat_map(u64::to_le_bytes)
            .collect();
        fnv1a(&bytes)
    }
}

/// Un método de una clase u objeto: en Python, una función indentada que no está dentro de otra; en
/// JS/TS, una unidad que empieza por su nombre (`otra(...) {`), no por `function`, `async` ni `(`.
fn is_method(function: &Function, tokens: &[Token], source: &str, language: Language) -> bool {
    let Some(first) = tokens.first() else {
        return false;
    };
    if language == Language::Python {
        let start = first.range.start as usize;
        let line = source.get(..start).unwrap_or_default();
        let indent = line.rsplit('\n').next().unwrap_or_default();
        return !function.nested && !indent.is_empty();
    }
    let arrow = tokens
        .get(1)
        .is_some_and(|t| t.kind == SyntaxKind::FatArrow);
    let form = matches!(
        first.kind,
        SyntaxKind::KwFunction | SyntaxKind::KwAsync | SyntaxKind::LParen | SyntaxKind::Lt
    );
    let asynchronous = first.kind == SyntaxKind::Ident && first.text(source) == "async";
    function.name.is_some() && !form && !asynchronous && !arrow
}

/// Quita de la cabecera de un método de Python su primer parámetro (`self` o `cls`) si el cuerpo no
/// lo usa: entonces el método hace lo mismo que una función del módulo con el mismo cuerpo.
fn drop_unused_receiver(tokens: &mut Vec<Token>, source: &str) {
    let Some(open) = tokens.iter().position(|t| t.kind == SyntaxKind::LParen) else {
        return;
    };
    let receiver = tokens
        .get(open + 1)
        .filter(|t| t.kind == SyntaxKind::Ident && matches!(t.text(source), "self" | "cls"));
    let Some(name) = receiver.map(|t| t.text(source)) else {
        return;
    };
    let previous = std::iter::once(None).chain(tokens.iter().map(|t| Some(t.kind)));
    let uses = tokens
        .iter()
        .zip(previous)
        .filter(|(t, before)| {
            let member = matches!(before, Some(SyntaxKind::Dot | SyntaxKind::QuestionDot));
            t.kind == SyntaxKind::Ident && !member && t.text(source) == name
        })
        .count();
    if uses != 1 {
        return;
    }
    let comma = tokens
        .get(open + 2)
        .is_some_and(|t| t.kind == SyntaxKind::Comma);
    let end = if comma { open + 3 } else { open + 2 };
    tokens.drain(open + 1..end.min(tokens.len()));
}

/// Los identificadores de `tokens` que no son atributos ni nombres locales.
fn free_names<'a>(
    tokens: &'a [Token],
    source: &'a str,
    locals: &'a BTreeSet<&'a str>,
) -> impl Iterator<Item = &'a str> {
    let previous = std::iter::once(None).chain(tokens.iter().map(|t| Some(t.kind)));
    tokens
        .iter()
        .zip(previous)
        .filter_map(move |(token, before)| {
            let member = matches!(before, Some(SyntaxKind::Dot | SyntaxKind::QuestionDot));
            let text = token.text(source);
            (token.kind == SyntaxKind::Ident && !member && !locals.contains(text)).then_some(text)
        })
}

/// La línea de la unidad empieza por `export`.
fn exported(source: &str, lines: &LineIndex, line: u32) -> bool {
    let start = lines.line_start(line).unwrap_or(0) as usize;
    source
        .get(start..)
        .is_some_and(|rest| rest.trim_start().starts_with("export "))
}

fn display_name(function: &Function) -> String {
    function
        .name
        .clone()
        .unwrap_or_else(|| ANONYMOUS.to_owned())
}

/// Tokens de `tokens` (ordenados y sin solapes) contenidos en `range`, sin los `NEWLINE`/`INDENT`/
/// `DEDENT` de los bordes: los `DEDENT` del bloque anterior empiezan donde empieza la unidad.
fn within(tokens: &[Token], range: TextRange) -> &[Token] {
    let start = tokens.partition_point(|t| t.range.start < range.start);
    let end = tokens.partition_point(|t| t.range.start < range.end);
    let mut slice = tokens.get(start..end.max(start)).unwrap_or_default();
    let structure = |t: &Token| {
        matches!(
            t.kind,
            SyntaxKind::LogicalNewline | SyntaxKind::Indent | SyntaxKind::Dedent
        )
    };
    while let Some((first, rest)) = slice.split_first() {
        if !structure(first) {
            break;
        }
        slice = rest;
    }
    while let Some((last, rest)) = slice.split_last() {
        if !structure(last) {
            break;
        }
        slice = rest;
    }
    slice
}
