//! `[[overrides]]`: presupuestos y niveles de regla por ruta, en `scan` y en la puerta, y protegidos
//! frente al agente como el resto de `.argus.toml`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use argus_reviewer::config::Config;
use argus_reviewer::gate::{check, Proposal};
use serde_json::json;

const CONFIG: &str = "[[overrides]]
paths = [\"tests\", \"*.test.ts\"]
budgets = { max_function_lines = 120 }
rules = { \"ARGUS-DUP-001\" = \"off\" }
";

const SUMA: &str = "export function sumaPonderada(xs: number[], ws: number[]): number {
  let total = 0;
  let peso = 0;
  for (let i = 0; i < xs.length; i++) {
    total += xs[i] * ws[i];
    peso += ws[i];
  }
  return peso === 0 ? 0 : total / peso;
}
";

fn long_function(name: &str, lines: usize) -> String {
    let body: String = (0..lines).map(|i| format!("  total += {i};\n")).collect();
    format!("export function {name}() {{\n  let total = 0;\n{body}  return total;\n}}\n")
}

fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    for (path, text) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    root
}

fn blocked(root: &Path, path: &str, content: &str) -> Vec<&'static str> {
    let config = Config::discover(root, None).unwrap();
    let proposal = Proposal {
        path: Path::new(path),
        content,
    };
    let verdict = check(root, &config, &proposal).unwrap();
    verdict
        .report
        .diagnostics
        .iter()
        .filter(|d| d.severity == argus_reviewer::reporters::Severity::Error)
        .map(|d| d.id)
        .collect()
}

#[test]
fn an_override_relaxes_budgets_only_on_its_paths() {
    let root = project("ovr_budgets", &[(".argus.toml", CONFIG)]);
    let long = long_function("larga", 90);
    assert!(blocked(&root, "tests/flujo.ts", &long).is_empty());
    assert!(blocked(&root, "src/flujo.test.ts", &long).is_empty());
    assert_eq!(blocked(&root, "src/flujo.ts", &long), ["ARGUS-BLOAT-002"]);
}

#[test]
fn an_override_changes_rule_levels_only_on_its_paths() {
    let root = project(
        "ovr_levels",
        &[(".argus.toml", CONFIG), ("src/lib/sumas.ts", SUMA)],
    );
    assert!(blocked(&root, "tests/sumas.ts", SUMA).is_empty());
    assert_eq!(blocked(&root, "src/otra.ts", SUMA), ["ARGUS-DUP-001"]);
}

#[test]
fn the_agent_cannot_add_an_override() {
    let root = project("ovr_guard", &[("src/a.ts", SUMA)]);
    let status = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&root)
        .status()
        .unwrap();
    assert!(status.success());
    let event = json!({
        "session_id": "ovr",
        "cwd": root,
        "hook_event_name": "PreToolUse",
        "tool_name": "Write",
        "tool_input": { "file_path": root.join(".argus.toml"), "content": CONFIG },
    });
    let mut child = Command::new(env!("CARGO_BIN_EXE_argus"))
        .args(["hook", "claude", "pre"])
        .current_dir(&root)
        .env("ARGUS_CACHE_DIR", "off")
        .env_remove("ARGUS_GATE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(event.to_string().as_bytes()).unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("deny"), "{stdout}");
    assert!(stdout.contains("[[overrides]]"), "{stdout}");
}
