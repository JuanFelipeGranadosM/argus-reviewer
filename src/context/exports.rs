//! Qué declara un módulo hacia fuera y qué funciones están en su nivel superior, sobre los tokens
//! significativos. Python: `def`/`class` de nivel de módulo sin `_` inicial. JS/TS: las formas `export`
//! (declaraciones, `export default`, `export { a as b }`); `module.exports` aún no se reconoce.

use crate::arena::Language;
use crate::lexer::Lexed;
use crate::syntax::SyntaxKind::{
    self, Comma, Dedent, EndOfFile, Ident, Indent, KwClass, KwConst, KwDef, KwDefault, KwEnum,
    KwExport, KwFunction, KwVar, LBrace, LBracket, LParen, RBrace, RBracket, RParen, Star,
};
use crate::syntax::Token;

/// Un nombre exportado (`default` para la exportación por defecto). `local` es el nombre dentro del
/// módulo; vacío en una reexportación (`from`) o en un `export default` anónimo.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Export {
    pub(super) exported: String,
    pub(super) local: String,
}

pub(super) struct ModuleTokens<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    /// Profundidad antes de cada token: bloques indentados en Python, `()`/`[]`/`{}` en JS/TS.
    depth: Vec<u32>,
    language: Language,
}

impl<'a> ModuleTokens<'a> {
    pub(super) fn new(source: &'a str, lexed: &Lexed, language: Language) -> Self {
        let tokens: Vec<Token> = lexed
            .tokens
            .iter()
            .copied()
            .filter(|t| !t.kind.is_trivia() && t.kind != EndOfFile)
            .collect();
        let depth = depths(&tokens, language);
        Self {
            source,
            tokens,
            depth,
            language,
        }
    }

    fn kind(&self, i: usize) -> Option<SyntaxKind> {
        self.tokens.get(i).map(|t| t.kind)
    }

    fn is(&self, i: usize, kind: SyntaxKind) -> bool {
        self.kind(i) == Some(kind)
    }

    fn text(&self, i: usize) -> &'a str {
        self.tokens.get(i).map_or("", |t| t.text(self.source))
    }

    fn is_word(&self, i: usize, word: &str) -> bool {
        self.text(i) == word && !self.is(i, SyntaxKind::String)
    }

    fn top(&self, i: usize) -> bool {
        self.depth.get(i) == Some(&0)
    }

    /// El token que empieza en `offset` está en el nivel superior del módulo.
    pub(super) fn module_level(&self, offset: u32) -> bool {
        self.tokens
            .binary_search_by_key(&offset, |t| t.range.start)
            .is_ok_and(|i| self.top(i))
    }

    /// Exportaciones en orden de aparición.
    pub(super) fn exports(&self) -> Vec<Export> {
        let mut out = Vec::new();
        for i in 0..self.tokens.len() {
            if !self.top(i) {
                continue;
            }
            match (self.language, self.kind(i)) {
                (Language::Python, Some(KwDef | KwClass)) => self.python_def(i, &mut out),
                (Language::JavaScript | Language::TypeScript, Some(KwExport)) => {
                    self.js_export(i, &mut out);
                }
                _ => {}
            }
        }
        out
    }

    fn python_def(&self, i: usize, out: &mut Vec<Export>) {
        let name = self.text(i + 1);
        if self.is(i + 1, Ident) && !name.starts_with('_') {
            out.push(same(name));
        }
    }

    fn js_export(&self, i: usize, out: &mut Vec<Export>) {
        let mut j = i + 1;
        let default = self.is(j, KwDefault);
        if default {
            j += 1;
        }
        while ["async", "declare", "abstract"]
            .iter()
            .any(|w| self.is_word(j, w))
        {
            j += 1;
        }
        let named_at = match self.kind(j) {
            Some(LBrace) => return self.export_list(j, out),
            Some(Ident) if self.is_word(j, "type") && self.is(j + 1, LBrace) => {
                return self.export_list(j + 1, out);
            }
            Some(KwFunction) if self.is(j + 1, Star) => j + 2,
            Some(KwFunction | KwClass | KwConst | KwVar | KwEnum) => j + 1,
            Some(Ident) if is_declaration_word(self.text(j)) => j + 1,
            Some(Ident) if default => j,
            _ => return,
        };
        let named_at = if self.is(named_at, KwEnum) {
            named_at + 1
        } else {
            named_at
        };
        if !self.is(named_at, Ident) {
            if default {
                out.push(Export {
                    exported: "default".to_owned(),
                    local: String::new(),
                });
            }
            return;
        }
        let local = self.text(named_at);
        out.push(Export {
            exported: if default { "default" } else { local }.to_owned(),
            local: local.to_owned(),
        });
    }

    /// `{ a, b as c, type T }`, y si le sigue `from`, una reexportación sin nombres locales.
    fn export_list(&self, open: usize, out: &mut Vec<Export>) {
        let Some(close) = (open + 1..self.tokens.len()).find(|&k| self.is(k, RBrace)) else {
            return;
        };
        let reexport = self.is_word(close + 1, "from");
        let mut start = open + 1;
        for k in open + 1..=close {
            if !matches!(self.kind(k), Some(Comma | RBrace)) {
                continue;
            }
            if let Some(export) = self.list_item(start, k) {
                out.push(if reexport {
                    Export {
                        local: String::new(),
                        ..export
                    }
                } else {
                    export
                });
            }
            start = k + 1;
        }
    }

    /// Elemento `[type] local [as exportado]` en `first..end` (sin incluir `end`).
    fn list_item(&self, first: usize, end: usize) -> Option<Export> {
        let first = if self.is_word(first, "type") && first + 1 < end {
            first + 1
        } else {
            first
        };
        if first >= end {
            return None;
        }
        let local = self.text(first);
        let exported = if self.is_word(first + 1, "as") && first + 2 < end {
            self.text(first + 2)
        } else {
            local
        };
        Some(Export {
            exported: exported.to_owned(),
            local: local.to_owned(),
        })
    }
}

fn same(name: &str) -> Export {
    Export {
        exported: name.to_owned(),
        local: name.to_owned(),
    }
}

fn is_declaration_word(word: &str) -> bool {
    matches!(word, "let" | "type" | "interface" | "namespace")
}

fn depths(tokens: &[Token], language: Language) -> Vec<u32> {
    let mut out = Vec::with_capacity(tokens.len());
    let mut depth = 0u32;
    for token in tokens {
        out.push(depth);
        match (language, token.kind) {
            (Language::Python, Indent) => depth += 1,
            (Language::Python, Dedent) => depth = depth.saturating_sub(1),
            (Language::JavaScript | Language::TypeScript, LParen | LBracket | LBrace) => {
                depth += 1;
            }
            (Language::JavaScript | Language::TypeScript, RParen | RBracket | RBrace) => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    out
}
