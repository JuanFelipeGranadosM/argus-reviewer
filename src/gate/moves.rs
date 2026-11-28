//! La puerta frente a `HEAD`: el texto de un archivo renombrado fuera del índice ([`renames`]) y la
//! historia con la que se emparejan las funciones movidas y los pares de clones
//! ([`crate::scan::history`]).

use std::path::Path;

use super::path::canonicalize_lenient;
use crate::git::Repo;
use crate::scan::{renames, walk};

/// El archivo propuesto visto desde su repositorio.
pub(super) struct InRepo {
    pub repo: Repo,
    /// Relativa a la raíz del repositorio, con `/`.
    pub target: String,
    /// Si el archivo aún no existe y su contenido es el de un archivo borrado desde `HEAD` (un
    /// renombrado fuera del índice), la ruta y el texto de ese archivo.
    pub renamed: Option<(String, String)>,
    /// El texto del archivo (o de su origen renombrado) en `HEAD`.
    pub head: Option<String>,
}

impl InRepo {
    pub(super) fn discover(root: &Path, path: &Path, proposed: &str) -> Option<Self> {
        let repo = Repo::discover(root).ok()?;
        let top = canonicalize_lenient(repo.root());
        let target = walk::display_path(&top, path);
        let renamed = if path.exists() {
            None
        } else {
            renames::previous(&repo, &target, proposed)
        };
        let source = renamed.as_ref().map_or(target.as_str(), |(old, _)| old);
        let head = repo
            .read_all("HEAD", &[source])
            .ok()
            .and_then(|mut texts| texts.remove(source));
        Some(Self {
            repo,
            target,
            renamed,
            head,
        })
    }

    /// Las rutas que no pueden ser el origen de una función movida: el propio archivo.
    pub(super) fn skip(&self) -> Vec<String> {
        let mut skip = vec![self.target.clone()];
        skip.extend(self.renamed.as_ref().map(|(old, _)| old.clone()));
        skip
    }
}
