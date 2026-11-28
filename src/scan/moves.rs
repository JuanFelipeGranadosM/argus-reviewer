//! Funciones que se mueven de archivo: partir un módulo largo (lo que pide ARGUS-BLOAT-001) obliga a
//! escribir en otro archivo funciones que ya existían. Una función de la base de otro archivo que el
//! cambio modifica o borra, y que ya no está en ese archivo en el disco, puede ser la versión anterior
//! de una función nueva ([`crate::scan::baseline::find`]). Solo da la identidad: lo que se excusa son
//! los problemas que esa función tenía en la base, ni uno más.
//!
//! Una función que sigue en su archivo de origen no se ha movido: la copia es ARGUS-DUP-001. Sigue en
//! el origen si queda allí su mismo texto o una función con su nombre que conserva al menos la mitad
//! de sus líneas; un envoltorio corto que llama a la movida no cuenta.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use super::baseline::{entities, find, Entity};
use crate::arena::Language;
use crate::git::Repo;

/// Un archivo de la base que el cambio modifica, renombra o borra.
pub(crate) struct Origin {
    /// Relativa a la raíz del repositorio, con `/`.
    pub path: String,
    pub text: String,
    pub language: Language,
    pub entities: Vec<Entity>,
    /// Las funciones de `entities` que ya no están en el archivo del disco.
    gone: Vec<usize>,
}

/// Las funciones que pueden haberse movido desde la base.
pub(crate) struct Origins {
    sources: Vec<Origin>,
}

impl Origins {
    /// Lee de `base` los archivos que el árbol de trabajo modifica, renombra o borra.
    pub(crate) fn collect(repo: &Repo, base: &str) -> Option<Self> {
        let mut paths: Vec<String> = repo
            .changes(base)
            .ok()?
            .into_iter()
            .filter_map(|change| change.base_path)
            .collect();
        paths.extend(repo.removed(base).ok()?);
        paths.retain(|path| Language::from_path(Path::new(path)).is_some());
        paths.sort();
        paths.dedup();
        let wanted: Vec<&str> = paths.iter().map(String::as_str).collect();
        let texts = repo.read_all(base, &wanted).ok()?;
        let sources = texts
            .into_iter()
            .filter_map(|(path, text)| origin(repo.root(), path, text))
            .collect();
        Some(Self { sources })
    }

    /// La función de la base, fuera de los archivos de `skip`, de la que `function` es la versión
    /// movida: su archivo y su índice.
    pub(crate) fn find(&self, function: &Entity, skip: &[String]) -> Option<(&Origin, usize)> {
        let candidates: Vec<(&Origin, usize)> = self
            .sources
            .iter()
            .filter(|s| !skip.contains(&s.path))
            .flat_map(|s| s.gone.iter().map(move |&at| (s, at)))
            .collect();
        let entities: Vec<&Entity> = candidates
            .iter()
            .filter_map(|(s, at)| s.entities.get(*at))
            .collect();
        find(&entities, function).and_then(|at| candidates.get(at).copied())
    }
}

/// Las funciones de `path` en la base (`text`) que ya no están en su versión del disco: ni su texto
/// ni una función con su nombre y al menos la mitad de sus líneas.
fn origin(root: &Path, path: String, text: String) -> Option<Origin> {
    let file = Path::new(&path);
    let language = Language::from_path(file)?;
    let current = fs::read(root.join(&path))
        .map(|bytes| entities(&String::from_utf8_lossy(&bytes), file, language))
        .unwrap_or_default();
    let hashes: BTreeSet<u64> = current.iter().map(|f| f.hash).collect();
    let base = entities(&text, file, language);
    let gone = base
        .iter()
        .enumerate()
        .filter(|(_, function)| {
            let kept = current.iter().any(|f| {
                f.name.is_some() && f.name == function.name && f.len() * 2 >= function.len()
            });
            !kept && !hashes.contains(&function.hash)
        })
        .map(|(at, _)| at)
        .collect();
    Some(Origin {
        path,
        text,
        language,
        entities: base,
        gone,
    })
}
