//! `argus tokens`: vuelca los tokens de un archivo (herramienta de desarrollo de los lexers).

use std::path::Path;
use std::process::ExitCode;

use argus_reviewer::arena::Language;
use argus_reviewer::lexer::lex_file;

use crate::{emit, tool_failure};

pub(crate) fn dump_tokens(path: &Path) -> ExitCode {
    let source = match std::fs::read_to_string(path) {
        Ok(source) => source,
        Err(err) => return tool_failure(format!("no se pudo leer {}: {err}", path.display())),
    };
    let Some(language) = Language::from_path(path) else {
        return tool_failure(format!("{}: extensión no soportada", path.display()));
    };
    let lexed = match lex_file(&source, language, path) {
        Ok(lexed) => lexed,
        Err(err) => return tool_failure(format!("{}: {err}", path.display())),
    };
    for token in &lexed.tokens {
        let range = token.range;
        emit(&format!(
            "{}..{} {:?} {:?}",
            range.start,
            range.end,
            token.kind,
            token.text(&source)
        ));
    }
    for error in &lexed.errors {
        eprintln!(
            "{}..{} error: {}",
            error.range.start, error.range.end, error.kind
        );
    }
    if lexed.errors.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
