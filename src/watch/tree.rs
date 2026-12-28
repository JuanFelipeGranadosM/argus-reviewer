//! Qué cambió en el disco, sin preguntar a git ni leer los archivos: solo fechas y tamaños. Arrancar
//! git en cada vuelta cuesta cientos de milisegundos en Windows.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::config::CONFIG_FILE;
use crate::scan::walk;

/// Vueltas entre dos recorridos completos. La fecha de una carpeta cambia al crear o borrar algo en
/// ella y adelanta el recorrido, pero solo se conocen las carpetas que ya tenían código.
const FULL_WALK_EVERY: usize = 15;

/// Fecha y tamaño; `None` si no existe.
type Stamp = Option<(SystemTime, u64)>;

pub(super) struct Tree {
    root: PathBuf,
    /// Lo que cambia el resultado sin ser código: los `.argus.toml` posibles y el `HEAD` de git.
    settings: Vec<PathBuf>,
    files: BTreeMap<PathBuf, Stamp>,
    dirs: BTreeMap<PathBuf, Stamp>,
    polls: usize,
}

impl Tree {
    pub(super) fn new(root: &Path, config: Option<&Path>) -> Self {
        let mut settings: Vec<PathBuf> = config.into_iter().map(Path::to_path_buf).collect();
        let absolute = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
        for dir in absolute.ancestors() {
            settings.push(dir.join(CONFIG_FILE));
            let git = dir.join(".git");
            if git.exists() {
                let git = git_dir(&git);
                settings.extend([git.join("HEAD"), git.join("logs").join("HEAD")]);
                break;
            }
        }
        Self {
            root: root.to_path_buf(),
            settings,
            files: BTreeMap::new(),
            dirs: BTreeMap::new(),
            polls: 0,
        }
    }

    /// Las rutas mostradas que cambiaron desde la llamada anterior; `None` si ninguna.
    pub(super) fn changed(&mut self, excludes: &[String]) -> Option<Vec<String>> {
        let first = self.polls == 0;
        let moved = self.dirs.iter().any(|(dir, old)| stamp(dir) != *old);
        let mut paths: Vec<PathBuf> = self.files.keys().cloned().collect();
        if moved || self.polls.is_multiple_of(FULL_WALK_EVERY) {
            if let Ok(found) = walk::collect(&self.root, excludes) {
                self.dirs = parents(&self.root, &found);
                paths = found;
                paths.extend(self.settings.iter().cloned());
            }
        }
        self.polls += 1;
        let now: BTreeMap<PathBuf, Stamp> = paths
            .into_iter()
            .map(|path| {
                let stamp = stamp(&path);
                (path, stamp)
            })
            .collect();
        let before = std::mem::replace(&mut self.files, now);
        if first {
            return Some(Vec::new());
        }
        let gone = before.keys().filter(|path| !self.files.contains_key(*path));
        let touched = self.files.iter().filter(|(path, now)| {
            before
                .get(*path)
                .map_or(now.is_some(), |before| before != *now)
        });
        let mut changed: Vec<String> = touched
            .map(|(path, _)| path)
            .chain(gone)
            .map(|path| walk::display_path(&self.root, path))
            .collect();
        changed.sort();
        (!changed.is_empty()).then_some(changed)
    }
}

/// Las carpetas de `files` hasta `root`, con su fecha.
fn parents(root: &Path, files: &[PathBuf]) -> BTreeMap<PathBuf, Stamp> {
    let mut dirs = BTreeMap::new();
    if root.is_dir() {
        dirs.insert(root.to_path_buf(), stamp(root));
    }
    for file in files {
        for dir in file.ancestors().skip(1) {
            if !dir.starts_with(root) || dirs.contains_key(dir) {
                break;
            }
            dirs.insert(dir.to_path_buf(), stamp(dir));
        }
    }
    dirs
}

fn stamp(path: &Path) -> Stamp {
    let meta = fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// La carpeta de git: en un worktree `.git` es un archivo que dice dónde está.
fn git_dir(git: &Path) -> PathBuf {
    let text = fs::read_to_string(git).unwrap_or_default();
    match (text.trim().strip_prefix("gitdir: "), git.parent()) {
        (Some(dir), Some(parent)) => parent.join(dir),
        _ => git.to_path_buf(),
    }
}
