//! `argus watch`: repite `argus diff` cada vez que cambia algo y dice qué problemas aparecen y cuáles
//! se arreglan. Aquí no hay terminal ni esperas: quien vigila decide cada cuánto preguntar
//! ([`Watcher::changed`]) y cómo mostrarlo.

mod events;
mod tree;

use std::path::{Path, PathBuf};

pub use events::{Event, Kind, Problem};

use self::tree::Tree;
use crate::config::Config;
use crate::progress::Progress;
use crate::reporters::Report;
use crate::scan::diff_with;

/// Lo que deja una revisión.
#[derive(Debug)]
pub struct Round {
    pub report: Report,
    /// Lo que cambió desde la revisión anterior; en la primera, todo lo pendiente es nuevo.
    pub events: Vec<Event>,
    /// La base es otra (un commit, un cambio de rama). Lo que desaparece ya no está pendiente, pero
    /// nadie lo ha arreglado: `events` queda vacío.
    pub rebased: bool,
}

pub struct Watcher {
    root: PathBuf,
    base: String,
    /// La ruta de `--config`.
    explicit: Option<PathBuf>,
    /// La última configuración válida: con el `.argus.toml` a medio escribir se sigue vigilando.
    config: Config,
    tree: Tree,
    last: Option<(String, Vec<Problem>)>,
}

impl Watcher {
    pub fn new(root: &Path, config: Config, explicit: Option<&Path>, base: &str) -> Self {
        Self {
            root: root.to_path_buf(),
            base: base.to_owned(),
            explicit: explicit.map(Path::to_path_buf),
            tree: Tree::new(root, explicit),
            config,
            last: None,
        }
    }

    /// Los archivos que cambiaron desde la última vez que se preguntó, o `None` si ninguno. La primera
    /// vez, una lista vacía: hay que revisar aunque nada haya cambiado.
    pub fn changed(&mut self) -> Option<Vec<String>> {
        self.tree.changed(&self.config.general.all_excludes())
    }

    /// Revisa lo que hay ahora frente a la base.
    pub fn review(&mut self) -> Result<Round, String> {
        self.config = Config::discover_upward(&self.root, self.explicit.as_deref())
            .map_err(|err| err.to_string())?;
        let report = diff_with(&self.root, &self.config, &self.base, &Progress::default())
            .map_err(|err| err.to_string())?;
        let incremental = report.summary.incremental.as_ref();
        let commit = incremental.map_or_else(String::new, |i| i.base_commit.clone());
        let problems = events::problems(&report);
        let (events, rebased) = match &self.last {
            Some((base, _)) if *base != commit => (Vec::new(), true),
            Some((_, before)) => (events::compare(before, &problems), false),
            None => (events::compare(&[], &problems), false),
        };
        self.last = Some((commit, problems));
        Ok(Round {
            report,
            events,
            rebased,
        })
    }
}
