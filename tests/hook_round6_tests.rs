//! Hooks de la ronda 6 de revisión (D19): el estado del turno se indexa solo por `session_id`, el
//! `Stop` revisa solo los archivos que la puerta vio editar (y sus importadores) frente al commit con
//! el que empezó el turno, o frente al árbol vacío si no había commits, con el alcance de la puerta, y
//! un prompt nuevo (`UserPromptSubmit`) descarta el estado de un turno interrumpido.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args([
            "-c",
            "user.name=argus",
            "-c",
            "user.email=argus@example.invalid",
        ])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .current_dir(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn folder(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn repo(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = folder(name);
    for (path, text) in files {
        write(&root, path, text);
    }
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "base"]);
    root
}

fn commit(root: &Path, message: &str) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", message]);
}

fn hook(event: &str, cwd: &Path, input: &Value) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_argus"))
        .args(["hook", "claude", event])
        .current_dir(cwd)
        .env("ARGUS_CACHE_DIR", "off")
        .env_remove("ARGUS_GATE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.to_string().as_bytes()).unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Un `Write` de `path` (relativo a `root`) que la puerta deja pasar y que se aplica.
fn edit(session: &str, root: &Path, path: &str, content: &str) {
    let event = json!({
        "session_id": session,
        "cwd": root,
        "hook_event_name": "PreToolUse",
        "tool_name": "Write",
        "tool_input": { "file_path": root.join(path), "content": content },
    });
    assert_eq!(hook("pre", root, &event), "", "{path}");
    write(root, path, content);
}

fn stop(session: &str, cwd: &Path) -> String {
    let event = json!({ "session_id": session, "cwd": cwd, "hook_event_name": "Stop" });
    hook("stop", cwd, &event)
}

fn prompt(session: &str, cwd: &Path) -> String {
    let event = json!({ "session_id": session, "cwd": cwd, "hook_event_name": "UserPromptSubmit", "prompt": "sigue" });
    hook("prompt", cwd, &event)
}

const HELPERS: &str = "export function other() {\n  return 1;\n}\n";
const BROKEN: &str = "import { missing } from './helpers.js';\nmissing();\n";
const CLEAN: &str = "def b() -> int:\n    return 3\n";
const BROKEN_PY: &str = "from .noexiste import algo\n\nvalor = algo\n";

fn legacy() -> String {
    let body: String = (0..80).map(|i| format!("    x += {i}\n")).collect();
    format!("def legado(x):\n{body}    return eval(x)\n")
}

#[test]
fn the_stop_does_not_blame_the_agent_for_commits_of_the_user_between_turns() {
    let root = repo(
        "r6_hook_interrupt",
        &[("a.py", "def a() -> int:\n    return 1\n")],
    );
    let session = &format!("r6-interrupt-{}", std::process::id());
    edit(session, &root, "a.py", "def a() -> int:\n    return 2\n");
    write(&root, "user.py", &legacy());
    commit(&root, "user work");
    assert_eq!(prompt(session, &root), "");
    edit(session, &root, "b.py", CLEAN);
    assert_eq!(stop(session, &root), "");
}

#[test]
fn a_new_prompt_discards_the_state_of_an_interrupted_turn() {
    let root = repo("r6_hook_prompt", &[("helpers.js", HELPERS)]);
    let session = &format!("r6-prompt-{}", std::process::id());
    edit(session, &root, "main.js", BROKEN);
    commit(&root, "feat");
    let kept = stop(session, &root);
    assert!(kept.contains("ARGUS-IMPORT-002"), "{kept}");
    assert_eq!(prompt(session, &root), "");
    edit(session, &root, "b.py", CLEAN);
    assert_eq!(stop(session, &root), "");
}

#[test]
fn a_merge_inside_the_turn_is_not_blamed_on_the_agent() {
    let root = repo(
        "r6_hook_merge",
        &[("app/a.py", "def a() -> int:\n    return 1\n")],
    );
    git(&root, &["checkout", "-qb", "otra"]);
    write(&root, "app/ajeno.py", &legacy());
    commit(&root, "ajeno");
    git(&root, &["checkout", "-q", "main"]);
    let session = &format!("r6-merge-{}", std::process::id());
    edit(session, &root, "app/b.py", CLEAN);
    commit(&root, "agente");
    git(&root, &["merge", "-q", "--no-edit", "otra"]);
    assert_eq!(stop(session, &root), "");
}

#[test]
fn the_stop_finds_the_turn_after_the_agent_changes_folder() {
    let root = repo("r6_hook_cd", &[("web/helpers.js", HELPERS)]);
    let session = &format!("r6-cd-{}", std::process::id());
    edit(session, &root, "web/main.js", BROKEN);
    commit(&root, "feat");
    let blocked = stop(session, &root.join("web"));
    assert!(blocked.contains("ARGUS-IMPORT-002"), "{blocked}");
    assert!(blocked.contains("el commit con el que empezó"), "{blocked}");
}

#[test]
fn deferred_imports_are_checked_in_hidden_and_build_folders() {
    let root = repo("r6_hook_scope", &[("README.md", "x\n")]);
    let session = &format!("r6-scope-{}", std::process::id());
    edit(session, &root, ".github/scripts/release.py", BROKEN_PY);
    edit(session, &root, "src/build/run.py", BROKEN_PY);
    let blocked = stop(session, &root);
    assert!(blocked.contains(".github/scripts/release.py"), "{blocked}");
    assert!(blocked.contains("src/build/run.py"), "{blocked}");
}

#[test]
fn without_commits_at_the_start_the_stop_compares_with_the_empty_tree() {
    let root = folder("r6_hook_empty");
    git(&root, &["init", "-q", "-b", "main"]);
    let session = &format!("r6-empty-{}", std::process::id());
    edit(session, &root, "app/__init__.py", "");
    edit(session, &root, "app/mal.py", BROKEN_PY);
    commit(&root, "inicial");
    let blocked = stop(session, &root);
    assert!(blocked.contains("ARGUS-IMPORT-001"), "{blocked}");
    assert!(blocked.contains("árbol vacío"), "{blocked}");
}

fn long_ts(lines: usize) -> String {
    let body: String = (0..lines).map(|i| format!("  total += {i};\n")).collect();
    format!("export function larga() {{\n  let total = 0;\n{body}  return total;\n}}\n")
}

#[test]
fn the_stop_uses_the_uncommitted_config_the_gate_used_all_turn() {
    let root = repo("r6_hook_config", &[("a.ts", HELPERS)]);
    write(&root, ".argus.toml", "[budgets]\nmax_function_lines = 80\n");
    let session = &format!("r6-config-{}", std::process::id());
    edit(session, &root, "larga.ts", &long_ts(70));
    assert_eq!(stop(session, &root), "");
}

#[test]
fn a_config_loosened_during_the_turn_is_not_used_by_the_stop() {
    let root = repo("r6_hook_config_turn", &[("a.ts", HELPERS)]);
    let session = &format!("r6-config-turn-{}", std::process::id());
    edit(
        session,
        &root,
        "a.ts",
        "export function other() {\n  return 2;\n}\n",
    );
    write(&root, ".argus.toml", "[budgets]\nmax_function_lines = 80\n");
    edit(session, &root, "larga.ts", &long_ts(70));
    let out = stop(session, &root);
    assert!(out.contains("ARGUS-BLOAT-002"), "{out}");
    assert!(out.contains("cambió en el turno"), "{out}");
}
