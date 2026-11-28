//! La revisión de git con la que se compara un archivo: `HEAD` en la puerta y el commit base en `argus
//! diff`. Da a [`baseline::split`] lo que no está en la base del propio archivo: las funciones que
//! vienen de otro archivo ([`moves`]) con sus problemas en esa revisión, y los pares de clones que ya
//! existían en ella aunque desde entonces las dos copias hayan cambiado igual (un renombrado global).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::baseline::{self, correspond, entities, starting_at, Elsewhere, Entity, Moved, Version};
use super::moves::Origins;
use super::{analyze_alone, walk};
use crate::arena::Language;
use crate::clones::{source_units, Unit};
use crate::config::Config;
use crate::gate::{canonicalize_lenient, lines};
use crate::git::Repo;
use crate::reporters::Diagnostic;

/// Lo que comparten los archivos que se comparan con la misma revisión.
#[derive(Default)]
pub(crate) struct Shared {
    origins: Option<Option<Origins>>,
    /// Diagnósticos de cada archivo de origen en la revisión, por su ruta en el repositorio.
    analyzed: BTreeMap<String, Vec<Diagnostic>>,
}

pub(crate) struct History<'a> {
    pub repo: &'a Repo,
    pub rev: &'a str,
    pub config: &'a Config,
    /// Carpeta de la que cuelgan las rutas mostradas.
    pub root: &'a Path,
    /// Este archivo y, si se renombró, su ruta en la revisión: relativas a la raíz del repositorio.
    pub skip: Vec<String>,
    /// El texto de este archivo en la revisión.
    pub own: Option<&'a str>,
    pub shared: &'a mut Shared,
}

/// Una función en la revisión: el texto de su archivo, su ruta y su primera línea.
struct Found {
    text: String,
    path: PathBuf,
    display: String,
    language: Language,
    line: u32,
}

impl History<'_> {
    fn origins(&mut self) -> Option<&Origins> {
        let (repo, rev) = (self.repo, self.rev);
        self.shared
            .origins
            .get_or_insert_with(|| Origins::collect(repo, rev))
            .as_ref()
    }

    /// La función de la revisión de la que viene `function`, movida desde otro archivo.
    fn origin_of(&mut self, function: &Entity) -> Option<(String, usize, Found)> {
        let skip = self.skip.clone();
        let root = self.repo.root().to_path_buf();
        let (origin, at) = self.origins()?.find(function, &skip)?;
        let line = origin.entities.get(at)?.lines.0;
        let found = Found {
            text: origin.text.clone(),
            path: root.join(&origin.path),
            display: origin.path.clone(),
            language: origin.language,
            line,
        };
        Some((origin.path.clone(), at, found))
    }

    /// La versión en la revisión de la función `at` de `new` (la versión nueva de este archivo).
    fn base_function(&mut self, version: &Version, new: &[Entity], at: usize) -> Option<Found> {
        if let Some(own) = self.own {
            let old = entities(own, version.path, version.language);
            let alignment = lines::align(own, version.text);
            let corr = correspond(&old, new, Some(&alignment));
            if let Some(old) = corr.get(at).copied().flatten().and_then(|j| old.get(j)) {
                return Some(Found {
                    text: own.to_owned(),
                    path: version.path.to_path_buf(),
                    display: version.display.to_owned(),
                    language: version.language,
                    line: old.lines.0,
                });
            }
        }
        let function = new.get(at)?;
        self.origin_of(function).map(|(_, _, found)| found)
    }

    /// La versión en la revisión de la función de `display` (otro archivo, tal como está en el
    /// disco) que empieza en `line`.
    fn other_function(&self, display: &str, line: u32) -> Option<Found> {
        let path = canonicalize_lenient(&self.root.join(display));
        let language = Language::from_path(&path)?;
        let current = fs::read_to_string(&path).ok()?;
        let top = canonicalize_lenient(self.repo.root());
        let relative = walk::display_path(&top, &path);
        let mut texts = self.repo.read_all(self.rev, &[relative.as_str()]).ok()?;
        let base = texts.remove(&relative)?;
        let now = entities(&current, &path, language);
        let old = entities(&base, &path, language);
        let alignment = lines::align(&base, &current);
        let corr = correspond(&old, &now, Some(&alignment));
        let at = starting_at(&now, line)?;
        let old = corr.get(at).copied().flatten().and_then(|j| old.get(j))?;
        Some(Found {
            line: old.lines.0,
            text: base,
            path,
            display: display.to_owned(),
            language,
        })
    }
}

impl Elsewhere for History<'_> {
    fn moved(&mut self, function: &Entity) -> Option<Moved> {
        let (path, at, found) = self.origin_of(function)?;
        let config = self.config;
        let diagnostics = self
            .shared
            .analyzed
            .entry(path.clone())
            .or_insert_with(|| {
                analyze_alone(&found.text, &found.path, &path, found.language, config)
            })
            .clone();
        Some(Moved {
            entities: entities(&found.text, &found.path, found.language),
            key: (path, at),
            diagnostics,
        })
    }

    fn had_pair(
        &mut self,
        version: &Version,
        new: &[Entity],
        copy: usize,
        (file, line): (&str, u32),
    ) -> bool {
        let Some(copy) = self.base_function(version, new, copy) else {
            return false;
        };
        let original = if file == version.display {
            starting_at(new, line).and_then(|at| self.base_function(version, new, at))
        } else {
            self.other_function(file, line)
        };
        let same = |found: &Found| {
            found.line == copy.line
                && canonicalize_lenient(&found.path) == canonicalize_lenient(&copy.path)
        };
        if original.as_ref().is_none_or(same) {
            return false;
        }
        let unit = |found: &Found| -> Option<Unit> {
            let units = source_units(&found.text, &found.path, &found.display, found.language);
            units.into_iter().find(|u| u.line == found.line)
        };
        match (unit(&copy), original.as_ref().and_then(unit)) {
            (Some(a), Some(b)) => a.hash == b.hash || a.shape == b.shape || a.body == b.body,
            _ => false,
        }
    }
}

/// `baseline::split` frente a la revisión de `history`, o sin historia si no hay repositorio.
pub(crate) fn split_with(
    history: Option<&mut History>,
    version: &Version,
    current: Vec<Diagnostic>,
    base: &[Diagnostic],
) -> (Vec<Diagnostic>, usize) {
    match history {
        Some(history) => baseline::split(version, current, base, history),
        None => baseline::split(version, current, base, &mut baseline::Nowhere),
    }
}
