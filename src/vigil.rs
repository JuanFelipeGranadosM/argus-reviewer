//! `argus watch` desde la línea de comandos: pregunta cada cierto tiempo, revisa y muestra.

use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use argus_reviewer::config::Config;
use argus_reviewer::console::{self, Board, Choice, Mode};
use argus_reviewer::watch::Watcher;

use crate::{emit, enable_cache, tool_failure};

/// Vigila hasta que se interrumpe. Solo termina por sí mismo si la primera revisión falla: después,
/// un fallo puede ser un archivo a medio guardar.
pub(crate) fn run(path: &Path, base: &str, config: Option<&Path>, every: Duration) -> ExitCode {
    enable_cache();
    let loaded = match Config::discover_upward(path, config) {
        Ok(loaded) => loaded.noticed(),
        Err(err) => return tool_failure(err),
    };
    let mode = console::detect(Choice::Auto, true).filter(|mode| *mode == Mode::Panel);
    let title = format!("argus watch {} --base {base}", path.display());
    let mut board = mode.map(|mode| Board::new(title, console::color(mode)));
    let mut watcher = Watcher::new(path, loaded, config, base);
    let mut started = false;
    loop {
        if let Some(files) = watcher.changed() {
            if let Some(board) = board.as_mut() {
                board.reviewing(files);
                board.draw();
            }
            match (watcher.review(), board.as_mut()) {
                (Err(err), _) if !started => return tool_failure(err),
                (Ok(round), Some(board)) => board.reviewed(&round),
                (Ok(round), None) => emit(&console::log(&round)),
                (Err(err), Some(board)) => board.failed(&err),
                (Err(err), None) => eprintln!("argus: {err}"),
            }
            started = true;
        }
        if let Some(board) = board.as_mut() {
            board.draw();
        }
        thread::sleep(every);
    }
}
