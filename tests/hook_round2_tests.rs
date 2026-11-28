//! Correcciones de la ronda 2 de revisión de los hooks: marcadores de git, nombres que Windows
//! normaliza, funciones movidas entre archivos e importadores que un cambio rompe sin tocarlos.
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

fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    for (path, text) in files {
        write(&root, path, text);
    }
    root
}

fn commit(root: &Path) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "base"]);
}

fn hook(event: &str, input: &Value, cwd: &Path) -> String {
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
    let text = input.to_string();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn write_event(root: &Path, file: &Path, content: &str) -> Value {
    json!({
        "cwd": root,
        "hook_event_name": "PreToolUse",
        "tool_name": "Write",
        "tool_input": { "file_path": file, "content": content },
    })
}

fn pre(root: &Path, file: &str, content: &str) -> String {
    hook("pre", &write_event(root, &root.join(file), content), root)
}

fn stop(root: &Path) -> String {
    hook(
        "stop",
        &json!({ "cwd": root, "hook_event_name": "Stop" }),
        root,
    )
}

#[test]
fn git_markers_cannot_be_written_and_a_fake_one_is_not_a_root() {
    let config = "[budgets]\nmax_function_lines = 30\n";
    let root = project(
        "h2_git",
        &[(".argus.toml", config), ("pkg/a.py", "x = 1\n")],
    );
    commit(&root);
    assert!(pre(&root, "pkg/.git", "gitdir: nada\n").contains("deny"));
    assert!(pre(&root, ".git/hooks/pre-commit", "exit 0\n").contains("deny"));
    write(&root, "pkg/.git", "gitdir: nada\n");
    let out = pre(&root, "pkg/a.py", &long_py("f", 40));
    assert!(out.contains("presupuesto es 30"), "{out}");
}

#[cfg(windows)]
#[test]
fn windows_spellings_of_a_file_are_the_file() {
    let root = project("h2_spelling", &[("a.py", "x = 1\n")]);
    let off = "[gate]\nenabled = false\n";
    assert!(pre(&root, ".ARGUS.TOML", off).contains("deny"));
    assert!(pre(&root, ".argus.toml.", off).contains("deny"));
    for name in ["nuevo.py.", "nuevo2.py "] {
        let out = pre(&root, name, &long_py("f", 80));
        assert!(out.contains("ARGUS-BLOAT-002"), "{name}: {out}");
    }
}

#[test]
fn moving_a_long_function_after_deleting_it_from_the_original_is_allowed() {
    let original = format!("import os\n\n\n{}", long_py("procesar", 90));
    let root = project("h2_move", &[("svc.py", &original)]);
    commit(&root);
    let moved = long_py("procesar", 90);
    let out = pre(&root, "pedidos.py", &moved);
    assert!(out.contains("ARGUS-DUP-001"), "{out}");
    write(&root, "svc.py", "import os\nfrom pedidos import procesar\n");
    assert_eq!(pre(&root, "pedidos.py", &moved), "");
    assert!(!pre(&root, "otro.py", &long_py("nueva", 95)).is_empty());
}

#[test]
fn the_stop_checks_importers_of_changed_and_deleted_modules() {
    let root = project(
        "h2_importers",
        &[
            ("src/util.ts", "export const uno = 1;\n"),
            (
                "src/b.ts",
                "import { uno } from './util';\n\nexport const dos = uno + 1;\n",
            ),
            ("src/viejo.ts", "export const tres = 3;\n"),
            (
                "src/c.ts",
                "import { tres } from './viejo';\n\nexport const cuatro = tres + 1;\n",
            ),
            (
                "src/d.ts",
                "import { nada } from './util';\n\nexport const cinco = nada;\n",
            ),
        ],
    );
    commit(&root);
    assert_eq!(stop(&root), "");
    write(&root, "src/util.ts", "export const unoNuevo = 1;\n");
    let out = stop(&root);
    assert!(out.contains("src/b.ts:1"), "{out}");
    assert!(!out.contains("src/d.ts"), "{out}");
    git(&root, &["checkout", "--", "src/util.ts"]);
    fs::remove_file(root.join("src/viejo.ts")).unwrap();
    let out = stop(&root);
    assert!(out.contains("ARGUS-IMPORT-001 src/c.ts:1"), "{out}");
}
