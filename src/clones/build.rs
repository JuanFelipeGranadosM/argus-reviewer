//! Construcción del índice de clones de un proyecto. Leer, lexear y tomar las huellas de cada archivo
//! es independiente del resto, así que se reparte entre hilos; el índice se llena después en el orden
//! de entrada, de modo que el resultado no depende del reparto.

use std::collections::BTreeMap;
use std::fs;
use std::num::NonZeroUsize;
use std::path::Path;
use std::thread;

use super::cache::{Cache, Entry, Stamp};
use super::{fingerprints, indexable, CloneIndex, Unit};
use crate::arena::Language;
use crate::lexer::lex_file;
use crate::progress::Progress;
use crate::scan::looks_generated;

const MAX_THREADS: usize = 16;

/// Qué hacer con un archivo tras mirar la caché.
enum Slot {
    /// La entrada guardada sigue valiendo.
    Cached,
    /// Huellas recién calculadas; sin fecha si la caché no está activa.
    Fresh(Option<Stamp>, Vec<Unit>),
    /// Ilegible o de un lenguaje desconocido: no entra en el índice.
    Skip,
}

impl CloneIndex {
    /// Lee y lexea cada `(ruta, ruta mostrada)`. Se omiten los archivos ilegibles, minificados o de
    /// un lenguaje desconocido: tampoco se analizan en `argus scan`.
    pub fn build<P: AsRef<Path> + Sync>(files: impl IntoIterator<Item = (P, String)>) -> Self {
        let files: Vec<(P, String)> = files.into_iter().collect();
        Self::fresh(&files, &Progress::default())
    }

    fn fresh<P: AsRef<Path> + Sync>(files: &[(P, String)], progress: &Progress) -> Self {
        let slots = resolve(files, None, progress);
        let mut index = Self::new();
        for ((_, display), slot) in files.iter().zip(slots) {
            if let Slot::Fresh(_, units) = slot {
                index.insert(display, &units);
            }
        }
        index
    }

    /// Como [`CloneIndex::build`], pero reutiliza las huellas de la caché en disco de `root` cuando
    /// está activa ([`super::cache::enable`]) y la actualiza con lo que haya cambiado. Anota cada archivo
    /// en `progress`.
    pub fn build_cached<P: AsRef<Path> + Sync>(
        root: &Path,
        files: Vec<(P, String)>,
        progress: &Progress,
    ) -> Self {
        let Some(mut cache) = Cache::open(root) else {
            return Self::fresh(&files, progress);
        };
        let slots = resolve(&files, Some(&cache), progress);
        let mut index = Self::new();
        let mut kept = BTreeMap::new();
        let mut dirty = false;
        for ((_, display), slot) in files.into_iter().zip(slots) {
            match slot {
                Slot::Cached => {
                    if let Some(entry) = cache.entries.remove(&display) {
                        index.insert(&display, &entry.units);
                        kept.insert(display, entry);
                    }
                }
                Slot::Fresh(stamp, units) => {
                    dirty = true;
                    index.insert(&display, &units);
                    if let Some(stamp) = stamp {
                        kept.insert(display, Entry { stamp, units });
                    }
                }
                Slot::Skip => {}
            }
        }
        if dirty || !cache.entries.is_empty() {
            cache.save(&kept);
        }
        index
    }
}

/// Un [`Slot`] por archivo, en el mismo orden que `files`.
fn resolve<P: AsRef<Path> + Sync>(
    files: &[(P, String)],
    cache: Option<&Cache>,
    progress: &Progress,
) -> Vec<Slot> {
    let threads = thread::available_parallelism()
        .map_or(1, NonZeroUsize::get)
        .clamp(1, MAX_THREADS);
    let chunk = files.len().div_ceil(threads).max(1);
    thread::scope(|scope| {
        let handles: Vec<_> = files
            .chunks(chunk)
            .map(|part| {
                let handle = scope.spawn(move || {
                    part.iter()
                        .map(|(path, display)| {
                            let slot = slot(path.as_ref(), display, cache);
                            progress.tick(display);
                            slot
                        })
                        .collect::<Vec<Slot>>()
                });
                (part.len(), handle)
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|(len, handle)| {
                handle
                    .join()
                    .unwrap_or_else(|_| (0..len).map(|_| Slot::Skip).collect())
            })
            .collect()
    })
}

fn slot(path: &Path, display: &str, cache: Option<&Cache>) -> Slot {
    let stamp = cache.and_then(|_| Stamp::of(path));
    let cached = cache
        .and_then(|cache| cache.entries.get(display))
        .is_some_and(|entry| Some(entry.stamp) == stamp);
    if cached {
        return Slot::Cached;
    }
    file_units(path, display).map_or(Slot::Skip, |units| Slot::Fresh(stamp, units))
}

/// Huellas de un archivo; vacías si está minificado o no se puede lexear, `None` si no se puede
/// leer o su lenguaje es desconocido.
fn file_units(path: &Path, display: &str) -> Option<Vec<Unit>> {
    let language = Language::from_path(path)?;
    let source = fs::read_to_string(path).ok()?;
    Some(source_units(&source, path, display, language))
}

/// Huellas de `source` como contenido de `path`, tal como entraría en el índice: vacías si está
/// minificado, generado o no se puede lexear.
pub fn source_units(source: &str, path: &Path, display: &str, language: Language) -> Vec<Unit> {
    if looks_generated(source, language) || !indexable(display, source) {
        return Vec::new();
    }
    let lexed = lex_file(source, language, path).ok();
    lexed.map_or_else(Vec::new, |lexed| fingerprints(source, &lexed, language))
}
