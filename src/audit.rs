//! `argus scan` y `argus diff` desde la línea de comandos: analizar, mostrar el avance si alguien lo
//! mira y escribir el informe.

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use argus_reviewer::config::Config;
use argus_reviewer::console::{self, Choice, Live};
use argus_reviewer::progress::{Phase, Progress};
use argus_reviewer::scan::{diff_with, scan_with};

use crate::{emit, render, tool_failure, Format, EXIT_BLOCKING};

pub(crate) struct Audit<'a> {
    pub path: &'a Path,
    pub format: Format,
    pub config: Option<&'a Path>,
    /// `None` para `scan` (todo el proyecto); la revisión de referencia para `diff`.
    pub base: Option<&'a str>,
    pub progress: Choice,
}

pub(crate) fn run(audit: &Audit) -> ExitCode {
    let config = match Config::discover_upward(audit.path, audit.config) {
        Ok(config) => config.noticed(),
        Err(err) => return tool_failure(err),
    };
    let mode = console::detect(audit.progress, matches!(audit.format, Format::Human));
    let progress = Arc::new(Progress::default());
    let started = Instant::now();
    let path = audit.path.display();
    let (title, plan) = match audit.base {
        Some(base) => (format!("argus diff {path} --base {base}"), Phase::DIFF),
        None => (format!("argus scan {path}"), Phase::SCAN),
    };
    let live = mode.and_then(|mode| Live::start(mode, title, plan, Arc::clone(&progress)));
    let result = match audit.base {
        Some(base) => diff_with(audit.path, &config, base, &progress),
        None => scan_with(audit.path, &config, &progress),
    };
    let elapsed = started.elapsed();
    if let Some(live) = live {
        live.finish();
    }
    let report = match result {
        Ok(report) => report,
        Err(err) => return tool_failure(err),
    };
    match render(&report, audit.format) {
        Ok(output) => emit(&output),
        Err(code) => return code,
    }
    if let Some(mode) = mode {
        let color = console::color(mode);
        console::write(&console::summary(&report, elapsed, color));
    }
    if report.has_blocking_issues() {
        ExitCode::from(EXIT_BLOCKING)
    } else {
        ExitCode::SUCCESS
    }
}
