//! `argus diff`: analiza solo lo que cambió desde una revisión y lista solo los problemas que el cambio
//! introduce o empeora. Los que ya existían se cuentan en el resumen: el agente recibe lo que acaba de
//! romper, no el historial del proyecto, y el informe no crece con el tamaño del repositorio.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::baseline::Version;
use super::dependents::{self, Candidate};
use super::history::{split_with, History, Shared};
use super::renames;
use super::{
    analyze, analyze_source, index_clones, language_enabled, python_files, walk, Clones, Outcome,
    ScanError,
};
use crate::arena::Language;
use crate::clones::{self, CloneIndex};
use crate::config::Config;
use crate::gate::canonicalize_lenient;
use crate::git::{Change, Repo};
use crate::modules::ModuleIndex;
use crate::reporters::{Diagnostic, Incremental, Report};

/// `argus diff` de lo que cambió bajo `root` desde el ancestro común de `base` y `HEAD`.
pub fn diff(root: &Path, config: &Config, base: &str) -> Result<Report, ScanError> {
    let (scope, repo) = open(root)?;
    let base_commit = repo.merge_base(base)?;
    let request = Request {
        scope,
        repo,
        base: base.to_owned(),
        base_commit,
        gate: false,
        only: None,
    };
    run(&request, config)
}

/// El `Stop`: con el alcance de la puerta ([`walk::excluded_for_gate`]), frente a `base` tal cual (el
/// commit con el que empezó el turno) o, si el repositorio no tenía commits, frente al árbol vacío.
/// Con `files` (los que la puerta vio editar en el turno), solo esos y sus importadores: los commits
/// del usuario, los merges y los pulls de archivos que el agente no editó no son suyos.
pub fn diff_turn(
    root: &Path,
    config: &Config,
    base: Option<&str>,
    files: Option<&[PathBuf]>,
) -> Result<Report, ScanError> {
    let (scope, repo) = open(root)?;
    let base_commit = match base {
        Some(commit) => repo.commit(commit)?,
        None => repo.empty_tree()?,
    };
    let top = canonicalize_lenient(repo.root());
    let only = files.map(|files| {
        files
            .iter()
            .map(|file| walk::display_path(&top, &canonicalize_lenient(file)))
            .collect()
    });
    let request = Request {
        scope,
        repo,
        base: base_commit.clone(),
        base_commit,
        gate: true,
        only,
    };
    run(&request, config)
}

fn open(root: &Path) -> Result<(PathBuf, Repo), ScanError> {
    let scope = fs::canonicalize(root).map_err(|_| ScanError::NotFound(root.to_path_buf()))?;
    let dir = if scope.is_file() {
        scope.parent().unwrap_or(&scope)
    } else {
        &scope
    };
    let repo = Repo::discover(dir)?;
    Ok((scope, repo))
}

/// Qué se compara: la carpeta, la revisión pedida y su commit, si con el alcance de la puerta y, en un
/// turno, los archivos (relativos a la raíz del repositorio) a los que se limita.
struct Request {
    scope: PathBuf,
    repo: Repo,
    base: String,
    base_commit: String,
    gate: bool,
    only: Option<Vec<String>>,
}

impl Request {
    fn wanted(&self, path: &str) -> bool {
        self.only
            .as_ref()
            .is_none_or(|only| only.iter().any(|p| p == path))
    }

    fn walk(&self, dir: &Path, config: &Config) -> Result<Vec<PathBuf>, ScanError> {
        if self.gate {
            walk::collect_for_gate(dir, &config.general.exclude)
        } else {
            walk::collect(dir, &config.general.all_excludes())
        }
    }

    fn excluded(&self, display: &str, config: &Config) -> bool {
        if self.gate {
            walk::excluded_for_gate(display, &config.general.exclude)
        } else {
            walk::excluded_path(display, &config.general.all_excludes())
        }
    }
}

fn run(request: &Request, config: &Config) -> Result<Report, ScanError> {
    let (repo, base_commit) = (&request.repo, request.base_commit.as_str());
    let scope = request.scope.as_path();
    let dir = if scope.is_file() {
        scope.parent().unwrap_or(scope)
    } else {
        scope
    };
    let mut report = Report::default();
    let mut incremental = Incremental {
        base: request.base.clone(),
        base_commit: base_commit.to_owned(),
        ..Incremental::default()
    };
    let mut changes = repo.changes(base_commit)?;
    renames::link(repo, base_commit, &mut changes);
    changes.retain(|c| request.wanted(&c.path));
    let files: Vec<File> = changes
        .into_iter()
        .filter_map(|change| in_scope(request, change, config))
        .filter(|file| language_enabled(config, file.language))
        .collect();
    let old_paths: Vec<&str> = files
        .iter()
        .filter_map(|f| f.change.base_path.as_deref())
        .collect();
    let base_texts = repo.read_all(base_commit, &old_paths)?;
    let project = request.walk(dir, config)?;
    let mut index = ModuleIndex::new(python_files(&project));
    let mut found = index_clones(scope, &project, config);
    for file in &files {
        let base = file.change.base_path.as_deref();
        let text = base.and_then(|old| base_texts.get(old));
        let units = text.map_or_else(Vec::new, |text| {
            clones::source_units(text, &file.path, &file.display, file.language)
        });
        found.mark_changed(&file.display, &units);
    }
    let context = Context {
        request,
        base_texts: &base_texts,
        config,
        clones: &found,
    };
    audit_all(&files, &context, &mut index, &mut report, &mut incremental);
    let mut removed = repo.removed(base_commit)?;
    removed.retain(|path| request.wanted(path));
    let changes = Changes {
        files: &files,
        base_texts: &base_texts,
        removed,
    };
    let broken = importers(repo, scope, &changes, &project, config, &mut index);
    report.diagnostics.extend(broken);
    report.summary.incremental = Some(incremental);
    report.finalize();
    Ok(report)
}

/// Con qué se audita cada archivo cambiado.
struct Context<'a> {
    request: &'a Request,
    base_texts: &'a BTreeMap<String, String>,
    config: &'a Config,
    clones: &'a CloneIndex,
}

/// Audita cada archivo cambiado frente a su base y a la historia del commit base ([`History`]) y
/// suma al informe lo nuevo.
fn audit_all(
    files: &[File],
    ctx: &Context,
    index: &mut ModuleIndex,
    report: &mut Report,
    incremental: &mut Incremental,
) {
    let mut shared = Shared::default();
    for file in files {
        incremental.files_changed += 1;
        let change = &file.change;
        let base_text = change
            .base_path
            .as_deref()
            .and_then(|old| ctx.base_texts.get(old));
        let mut skip = vec![change.path.clone()];
        skip.extend(change.base_path.clone());
        let mut history = History {
            repo: &ctx.request.repo,
            rev: &ctx.request.base_commit,
            config: ctx.config,
            root: &ctx.request.scope,
            skip,
            own: base_text.map(String::as_str),
            shared: &mut shared,
        };
        let Some((fresh, preexisting)) = audit(file, base_text, ctx, index, &mut history) else {
            report.summary.files_generated += 1;
            continue;
        };
        report.summary.files_scanned += 1;
        incremental.preexisting_issues += preexisting;
        report.diagnostics.extend(fresh);
    }
}

/// Los problemas nuevos de un archivo cambiado frente a su versión base y cuántos ya existían; `None`
/// si parece generado.
fn audit(
    file: &File,
    base_text: Option<&String>,
    ctx: &Context,
    index: &mut ModuleIndex,
    history: &mut History,
) -> Option<(Vec<Diagnostic>, usize)> {
    let mut dup = Clones::Ready(ctx.clones);
    let (path, display, language) = (&file.path, &file.display, file.language);
    let config = ctx.config;
    let Outcome::Analyzed(current) = analyze(path, display, language, config, index, &mut dup)
    else {
        return None;
    };
    let before = base_diagnostics(file, base_text, config, index, &mut dup);
    let text = fs::read_to_string(path).unwrap_or_default();
    let version = Version {
        path,
        display,
        language,
        base: base_text.map(String::as_str),
        text: &text,
    };
    Some(split_with(Some(history), &version, current, &before))
}

/// Lo que cambió desde la base: los archivos auditados, sus textos base y las rutas que ya no existen.
struct Changes<'a> {
    files: &'a [File],
    base_texts: &'a BTreeMap<String, String>,
    removed: Vec<String>,
}

/// Imports rotos que el cambio provoca en archivos que no cambiaron ([`dependents`]).
fn importers(
    repo: &Repo,
    scope: &Path,
    changes: &Changes,
    project: &[PathBuf],
    config: &Config,
    index: &mut ModuleIndex,
) -> Vec<Diagnostic> {
    let (files, base_texts) = (changes.files, changes.base_texts);
    let modified: Vec<(&Path, Option<&String>)> = files
        .iter()
        .filter_map(|f| {
            let base = f.change.base_path.as_deref()?;
            (base == f.change.path).then(|| (f.path.as_path(), base_texts.get(base)))
        })
        .collect();
    let root = fs::canonicalize(repo.root()).unwrap_or_else(|_| repo.root().to_path_buf());
    let mut gone: Vec<String> = changes.removed.clone();
    gone.extend(files.iter().filter_map(|f| {
        let base = f.change.base_path.as_ref()?;
        (*base != f.change.path).then(|| base.clone())
    }));
    let affected = dependents::affected(&root, &modified, &gone);
    let candidates: Vec<Candidate> = project
        .iter()
        .filter(|path| !files.iter().any(|f| &f.path == *path))
        .filter_map(|path| {
            let language = Language::from_path(path).filter(|&l| language_enabled(config, l))?;
            let display = walk::display_path(scope, path);
            Some(Candidate {
                path,
                display,
                language,
            })
        })
        .collect();
    dependents::broken_importers(&candidates, &affected, config, index)
}

/// Un archivo cambiado que se audita.
struct File {
    change: Change,
    path: PathBuf,
    display: String,
    language: Language,
}

/// El cambio, si cae bajo la carpeta pedida, sigue existiendo, no está excluido y es de un lenguaje
/// conocido.
fn in_scope(request: &Request, change: Change, config: &Config) -> Option<File> {
    let path = fs::canonicalize(request.repo.root().join(&change.path)).ok()?;
    if !path.starts_with(&request.scope) || !path.is_file() {
        return None;
    }
    let display = walk::display_path(&request.scope, &path);
    if request.excluded(&display, config) {
        return None;
    }
    let language = Language::from_path(&path)?;
    Some(File {
        change,
        path,
        display,
        language,
    })
}

/// Diagnósticos de la versión base del archivo, analizada con la misma ruta y configuración. Sus
/// imports se comprueban contra el disco actual: lo que importa es si el cambio los rompe.
fn base_diagnostics(
    file: &File,
    text: Option<&String>,
    config: &Config,
    index: &mut ModuleIndex,
    dup: &mut Clones,
) -> Vec<Diagnostic> {
    let Some(text) = text else {
        return Vec::new();
    };
    let path = &file.path;
    match analyze_source(text, path, &file.display, file.language, config, index, dup) {
        Outcome::Analyzed(diagnostics) => diagnostics,
        Outcome::Generated => Vec::new(),
    }
}
