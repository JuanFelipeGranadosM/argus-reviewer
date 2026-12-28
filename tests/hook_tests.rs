//! `argus hook claude <pre|stop|session>`: el binario recibe el evento de Claude Code por stdin y
//! responde con el JSON de hooks, o sin salida para dejar pasar.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

const OK_PY: &str = "def suma(a: int, b: int) -> int:\n    return a + b\n";

const NORMALIZA: &str = "def normaliza(valores: list[float]) -> list[float]:
    total = sum(valores)
    if total == 0:
        return [0.0 for _ in valores]
    resultado = []
    for valor in valores:
        resultado.append(valor / total)
    return resultado
";

const ESCALA: &str = "def escala(xs: list[float]) -> list[float]:
    suma = sum(xs)
    if suma == 0:
        return [0.0 for _ in xs]
    salida = []
    for x in xs:
        salida.append(x / suma)
    return salida
";

fn long_function(name: &str, lines: usize) -> String {
    let body: String = (0..lines).map(|i| format!("  total += {i};\n")).collect();
    format!("export function {name}() {{\n  let total = 0;\n{body}  return total;\n}}\n")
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
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Un repositorio git propio: si no, la raíz sería la del repositorio de argus.
fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = tmp(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    for (path, text) in files {
        write(&root, path, text);
    }
    root
}

struct Run {
    stdout: String,
    stderr: String,
}

impl Run {
    fn json(&self) -> Value {
        serde_json::from_str(&self.stdout)
            .map_err(|err| format!("{err}: {} / {}", self.stdout, self.stderr))
            .unwrap()
    }

    fn deny_reason(&self) -> String {
        let json = self.json();
        let output = &json["hookSpecificOutput"];
        assert_eq!(output["hookEventName"], "PreToolUse");
        assert_eq!(output["permissionDecision"], "deny");
        output["permissionDecisionReason"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn allowed(&self) -> bool {
        self.stdout.trim().is_empty()
    }
}

fn hook_with(event: &str, input: &str, env: &[(&str, &str)]) -> Run {
    let mut command = Command::new(env!("CARGO_BIN_EXE_argus"));
    command
        .args(["hook", "claude", event])
        .env("ARGUS_CACHE_DIR", tmp("hook_cache"))
        .env_remove("ARGUS_GATE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in env {
        command.env(key, value);
    }
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0), "un hook siempre sale con 0");
    Run {
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

fn hook(event: &str, input: &Value) -> Run {
    hook_with(event, &input.to_string(), &[])
}

/// El estado del turno es por sesión: cada prueba, con su proyecto, es una sesión distinta.
fn session(cwd: &Path) -> String {
    let tmp = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let project = cwd
        .strip_prefix(tmp)
        .ok()
        .and_then(|rest| rest.components().next())
        .map(|part| part.as_os_str().to_string_lossy().into_owned());
    format!("s1-{}", project.unwrap_or_default())
}

fn pre(cwd: &Path, tool: &str, input: Value) -> Value {
    json!({
        "session_id": session(cwd),
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "tool_input": input,
    })
}

#[test]
fn a_clean_write_is_allowed_without_output() {
    let root = project("hook_write_clean", &[("src/ok.py", OK_PY)]);
    let content = format!("{OK_PY}\n\ndef resta(a: int, b: int) -> int:\n    return a - b\n");
    let input = json!({ "file_path": "src/ok.py", "content": content });
    let run = hook("pre", &pre(&root, "Write", input));
    assert!(run.allowed(), "{} / {}", run.stdout, run.stderr);
}

#[test]
fn a_write_that_breaks_a_budget_is_denied_with_the_fix() {
    let root = project("hook_write_blocked", &[("src/ok.py", OK_PY)]);
    let file = root.join("src/larga.ts");
    let input = json!({ "file_path": file, "content": long_function("larga", 70) });
    let reason = hook("pre", &pre(&root, "Write", input)).deny_reason();
    let lines: Vec<&str> = reason.lines().collect();
    assert_eq!(lines.len(), 2, "{reason}");
    assert!(
        lines[0].starts_with("ARGUS-BLOAT-002 src/larga.ts:1 — "),
        "{reason}"
    );
    assert!(lines[0].contains(". Haz: "), "{reason}");
    assert!(lines[1].contains("esta edición"), "{reason}");
    assert!(lines[1].contains("no bloquea"), "{reason}");
}

#[test]
fn an_edit_is_applied_to_the_file_on_disk_before_checking() {
    let original = long_function("larga", 50);
    let root = project("hook_edit", &[("src/app.ts", &original)]);
    let small = json!({ "file_path": "src/app.ts", "old_string": "  total += 1;\n", "new_string": "  total += 100;\n" });
    assert!(hook("pre", &pre(&root, "Edit", small)).allowed());
    let extra: String = (0..20).map(|i| format!("  total -= {i};\n")).collect();
    let grow = json!({
        "file_path": "src/app.ts",
        "old_string": "  return total;\n",
        "new_string": format!("{extra}  return total;\n"),
    });
    let reason = hook("pre", &pre(&root, "Edit", grow)).deny_reason();
    assert!(
        reason.starts_with("ARGUS-BLOAT-002 src/app.ts:1"),
        "{reason}"
    );
    assert_eq!(
        fs::read_to_string(root.join("src/app.ts")).unwrap(),
        original
    );
}

#[test]
fn a_multi_edit_applies_its_edits_in_order() {
    let root = project("hook_multi", &[("src/app.ts", &long_function("larga", 40))]);
    let extra: String = (0..40).map(|i| format!("  total -= {i};\n")).collect();
    let edits = json!([
        { "old_string": "  return total;\n", "new_string": "  // marca\n  return total;\n" },
        { "old_string": "  // marca\n", "new_string": extra },
    ]);
    let input = json!({ "file_path": "src/app.ts", "edits": edits });
    let reason = hook("pre", &pre(&root, "MultiEdit", input)).deny_reason();
    assert!(
        reason.starts_with("ARGUS-BLOAT-002 src/app.ts:1"),
        "{reason}"
    );
    let harmless = json!([{ "old_string": "  total += 1;\n", "new_string": "  total += 2;\n" }]);
    let input = json!({ "file_path": "src/app.ts", "edits": harmless });
    assert!(hook("pre", &pre(&root, "MultiEdit", input)).allowed());
}

#[test]
fn an_edit_that_does_not_apply_is_left_to_the_tool() {
    let root = project("hook_edit_missing", &[("src/ok.py", OK_PY)]);
    let input = json!({
        "file_path": "src/ok.py",
        "old_string": "no está en el archivo",
        "new_string": long_function("larga", 70),
    });
    let run = hook("pre", &pre(&root, "Edit", input));
    assert!(run.allowed(), "{}", run.stdout);
    let input = json!({ "file_path": "src/nuevo.ts", "old_string": "x", "new_string": "y" });
    assert!(hook("pre", &pre(&root, "Edit", input)).allowed());
}

#[test]
fn unsupported_languages_and_other_tools_pass_through() {
    let root = project("hook_unsupported", &[]);
    let input = json!({ "file_path": "src/main.rs", "content": long_function("larga", 200) });
    assert!(hook("pre", &pre(&root, "Write", input)).allowed());
    let input = json!({ "command": "rm -rf build" });
    assert!(hook("pre", &pre(&root, "Bash", input)).allowed());
}

#[test]
fn the_gate_can_be_switched_off() {
    let root = project("hook_off", &[]);
    let input = json!({ "file_path": "src/larga.ts", "content": long_function("larga", 70) });
    let event = pre(&root, "Write", input).to_string();
    assert!(!hook_with("pre", &event, &[]).allowed());
    assert!(hook_with("pre", &event, &[("ARGUS_GATE", "off")]).allowed());
    write(&root, ".argus.toml", "[gate]\nenabled = false\n");
    assert!(hook_with("pre", &event, &[]).allowed());
    write(&root, ".argus.toml", "[general]\nexclude = [\"src\"]\n");
    assert!(hook_with("pre", &event, &[]).allowed());
}

#[test]
fn internal_failures_fail_open_unless_configured() {
    let root = project("hook_fail_open", &[]);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/binario.py"), [0xff, 0xfe, 0x00]).unwrap();
    let input = json!({ "file_path": "src/binario.py", "old_string": "a", "new_string": "b" });
    let event = pre(&root, "Edit", input).to_string();
    let run = hook_with("pre", &event, &[]);
    assert!(run.allowed(), "{}", run.stdout);
    assert!(run.stderr.contains("fail_open"), "{}", run.stderr);
    write(&root, ".argus.toml", "[gate]\nfail_open = false\n");
    let reason = hook_with("pre", &event, &[]).deny_reason();
    assert!(reason.contains("fail_open = false"), "{reason}");
    let garbage = hook_with("pre", "esto no es json", &[]);
    assert!(garbage.allowed());
    assert!(garbage.stderr.contains("evento de hook no válido"));
}

#[test]
fn a_copied_function_is_denied_and_the_cache_follows_the_disk() {
    let root = project(
        "hook_dup_cache",
        &[("util/num.py", NORMALIZA), ("app/main.py", OK_PY)],
    );
    let input = json!({ "file_path": "app/copia.py", "content": ESCALA });
    let event = pre(&root, "Write", input);
    for _ in 0..2 {
        let reason = hook("pre", &event).deny_reason();
        assert!(
            reason.starts_with("ARGUS-DUP-001 app/copia.py:1"),
            "{reason}"
        );
        assert!(reason.contains("util/num.py:1"), "{reason}");
    }
    write(&root, "util/num.py", OK_PY);
    assert!(hook("pre", &event).allowed());
    let cached = fs::read_dir(tmp("hook_cache")).unwrap().flatten();
    assert!(cached
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .any(|name| name.starts_with("clones-")));
    let mut inside: Vec<String> = Vec::new();
    for entry in fs::read_dir(&root).unwrap().flatten() {
        inside.push(entry.file_name().to_string_lossy().into_owned());
    }
    inside.sort();
    assert_eq!(inside, [".git", "app", "util"]);
}

fn stop_event(cwd: &Path, active: bool) -> Value {
    json!({ "session_id": session(cwd), "cwd": cwd, "hook_event_name": "Stop", "stop_hook_active": active })
}

#[test]
fn stop_blocks_new_problems_since_head_once() {
    let root = project("hook_stop", &[("src/ok.py", OK_PY)]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    assert!(hook("stop", &stop_event(&root, false)).allowed());
    let input = json!({ "file_path": "src/larga.ts", "content": long_function("larga", 10) });
    assert!(hook("pre", &pre(&root, "Write", input)).allowed());
    write(&root, "src/larga.ts", &long_function("larga", 70));
    let json = hook("stop", &stop_event(&root.join("src"), false)).json();
    assert_eq!(json["decision"], "block");
    let reason = json["reason"].as_str().unwrap();
    assert!(
        reason.contains("ARGUS-BLOAT-002 src/larga.ts:1 — "),
        "{reason}"
    );
    assert!(reason.contains("HEAD"), "{reason}");
    assert!(hook("stop", &stop_event(&root, true)).allowed());
}

#[test]
fn session_start_injects_the_project_map_and_the_rules() {
    let mut files = vec![("util/num.py", NORMALIZA.to_owned())];
    for i in 0..60 {
        files.push((
            Box::leak(format!("pkg/m{i:02}.py").into_boxed_str()),
            format!("def f{i}(a: int) -> int:\n    return a + {i}\n"),
        ));
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (*p, t.as_str())).collect();
    let root = project("hook_session", &files);
    let event = json!({ "session_id": "s1", "cwd": root, "hook_event_name": "SessionStart", "source": "startup" });
    let json = hook("session", &event).json();
    let output = &json["hookSpecificOutput"];
    assert_eq!(output["hookEventName"], "SessionStart");
    let context = output["additionalContext"].as_str().unwrap();
    let lines: Vec<&str> = context.lines().collect();
    assert!(lines.len() <= 43, "{context}");
    assert!(lines[0].starts_with("proyecto "), "{context}");
    assert!(context.contains("pkg/m00.py:1 f0(a)"), "{context}");
    assert!(context.contains("omitidos"), "{context}");
    let rules = &lines[lines.len() - 3..];
    assert!(rules[0].contains("Write/Edit/MultiEdit"), "{context}");
    assert!(rules[1].contains("reutiliza"), "{context}");
    assert!(rules[2].contains("un paso por línea"), "{context}");
}

#[test]
fn broken_imports_wait_for_stop_because_the_module_may_come_next() {
    let root = project("hook_import_later", &[("src/ok.py", OK_PY)]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    let importer = "import { doble } from './nuevo';\nexport const cuadruple = (x: number) => doble(doble(x));\n";
    let input = json!({ "file_path": "src/main.ts", "content": importer });
    let run = hook("pre", &pre(&root, "Write", input));
    assert!(run.allowed(), "{}", run.stdout);
    write(&root, "src/main.ts", importer);
    let json = hook("stop", &stop_event(&root, false)).json();
    let reason = json["reason"].as_str().unwrap();
    assert!(
        reason.contains("ARGUS-IMPORT-001 src/main.ts:1"),
        "{reason}"
    );
    write(
        &root,
        "src/nuevo.ts",
        "export const doble = (x: number) => x * 2;\n",
    );
    assert!(hook("stop", &stop_event(&root, false)).allowed());
}

#[test]
fn a_duplicate_denial_explains_how_to_move_a_function() {
    let root = project("hook_dup_move", &[("util/num.py", NORMALIZA)]);
    let input = json!({ "file_path": "app/destino.py", "content": ESCALA });
    let reason = hook("pre", &pre(&root, "Write", input)).deny_reason();
    assert!(reason.contains("moviendo la función"), "{reason}");
}

#[test]
fn the_cache_is_never_written_inside_the_project() {
    let root = project("hook_cache_inside", &[("util/num.py", NORMALIZA)]);
    let inside = root.join("cache/argus");
    let input = json!({ "file_path": "app/copia.py", "content": ESCALA });
    let event = pre(&root, "Write", input).to_string();
    let dir = inside.to_str().unwrap();
    let reason = hook_with("pre", &event, &[("ARGUS_CACHE_DIR", dir)]).deny_reason();
    assert!(reason.starts_with("ARGUS-DUP-001"), "{reason}");
    assert!(!root.join("cache").exists());
}
