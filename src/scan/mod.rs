//! Pipeline de `argus scan`: recorrer, lexear, aplicar reglas y producir un [`Report`] determinista.

pub(crate) mod baseline;
mod dependents;
mod generated;
pub(crate) mod history;
mod incremental;
pub(crate) mod moves;
pub(crate) mod renames;
mod request;
pub(crate) mod walk;

use std::fs;
use std::path::{Path, PathBuf};

use crate::arena::Language;
use crate::clones::{self, CloneIndex};
use crate::config::Config;
use crate::git::GitError;
use crate::lexer::lex_file;
use crate::modules::{self, ModuleIndex};
use crate::progress::{Phase, Progress};
use crate::reporters::{Diagnostic, Report};
use crate::rules::{self, FileContext, UNREADABLE_FILE};

/// Cómo entra un archivo en ARGUS-DUP-001.
pub(crate) enum Clones<'a> {
    /// El índice del proyecto ya está completo: la regla se aplica al analizar el archivo.
    Ready(&'a CloneIndex),
    /// Escaneo completo: se anotan las huellas y la regla se aplica al final, sin relexear.
    Collect(&'a mut CloneIndex),
}

pub(crate) enum Outcome {
    Analyzed(Vec<Diagnostic>),
    Generated,
}

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("no existe la ruta {0}")]
    NotFound(PathBuf),
    #[error("no se pudo leer {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{0}")]
    Git(#[from] GitError),
}

pub(crate) use generated::looks_generated;
pub use incremental::{diff, diff_turn, diff_with};

pub fn scan(root: &Path, config: &Config) -> Result<Report, ScanError> {
    scan_with(root, config, &Progress::default())
}

/// [`scan`] que va anotando su avance en `progress`.
pub fn scan_with(root: &Path, config: &Config, progress: &Progress) -> Result<Report, ScanError> {
    if !root.exists() {
        return Err(ScanError::NotFound(root.to_path_buf()));
    }
    let mut report = Report::default();
    progress.start(Phase::Walk, 0);
    let mut files = walk::collect(root, &config.general.all_excludes())?;
    let mut index = ModuleIndex::new(python_files(&files));
    let mut found = CloneIndex::new();
    let mut dup = Clones::Collect(&mut found);
    files.retain(|p| Language::from_path(p).is_some_and(|l| language_enabled(config, l)));
    progress.start(Phase::Analyze, files.len());
    for path in files {
        let Some(language) = Language::from_path(&path) else {
            continue;
        };
        let display = walk::display_path(root, &path);
        match analyze(&path, &display, language, config, &mut index, &mut dup) {
            Outcome::Analyzed(diagnostics) => {
                report.summary.files_scanned += 1;
                progress.found(&diagnostics);
                report.diagnostics.extend(diagnostics);
            }
            Outcome::Generated => report.summary.files_generated += 1,
        }
        progress.tick(&display);
    }
    progress.start(Phase::Clones, 0);
    let duplicates = rules::project_duplicates(&found, config);
    progress.found(&duplicates);
    report.diagnostics.extend(duplicates);
    report.finalize();
    Ok(report)
}

/// Índice de clones de los archivos de `root` que `argus scan` analizaría, con las rutas mostradas
/// relativas a `root`.
pub fn clone_index(root: &Path, config: &Config) -> Result<CloneIndex, ScanError> {
    let files = walk::collect(root, &config.general.all_excludes())?;
    Ok(index_clones(root, &files, config, &Progress::default()))
}

pub(crate) fn index_clones(
    root: &Path,
    files: &[PathBuf],
    config: &Config,
    progress: &Progress,
) -> CloneIndex {
    let files: Vec<(&PathBuf, String)> = files
        .iter()
        .filter_map(|path| {
            let language = Language::from_path(path)?;
            language_enabled(config, language).then(|| (path, walk::display_path(root, path)))
        })
        .collect();
    progress.start(Phase::Index, files.len());
    CloneIndex::build_cached(root, files, progress)
}

pub(crate) fn python_files(files: &[PathBuf]) -> Vec<PathBuf> {
    files
        .iter()
        .filter(|p| Language::from_path(p) == Some(Language::Python))
        .cloned()
        .collect()
}

pub(crate) fn language_enabled(config: &Config, language: Language) -> bool {
    let name = match language {
        Language::Python => "python",
        Language::JavaScript => "javascript",
        Language::TypeScript => "typescript",
    };
    config
        .general
        .languages
        .iter()
        .any(|l| l.eq_ignore_ascii_case(name))
}

fn analyze(
    path: &Path,
    display: &str,
    language: Language,
    config: &Config,
    index: &mut ModuleIndex,
    dup: &mut Clones,
) -> Outcome {
    match fs::read_to_string(path) {
        Ok(source) => analyze_source(&source, path, display, language, config, index, dup),
        Err(err) => Outcome::Analyzed(unreadable(display, &err.to_string(), config)),
    }
}

/// Analiza `source` como si fuera el contenido de `path` (el modo incremental pasa la versión base).
pub(crate) fn analyze_source(
    source: &str,
    path: &Path,
    display: &str,
    language: Language,
    config: &Config,
    index: &mut ModuleIndex,
    dup: &mut Clones,
) -> Outcome {
    if looks_generated(source, language) {
        return Outcome::Generated;
    }
    let lexed = match lex_file(source, language, path) {
        Ok(lexed) => lexed,
        Err(err) => return Outcome::Analyzed(unreadable(display, &err.to_string(), config)),
    };
    let semantic = modules::analyze(path, source, &lexed, language, index);
    let indexable = clones::indexable(display, source);
    let ready = match dup {
        Clones::Ready(found) if indexable => Some(*found),
        Clones::Ready(_) | Clones::Collect(_) => None,
    };
    let ctx = FileContext::new(display, source, &lexed, language, config)
        .with_semantic(semantic.as_ref())
        .with_clones(ready);
    let diagnostics = rules::check(&ctx);
    if let (Clones::Collect(found), true) = (dup, indexable) {
        let units = clones::units(source, &lexed, language, &ctx.outline, &ctx.lines);
        found.insert(display, &units);
    }
    Outcome::Analyzed(diagnostics)
}

/// Analiza `source` sin el resto del proyecto (sin índices de módulos ni de clones): basta para los
/// problemas de cada función de un archivo de la base del que se mueve alguna.
pub(crate) fn analyze_alone(
    source: &str,
    path: &Path,
    display: &str,
    language: Language,
    config: &Config,
) -> Vec<Diagnostic> {
    let mut index = ModuleIndex::new(Vec::new());
    let mut found = CloneIndex::new();
    let mut dup = Clones::Collect(&mut found);
    match analyze_source(
        source, path, display, language, config, &mut index, &mut dup,
    ) {
        Outcome::Analyzed(diagnostics) => diagnostics,
        Outcome::Generated => Vec::new(),
    }
}

fn unreadable(display: &str, reason: &str, config: &Config) -> Vec<Diagnostic> {
    let mut diagnostics = vec![UNREADABLE_FILE.diagnostic(
        display,
        (1, 1),
        format!("No se analizó el archivo: {reason}."),
        None,
    )];
    rules::apply_levels(config, &mut diagnostics);
    diagnostics
}
