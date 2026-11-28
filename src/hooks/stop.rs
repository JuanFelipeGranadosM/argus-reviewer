//! El hook `Stop`: `argus diff` de los archivos que la puerta vio editar en el turno ([`turn`]), en
//! cada repositorio contra el commit que tenía cuando la puerta lo vio por primera vez (el árbol vacío
//! si aún no tenía commits). Sin `session_id` no hay turno que seguir: revisa lo que queda sin commit en
//! el repositorio de `cwd`. Pide seguir con `decision = "block"` si hay problemas bloqueantes nuevos.

use std::path::{Path, PathBuf};

use serde_json::json;

use super::config_guard;
use super::event::HookEvent;
use super::message::blocking_lines;
use super::turn::{self, Seen};
use super::{git_root, Response};
use crate::config::{Config, ConfigError, Gate, CONFIG_FILE};
use crate::gate::canonicalize_lenient;
use crate::git::Repo;
use crate::reporters::Report;
use crate::scan::{self, ScanError};

/// Lo que deja la revisión de un repositorio: motivos para no terminar y avisos para stderr.
#[derive(Default)]
struct Review {
    reasons: Vec<String>,
    warnings: Vec<String>,
}

pub(super) fn stop(event: &HookEvent) -> Response {
    let session = event.session_id.as_deref().filter(|s| !s.is_empty());
    if event.stop_hook_active {
        turn::clear(session);
        return Response::allow();
    }
    let targets = match session {
        Some(_) => turn::seen(session),
        None => git_root(&event.cwd())
            .into_iter()
            .map(uncommitted)
            .collect(),
    };
    let several = targets.len() > 1;
    let mut all = Review::default();
    for target in &targets {
        let review = review(target, session.is_some(), several);
        all.reasons.extend(review.reasons);
        all.warnings.extend(review.warnings);
    }
    let warning = (!all.warnings.is_empty()).then(|| {
        all.warnings.join(
            "
",
        )
    });
    if all.reasons.is_empty() {
        turn::clear(session);
        return Response {
            stdout: None,
            warning,
        };
    }
    let mut response = block(&all.reasons.join(
        "

",
    ));
    response.warning = warning;
    response
}

/// Sin turno: lo que queda sin commit en `root`.
fn uncommitted(root: PathBuf) -> Seen {
    let base = Repo::discover(&root).ok().and_then(|repo| repo.head());
    Seen {
        root,
        base,
        files: Vec::new(),
        config: None,
    }
}

/// Contra qué se compara un repositorio.
enum Against {
    Head,
    Commit(String),
    Empty(String),
}

impl Against {
    fn rev(&self) -> &str {
        match self {
            Self::Head => "HEAD",
            Self::Commit(rev) | Self::Empty(rev) => rev,
        }
    }
}

/// `argus diff` de un repositorio del turno (o, sin turno, de todo lo que queda sin commit).
fn review(target: &Seen, in_turn: bool, several: bool) -> Review {
    let root = canonicalize_lenient(&target.root);
    let repo = Repo::discover(&root).ok();
    let head = repo.as_ref().and_then(Repo::head);
    let against = match (&target.base, repo.as_ref()) {
        (Some(base), _) if head.as_deref() != Some(base.as_str()) => Against::Commit(base.clone()),
        (None, Some(repo)) => match repo.empty_tree() {
            Ok(tree) => Against::Empty(tree),
            Err(_) => Against::Head,
        },
        _ => Against::Head,
    };
    let unchanged = target.config == Some(turn::config_stamp(&root));
    let (config, warning) = match committed_config(&root, against.rev(), unchanged) {
        Ok(found) => found,
        Err(err) => return failure(&Gate::default(), &err),
    };
    let mut review = Review {
        reasons: Vec::new(),
        warnings: warning.into_iter().collect(),
    };
    if !config.gate.enabled {
        return review;
    }
    let found = run_diff(&root, &config, &against, in_turn.then_some(&target.files));
    let found = match found {
        Err(_) if !matches!(against, Against::Head) => run_diff(
            &root,
            &config,
            &Against::Head,
            in_turn.then_some(&target.files),
        )
        .map(|report| (report, Against::Head)),
        other => other.map(|report| (report, against)),
    };
    match found {
        Ok((report, against)) if report.has_blocking_issues() => {
            let place = several.then_some(root.as_path());
            let mut text = reason(&report, place, &against, in_turn);
            if let Some(warning) = review.warnings.first() {
                text.push_str(&format!("\n\n{}", warning.trim_start_matches("argus: ")));
            }
            review.reasons.push(text);
        }
        Ok(_) => {}
        Err(err) => {
            let failed = failure(&config.gate, &err);
            review.reasons.extend(failed.reasons);
            review.warnings.extend(failed.warnings);
        }
    }
    review
}

fn run_diff(
    root: &Path,
    config: &Config,
    against: &Against,
    files: Option<&Vec<PathBuf>>,
) -> Result<Report, ScanError> {
    let files = files.map(Vec::as_slice);
    match against {
        Against::Empty(_) => scan::diff_turn(root, config, None, files),
        _ => scan::diff_turn(root, config, Some(against.rev()), files),
    }
}

fn reason(report: &Report, place: Option<&Path>, against: &Against, in_turn: bool) -> String {
    let scope = if in_turn {
        "en los archivos editados en este turno"
    } else {
        "en los cambios sin commit"
    };
    let (what, reference) = match against {
        Against::Head => (format!("{scope} (argus diff contra HEAD)"), "HEAD".to_owned()),
        Against::Commit(base) => {
            let short = base.get(..10).unwrap_or(base);
            (
                format!("{scope}, también lo ya commiteado (argus diff contra {short}, el commit con el que empezó)"),
                "ese commit".to_owned(),
            )
        }
        Against::Empty(_) => (
            format!("{scope} (argus diff contra el árbol vacío: el repositorio no tenía commits al empezar)"),
            "el árbol vacío".to_owned(),
        ),
    };
    let place = place.map_or_else(String::new, |root| format!(" de {}", root.display()));
    let mut lines = vec![format!(
        "Argus encontró problemas bloqueantes nuevos{place} {what}:"
    )];
    lines.extend(blocking_lines(report, &[]));
    lines.push(format!(
        "Son nuevos o empeorados respecto a {reference}; los que ya existían y no empeoran ({}) no bloquean. Corrígelos antes de terminar.",
        report.summary.incremental.as_ref().map_or(0, |i| i.preexisting_issues)
    ));
    lines.join(
        "
",
    )
}

fn block(reason: &str) -> Response {
    Response::reply(&json!({ "decision": "block", "reason": reason }))
}

fn failure(gate: &Gate, err: &dyn std::fmt::Display) -> Review {
    let mut review = Review::default();
    if gate.fail_open {
        review.warnings.push(format!(
            "argus: no se pudieron revisar los cambios ({err}); se permite terminar (fail_open)"
        ));
    } else {
        review.reasons.push(format!(
            "Argus no pudo revisar los cambios: {err}. Con [gate] fail_open = false no se da el turno por terminado."
        ));
    }
    review
}

/// La configuración con la que revisa el `Stop`: la del árbol de trabajo si no cambió en el turno
/// (`unchanged`: la misma con la que revisó la puerta) o si no afloja la de `base` (o la de por
/// defecto si no hay ninguna en él). Si no es válida, o cambió en el turno y afloja, la de referencia,
/// con un aviso. Así no depende de lo que el agente haya escrito, o commiteado, en `.argus.toml`.
pub(super) fn committed_config(
    root: &Path,
    base: &str,
    unchanged: bool,
) -> Result<(Config, Option<String>), ConfigError> {
    if unchanged {
        if let Ok(working) = Config::discover(root, None) {
            return Ok((working, None));
        }
    }
    let committed = Repo::discover(root)
        .ok()
        .and_then(|repo| repo.read_all(base, &[CONFIG_FILE]).ok())
        .and_then(|mut texts| texts.remove(CONFIG_FILE));
    let reference = match committed {
        Some(text) => Config::parse(&text, &root.join(CONFIG_FILE))?,
        None => Config::default(),
    };
    let working = match Config::discover(root, None) {
        Ok(working) => working,
        Err(err) => {
            let warning = format!("argus: {err}; el Stop usa la configuración de {base}");
            return Ok((reference, Some(warning)));
        }
    };
    let loosened = config_guard::weakened(&reference, &working);
    if loosened.is_empty() {
        return Ok((working, None));
    }
    let warning = format!(
        "argus: el .argus.toml cambió en el turno y afloja la puerta ({}); el Stop usa la configuración de {base}",
        loosened.join("; ")
    );
    Ok((reference, Some(warning)))
}
