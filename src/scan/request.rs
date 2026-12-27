//! Qué compara `argus diff`: la carpeta, la revisión, el alcance y los archivos cambiados que entran.

use std::fs;
use std::path::{Path, PathBuf};

use super::{walk, ScanError};
use crate::arena::Language;
use crate::config::Config;
use crate::git::{Change, Repo};

pub(super) fn open(root: &Path) -> Result<(PathBuf, Repo), ScanError> {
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
pub(super) struct Request {
    pub(super) scope: PathBuf,
    pub(super) repo: Repo,
    pub(super) base: String,
    pub(super) base_commit: String,
    pub(super) gate: bool,
    pub(super) only: Option<Vec<String>>,
}

impl Request {
    pub(super) fn wanted(&self, path: &str) -> bool {
        self.only
            .as_ref()
            .is_none_or(|only| only.iter().any(|p| p == path))
    }

    pub(super) fn walk(&self, config: &Config) -> Result<Vec<PathBuf>, ScanError> {
        let scope = self.scope.as_path();
        let dir = if scope.is_file() {
            scope.parent().unwrap_or(scope)
        } else {
            scope
        };
        if self.gate {
            walk::collect_for_gate(dir, &config.general.exclude)
        } else {
            walk::collect(dir, &config.general.all_excludes())
        }
    }

    pub(super) fn excluded(&self, display: &str, config: &Config) -> bool {
        if self.gate {
            walk::excluded_for_gate(display, &config.general.exclude)
        } else {
            walk::excluded_path(display, &config.general.all_excludes())
        }
    }
}

/// Un archivo cambiado que se audita.
pub(super) struct File {
    pub(super) change: Change,
    pub(super) path: PathBuf,
    pub(super) display: String,
    pub(super) language: Language,
}

/// El cambio, si cae bajo la carpeta pedida, sigue existiendo, no está excluido y es de un lenguaje
/// conocido.
pub(super) fn in_scope(request: &Request, change: Change, config: &Config) -> Option<File> {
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
