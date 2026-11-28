//! Reconstrucción del contenido propuesto a partir de las ediciones de `Edit` y `MultiEdit` de
//! Claude Code, con su misma semántica: el texto a sustituir debe aparecer y, sin `replace_all`, una
//! sola vez. Las ediciones de un `MultiEdit` se aplican en orden, cada una sobre el resultado de la
//! anterior.
//!
//! Como Claude Code, un archivo con finales CRLF se edita normalizado a LF (el modelo envía
//! `old_string` con LF) y el resultado vuelve a CRLF; y si el texto no aparece tal cual, se busca
//! tratando las comillas tipográficas (‘ ’ “ ”) como sus equivalentes rectas.

use serde::Deserialize;

use super::GateError;

/// Una sustitución de texto, con los nombres de campo del evento de Claude Code.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
pub struct Edit {
    #[serde(rename = "old_string")]
    pub old: String,
    #[serde(rename = "new_string")]
    pub new: String,
    #[serde(default)]
    pub replace_all: bool,
}

/// Aplica una sustitución. Un `old` vacío solo vale para crear un archivo vacío o inexistente.
pub fn apply_edit(
    current: &str,
    old: &str,
    new: &str,
    replace_all: bool,
) -> Result<String, GateError> {
    if !current.contains("\r\n") {
        return replace(current, old, new, replace_all);
    }
    let lf = |text: &str| text.replace("\r\n", "\n");
    let edited = replace(&lf(current), &lf(old), &lf(new), replace_all)?;
    Ok(edited.replace('\n', "\r\n"))
}

/// Aplica `edits` en orden; el error indica qué edición (base 1) falló.
pub fn apply_edits(current: &str, edits: &[Edit]) -> Result<String, GateError> {
    let mut text = current.to_owned();
    for (i, edit) in edits.iter().enumerate() {
        text = apply_edit(&text, &edit.old, &edit.new, edit.replace_all).map_err(|source| {
            GateError::InEdit {
                index: i + 1,
                source: Box::new(source),
            }
        })?;
    }
    Ok(text)
}

fn replace(current: &str, old: &str, new: &str, replace_all: bool) -> Result<String, GateError> {
    if old.is_empty() {
        return if current.is_empty() {
            Ok(new.to_owned())
        } else {
            Err(GateError::EmptyEdit)
        };
    }
    let mut found: Vec<(usize, usize)> = current
        .match_indices(old)
        .map(|(at, text)| (at, at + text.len()))
        .collect();
    if found.is_empty() {
        found = quote_insensitive(current, old);
    }
    match found.len() {
        0 => Err(GateError::EditNotFound),
        1 => Ok(splice(current, &found, new)),
        _ if replace_all => Ok(splice(current, &found, new)),
        count => Err(GateError::EditAmbiguous { count }),
    }
}

/// Sustituye por `new` los tramos de bytes `spans`, ordenados y sin solapes.
fn splice(current: &str, spans: &[(usize, usize)], new: &str) -> String {
    let mut out = String::with_capacity(current.len() + new.len());
    let mut last = 0;
    for &(start, end) in spans {
        out.push_str(current.get(last..start).unwrap_or_default());
        out.push_str(new);
        last = end;
    }
    out.push_str(current.get(last..).unwrap_or_default());
    out
}

fn straight(c: char) -> char {
    match c {
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{201C}' | '\u{201D}' => '"',
        other => other,
    }
}

/// Apariciones de `old` en `current` con las comillas tipográficas igualadas a las rectas, como
/// tramos de bytes de `current`.
fn quote_insensitive(current: &str, old: &str) -> Vec<(usize, usize)> {
    let mut normalized = String::with_capacity(current.len());
    let mut origin = Vec::with_capacity(current.len() + 1);
    for (at, c) in current.char_indices() {
        let s = straight(c);
        origin.extend(std::iter::repeat_n(at, s.len_utf8()));
        normalized.push(s);
    }
    origin.push(current.len());
    let old: String = old.chars().map(straight).collect();
    normalized
        .match_indices(&old)
        .filter_map(|(at, text)| Some((*origin.get(at)?, *origin.get(at + text.len())?)))
        .collect()
}
