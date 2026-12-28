//! Los hooks de Claude Code. Formato de respuesta: `PreToolUse` deniega con
//! `hookSpecificOutput.permissionDecision = "deny"`, `Stop` pide seguir con `decision = "block"` y
//! `SessionStart` añade `hookSpecificOutput.additionalContext`. `UserPromptSubmit` no responde: solo
//! empieza un turno nuevo ([`turn`]). `PostToolUse` tampoco: formatea el archivo escrito ([`format`]).
//! Sin salida, Claude Code sigue igual.

use std::path::Path;

use serde_json::json;

use super::config_guard;
use super::event::{read_current, HookEvent};
use super::format;
use super::message::blocking_lines;
use super::{
    git_root, inside_git_dir, is_config_file, loose_root, marked_root, stop, switched_off, turn,
    Response, LOOSE_MAX_FILES,
};
use crate::arena::Language;
use crate::config::{Config, Gate};
use crate::context::{context, render_human};
use crate::gate::{self, Proposal, Verdict};
use crate::reporters::Diagnostic;

/// Líneas máximas del mapa de contexto que se inyecta al empezar la sesión.
pub const SESSION_MAP_LINES: usize = 40;

const SESSION_RULES: [&str; 3] = [
    "Argus revisa cada Write/Edit/MultiEdit antes de escribirlo: deniega la edición que introduce o empeora un problema bloqueante (presupuestos de archivo y función, código duplicado, errores de sintaxis...) y responde con la corrección «Haz:». Lo que el archivo ya tenía no bloquea. Los imports rotos no se revisan en cada escritura sino al terminar el turno (en un repositorio git), con todos los archivos ya escritos.",
    "Antes de crear una función, busca en las auxiliares exportadas del mapa y reutiliza la que exista: copiar el cuerpo de otra función se deniega (ARGUS-DUP-001).",
    "Escribe código que una persona pueda leer en voz alta y explicar a otra: funciones con un nombre que diga qué hacen y una sola tarea; un paso por línea, con variables intermedias que nombren cada resultado; salidas tempranas en lugar de `if` anidados; nada de ternarios dentro de otros, varias sentencias en una línea ni cadenas de callbacks comprimidas. Comenta solo el porqué, nunca lo que la línea ya dice ni cómo era antes el código: eso va en el mensaje del commit.",
];

/// Reglas entre archivos que la puerta no aplica edición a edición: el agente suele escribir el
/// importador antes que el módulo nuevo, y el `Stop` las revisa con todo ya escrito.
pub const DEFERRED_TO_STOP: &[&str] = &["ARGUS-IMPORT-001", "ARGUS-IMPORT-002"];

/// Pista de la CLI en el mapa humano: el agente no ejecuta `argus contexto`.
const CLI_HINT: &str = "; amplía con --max-lines";

const DUPLICATE: &str = "ARGUS-DUP-001 ";

const GIT_MARKER: &str = "Argus no deja escribir un `.git` ni nada dentro de uno con Write/Edit: un marcador de repositorio cambia la raíz del proyecto y, con ella, la configuración y el índice de clones. Usa los comandos de git.";

const LOOSE_MOVE_HINT: &str = "Fuera de un repositorio git no hay último commit con el que comparar: una función que se mueve a otro archivo con excesos de longitud, parámetros o complejidad cuenta como nueva. Acórtala antes de moverla.";

/// Reglas por función cuyos excesos un movimiento conserva.
const MOVABLE: [&str; 3] = ["ARGUS-BLOAT-002 ", "ARGUS-BLOAT-003 ", "ARGUS-BLOAT-004 "];

const STREAM: &str = "Argus no deja escribir flujos alternativos NTFS (`archivo:flujo`) con Write/Edit: escribe el archivo con su nombre normal.";

const MOVE_HINT: &str = "Si estás moviendo la función a este archivo, bórrala primero del original y vuelve a escribir esta: los problemas que ya tenía en el último commit (longitud, parámetros, complejidad, `eval`, capturas vacías, `any`) no bloquean mientras no empeoren; uno que no tenía, sí.";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    /// `PreToolUse` con matcher `Write|Edit|MultiEdit`.
    Pre,
    Stop,
    SessionStart,
    /// Un prompt nuevo del usuario: el turno anterior, aunque se interrumpiera, ya terminó.
    UserPromptSubmit,
    /// `PostToolUse` con matcher `Write|Edit|MultiEdit`: el formateador del proyecto.
    PostToolUse,
}

/// Responde al evento JSON `input` de Claude Code.
pub fn run(event: Event, input: &str) -> Response {
    if switched_off() {
        return Response::allow();
    }
    let parsed = match HookEvent::parse(input) {
        Ok(parsed) => parsed,
        Err(err) => return invalid_event(event, &err),
    };
    match event {
        Event::Pre => pre(&parsed),
        Event::Stop => stop::stop(&parsed),
        Event::SessionStart => session(&parsed),
        Event::UserPromptSubmit => {
            turn::clear(parsed.session_id.as_deref());
            Response::allow()
        }
        Event::PostToolUse => format::format(&parsed),
    }
}

/// Un evento ilegible se permite con un aviso, salvo un `PreToolUse` con `fail_open = false` en el
/// proyecto de la carpeta del proceso.
fn invalid_event(event: Event, err: &dyn std::fmt::Display) -> Response {
    let reason = format!("evento de hook no válido: {err}");
    let gate = std::env::current_dir()
        .ok()
        .and_then(|dir| Config::discover(&git_root(&dir).unwrap_or(dir), None).ok())
        .map(|config| config.gate)
        .unwrap_or_default();
    if event == Event::Pre && !gate.fail_open {
        return pre_failure(&gate, &reason);
    }
    Response::warn(format!("argus: {reason}"))
}

fn pre(event: &HookEvent) -> Response {
    let Some(target) = event.target() else {
        return Response::allow();
    };
    let Some(target) = gate::main_stream(&target).map(|t| gate::canonicalize_lenient(&t)) else {
        return deny(STREAM);
    };
    let (root, in_git) = match git_root(&target) {
        Some(root) => (root, true),
        None => (loose_root(&target), false),
    };
    let config = match Config::discover(&root, None) {
        Ok(config) => config,
        Err(err) => return pre_failure(&Gate::default(), &err),
    };
    if !config.gate.enabled {
        return Response::allow();
    }
    if inside_git_dir(&target) {
        return deny(GIT_MARKER);
    }
    if in_git {
        turn::record(event.session_id.as_deref(), &root, &target);
    }
    let is_config = is_config_file(&target, &root, !in_git);
    if Language::from_path(&target).is_none() && !is_config {
        return Response::allow();
    }
    let current = if event.replaces_whole_file() {
        String::new()
    } else {
        match read_current(&target) {
            Ok(current) => current,
            Err(err) => return pre_failure(&config.gate, &err),
        }
    };
    let proposed = match event.proposed(&current) {
        None => return Response::allow(),
        Some(Ok(proposed)) => proposed,
        Some(Err(err)) => {
            let reason =
                format!("no se pudo reconstruir la edición sobre el archivo actual: {err}");
            return pre_failure(&config.gate, &reason);
        }
    };
    if is_config {
        return config_guard::denial(&config, &proposed, &target)
            .map_or_else(Response::allow, |reason| deny(&reason));
    }
    let proposal = Proposal {
        path: &target,
        content: &proposed,
    };
    let limit = (!in_git).then_some(LOOSE_MAX_FILES);
    match gate::check_limited(&root, &config, &proposal, limit) {
        Ok(verdict) => verdict_response(&verdict, in_git),
        Err(err) => pre_failure(&config.gate, &err),
    }
}

/// Deniega si queda algún problema bloqueante que no se aplace al `Stop`.
fn verdict_response(verdict: &Verdict, in_git: bool) -> Response {
    let mut lines = blocking_lines(&verdict.report, DEFERRED_TO_STOP);
    if lines.is_empty() {
        return Response::allow();
    }
    let starts = |prefixes: &[&str]| {
        lines
            .iter()
            .any(|line| prefixes.iter().any(|p| line.starts_with(p)))
    };
    if in_git && starts(&[DUPLICATE]) && verdict.report.diagnostics.iter().any(cites_other_file) {
        lines.push(MOVE_HINT.to_owned());
    } else if !in_git && starts(&MOVABLE) {
        lines.push(LOOSE_MOVE_HINT.to_owned());
    }
    lines.push(format!(
        "Estos problemas los introduce o empeora esta edición; los que el archivo ya tenía y no empeoran ({}) no bloquean. Corrígelos y vuelve a escribir.",
        verdict.preexisting
    ));
    deny(&lines.join(
        "
",
    ))
}

/// Un ARGUS-DUP-001 cuyo original («igual que `f` en ruta:línea») está en otro archivo: solo entonces
/// la copia puede ser una función a medio mover.
fn cites_other_file(diagnostic: &Diagnostic) -> bool {
    diagnostic.id == DUPLICATE.trim_end()
        && diagnostic
            .message
            .match_indices("` en ")
            .filter_map(|(at, marker)| diagnostic.message.get(at + marker.len()..))
            .filter_map(|rest| rest.split_once(':').map(|(file, _)| file))
            .any(|file| file != diagnostic.file)
}

fn deny(reason: &str) -> Response {
    Response::reply(&json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }
    }))
}

fn pre_failure(gate: &Gate, err: &dyn std::fmt::Display) -> Response {
    if gate.fail_open {
        Response::warn(format!(
            "argus: no se pudo evaluar la edición ({err}); se permite (fail_open)"
        ))
    } else {
        deny(&format!(
            "Argus no pudo evaluar la edición: {err}. Con [gate] fail_open = false se deniega."
        ))
    }
}

/// Empezar, reanudar o limpiar la sesión cierra cualquier turno anterior; compactarla no, porque
/// puede ocurrir a mitad de un turno.
fn session(event: &HookEvent) -> Response {
    if event.source.as_deref() != Some("compact") {
        turn::clear(event.session_id.as_deref());
    }
    let cwd = event.cwd();
    let root = git_root(&cwd).or_else(|| marked_root(&cwd));
    let config = match Config::discover(root.as_deref().unwrap_or(&cwd), None) {
        Ok(config) => config,
        Err(err) => return Response::warn(format!("argus: {err}")),
    };
    if !config.gate.enabled {
        return Response::allow();
    }
    let (map, warning) = match root.map(|root| session_map(&root, &config)) {
        None => (Vec::new(), None),
        Some(Ok(map)) => (map, None),
        Some(Err(err)) => (
            Vec::new(),
            Some(format!("argus: sin mapa de contexto: {err}")),
        ),
    };
    let mut lines = map;
    lines.extend(SESSION_RULES.iter().map(|rule| (*rule).to_owned()));
    let mut response = Response::reply(&json!({
        "hookSpecificOutput": {
            "hookEventName": "SessionStart",
            "additionalContext": lines.join("\n"),
        }
    }));
    response.warning = warning;
    response
}

fn session_map(root: &Path, config: &Config) -> Result<Vec<String>, crate::context::ContextError> {
    let map = context(root, root, config, SESSION_MAP_LINES)?;
    Ok(render_human(&map)
        .lines()
        .take(SESSION_MAP_LINES)
        .map(|line| line.replace(CLI_HINT, ""))
        .collect())
}
