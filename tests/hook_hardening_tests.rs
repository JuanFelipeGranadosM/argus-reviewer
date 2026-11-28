//! Correcciones de la ronda de revisión de los hooks de Claude Code: ediciones sobre CRLF, entradas
//! patológicas, configuración que el agente no puede aflojar y raíces fuera de git.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

fn long_py(name: &str, lines: usize) -> String {
    let body: String = (0..lines).map(|i| format!("    total += {i}\n")).collect();
    format!("def {name}(a: int) -> int:\n    total = a\n{body}    return total\n")
}

fn tmp(name: &str) -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(name)
}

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
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn write(root: &Path, path: &str, text: &[u8]) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn fresh(root: &Path) {
    let _ = fs::remove_dir_all(root);
    fs::create_dir_all(root).unwrap();
}

fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = tmp(name);
    fresh(&root);
    git(&root, &["init", "-q", "-b", "main"]);
    for (path, text) in files {
        write(&root, path, text.as_bytes());
    }
    root
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Run {
    fn allowed(&self) -> bool {
        self.stdout.trim().is_empty()
    }

    fn reason(&self) -> String {
        let json: Value = serde_json::from_str(&self.stdout).unwrap();
        let pre = json["hookSpecificOutput"]["permissionDecisionReason"].as_str();
        pre.or_else(|| json["reason"].as_str())
            .unwrap_or_default()
            .to_owned()
    }
}

fn argus(args: &[&str], input: &str, cwd: &Path, env: &[(&str, &str)]) -> Run {
    let mut command = Command::new(env!("CARGO_BIN_EXE_argus"));
    command
        .args(args)
        .current_dir(cwd)
        .env("ARGUS_CACHE_DIR", "off")
        .env_remove("ARGUS_GATE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in env {
        command.env(key, value);
    }
    let mut child = command.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    Run {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

fn hook(event: &str, input: &Value, cwd: &Path) -> Run {
    let run = argus(&["hook", "claude", event], &input.to_string(), cwd, &[]);
    assert_eq!(
        run.code,
        Some(0),
        "un hook siempre sale con 0: {}",
        run.stderr
    );
    run
}

fn pre(cwd: &Path, tool: &str, input: Value) -> Value {
    json!({ "cwd": cwd, "hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": input })
}

#[test]
fn multiline_edits_on_crlf_files_are_checked() {
    let base = "def f(a):\r\n    return a\r\n\r\n\r\ndef g(b):\r\n    return b\r\n";
    let root = project("hh_crlf", &[("m.py", base)]);
    let new = format!("{}\n\ndef f2(a):\n    return a\n", long_py("f", 80));
    let edit = json!({ "file_path": "m.py", "old_string": "def f(a):\n    return a\n", "new_string": new });
    let run = hook("pre", &pre(&root, "Edit", edit), &root);
    assert!(run.reason().contains("ARGUS-BLOAT-002"), "{}", run.stdout);
    let edits =
        json!([{ "old_string": "def g(b):\n    return b\n", "new_string": long_py("g", 80) }]);
    let multi = json!({ "file_path": "m.py", "edits": edits });
    let run = hook("pre", &pre(&root, "MultiEdit", multi), &root);
    assert!(run.reason().contains("ARGUS-BLOAT-002"), "{}", run.stdout);
}

#[test]
fn an_edit_that_cannot_be_rebuilt_is_reported() {
    let root = project("hh_unbuilt", &[("m.py", "x = 1\n")]);
    let edit = json!({ "file_path": "m.py", "old_string": "no aparece", "new_string": "y" });
    let run = hook("pre", &pre(&root, "Edit", edit), &root);
    assert!(run.allowed());
    assert!(
        run.stderr.contains("no se pudo reconstruir"),
        "{}",
        run.stderr
    );
}

#[test]
fn deep_nesting_does_not_crash_the_process() {
    let root = project("hh_deep", &[]);
    let depth = 5_000;
    let js = format!(
        "export const x = {}{};\n",
        "[\n".repeat(depth),
        "]\n".repeat(depth)
    );
    let ts = format!(
        "export type T = {}number{};\n",
        "Array<\n".repeat(depth),
        ">\n".repeat(depth)
    );
    let py = format!("x = {}{}", "[\n".repeat(depth), "]\n".repeat(depth));
    for (path, content) in [("a.js", &js), ("b.ts", &ts), ("c.py", &py)] {
        hook(
            "pre",
            &pre(
                &root,
                "Write",
                json!({ "file_path": path, "content": content }),
            ),
            &root,
        );
        write(&root, path, content.as_bytes());
    }
    let run = argus(&["scan", "."], "", &root, &[]);
    assert!(
        matches!(run.code, Some(0 | 1)),
        "{:?} {}",
        run.code,
        run.stderr
    );
}

#[test]
fn the_agent_cannot_loosen_the_gate_configuration() {
    let root = project("hh_config", &[]);
    for text in [
        "[gate]\nenabled = false\n",
        "[general]\nexclude = [\"src\"]\n",
        "[budgets]\nmax_function_lines = 100000\n",
        "[rules]\n\"ARGUS-BLOAT-002\" = \"off\"\n",
        "[general\n",
    ] {
        let write = json!({ "file_path": ".argus.toml", "content": text });
        let run = hook("pre", &pre(&root, "Write", write), &root);
        assert!(!run.allowed(), "{text}");
    }
    let stricter =
        json!({ "file_path": ".argus.toml", "content": "[budgets]\nmax_function_lines = 40\n" });
    assert!(hook("pre", &pre(&root, "Write", stricter), &root).allowed());
}

#[test]
fn stop_uses_the_committed_configuration() {
    let root = project("hh_stop_head", &[("app.py", "x = 1\n")]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "base"]);
    write(&root, ".argus.toml", b"[gate]\nenabled = false\n");
    write(&root, "nuevo.py", long_py("larga", 80).as_bytes());
    let run = hook(
        "stop",
        &json!({ "cwd": root, "hook_event_name": "Stop" }),
        &root,
    );
    assert!(run.reason().contains("ARGUS-BLOAT-002"), "{}", run.stdout);
}

#[test]
fn stop_reviews_a_repository_without_commits() {
    let root = project("hh_unborn", &[("m.py", &long_py("larga", 80))]);
    let run = hook(
        "stop",
        &json!({ "cwd": root, "hook_event_name": "Stop" }),
        &root,
    );
    assert!(
        run.reason().contains("ARGUS-BLOAT-002"),
        "{} {}",
        run.stdout,
        run.stderr
    );
}

#[test]
fn malformed_events_respect_fail_open_and_odd_types_are_tolerated() {
    let root = project(
        "hh_event",
        &[(".argus.toml", "[gate]\nfail_open = false\n")],
    );
    let run = argus(
        &["hook", "claude", "pre"],
        "{\"tool_name\":\"Write\",",
        &root,
        &[],
    );
    assert!(run.stdout.contains("deny"), "{}", run.stdout);
    let odd = json!({
        "cwd": root, "tool_name": "Write", "stop_hook_active": null,
        "tool_input": { "file_path": "n.py", "content": long_py("larga", 80), "replace_all": "yes" },
    });
    assert!(hook("pre", &odd, &root)
        .reason()
        .contains("ARGUS-BLOAT-002"));
}

#[test]
fn a_write_over_a_non_utf8_file_is_checked() {
    let root = project("hh_latin1", &[]);
    write(&root, "lat.py", b"# a\xf1o\nx = 1\n");
    let input = json!({ "file_path": "lat.py", "content": long_py("larga", 80) });
    assert!(hook("pre", &pre(&root, "Write", input), &root)
        .reason()
        .contains("ARGUS-BLOAT-002"));
}

#[test]
fn a_relative_cache_dir_is_ignored() {
    let root = project("hh_cache_rel", &[]);
    let input = json!({ "file_path": "n.py", "content": "x = 1\n" });
    let event = pre(&root, "Write", input).to_string();
    let run = argus(
        &["hook", "claude", "pre"],
        &event,
        &root,
        &[("ARGUS_CACHE_DIR", "argus-cache")],
    );
    assert_eq!(run.code, Some(0));
    assert!(!root.join("argus-cache").exists());
}

#[test]
fn old_cache_files_are_pruned() {
    let root = project("hh_prune", &[("m.py", "x = 1\n")]);
    let cache = tmp("hh_prune_cache");
    fresh(&cache);
    let old = cache.join("clones-0000000000000000.txt");
    fs::write(&old, "argus-clones 2\tx\n").unwrap();
    let file = fs::File::options().write(true).open(&old).unwrap();
    let past = std::time::SystemTime::now() - std::time::Duration::from_secs(60 * 24 * 60 * 60);
    file.set_modified(past).unwrap();
    drop(file);
    let cache_dir = cache.to_str().unwrap();
    let run = argus(
        &["check", "m.py", "--root", "."],
        "x = 2\n",
        &root,
        &[("ARGUS_CACHE_DIR", cache_dir)],
    );
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(!old.exists());
}

#[test]
fn session_rules_match_what_the_gate_does() {
    let root = project("hh_session", &[("app.py", "x = 1\n")]);
    let run = hook(
        "session",
        &json!({ "cwd": root, "hook_event_name": "SessionStart" }),
        &root,
    );
    let json: Value = serde_json::from_str(&run.stdout).unwrap();
    let context = json["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(context.contains("al terminar el turno"), "{context}");
    assert!(!context.contains("--max-lines"), "{context}");
}

#[test]
fn outside_git_the_roots_are_bounded() {
    let outside = std::env::temp_dir().join("argus-hh-fuera-de-git");
    fresh(&outside);
    let session = hook(
        "session",
        &json!({ "cwd": outside, "hook_event_name": "SessionStart" }),
        &outside,
    );
    assert!(session.stderr.is_empty(), "{}", session.stderr);
    let input = json!({ "file_path": "nuevo.py", "content": long_py("larga", 80) });
    let run = hook("pre", &pre(&outside, "Write", input), &outside);
    assert!(run.reason().contains("ARGUS-BLOAT-002"), "{}", run.stdout);
    let _ = fs::remove_dir_all(&outside);
}

#[test]
fn a_misconfigured_hook_never_exits_with_two() {
    let root = tmp("hh_bogus");
    fresh(&root);
    let run = argus(&["hook", "claude", "bogus"], "{}", &root, &[]);
    assert_eq!(run.code, Some(0));
    assert!(
        run.stderr.contains("hook mal configurado"),
        "{}",
        run.stderr
    );
}

#[test]
fn a_closed_stdout_does_not_panic() {
    let root = project("hh_pipe", &[]);
    for i in 0..40 {
        write(&root, &format!("m{i}.py"), long_py("larga", 80).as_bytes());
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_argus"))
        .args(["scan", ".", "--format", "agent"])
        .current_dir(&root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();
    assert_ne!(
        output.status.code(),
        Some(101),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(windows)]
#[test]
fn an_unreadable_folder_does_not_switch_the_gate_off() {
    let root = project("hh_unreadable", &[("datos/x.py", "x = 1\n")]);
    let user = std::env::var("USERNAME").unwrap();
    let folder = root.join("datos");
    let icacls = |args: &[&str]| {
        Command::new("icacls")
            .arg(&folder)
            .args(args)
            .output()
            .unwrap()
    };
    let denied = icacls(&["/deny", &format!("{user}:(OI)(CI)(RD)")]);
    let input = json!({ "file_path": "m.py", "content": long_py("larga", 80) });
    let run = hook("pre", &pre(&root, "Write", input), &root);
    icacls(&["/remove:d", &user]);
    if denied.status.success() {
        assert!(
            run.reason().contains("ARGUS-BLOAT-002"),
            "{} {}",
            run.stdout,
            run.stderr
        );
    }
}
