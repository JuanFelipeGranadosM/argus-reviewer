//! Lo que la puerta vio editar en el turno: cada archivo con la raíz de su repositorio y el commit que
//! tenía esa raíz la primera vez.
//!
//! La puerta aplaza los imports al `Stop` ([`super::claude::DEFERRED_TO_STOP`]) y no ve lo que se
//! escribe con Bash. El `Stop` revisa esos archivos (y sus importadores) contra el commit con el que
//! empezó el turno, así que un commit del agente dentro del turno no deja nada sin revisar, y los
//! commits del usuario, un merge o un pull de archivos que el agente no editó no se le atribuyen.
//!
//! El estado se indexa solo por `session_id`: el agente puede cambiar de carpeta (`cd`) y el `cwd`
//! del `Stop` no es el de las ediciones. Vive en el temporal, nunca dentro del proyecto. Se borra
//! cuando el `Stop` deja terminar, al llegar un prompt nuevo (`UserPromptSubmit`: un turno que el
//! usuario interrumpió no llega a su `Stop`) y al empezar o reanudar la sesión.
//!
//! De cada repositorio se guarda también la huella de su `.argus.toml` al empezar el turno: si no
//! cambió, es la configuración del usuario con la que la puerta revisó todo el turno, y el `Stop` usa
//! la misma aunque no tenga commit.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::clones::fnv1a;
use crate::config::CONFIG_FILE;
use crate::git::Repo;

/// Horas tras las que se borra el estado de un turno que nunca llegó a cerrarse.
const MAX_AGE_HOURS: u64 = 48;

/// Un repositorio del turno, su commit al empezar (`None` si aún no tenía commits) y los archivos que
/// la puerta revisó en él.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Seen {
    pub root: PathBuf,
    pub base: Option<String>,
    pub files: Vec<PathBuf>,
    /// Huella del `.argus.toml` de `root` al empezar el turno ([`config_stamp`]); `None` si no se sabe.
    pub config: Option<u64>,
}

/// Huella del `.argus.toml` de `root`: la de un archivo vacío si no lo hay, que también es la
/// configuración por defecto.
pub(super) fn config_stamp(root: &Path) -> u64 {
    fnv1a(&fs::read(root.join(CONFIG_FILE)).unwrap_or_default())
}

/// Anota `file` (que la puerta revisa) en `root`, su raíz git, con el `HEAD` de la raíz si es la
/// primera vez que se ve en el turno.
pub(super) fn record(session: Option<&str>, root: &Path, file: &Path) {
    let Some(state) = state_file(session) else {
        return;
    };
    let mut seen = read(&state);
    let known = seen.iter().find(|s| s.root == root).map(|s| s.base.clone());
    let base = known.unwrap_or_else(|| Repo::discover(root).ok().and_then(|repo| repo.head()));
    match seen.iter_mut().find(|s| s.root == root) {
        Some(entry) if entry.files.iter().any(|f| f == file) => return,
        Some(entry) => entry.files.push(file.to_path_buf()),
        None => seen.push(Seen {
            root: root.to_path_buf(),
            base,
            files: vec![file.to_path_buf()],
            config: Some(config_stamp(root)),
        }),
    }
    if let Some(dir) = state.parent() {
        let _ = fs::create_dir_all(dir);
        prune(dir);
    }
    let text: String = seen
        .iter()
        .flat_map(|s| {
            let base = s.base.as_deref().unwrap_or("");
            let files = s
                .files
                .iter()
                .map(move |file| format!("{base}\t{}\t{}\n", s.root.display(), file.display()));
            let stamp = s
                .config
                .map(|stamp| format!("#{stamp:016x}\t{}\n", s.root.display()));
            files.chain(stamp)
        })
        .collect();
    let _ = fs::write(&state, text);
}

/// Los repositorios y archivos anotados en el turno de `session`.
pub(super) fn seen(session: Option<&str>) -> Vec<Seen> {
    state_file(session).map_or_else(Vec::new, |state| read(&state))
}

/// El turno termina (o empieza otro): el siguiente vuelve a anotar desde su primera edición.
pub(super) fn clear(session: Option<&str>) {
    if let Some(state) = state_file(session) {
        let _ = fs::remove_file(state);
    }
}

fn read(state: &Path) -> Vec<Seen> {
    let text = fs::read_to_string(state).unwrap_or_default();
    let mut seen: Vec<Seen> = Vec::new();
    for line in text.lines() {
        if let Some(stamp) = line.strip_prefix('#') {
            stamp_entry(&mut seen, stamp);
            continue;
        }
        let mut parts = line.splitn(3, '\t');
        let (Some(base), Some(root), Some(file)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let root = PathBuf::from(root);
        let file = PathBuf::from(file);
        match seen.iter_mut().find(|s| s.root == root) {
            Some(entry) => entry.files.push(file),
            None => seen.push(Seen {
                root,
                base: (!base.is_empty()).then(|| base.to_owned()),
                files: vec![file],
                config: None,
            }),
        }
    }
    seen
}

fn stamp_entry(seen: &mut [Seen], line: &str) {
    let Some((stamp, root)) = line.split_once('\t') else {
        return;
    };
    let root = Path::new(root);
    if let Some(entry) = seen.iter_mut().find(|s| s.root == root) {
        entry.config = u64::from_str_radix(stamp, 16).ok();
    }
}

/// Sin `session_id` no hay turno que seguir: el `Stop` revisa solo el repositorio de `cwd`.
fn state_file(session: Option<&str>) -> Option<PathBuf> {
    let session = session.filter(|s| !s.is_empty())?;
    let dir = env::temp_dir().join("argus").join("turns");
    Some(dir.join(format!("{:016x}", fnv1a(session.as_bytes()))))
}

fn prune(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let max_age = Duration::from_secs(MAX_AGE_HOURS * 60 * 60);
    for entry in entries.flatten() {
        let stale = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > max_age);
        if stale {
            let _ = fs::remove_file(entry.path());
        }
    }
}
