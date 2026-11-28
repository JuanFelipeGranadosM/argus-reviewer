//! Caché en disco de las huellas de cada archivo, para que la puerta y el modo incremental no lexeen
//! el proyecto entero en cada llamada.
//!
//! Solo la usa quien la activa con [`enable`] (el binario en `check` y en los hooks): la
//! biblioteca no escribe nada fuera de lo que se le pide. Hay un archivo por raíz de proyecto en el
//! directorio de caché del usuario, nunca dentro del proyecto analizado. Una entrada vale mientras el
//! archivo conserve su tamaño y su fecha de modificación, y todas caducan si cambia el ejecutable de
//! argus (las huellas dependen de su lexer). Cualquier fallo de la caché se ignora: solo cuesta
//! recalcular.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

use super::{fnv1a, Unit};

const HEADER: &str = "argus-clones 4";

static DIR: OnceLock<PathBuf> = OnceLock::new();

/// Activa la caché en `dir` para el resto del proceso. Solo cuenta la primera llamada.
pub fn enable(dir: PathBuf) {
    let _ = DIR.set(dir);
}

/// `ARGUS_CACHE_DIR` si está definido (`off` la desactiva) o el directorio de caché del usuario.
/// Una ruta relativa se ignora: dependería de la carpeta del proceso, que puede ser un proyecto.
pub fn default_dir() -> Option<PathBuf> {
    match env::var_os("ARGUS_CACHE_DIR") {
        Some(dir) if dir.eq_ignore_ascii_case("off") => None,
        Some(dir) if Path::new(&dir).is_absolute() => Some(PathBuf::from(dir)),
        Some(dir) if !dir.is_empty() => None,
        _ => user_cache_dir().map(|dir| dir.join("argus")),
    }
}

/// Días sin usarse tras los que se borra la caché de una raíz (las de proyectos ya borrados o
/// temporales no se vuelven a abrir).
const MAX_AGE_DAYS: u64 = 30;

/// Borra las cachés de `dir` que llevan más de [`MAX_AGE_DAYS`] sin escribirse.
fn prune(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let max_age = std::time::Duration::from_secs(MAX_AGE_DAYS * 24 * 60 * 60);
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let stale = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > max_age);
        if name.starts_with("clones-") && stale {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn user_cache_dir() -> Option<PathBuf> {
    let var = |name: &str| {
        env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        var("LOCALAPPDATA")
    } else {
        var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|home| home.join(".cache")))
    }
}

/// Tamaño y fecha de modificación (ns desde 1970) de un archivo.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Stamp {
    size: u64,
    mtime: u128,
}

impl Stamp {
    pub(super) fn of(path: &Path) -> Option<Self> {
        let meta = fs::metadata(path).ok()?;
        let mtime = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(Self {
            size: meta.len(),
            mtime: mtime.as_nanos(),
        })
    }
}

pub(super) struct Entry {
    pub stamp: Stamp,
    pub units: Vec<Unit>,
}

/// Las entradas guardadas para `root`, por ruta mostrada, y dónde se guardan. `None` si la caché no
/// está activa o su directorio cae dentro de `root`.
pub(super) struct Cache {
    file: PathBuf,
    version: String,
    pub entries: BTreeMap<String, Entry>,
}

impl Cache {
    pub(super) fn open(root: &Path) -> Option<Self> {
        let dir = DIR.get()?;
        let root = fs::canonicalize(root).ok()?;
        if inside(dir, &root) {
            return None;
        }
        let key = fnv1a(root.to_string_lossy().as_bytes());
        let file = dir.join(format!("clones-{key:016x}.txt"));
        let version = exe_version();
        let entries = fs::read_to_string(&file)
            .ok()
            .and_then(|text| parse(&text, &version))
            .unwrap_or_default();
        Some(Self {
            file,
            version,
            entries,
        })
    }

    /// Escribe `entries` de forma atómica (archivo temporal y renombrado).
    pub(super) fn save(&self, entries: &BTreeMap<String, Entry>) {
        let mut text = format!("{HEADER}\t{}\n", self.version);
        for (display, entry) in entries {
            if !storable(display) || entry.units.iter().any(|u| !storable(&u.name)) {
                continue;
            }
            let Stamp { size, mtime } = entry.stamp;
            text.push_str(&format!("F\t{size}\t{mtime}\t{display}\n"));
            for u in &entry.units {
                let (line, end, hash, exact) = (u.line, u.end_line, u.hash, u.exact);
                let flags =
                    u8::from(u.exported) | (u8::from(u.bound) << 1) | (u8::from(u.method) << 2);
                text.push_str(&format!(
                    "U\t{line}\t{end}\t{hash}\t{}\t{}\t{exact}\t{flags}\t{}\t{}\n",
                    u.shape, u.body, u.context, u.name
                ));
            }
        }
        let Some(dir) = self.file.parent() else {
            return;
        };
        let tmp = self
            .file
            .with_extension(format!("tmp{}", std::process::id()));
        let written = fs::create_dir_all(dir).and_then(|()| fs::write(&tmp, text));
        if written.and_then(|()| fs::rename(&tmp, &self.file)).is_err() {
            let _ = fs::remove_file(&tmp);
        }
        prune(dir);
    }
}

/// Si `dir` (exista o no) cae dentro de `root`, ya canonicalizada: se canonicaliza su ancestro más
/// cercano que exista, porque la caché aún puede no haberse creado.
pub(crate) fn inside(dir: &Path, root: &Path) -> bool {
    let absolute = env::current_dir().map_or_else(|_| dir.to_path_buf(), |cwd| cwd.join(dir));
    absolute
        .ancestors()
        .any(|ancestor| fs::canonicalize(ancestor).is_ok_and(|found| found.starts_with(root)))
}

fn storable(text: &str) -> bool {
    !text.contains(['\t', '\n', '\r'])
}

/// Identifica el ejecutable en curso por su tamaño y fecha: una compilación nueva invalida la caché.
fn exe_version() -> String {
    let stamp = env::current_exe().ok().and_then(|exe| Stamp::of(&exe));
    let stamp = stamp.map_or_else(String::new, |s| format!("{}-{}", s.size, s.mtime));
    format!("{}-{stamp}", env!("CARGO_PKG_VERSION"))
}

fn parse(text: &str, version: &str) -> Option<BTreeMap<String, Entry>> {
    let mut lines = text.lines();
    let (header, stored) = lines.next()?.split_once('\t')?;
    if header != HEADER || stored != version {
        return None;
    }
    let mut entries = BTreeMap::new();
    let mut current: Option<(String, Entry)> = None;
    for line in lines {
        let mut fields = line.split('\t');
        match fields.next()? {
            "F" => {
                let stamp = Stamp {
                    size: fields.next()?.parse().ok()?,
                    mtime: fields.next()?.parse().ok()?,
                };
                let display = fields.next()?.to_owned();
                let entry = Entry {
                    stamp,
                    units: Vec::new(),
                };
                if let Some((display, entry)) = current.replace((display, entry)) {
                    entries.insert(display, entry);
                }
            }
            "U" => current.as_mut()?.1.units.push(parse_unit(fields)?),
            _ => return None,
        }
    }
    if let Some((display, entry)) = current {
        entries.insert(display, entry);
    }
    Some(entries)
}

fn parse_unit<'a>(mut fields: impl Iterator<Item = &'a str>) -> Option<Unit> {
    let line = fields.next()?.parse().ok()?;
    let end_line = fields.next()?.parse().ok()?;
    let hash = fields.next()?.parse().ok()?;
    let shape = fields.next()?.parse().ok()?;
    let body = fields.next()?.parse().ok()?;
    let exact = fields.next()?.parse().ok()?;
    let flags: u8 = fields.next()?.parse().ok()?;
    let context = fields.next()?.parse().ok()?;
    Some(Unit {
        line,
        end_line,
        hash,
        shape,
        body,
        exact,
        name: fields.next()?.to_owned(),
        exported: flags & 1 != 0,
        bound: flags & 2 != 0,
        context,
        method: flags & 4 != 0,
    })
}
