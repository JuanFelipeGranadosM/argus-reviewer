//! ARGUS-SOUP-003: comentarios que cuentan cómo era antes el código (`// Antes se copiaba...`,
//! `// Extracted from index.js`) en lugar de explicar el que hay.
//!
//! Solo cuentan las frases que no admiten otra lectura. «Ya no», «se movió» o una fecha también hablan de
//! lo que pasa al ejecutar, y una decisión con su fecha es un motivo: ninguna basta para marcar.

use super::{grouped, FileContext, Rule};
use crate::lexer::comments::CommentKind;
use crate::reporters::{AgentAction, Diagnostic, Severity};

pub(super) const HISTORY_COMMENT: Rule = Rule {
    id: "ARGUS-SOUP-003",
    name: "history-comment",
    severity: Severity::Suggestion,
};

/// Palabras tras «Antes» entre las que se busca el verbo en pasado.
const VERB_WINDOW: usize = 6;

/// Palabras de la frase que se citan en el mensaje.
const CITED_WORDS: usize = 7;

/// Con «se» delante y al empezar la frase: `Se quitó porque...`.
const REMOVALS: &[&str] = &[
    "quito",
    "quitaron",
    "elimino",
    "eliminaron",
    "borro",
    "borraron",
    "retiro",
    "retiraron",
    "corrigio",
    "corrigieron",
    "arreglo",
    "reemplazo",
    "reemplazaron",
    "renombro",
    "renombraron",
    "intento",
];

/// Traslados de código: solo cuentan si lo que sigue es una ruta.
const MOVES: &[&str] = &[
    "extraido",
    "extraida",
    "extraidos",
    "extraidas",
    "extrajo",
    "extrajeron",
    "movido",
    "movida",
    "movidos",
    "movidas",
    "movio",
    "movieron",
    "migrado",
    "migrada",
    "extracted",
    "moved",
    "refactored",
    "migrated",
];

const PREPOSITIONS: &[&str] = &["de", "desde", "a", "from", "to", "into"];

const SOURCE_EXTENSIONS: &[&str] = &[
    ".js", ".jsx", ".ts", ".tsx", ".mjs", ".cjs", ".py", ".css", ".vue",
];

/// Terminan como un pasado (`-ía`) sin serlo.
const NOT_VERBS: &[&str] = &[
    "día",
    "vía",
    "todavía",
    "vacía",
    "guía",
    "compañía",
    "garantía",
    "energía",
    "tecnología",
    "fotografía",
    "anomalía",
];

/// Pasados frecuentes que no se reconocen por su final, o que se escriben sin tilde.
const PAST_VERBS: &[&str] = &[
    "era", "eran", "iba", "iban", "habia", "habian", "tenia", "tenian", "decia", "podia",
    "devolvia", "salia", "vivia", "existia", "debia",
];

struct Word<'a> {
    raw: &'a str,
    /// En minúsculas, sin tildes ni signos alrededor.
    plain: String,
    line: u32,
    starts: bool,
}

pub(super) fn check(ctx: &FileContext, out: &mut Vec<Diagnostic>) {
    let found = blocks(ctx)
        .iter()
        .flat_map(|words| (0..words.len()).filter_map(|at| history_at(words.get(at..)?, at, words)))
        .collect();
    let action = AgentAction::new(
        "describe_present",
        "Dejar solo lo que explica el código de ahora y pasar la historia al mensaje del commit. Si el pasado encierra una advertencia, escribirla en presente: «No hacer X: provoca Y». Conservar el resto del comentario.",
    );
    let nouns = (
        "comentario que cuenta cómo era antes el código",
        "comentarios que cuentan cómo era antes el código",
    );
    grouped(ctx, &HISTORY_COMMENT, found, nouns, action, out);
}

/// Las palabras de cada bloque de comentarios: una frase puede seguir en la línea de debajo.
fn blocks<'a>(ctx: &FileContext<'a>) -> Vec<Vec<Word<'a>>> {
    let mut blocks: Vec<Vec<Word>> = Vec::new();
    let mut next_line = 0;
    for comment in &ctx.comments {
        if !matches!(comment.kind, CommentKind::Narrative | CommentKind::Doc) {
            continue;
        }
        if !comment.own_line || comment.line != next_line {
            blocks.push(Vec::new());
        }
        let Some(words) = blocks.last_mut() else {
            continue;
        };
        next_line = comment.line;
        for text in comment.text.lines() {
            push_words(text, next_line, words);
            next_line += 1;
        }
    }
    blocks
}

fn push_words<'a>(text: &'a str, line: u32, words: &mut Vec<Word<'a>>) {
    let delimiters = ['/', '*', '#', '!'];
    let body = text.trim().trim_start_matches(delimiters);
    let mut after_dash = false;
    for raw in body.split_whitespace() {
        let plain: String = raw
            .trim_matches(|c: char| !c.is_alphanumeric())
            .chars()
            .flat_map(char::to_lowercase)
            .map(without_accent)
            .collect();
        if plain.is_empty() {
            after_dash = raw.chars().all(|c| matches!(c, '-' | '–' | '—' | '•'));
            continue;
        }
        let ended = words.last().is_none_or(|previous| ends_sentence(previous));
        let capital = raw.chars().find(|c| c.is_alphabetic());
        words.push(Word {
            raw,
            plain,
            line,
            starts: ended || after_dash || capital.is_some_and(char::is_uppercase),
        });
        after_dash = false;
    }
}

const fn without_accent(c: char) -> char {
    match c {
        'á' => 'a',
        'é' => 'e',
        'í' => 'i',
        'ó' => 'o',
        'ú' => 'u',
        other => other,
    }
}

fn ends_sentence(word: &Word) -> bool {
    word.raw.ends_with(['.', ';', ':', '?', '!'])
}

/// La línea y el comienzo de la frase que cuenta historia a partir de `rest`, la cola de `words` en `at`.
fn history_at(rest: &[Word], at: usize, words: &[Word]) -> Option<(u32, String)> {
    let first = rest.first()?;
    let before = at.checked_sub(1).and_then(|i| words.get(i));
    let tells = was_before(rest, before)
        || (first.starts && first.plain == "se" && next_in(rest, REMOVALS))
        || moved_from_file(rest)
        || used_to(rest, before);
    tells.then(|| (first.line, cite(rest)))
}

fn next_in(rest: &[Word], options: &[&str]) -> bool {
    rest.get(1)
        .is_some_and(|word| options.contains(&word.plain.as_str()))
}

/// `Antes se copiaba...`, `lo que antes hacía la ruta`; no `Antes de guardar` ni `Antes se valida`.
fn was_before(rest: &[Word], before: Option<&Word>) -> bool {
    let Some((first, after)) = rest.split_first() else {
        return false;
    };
    let introduced = first.starts || before.is_some_and(|word| word.plain == "que");
    if first.plain != "antes" || !introduced || next_in(rest, &["de", "del", "que"]) {
        return false;
    }
    let end = after.iter().position(ends_sentence);
    let sentence = end.map_or(after.len(), |last| last + 1);
    after
        .iter()
        .take(sentence.min(VERB_WINDOW))
        .any(is_past_verb)
}

fn is_past_verb(word: &Word) -> bool {
    let spoken = word
        .raw
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    // `-ría` es condicional: lo que pasaría, no lo que pasaba.
    let imperfect = ["aba", "aban", "ía", "ían"]
        .iter()
        .any(|end| spoken.ends_with(end))
        && !spoken.ends_with("ría")
        && !spoken.ends_with("rían");
    PAST_VERBS.contains(&word.plain.as_str())
        || (imperfect && !NOT_VERBS.contains(&spoken.as_str()))
}

/// `Extraído de routes/variables.js`, `se movieron a src/index.css`.
fn moved_from_file(rest: &[Word]) -> bool {
    let [verb, preposition, path, ..] = rest else {
        return false;
    };
    MOVES.contains(&verb.plain.as_str())
        && PREPOSITIONS.contains(&preposition.plain.as_str())
        && SOURCE_EXTENSIONS
            .iter()
            .any(|extension| path.plain.ends_with(extension))
}

/// `This used to return null`, `Previously, ...`; no `the flag used to enable it`.
fn used_to(rest: &[Word], before: Option<&Word>) -> bool {
    let Some(first) = rest.first() else {
        return false;
    };
    let subject = before.is_some_and(|word| {
        matches!(
            word.plain.as_str(),
            "it" | "this" | "that" | "we" | "they" | "there"
        )
    });
    let previously = first.starts
        && first.plain == "previously"
        && (first.raw.ends_with(',') || next_in(rest, &["this", "we", "it", "the", "there"]));
    previously || (subject && first.plain == "used" && next_in(rest, &["to"]))
}

fn cite(sentence: &[Word]) -> String {
    let end = sentence.iter().position(ends_sentence);
    let length = end.map_or(sentence.len(), |last| last + 1);
    let mut cited = sentence
        .iter()
        .take(length.min(CITED_WORDS))
        .map(|word| word.raw)
        .collect::<Vec<_>>()
        .join(" ")
        .replace('`', "'");
    if length > CITED_WORDS {
        cited.push_str(" …");
    }
    cited
}
