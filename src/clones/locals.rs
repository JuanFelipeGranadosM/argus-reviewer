//! Nombres que una unidad liga por sí misma (parámetros, asignaciones, variables de bucle, `as`,
//! declaraciones): son los únicos que el α-renombrado iguala.
//!
//! Los nombres libres (funciones del módulo, builtins, globales) y los atributos se conservan: dos
//! cuerpos que solo difieren en a qué función llaman no hacen lo mismo y no son un clon.

use std::collections::BTreeSet;

use crate::arena::Language;
use crate::syntax::SyntaxKind::{self, *};
use crate::syntax::Token;

/// Tope de tokens al buscar el `=` de una asignación a varios nombres (`a, b = ...`).
const MAX_TARGET_LOOKAHEAD: usize = 64;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Mode {
    Plain,
    /// Tras `for`, hasta `in`/`of`.
    ForTarget,
    /// Tras `lambda`, hasta `:`.
    LambdaParams,
    /// Tras `const`/`let`/`var`, hasta el `=` (o `;`) del mismo nivel.
    Declare(u32),
    /// La anotación de tipo de una declaración (`const x: T = ...`): sus nombres no son locales.
    DeclareType(u32),
    /// Python: el patrón de un `case`, hasta su `:` o su guarda `if`. Sus nombres sueltos son capturas.
    Case(u32),
}

fn is_assignment(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        Eq | PlusEq
            | MinusEq
            | StarEq
            | DoubleStarEq
            | SlashEq
            | DoubleSlashEq
            | PercentEq
            | AtEq
            | AmpEq
            | PipeEq
            | CaretEq
            | LShiftEq
            | RShiftEq
            | AmpAmpEq
            | PipePipeEq
            | QuestionQuestionEq
    )
}

struct Scan<'a> {
    tokens: &'a [Token],
    source: &'a str,
    language: Language,
}

impl<'a> Scan<'a> {
    fn kind(&self, i: usize) -> Option<SyntaxKind> {
        self.tokens.get(i).map(|t| t.kind)
    }

    fn text(&self, i: usize) -> &'a str {
        self.tokens.get(i).map_or("", |t| t.text(self.source))
    }

    fn is_word(&self, i: usize, word: &str) -> bool {
        self.kind(i) == Some(Ident) && self.text(i) == word
    }

    /// `let` es una palabra contextual: solo declara si le sigue un nombre o un patrón.
    fn declares(&self, i: usize) -> bool {
        match self.kind(i) {
            Some(KwConst | KwVar) => self.language != Language::Python,
            Some(Ident) if self.is_word(i, "let") && self.language != Language::Python => {
                matches!(self.kind(i + 1), Some(Ident | LBrace | LBracket))
            }
            _ => false,
        }
    }

    /// Python: `a, b = ...`, un nombre seguido de coma en una sentencia con `=` de primer nivel.
    fn tuple_target(&self, i: usize) -> bool {
        let mut depth = 0u32;
        for j in i + 1..(i + MAX_TARGET_LOOKAHEAD).min(self.tokens.len()) {
            match self.kind(j) {
                Some(LParen | LBracket | LBrace) => depth += 1,
                Some(RParen | RBracket | RBrace) => depth = depth.saturating_sub(1),
                Some(Eq) if depth == 0 => return true,
                Some(LogicalNewline | Colon) | None => return false,
                _ => {}
            }
        }
        false
    }

    fn binds(&self, i: usize, mode: Mode, depth: u32, in_braces: bool) -> bool {
        let previous = i.checked_sub(1).and_then(|p| self.kind(p));
        match mode {
            Mode::DeclareType(_) => return false,
            Mode::Declare(at) if depth > at && in_braces => {
                return matches!(previous, Some(Colon | Ellipsis));
            }
            Mode::ForTarget | Mode::LambdaParams | Mode::Declare(_) => return true,
            Mode::Case(_) => return self.captures(i),
            Mode::Plain => {}
        }
        let keyword = matches!(previous, Some(KwAs | KwDef | KwClass | KwFunction));
        let catch_param = previous == Some(LParen)
            && i.checked_sub(2).and_then(|p| self.kind(p)) == Some(KwCatch);
        if keyword || catch_param {
            return true;
        }
        let Some(next) = self.kind(i + 1) else {
            return false;
        };
        let python = self.language == Language::Python;
        match next {
            ColonEq | FatArrow => true,
            Colon => python && depth == 0 && self.starts_statement(i),
            kind if is_assignment(kind) => !python || depth == 0,
            Comma => python && depth == 0 && self.tuple_target(i),
            _ => false,
        }
    }

    /// Un nombre de un patrón de `case` que liga: no `_`, ni una clase (`Punto(...)`), ni un valor con
    /// punto (`Color.ROJO`), ni la clave de un argumento (`Punto(x=0)`).
    fn captures(&self, i: usize) -> bool {
        let next = self.kind(i + 1);
        self.text(i) != "_" && !matches!(next, Some(LParen | Dot | Eq))
    }

    /// El token `i` empieza una sentencia: `total: int = 0` liga `total`, como `total = 0`.
    fn starts_statement(&self, i: usize) -> bool {
        i.checked_sub(1)
            .and_then(|p| self.kind(p))
            .is_none_or(|k| matches!(k, LogicalNewline | Indent | Dedent))
    }

    /// Python: `case` al principio de una sentencia y seguido de un patrón, no de un operador.
    fn opens_case(&self, i: usize) -> bool {
        let starts = self.starts_statement(i);
        let operator = self.kind(i + 1).is_none_or(|k| {
            is_assignment(k) || matches!(k, Dot | Comma | Colon | RParen | LogicalNewline)
        });
        self.language == Language::Python && self.is_word(i, "case") && starts && !operator
    }

    fn next_mode(&self, i: usize, mode: Mode, depth: u32) -> Mode {
        let kind = self.kind(i);
        if self.declares(i) {
            return Mode::Declare(depth);
        }
        if self.opens_case(i) {
            return Mode::Case(depth);
        }
        match (mode, kind) {
            (_, Some(KwFor)) => Mode::ForTarget,
            (_, Some(KwLambda)) => Mode::LambdaParams,
            (Mode::ForTarget, Some(KwIn | Semicolon | LogicalNewline | Colon | LBrace)) => {
                Mode::Plain
            }
            (Mode::ForTarget, Some(Ident)) if self.is_word(i, "of") => Mode::Plain,
            (Mode::LambdaParams, Some(Colon | LogicalNewline)) => Mode::Plain,
            (Mode::Case(at), Some(Colon | KwIf)) if depth == at => Mode::Plain,
            (Mode::Case(_), Some(LogicalNewline)) => Mode::Plain,
            (Mode::Declare(at), Some(Colon)) if depth == at => Mode::DeclareType(at),
            (
                Mode::Declare(at) | Mode::DeclareType(at),
                Some(Eq | Semicolon | LogicalNewline | KwIn),
            ) if depth == at => Mode::Plain,
            (Mode::Declare(at), Some(Ident)) if depth == at && self.is_word(i, "of") => Mode::Plain,
            _ => mode,
        }
    }
}

/// Nombres ligados en `tokens` (solo significativos) más los parámetros declarados en `params`.
///
/// En un patrón de objeto (`const { width } = caja`) solo se liga el valor de `clave: nombre`: el
/// nombre abreviado es también la propiedad que se lee y se conserva, como un atributo.
pub(super) fn collect<'a>(
    tokens: &'a [Token],
    source: &'a str,
    language: Language,
    params: impl IntoIterator<Item = &'a str>,
) -> BTreeSet<&'a str> {
    let scan = Scan {
        tokens,
        source,
        language,
    };
    let mut locals: BTreeSet<&str> = params.into_iter().collect();
    let mut mode = Mode::Plain;
    let mut open: Vec<SyntaxKind> = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        let depth = u32::try_from(open.len()).unwrap_or(u32::MAX);
        let member = matches!(
            i.checked_sub(1).and_then(|p| scan.kind(p)),
            Some(Dot | QuestionDot)
        );
        let in_braces = open.last() == Some(&LBrace);
        if token.kind == Ident
            && !member
            && !scan.declares(i)
            && scan.binds(i, mode, depth, in_braces)
        {
            locals.insert(scan.text(i));
        }
        mode = scan.next_mode(i, mode, depth);
        match token.kind {
            LParen | LBracket | LBrace => open.push(token.kind),
            RParen | RBracket | RBrace => {
                open.pop();
            }
            _ => {}
        }
    }
    locals
}

/// Nombres que el módulo define en su nivel superior.
pub(super) struct Definitions<'a> {
    /// `def` y `class` en Python; `function`, `class`, `const`, `let` y `var` en JS/TS.
    pub all: BTreeSet<&'a str>,
    /// Los de `all` que no son clases.
    pub helpers: BTreeSet<&'a str>,
}

pub(super) fn module_definitions<'a>(
    tokens: &'a [Token],
    source: &'a str,
    language: Language,
) -> Definitions<'a> {
    let scan = Scan {
        tokens,
        source,
        language,
    };
    let python = language == Language::Python;
    let mut names = Definitions {
        all: BTreeSet::new(),
        helpers: BTreeSet::new(),
    };
    let mut depth = 0i64;
    for (i, token) in tokens.iter().enumerate() {
        match token.kind {
            LParen | LBracket | LBrace | Indent => depth += 1,
            RParen | RBracket | RBrace | Dedent => depth -= 1,
            _ => {}
        }
        let defines = match token.kind {
            KwClass => true,
            KwDef => python,
            KwFunction | KwConst | KwVar => !python,
            Ident => !python && scan.is_word(i, "let"),
            _ => false,
        };
        if depth != 0 || !defines {
            continue;
        }
        let name = (i + 1..i + 3).find(|&j| scan.kind(j) == Some(Ident));
        if let Some(j) = name {
            names.all.insert(scan.text(j));
            if token.kind != KwClass {
                names.helpers.insert(scan.text(j));
            }
        }
    }
    names
}
