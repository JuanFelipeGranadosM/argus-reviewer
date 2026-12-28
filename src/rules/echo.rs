//! ARGUS-SOUP-002: comentarios que solo repiten la línea que tienen debajo (`// Return the result`
//! sobre `return result;`).
//!
//! Solo se marca el que se puede borrar sin perder nada: empieza por un verbo que la línea ya expresa
//! (devolver, comprobar, recorrer...) y todas sus demás palabras están en ella. Una sola palabra de más
//! (un porqué, una condición, una unidad) lo salva.

use std::collections::HashSet;

use super::{grouped, FileContext, Rule};
use crate::arena::Language;
use crate::lexer::comments::{js_comment_body, CommentKind};
use crate::reporters::{AgentAction, Diagnostic, Severity};
use crate::syntax::SyntaxKind::{
    self, ColonEq, Eq, KwDel, KwDelete, KwFor, KwIf, KwImport, KwRaise, KwReturn, KwThrow, KwWhile,
    LBrace, LBracket, LParen, PlusEq, PlusPlus,
};
use crate::syntax::Token;

pub(super) const ECHO_COMMENT: Rule = Rule {
    id: "ARGUS-SOUP-002",
    name: "echo-comment",
    severity: Severity::Suggestion,
};

/// Lo que hace la línea, visto en sus tokens.
type Evidence = &'static [SyntaxKind];

const ASSIGNS: Evidence = &[Eq, ColonEq];
const CALLS: Evidence = &[Eq, ColonEq, LParen];

/// Verbos con los que empieza un comentario y los tokens que ya los dicen. Un verbo también vale si la
/// línea llama o define algo con ese nombre (`// Validate the user` sobre `validate(user)`).
const VERBS: &[(&[&str], Evidence)] = &[
    (
        &[
            "return", "returns", "devolver", "devuelve", "retornar", "retorna",
        ],
        &[KwReturn],
    ),
    (
        &[
            "check",
            "checks",
            "verify",
            "validate",
            "verificar",
            "verifica",
            "comprobar",
            "comprueba",
            "validar",
            "valida",
        ],
        &[KwIf],
    ),
    (
        &["loop", "iterate", "recorrer", "recorre", "iterar", "itera"],
        &[KwFor, KwWhile],
    ),
    (
        &[
            "initialize",
            "init",
            "create",
            "define",
            "declare",
            "set",
            "assign",
            "store",
            "update",
            "inicializar",
            "inicializa",
            "crear",
            "crea",
            "definir",
            "define",
            "declarar",
            "asignar",
            "asigna",
            "guardar",
            "guarda",
            "actualizar",
            "actualiza",
        ],
        ASSIGNS,
    ),
    (
        &[
            "get",
            "gets",
            "fetch",
            "load",
            "retrieve",
            "calculate",
            "compute",
            "obtener",
            "obtiene",
            "traer",
            "cargar",
            "carga",
            "calcular",
            "calcula",
        ],
        ASSIGNS,
    ),
    (
        &[
            "call", "calls", "invoke", "llamar", "llama", "invocar", "invoca",
        ],
        CALLS,
    ),
    (&["import", "imports", "importar", "importa"], &[KwImport]),
    (&["throw", "raise", "lanzar", "lanza"], &[KwThrow, KwRaise]),
    (
        &["increment", "incrementar", "incrementa"],
        &[PlusPlus, PlusEq],
    ),
    (
        &[
            "add", "append", "push", "insert", "agregar", "agrega", "añadir", "añade",
        ],
        &[PlusEq],
    ),
    (
        &["remove", "delete", "eliminar", "elimina", "borrar", "borra"],
        &[KwDelete, KwDel],
    ),
];

/// Llamadas que insertan: `// Add the item` sobre `list.push(item)`.
const INSERTIONS: &[&str] = &["add", "append", "push", "insert", "unshift"];

const EMPTY_WORDS: &[&str] = &[
    "the", "a", "an", "to", "of", "in", "on", "for", "from", "with", "by", "and", "or", "is",
    "are", "it", "its", "this", "that", "each", "every", "if", "into", "new", "through", "over",
    "el", "la", "los", "las", "un", "una", "de", "del", "al", "en", "con", "por", "para", "y", "o",
    "es", "son", "cada", "si", "su", "sus", "se", "lo", "nuevo", "nueva",
];

/// Sustantivos que nombran un literal: `// Initialize the result array` sobre `const result = [];`.
const LITERAL_NOUNS: &[(&[&str], SyntaxKind)] = &[
    (&["array", "list", "lista", "arreglo"], LBracket),
    (
        &["object", "dict", "dictionary", "objeto", "diccionario"],
        LBrace,
    ),
];

pub(super) fn check(ctx: &FileContext, out: &mut Vec<Diagnostic>) {
    let own: HashSet<u32> = ctx
        .comments
        .iter()
        .filter(|c| c.own_line)
        .map(|c| c.line)
        .collect();
    let found = ctx
        .comments
        .iter()
        .filter(|c| c.own_line && c.kind == CommentKind::Narrative)
        .filter(|c| !own.contains(&c.line.saturating_sub(1)) && !own.contains(&(c.line + 1)))
        .filter_map(|c| {
            let body = match ctx.language {
                Language::Python => c.text.trim_start_matches('#').trim(),
                Language::JavaScript | Language::TypeScript => js_comment_body(c.text),
            };
            repeats(body, &Line::new(ctx, c.line + 1)).then(|| (c.line, body.to_owned()))
        })
        .collect();
    let action = AgentAction::new(
        "remove_comments",
        "Borrar estos comentarios: la línea de debajo ya dice lo mismo. Si había un motivo que contar, escribir ese motivo.",
    );
    grouped(
        ctx,
        &ECHO_COMMENT,
        found,
        (
            "comentario que solo repite la línea siguiente",
            "comentarios que solo repiten la línea siguiente",
        ),
        action,
        out,
    );
}

/// El código de una línea: sus tokens, las palabras que nombra y, de ellas, las de lo que llama o
/// define.
struct Line {
    kinds: Vec<SyntaxKind>,
    words: HashSet<String>,
    actions: HashSet<String>,
}

impl Line {
    fn new(ctx: &FileContext, line: u32) -> Self {
        let tokens = &ctx.lexed.tokens;
        let first = ctx.lines.line_start(line).map_or(tokens.len(), |start| {
            tokens.partition_point(|t| t.range.start < start)
        });
        let on_line = |t: &&Token| ctx.lines.line(t.range.start) == line;
        let code: Vec<&Token> = tokens
            .iter()
            .skip(first)
            .take_while(on_line)
            .filter(|t| !t.kind.is_trivia())
            .collect();
        let words = code.iter().flat_map(|t| words(t.text(ctx.source)));
        let actions = code
            .windows(2)
            .filter_map(|pair| match pair {
                [name, next] if matches!(next.kind, LParen | Eq) => Some(name),
                _ => None,
            })
            .flat_map(|t| self::words(t.text(ctx.source)));
        Self {
            words: words.collect(),
            actions: actions.collect(),
            kinds: code.iter().map(|t| t.kind).collect(),
        }
    }

    fn has(&self, kinds: &[SyntaxKind]) -> bool {
        kinds.iter().any(|kind| self.kinds.contains(kind))
    }

    fn names(&self, word: &str) -> bool {
        let noun = LITERAL_NOUNS
            .iter()
            .find(|(nouns, _)| nouns.contains(&word));
        noun.is_some_and(|(_, kind)| self.has(&[*kind]))
            || self.words.iter().any(|known| same_word(known, word))
    }

    /// La línea hace lo que dice el verbo.
    fn does(&self, verb: &str) -> bool {
        let Some((verbs, evidence)) = VERBS.iter().find(|(verbs, _)| verbs.contains(&verb)) else {
            return false;
        };
        let inserts =
            verbs.contains(&"push") && INSERTIONS.iter().any(|w| self.actions.contains(*w));
        inserts || self.has(evidence) || verbs.iter().any(|v| self.actions.contains(*v))
    }
}

fn repeats(body: &str, line: &Line) -> bool {
    // Código comentado, un título de sección (`── GET /ruta ──`) o una frase con signos: dice más que
    // sus palabras.
    let signs = |c: char| !(c.is_alphanumeric() || matches!(c, ' ' | '.' | ',' | '\'' | '_'));
    let title = body
        .split(' ')
        .next()
        .is_some_and(|w| w.chars().all(char::is_uppercase));
    if title || body.contains(signs) {
        return false;
    }
    let spoken = words(body);
    let Some((verb, rest)) = spoken.split_first() else {
        return false;
    };
    let mut content = rest
        .iter()
        .filter(|w| !EMPTY_WORDS.contains(&w.as_str()))
        .peekable();
    content.peek().is_some() && line.does(verb) && content.all(|word| line.names(word))
}

/// Palabras en minúsculas de un texto, con los identificadores partidos: `userName`, `user_name`.
fn words(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut word = String::new();
    let mut lower_before = false;
    for c in text.chars() {
        let starts = c.is_uppercase() && lower_before;
        if (starts || !c.is_alphanumeric()) && !word.is_empty() {
            found.push(std::mem::take(&mut word));
        }
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
        }
        lower_before = c.is_lowercase() || c.is_numeric();
    }
    if !word.is_empty() {
        found.push(word);
    }
    found
}

/// Iguales salvo el plural o el participio: `item` e `items`, `process` y `processed`.
fn same_word(a: &str, b: &str) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    long.strip_prefix(short).is_some_and(|suffix| {
        suffix.is_empty() || (short.len() > 2 && matches!(suffix, "s" | "es" | "d" | "ed"))
    })
}
