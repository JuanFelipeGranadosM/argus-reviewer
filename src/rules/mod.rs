//! Motor de reglas. Cada regla tiene un ID estable (`ARGUS-<ÁREA>-<NNN>`) que los agentes y las
//! supresiones pueden referenciar; un ID publicado nunca se reutiliza para otra regla.

mod accumulators;
mod bloat;
mod comments;
mod dead;
mod functions;
mod idioms;
mod imports;
mod naming;
mod safety;
mod typing;
mod typing_gaps;

use crate::arena::Language;
use crate::config::{Budgets, Config, Level};
use crate::lexer::comments::{classify_js, classify_python, CommentKind};
use crate::lexer::Lexed;
use crate::modules::FileSemantic;
use crate::reporters::{AgentAction, Diagnostic, Severity};
use crate::structure::{self, Outline};
use crate::syntax::{LineIndex, SyntaxKind, TextRange};

pub struct Rule {
    pub id: &'static str,
    pub name: &'static str,
    pub severity: Severity,
}

pub const SYNTAX_ERROR: Rule = Rule {
    id: "ARGUS-SYNTAX-001",
    name: "syntax-error",
    severity: Severity::Error,
};

pub const UNREADABLE_FILE: Rule = Rule {
    id: "ARGUS-IO-001",
    name: "unreadable-file",
    severity: Severity::Warning,
};

/// Todas las reglas publicadas: `[rules]` solo admite estos IDs.
const CATALOG: &[Rule] = &[
    SYNTAX_ERROR,
    UNREADABLE_FILE,
    bloat::FILE_TOO_LONG,
    functions::FUNCTION_TOO_LONG,
    functions::TOO_MANY_PARAMETERS,
    functions::HIGH_COMPLEXITY,
    comments::COMMENT_SOUP,
    typing_gaps::BARE_SUPPRESSION,
    typing::EXPLICIT_ANY,
    typing::MISSING_ANNOTATIONS,
    safety::EMPTY_CATCH,
    safety::DYNAMIC_EVAL,
    idioms::NONE_EQUALITY,
    idioms::LOOSE_EQUALITY,
    idioms::VAR_DECLARATION,
    idioms::DEBUGGER_STATEMENT,
    idioms::LAMBDA_ASSIGNMENT,
    naming::NAMING_INCONSISTENCY,
    accumulators::ACCUMULATOR_LOOP,
    dead::UNUSED_IMPORT,
    dead::UNUSED_VARIABLE,
    imports::UNRESOLVED_IMPORT,
    imports::MISSING_EXPORT,
];

/// Nombres que se citan en el mensaje de un diagnóstico agrupado; el resto va en `agent_action.lines`.
const NAMES_IN_MESSAGE: usize = 5;

/// Los primeros nombres de `names`, entre comillas invertidas y con `…` si hay más.
fn cite(names: &[String]) -> String {
    let mut cited = names
        .iter()
        .take(NAMES_IN_MESSAGE)
        .map(|n| format!("`{n}`"))
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > NAMES_IN_MESSAGE {
        cited.push_str(", …");
    }
    cited
}

pub fn is_known(id: &str) -> bool {
    CATALOG.iter().any(|rule| rule.id == id)
}

/// Aplica los niveles de `[rules]`: quita las reglas apagadas y cambia la severidad del resto.
pub fn apply_levels(config: &Config, diagnostics: &mut Vec<Diagnostic>) {
    if config.rules.is_empty() {
        return;
    }
    diagnostics.retain_mut(|d| {
        d.severity = match config.rules.get(d.id) {
            None => return true,
            Some(Level::Off) => return false,
            Some(Level::Suggestion) => Severity::Suggestion,
            Some(Level::Warning) => Severity::Warning,
            Some(Level::Error) => Severity::Error,
        };
        true
    });
}

impl Rule {
    pub fn diagnostic(
        &self,
        file: &str,
        (line_start, line_end): (u32, u32),
        message: String,
        agent_action: Option<AgentAction>,
    ) -> Diagnostic {
        Diagnostic {
            id: self.id,
            severity: self.severity,
            rule: self.name,
            file: file.to_owned(),
            line_start,
            line_end,
            message,
            agent_action,
            metric: 0,
        }
    }
}

pub struct ClassifiedComment<'a> {
    pub text: &'a str,
    pub line: u32,
    pub kind: CommentKind,
    /// El comentario ocupa su propia línea (no va detrás de código).
    pub own_line: bool,
}

/// Todo lo que una regla necesita saber de un archivo, calculado una sola vez.
pub struct FileContext<'a> {
    pub file: &'a str,
    pub source: &'a str,
    pub lexed: &'a Lexed,
    pub language: Language,
    pub lines: LineIndex,
    pub comments: Vec<ClassifiedComment<'a>>,
    pub outline: Outline,
    pub budgets: &'a Budgets,
    pub config: &'a Config,
    /// Arena ligada e imports comprobados; `None` si no se pudo construir.
    pub semantic: Option<&'a FileSemantic>,
}

impl<'a> FileContext<'a> {
    pub fn new(
        file: &'a str,
        source: &'a str,
        lexed: &'a Lexed,
        language: Language,
        config: &'a Config,
    ) -> Self {
        let lines = LineIndex::new(source);
        let classify = match language {
            Language::Python => classify_python,
            Language::JavaScript | Language::TypeScript => classify_js,
        };
        let mut comments = Vec::new();
        let mut in_header = true;
        for token in &lexed.tokens {
            if token.kind == SyntaxKind::Comment {
                let text = token.text(source);
                let line = lines.line(token.range.start);
                let line_start = lines.line_start(line).unwrap_or(token.range.start);
                let before = TextRange::new(line_start, token.range.start).slice(source);
                comments.push(ClassifiedComment {
                    text,
                    line,
                    kind: classify(text, in_header),
                    own_line: before.trim().is_empty(),
                });
            } else if !token.kind.is_trivia() {
                in_header = false;
            }
        }
        Self {
            file,
            source,
            lexed,
            language,
            lines,
            comments,
            outline: structure::outline(source, lexed, language),
            budgets: &config.budgets,
            config,
            semantic: None,
        }
    }

    pub fn with_semantic(mut self, semantic: Option<&'a FileSemantic>) -> Self {
        self.semantic = semantic;
        self
    }

    /// Líneas (primera y última) que ocupa un rango.
    pub fn line_span(&self, range: TextRange) -> (u32, u32) {
        let start = self.lines.line(range.start);
        let end = self.lines.line(range.end.saturating_sub(1)).max(start);
        (start, end)
    }

    /// Líneas que contienen al menos un token significativo (las cadenas multilínea cuentan entera).
    pub fn code_lines(&self) -> u32 {
        let mut seen = vec![false; self.lines.line_count() as usize + 2];
        for token in &self.lexed.tokens {
            if token.kind.is_trivia()
                || token.range.is_empty()
                || token.kind == SyntaxKind::LogicalNewline
            {
                continue;
            }
            let first = self.lines.line(token.range.start);
            let last = self.lines.line(token.range.end.saturating_sub(1));
            for line in first..=last {
                if let Some(slot) = seen.get_mut(line as usize) {
                    *slot = true;
                }
            }
        }
        u32::try_from(seen.iter().filter(|&&s| s).count()).unwrap_or(u32::MAX)
    }
}

/// Un diagnóstico por archivo que enumera `found` (línea y nombre): `(one, many)` es el sustantivo en
/// singular y plural, y la métrica es el número de sitios.
fn grouped(
    ctx: &FileContext,
    rule: &Rule,
    mut found: Vec<(u32, String)>,
    (one, many): (&str, &str),
    action: AgentAction,
    out: &mut Vec<Diagnostic>,
) {
    found.sort();
    found.dedup();
    let mut lines: Vec<u32> = found.iter().map(|(line, _)| *line).collect();
    lines.dedup();
    let (Some(&first), Some(&last)) = (lines.first(), lines.last()) else {
        return;
    };
    let names: Vec<String> = found.into_iter().map(|(_, name)| name).collect();
    let noun = if names.len() == 1 { one } else { many };
    let message = format!("{} {noun}: {}.", names.len(), cite(&names));
    let count = u32::try_from(names.len()).unwrap_or(u32::MAX);
    let action = Some(action.with_lines(lines));
    let diagnostic = rule.diagnostic(ctx.file, (first, last), message, action);
    out.push(diagnostic.with_metric(count));
}

pub fn check(ctx: &FileContext) -> Vec<Diagnostic> {
    let mut out = syntax_errors(ctx);
    bloat::check(ctx, &mut out);
    comments::check(ctx, &mut out);
    typing_gaps::check(ctx, &mut out);
    functions::check(ctx, &mut out);
    typing::check(ctx, &mut out);
    safety::check(ctx, &mut out);
    idioms::check(ctx, &mut out);
    naming::check(ctx, &mut out);
    accumulators::check(ctx, &mut out);
    dead::check(ctx, &mut out);
    imports::check(ctx, &mut out);
    apply_levels(ctx.config, &mut out);
    out
}

fn syntax_errors(ctx: &FileContext) -> Vec<Diagnostic> {
    ctx.lexed
        .errors
        .iter()
        .map(|error| {
            let start = ctx.lines.line(error.range.start);
            let end = ctx.lines.line(error.range.end.saturating_sub(1)).max(start);
            let action = AgentAction::new(
                "fix_syntax",
                "Corregir el error de sintaxis; el resto del archivo se analizó con recuperación de errores.",
            );
            SYNTAX_ERROR.diagnostic(ctx.file, (start, end), error.kind.to_string(), Some(action))
        })
        .collect()
}
