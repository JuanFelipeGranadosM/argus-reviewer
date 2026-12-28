//! El hilo que dibuja el avance mientras el análisis trabaja en el suyo.

use std::fmt::Write;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::{color, frame, write, Mode};
use crate::progress::{Phase, Progress};

const FRAME: Duration = Duration::from_millis(100);
/// Una auditoría más corta no llega a dibujar nada: un panel que aparece y desaparece solo parpadea.
const DELAY: Duration = Duration::from_millis(250);
/// Columnas de [`Mode::Line`]: caben en la consola de 80 sin saltar de línea.
const LINE_WIDTH: usize = 78;

/// El dibujo en marcha. Termina con [`Live::finish`], que borra el panel antes de que se escriba el
/// informe.
pub struct Live {
    stop: Sender<()>,
    thread: JoinHandle<()>,
}

impl Live {
    /// `None` si el sistema no da un hilo: se audita igual, sin progreso.
    pub fn start(
        mode: Mode,
        title: String,
        plan: &'static [Phase],
        progress: Arc<Progress>,
    ) -> Option<Self> {
        let (stop, stopped) = mpsc::channel::<()>();
        let mut canvas = Canvas {
            mode,
            title,
            plan,
            progress,
            started: Instant::now(),
            ticks: 0,
            drawn: 0,
        };
        let thread = thread::Builder::new()
            .name("consola".to_owned())
            .spawn(move || {
                let mut wait = DELAY;
                while stopped.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
                    canvas.draw();
                    wait = FRAME;
                }
                canvas.erase();
            })
            .ok()?;
        Some(Self { stop, thread })
    }

    pub fn finish(self) {
        drop(self.stop);
        let _ = self.thread.join();
    }
}

struct Canvas {
    mode: Mode,
    title: String,
    plan: &'static [Phase],
    progress: Arc<Progress>,
    started: Instant,
    ticks: usize,
    /// Líneas del panel en pantalla o, en [`Mode::Plain`], etapas ya escritas.
    drawn: usize,
}

impl Canvas {
    fn draw(&mut self) {
        let state = self.progress.snapshot();
        self.ticks += 1;
        match self.mode {
            Mode::Panel => {
                let now = (self.started.elapsed(), self.ticks);
                let lines = frame::panel(&self.title, self.plan, &state, now, color(self.mode));
                write(&repaint(self.drawn, &lines));
                self.drawn = lines.len();
            }
            Mode::Line => {
                let text: String = frame::line(&state, self.ticks)
                    .chars()
                    .take(LINE_WIDTH)
                    .collect();
                write(&format!("\r{text:<LINE_WIDTH$}"));
                self.drawn = 1;
            }
            Mode::Plain => {
                let fresh: String = state
                    .steps
                    .iter()
                    .skip(self.drawn)
                    .map(frame::plain)
                    .collect();
                write(&fresh);
                self.drawn = state.steps.len();
            }
        }
    }

    fn erase(&mut self) {
        match self.mode {
            Mode::Panel if self.drawn > 0 => write(&format!("\x1b[{}A\x1b[J", self.drawn)),
            Mode::Line if self.drawn > 0 => write(&format!("\r{:LINE_WIDTH$}\r", "")),
            Mode::Plain => self.draw(),
            Mode::Panel | Mode::Line => {}
        }
    }
}

/// Reescribe el panel sobre el anterior. El ajuste de línea se apaga mientras tanto: en una terminal
/// más estrecha que el panel, las líneas partidas descuadrarían la cuenta de las que hay que subir. Si
/// el anterior era más alto, borra lo que sobra.
pub(super) fn repaint(previous: usize, lines: &[String]) -> String {
    let mut out = String::from("\x1b[?7l");
    if previous > 0 {
        let _ = write!(out, "\x1b[{previous}A");
    }
    for line in lines {
        let _ = write!(out, "{line}\x1b[K\r\n");
    }
    out.push_str("\x1b[J\x1b[?7h");
    out
}

#[cfg(test)]
mod tests {
    use super::repaint;

    #[test]
    fn a_new_frame_overwrites_the_previous_one() {
        let lines = ["a".to_owned(), "b".to_owned()];
        assert!(!repaint(0, &lines).contains("\x1b[0A"));
        assert!(repaint(2, &lines).starts_with("\x1b[?7l\x1b[2A"));
    }
}
