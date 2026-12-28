//! Puerta previa a la escritura (D19): decide si la edición que un agente propone para un archivo
//! introduce o empeora un problema bloqueante, antes de que llegue al disco.
//!
//! La versión del disco y la propuesta se analizan con la misma ruta, la misma configuración y el
//! mismo índice de módulos, y se emparejan como en `argus diff` (`scan::baseline`): la identidad de
//! cada función es generosa (renombrada, sangrada, de método a función, movida desde otro archivo
//! según `HEAD`) y la excusa estricta: un problema es previo solo si la función que le corresponde ya
//! lo tenía, con la misma regla y sin empeorar. Lo previo se cuenta en `preexisting`, no se lista y
//! no bloquea.
//!
//! ARGUS-DUP-001 compara las funciones de ambas versiones con el índice de clones del proyecto sin
//! contar la versión indexada del propio archivo: una función que la edición copia de otra (de otro
//! archivo o del mismo) sale como nueva y bloquea.

mod edit;
pub(crate) mod lines;
mod moves;
mod path;

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

pub use edit::{apply_edit, apply_edits, Edit};
pub use path::{canonicalize_lenient, main_stream};

use crate::arena::Language;
use crate::clones::CloneIndex;
use crate::config::Config;
use crate::modules::ModuleIndex;
use crate::progress::Progress;
use crate::reporters::{Diagnostic, GateSummary, Report};
use crate::rules;
use crate::scan::baseline::{self, Nowhere, Version};
use crate::scan::history::{split_with, History, Shared};
use crate::scan::{self, walk, Clones, Outcome, ScanError};
use moves::InRepo;

/// Tamaño a partir del cual el contenido propuesto no se analiza entero: el hook debe responder dentro
/// de su timeout. Si no parece generado, solo se cuentan sus líneas (ARGUS-BLOAT-001).
const MAX_ANALYZED_BYTES: usize = 2 * 1024 * 1024;

/// El contenido completo que tendría `path` tras la edición.
pub struct Proposal<'a> {
    pub path: &'a Path,
    pub content: &'a str,
}

pub struct Verdict {
    /// Solo los diagnósticos nuevos o empeorados, con `Report::finalize` hecho y `summary.gate`.
    pub report: Report,
    /// `report.has_blocking_issues()`.
    pub blocked: bool,
    /// Problemas que el archivo ya tenía y la edición no empeora.
    pub preexisting: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum GateError {
    #[error("{} es una carpeta, no un archivo", .0.display())]
    IsDirectory(PathBuf),
    #[error("{} nombra un flujo alternativo NTFS, no un archivo", .0.display())]
    Stream(PathBuf),
    #[error("no existe la raíz del proyecto {0}")]
    RootNotFound(PathBuf),
    #[error("no se pudo leer {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(transparent)]
    Scan(#[from] ScanError),
    #[error("el texto a sustituir no aparece en el archivo")]
    EditNotFound,
    #[error(
        "el texto a sustituir aparece {count} veces; amplía el contexto para que sea único o usa replace_all"
    )]
    EditAmbiguous { count: usize },
    #[error("un texto a sustituir vacío solo sirve para crear un archivo vacío")]
    EmptyEdit,
    #[error("edición {index}: {source}")]
    InEdit {
        index: usize,
        source: Box<GateError>,
    },
}

/// Evalúa `proposal` frente al archivo actual de `root`. Si el archivo no existe, todo es nuevo. Un
/// lenguaje no soportado o desactivado, un archivo excluido, uno generado o la puerta apagada
/// (`[gate] enabled = false`) se permiten sin diagnósticos.
pub fn check(root: &Path, config: &Config, proposal: &Proposal) -> Result<Verdict, GateError> {
    check_limited(root, config, proposal, None)
}

/// Como [`check`], pero con los índices del proyecto (módulos y clones) construidos sobre como mucho
/// `max_files` archivos, los más cercanos a la raíz, y con el recorrido también acotado: fuera de un
/// repositorio, la raíz puede ser la carpeta personal o el disco entero.
pub fn check_limited(
    root: &Path,
    config: &Config,
    proposal: &Proposal,
    max_files: Option<usize>,
) -> Result<Verdict, GateError> {
    let target =
        main_stream(proposal.path).ok_or_else(|| GateError::Stream(proposal.path.to_path_buf()))?;
    let located = path::locate(root, &target)?;
    if located.path.is_dir() {
        return Err(GateError::IsDirectory(located.path));
    }
    let mut report = Report::default();
    let language = Language::from_path(&located.path)
        .filter(|&language| scan::language_enabled(config, language));
    let excluded =
        located.inside && walk::excluded_for_gate(&located.display, &config.general.exclude);
    let preexisting = match language {
        Some(language) if config.gate.enabled && !excluded => {
            let file = File {
                path: &located.path,
                display: &located.display,
                language,
            };
            let project = Limits {
                root: &located.root,
                max_files,
            };
            evaluate(&project, &file, proposal.content, config, &mut report)?
        }
        _ => 0,
    };
    report.summary.gate = Some(GateSummary {
        path: located.display,
        blocked: false,
        preexisting_issues: preexisting,
    });
    report.finalize();
    let blocked = report.has_blocking_issues();
    if let Some(gate) = report.summary.gate.as_mut() {
        gate.blocked = blocked;
    }
    Ok(Verdict {
        report,
        blocked,
        preexisting,
    })
}

/// La raíz del proyecto y cuántos archivos indexar de ella como mucho.
struct Limits<'a> {
    root: &'a Path,
    max_files: Option<usize>,
}

/// Indexa el proyecto y deja en `report` lo que `proposed` introduce o empeora en `file`. Devuelve
/// cuántos problemas ya existían. En git, la historia de `HEAD` da las funciones movidas desde otro
/// archivo y los pares de clones que ya existían ([`history`]).
fn evaluate(
    limits: &Limits,
    file: &File,
    proposed: &str,
    config: &Config,
    report: &mut Report,
) -> Result<usize, GateError> {
    let mut current = read_current(file.path)?;
    let in_repo = InRepo::discover(limits.root, file.path, proposed);
    if let Some((_, text)) = in_repo.as_ref().and_then(|r| r.renamed.as_ref()) {
        current.clone_from(text);
    }
    let excludes = &config.general.exclude;
    let files = match limits.max_files {
        Some(max) => walk::collect_for_gate_limited(limits.root, excludes, max)?,
        None => walk::collect_for_gate(limits.root, excludes)?,
    };
    let mut project = Project {
        modules: ModuleIndex::new(scan::python_files(&files)),
        clones: scan::index_clones(limits.root, &files, config, &Progress::default()),
    };
    let mut shared = Shared::default();
    let mut history = in_repo.as_ref().map(|in_repo| History {
        repo: &in_repo.repo,
        rev: "HEAD",
        config,
        root: limits.root,
        skip: in_repo.skip(),
        own: in_repo.head.as_deref(),
        shared: &mut shared,
    });
    let head = in_repo.as_ref().and_then(|r| r.head.as_deref());
    let versions = (current.as_str(), proposed, head);
    Ok(compare(
        file,
        versions,
        config,
        &mut project,
        history.as_mut(),
        report,
    ))
}

/// Índices del proyecto con los que se analizan las dos versiones.
struct Project {
    modules: ModuleIndex,
    clones: CloneIndex,
}

struct File<'a> {
    path: &'a Path,
    display: &'a str,
    language: Language,
}

/// Deja en `report` lo nuevo o empeorado de `proposed` frente a `current` (y frente a `head`, la
/// versión del último commit, si la hay) y devuelve cuántos problemas ya existían.
fn compare(
    file: &File,
    (current, proposed, head): (&str, &str, Option<&str>),
    config: &Config,
    project: &mut Project,
    history: Option<&mut History>,
    report: &mut Report,
) -> usize {
    let version = Version {
        path: file.path,
        display: file.display,
        language: file.language,
        base: Some(current),
        text: proposed,
    };
    if proposed.len() > MAX_ANALYZED_BYTES {
        report.summary.files_generated += 1;
        if scan::looks_generated(proposed, file.language) {
            return 0;
        }
        let before = rules::oversized_file(file.display, current, config);
        let after = rules::oversized_file(file.display, proposed, config);
        let (fresh, preexisting) = baseline::split(&version, after, &before, &mut Nowhere);
        report.diagnostics.extend(fresh);
        return preexisting;
    }
    let after = match analyze(file, proposed, config, project) {
        Outcome::Analyzed(diagnostics) => diagnostics,
        Outcome::Generated => {
            report.summary.files_generated += 1;
            return 0;
        }
    };
    report.summary.files_scanned += 1;
    let before = match analyze(file, current, config, project) {
        Outcome::Analyzed(diagnostics) if !current.is_empty() => diagnostics,
        _ => Vec::new(),
    };
    let committed = head.filter(|head| *head != current && !head.is_empty());
    let against_head = committed.map(|head| (head, after.clone()));
    let (fresh, preexisting) = split_with(history, &version, after, &before);
    let Some((head, after)) = against_head.filter(|_| !fresh.is_empty()) else {
        report.diagnostics.extend(fresh);
        return preexisting;
    };
    let still = new_against_head(file, (head, proposed), config, project, after, &fresh);
    let excused = fresh.len() - still.len();
    report.diagnostics.extend(still);
    preexisting + excused
}

/// De `fresh` (lo nuevo frente al disco), lo que también es nuevo frente a `head`, con el mensaje de esa
/// comparación. En un turno el archivo puede bajar de su medida del último commit (quitar dos
/// comentarios) y volver a subir sin pasarla (un import): no empeora nada respecto a como empezó, que es
/// lo que revisa el `Stop`.
fn new_against_head(
    file: &File,
    (head, proposed): (&str, &str),
    config: &Config,
    project: &mut Project,
    after: Vec<Diagnostic>,
    fresh: &[Diagnostic],
) -> Vec<Diagnostic> {
    let Outcome::Analyzed(before) = analyze(file, head, config, project) else {
        return fresh.to_vec();
    };
    let version = Version {
        path: file.path,
        display: file.display,
        language: file.language,
        base: Some(head),
        text: proposed,
    };
    let same = |a: &Diagnostic, b: &Diagnostic| {
        (a.id, a.line_start, a.line_end, a.metric, &a.items)
            == (b.id, b.line_start, b.line_end, b.metric, &b.items)
    };
    let (against_head, _) = baseline::split(&version, after, &before, &mut Nowhere);
    against_head
        .into_iter()
        .filter(|d| fresh.iter().any(|f| same(f, d)))
        .collect()
}

fn analyze(file: &File, source: &str, config: &Config, project: &mut Project) -> Outcome {
    let mut dup = Clones::Ready(&project.clones);
    scan::analyze_source(
        source,
        file.path,
        file.display,
        file.language,
        config,
        &mut project.modules,
        &mut dup,
    )
}

/// El archivo del disco, o vacío si aún no existe. Los bytes que no son UTF-8 se sustituyen: la base
/// solo sirve para saber qué problemas ya había.
fn read_current(path: &Path) -> Result<String, GateError> {
    match fs::read(path) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(source) => Err(GateError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}
