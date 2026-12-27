//! Consola de `argus scan` y `argus diff` (el avance mientras trabajan y un resumen al terminar) y
//! panel de `argus watch`. Todo va a stderr, de modo que stdout (el informe humano o el JSON) no
//! cambia nunca.

mod frame;
mod live;
mod summary;
mod watch;

use std::env;
use std::io::{self, IsTerminal, Write};

pub use live::Live;
pub use summary::summary;
pub use watch::{log, Board};

/// Cómo se dibuja.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Mode {
    /// Panel que se redibuja en su sitio con secuencias ANSI.
    Panel,
    /// Una sola línea que se reescribe con `\r`: terminales que quizá no interpretan ANSI.
    Line,
    /// Una línea por etapa, para registros que no son una terminal.
    Plain,
}

/// Lo que pide el usuario con `--progress`.
#[derive(Copy, Clone, Debug, Eq, PartialEq, clap::ValueEnum)]
pub enum Choice {
    Auto,
    Always,
    Never,
}

/// El modo para esta ejecución, o `None` si no se muestra nada. En automático solo lo ve una persona:
/// `human` es que se pidió el informe para humanos, no el JSON de un harness.
pub fn detect(choice: Choice, human: bool) -> Option<Mode> {
    let terminal = io::stderr().is_terminal();
    let watched = terminal && human && env::var_os("CI").is_none();
    match choice {
        Choice::Never => None,
        Choice::Auto if !watched => None,
        Choice::Always if !terminal => Some(Mode::Plain),
        Choice::Auto | Choice::Always if understands_ansi() => Some(Mode::Panel),
        Choice::Auto | Choice::Always => Some(Mode::Line),
    }
}

/// Si se puede usar color en stderr.
pub fn color(mode: Mode) -> bool {
    mode == Mode::Panel && env::var_os("NO_COLOR").is_none()
}

/// La consola clásica de Windows no interpreta ANSI salvo que un programa lo active con una llamada al
/// sistema (`unsafe`): solo se da por hecho en las terminales que se identifican.
fn understands_ansi() -> bool {
    let term = env::var("TERM").unwrap_or_default();
    if term == "dumb" {
        return false;
    }
    let known = ["WT_SESSION", "TERM_PROGRAM", "ANSICON"];
    !cfg!(windows) || !term.is_empty() || known.iter().any(|name| env::var_os(name).is_some())
}

/// Escribe en stderr de una vez; si está cerrado, no pasa nada.
pub fn write(text: &str) {
    let mut err = io::stderr().lock();
    let _ = err.write_all(text.as_bytes());
    let _ = err.flush();
}
