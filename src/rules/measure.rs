//! Líneas de código: las que tienen algún token que no es espacio ni comentario. ARGUS-BLOAT-001 y
//! ARGUS-BLOAT-002 miden en ellas y no en líneas físicas, para que documentar (un comentario, un
//! docstring) o el estilo del formateador no empeoren la medida: la puerta no debe denegar que se
//! documente. En el archivo tampoco cuentan los imports ni las reexportaciones (`export … from`):
//! conectar un módulo nuevo no es hacer crecer el archivo.

use crate::arena::Language;
use crate::lexer::Lexed;
use crate::syntax::{LineIndex, SyntaxKind, Token};

/// Tokens hacia delante en los que se busca el módulo de un `import` o `export … from` de JS/TS.
const IMPORT_LOOKAHEAD: usize = 400;

/// Qué líneas (por número, desde 1) son código y cuáles son de imports.
#[derive(Clone, Debug, Default)]
pub struct CodeLines {
    code: Vec<bool>,
    imports: Vec<bool>,
}

impl CodeLines {
    pub fn new(source: &str, lexed: &Lexed, lines: &LineIndex, language: Language) -> Self {
        let size = lines.line_count() as usize + 2;
        let mut out = Self {
            code: vec![false; size],
            imports: vec![false; size],
        };
        let sig: Vec<&Token> = lexed
            .tokens
            .iter()
            .filter(|t| !t.kind.is_trivia() && t.kind != SyntaxKind::EndOfFile)
            .collect();
        let python = language == Language::Python;
        let mut i = 0;
        while let Some(token) = sig.get(i) {
            if python && starts_statement(&sig, i) {
                if let Some(end) = docstring_end(&sig, i) {
                    i = end;
                    continue;
                }
                if matches!(token.kind, SyntaxKind::KwImport | SyntaxKind::KwFrom) {
                    let end = statement_end(&sig, i);
                    out.mark_imports(&sig, (i, end), lines);
                }
            } else if !python {
                if let Some(end) = js_import_end(source, &sig, i) {
                    out.mark_imports(&sig, (i, end), lines);
                }
            }
            if token.kind != SyntaxKind::LogicalNewline && !token.range.is_empty() {
                mark(&mut out.code, token, lines);
            }
            i += 1;
        }
        out
    }

    /// Líneas de código entre `first` y `last`, ambas incluidas.
    pub fn in_span(&self, (first, last): (u32, u32)) -> u32 {
        let count = (first..=last)
            .filter(|&line| self.code.get(line as usize).copied().unwrap_or(false))
            .count();
        u32::try_from(count).unwrap_or(u32::MAX)
    }

    /// Líneas de código del archivo que no son de imports.
    pub fn file(&self) -> u32 {
        let count = self
            .code
            .iter()
            .zip(&self.imports)
            .filter(|(code, import)| **code && !**import)
            .count();
        u32::try_from(count).unwrap_or(u32::MAX)
    }

    fn mark_imports(&mut self, sig: &[&Token], (first, last): (usize, usize), lines: &LineIndex) {
        for token in sig.get(first..=last).unwrap_or_default() {
            mark(&mut self.imports, token, lines);
        }
    }
}

fn mark(slots: &mut [bool], token: &Token, lines: &LineIndex) {
    let first = lines.line(token.range.start);
    let last = lines.line(token.range.end.saturating_sub(1)).max(first);
    for line in first..=last {
        if let Some(slot) = slots.get_mut(line as usize) {
            *slot = true;
        }
    }
}

fn kind(sig: &[&Token], i: usize) -> Option<SyntaxKind> {
    sig.get(i).map(|t| t.kind)
}

/// En Python, el token `i` empieza una sentencia.
fn starts_statement(sig: &[&Token], i: usize) -> bool {
    use SyntaxKind::{Dedent, Indent, LogicalNewline};
    i == 0 || matches!(kind(sig, i - 1), Some(LogicalNewline | Indent | Dedent))
}

/// Una sentencia de Python que es solo una cadena (un docstring, o una cadena suelta usada como
/// comentario): el índice tras ella, o `None` si no lo es.
fn docstring_end(sig: &[&Token], i: usize) -> Option<usize> {
    let mut j = i;
    while matches!(kind(sig, j), Some(SyntaxKind::String | SyntaxKind::FString)) {
        j += 1;
    }
    let only_strings = j > i && matches!(kind(sig, j), None | Some(SyntaxKind::LogicalNewline));
    only_strings.then_some(j)
}

/// Último token de la sentencia de Python que empieza en `i`, sin su fin de línea.
fn statement_end(sig: &[&Token], i: usize) -> usize {
    let mut j = i;
    while !matches!(kind(sig, j + 1), None | Some(SyntaxKind::LogicalNewline)) {
        j += 1;
    }
    j
}

/// `import … from 'x'`, `import 'x'` o `export {…} / * from 'x'` que empieza en `i`: el índice de su
/// último token (el `;` si lo lleva). `import(…)` e `import.meta` no son sentencias de import.
fn js_import_end(source: &str, sig: &[&Token], i: usize) -> Option<usize> {
    use SyntaxKind::{Dot, Eq, Ident, KwExport, KwImport, LBrace, LParen, Semicolon, Star};
    let word = |j: usize, text: &str| {
        sig.get(j)
            .is_some_and(|t| t.kind == Ident && t.text(source) == text)
    };
    match kind(sig, i)? {
        KwImport if matches!(kind(sig, i + 1), Some(LParen | Dot)) => return None,
        KwImport => {}
        KwExport => {
            let at = if word(i + 1, "type") { i + 2 } else { i + 1 };
            if !matches!(kind(sig, at), Some(Star | LBrace)) {
                return None;
            }
        }
        _ => return None,
    }
    let module = (i + 1..i + IMPORT_LOOKAHEAD)
        .take_while(|&j| !matches!(kind(sig, j), None | Some(Semicolon | Eq | LParen)))
        .find(|&j| {
            kind(sig, j) == Some(SyntaxKind::String)
                && (word(j - 1, "from") || kind(sig, j - 1) == Some(KwImport))
        })?;
    Some(if kind(sig, module + 1) == Some(Semicolon) {
        module + 1
    } else {
        module
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::lex_file;
    use std::path::Path;

    fn measured(file: &str, source: &str) -> CodeLines {
        let path = Path::new(file);
        let language = Language::from_path(path).unwrap_or(Language::Python);
        let lexed = lex_file(source, language, path).unwrap_or_default();
        CodeLines::new(source, &lexed, &LineIndex::new(source), language)
    }

    #[test]
    fn python_docstrings_comments_and_imports_are_not_code() {
        let source = "\"\"\"Módulo.\n\nVarias líneas.\n\"\"\"\nimport os\nfrom a import (\n    b,\n)\n\n\ndef f():\n    \"\"\"Doc.\"\"\"\n    # comentario\n    x = '''texto\n    largo'''\n    return x\n";
        let code = measured("m.py", source);
        assert_eq!(code.file(), 4);
        assert_eq!(code.in_span((11, 16)), 4);
    }

    #[test]
    fn js_imports_and_reexports_are_not_file_code() {
        let source = "import { a,\n  b } from './x';\nexport * from './y';\nexport type { T } from './t';\nimport './s.css';\n/** doc */\nconst z = import('./w');\nexport { a };\n";
        let code = measured("m.ts", source);
        assert_eq!(code.file(), 2);
    }
}
