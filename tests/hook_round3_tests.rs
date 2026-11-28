//! Hooks de la ronda 5 de revisión (D19): el `Stop` revisa los repositorios que la puerta vio en el
//! turno frente al commit con el que empezaron, también si el agente hizo commit o si editó otro
//! repositorio, y fuera de git rige el `.argus.toml` del proyecto aunque haya un marcador más arriba.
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
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Una carpeta nueva; `loose` la crea fuera de todo repositorio (el de argus contiene `target/`).
fn folder(name: &str, loose: bool) -> PathBuf {
    let base = if loose {
        std::env::temp_dir()
    } else {
        PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
    };
    let root = base.join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn repo(root: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        write(root, path, text);
    }
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "base"]);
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

fn pre(session: &str, cwd: &Path, file: &Path, content: &str) -> String {
    let event = json!({
        "session_id": session,
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Write",
        "tool_input": { "file_path": file, "content": content },
    });
    hook("pre", cwd, &event)
}

fn stop(session: &str, cwd: &Path) -> String {
    let event = json!({ "session_id": session, "cwd": cwd, "hook_event_name": "Stop" });
    hook("stop", cwd, &event)
}

const HELPERS: &str = "export function other() {\n  return 1;\n}\n";
const BROKEN: &str =
    "import { missing } from './helpers.js';\nimport x from './nowhere.js';\nmissing(x);\n";

#[test]
fn imports_deferred_to_the_stop_are_checked_after_a_commit_in_the_turn() {
    let root = folder("r5_hook_commit", false);
    repo(&root, &[("helpers.js", HELPERS)]);
    let session = "r5-commit";
    let main = root.join("main.js");
    assert_eq!(pre(session, &root, &main, BROKEN), "");
    write(&root, "main.js", BROKEN);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "feat"]);
    let blocked = stop(session, &root);
    assert!(blocked.contains("\"block\""), "{blocked}");
    assert!(blocked.contains("ARGUS-IMPORT-002"), "{blocked}");
    assert!(blocked.contains("este turno"), "{blocked}");
    let event = json!({ "session_id": session, "cwd": root, "stop_hook_active": true });
    assert_eq!(hook("stop", &root, &event), "");
    assert_eq!(stop(session, &root), "");
}

#[test]
fn the_stop_checks_the_repositories_edited_outside_the_session_folder() {
    let workspace = folder("argus_r5_hook_workspace", true);
    let app = workspace.join("app");
    fs::create_dir_all(&app).unwrap();
    repo(&app, &[("helpers.js", HELPERS)]);
    let session = "r5-workspace";
    let main = app.join("main.js");
    assert_eq!(pre(session, &workspace, &main, BROKEN), "");
    write(&app, "main.js", BROKEN);
    let blocked = stop(session, &workspace);
    assert!(blocked.contains("ARGUS-IMPORT-002"), "{blocked}");
    assert_eq!(stop("r5-other-session", &workspace), "");
    let _ = fs::remove_dir_all(&workspace);
}

#[test]
fn outside_git_the_project_config_wins_over_a_loose_marker_above_it() {
    let outer = folder("argus_r5_hook_loose", true);
    write(&outer, "package.json", "{}");
    write(&outer, "app/pyproject.toml", "[project]\nname = 'app'\n");
    write(
        &outer,
        "app/.argus.toml",
        "[rules]\n\"ARGUS-BLOAT-002\" = \"off\"\n",
    );
    let lines: String = (0..92).map(|i| format!("    x{i} = {i}\n")).collect();
    let big = format!("def f():\n{lines}");
    let app = outer.join("app");
    let allowed = pre("r5-loose", &app, &app.join("big.py"), &big);
    assert_eq!(allowed, "");
    write(&outer, "lib/pyproject.toml", "[project]\nname = 'lib'\n");
    let denied = pre("r5-loose", &outer, &outer.join("lib/big.py"), &big);
    let _ = fs::remove_dir_all(&outer);
    assert!(denied.contains("ARGUS-BLOAT-002"), "{denied}");
}
