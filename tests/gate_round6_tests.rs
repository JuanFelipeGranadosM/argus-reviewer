//! Ronda 6 de revisión de la puerta (D19): la identidad de una función es generosa (homónima,
//! renombrada, movida, de método a función, anónima, de JS a TS) y la excusa es estricta (solo lo
//! que la función correspondiente ya tenía, con la misma regla y sin empeorar).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use argus_reviewer::config::Config;
use argus_reviewer::gate::{check, Proposal, Verdict};
use argus_reviewer::reporters::Severity;
use serde_json::Value;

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
    for (path, text) in files {
        write(&root, path, text);
    }
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "base"]);
    root
}

fn gate(root: &Path, path: &str, content: &str) -> Verdict {
    let proposal = Proposal {
        path: Path::new(path),
        content,
    };
    check(root, &Config::default(), &proposal).unwrap()
}

fn ids(verdict: &Verdict) -> Vec<&'static str> {
    let errors = verdict.report.diagnostics.iter();
    errors
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.id)
        .collect()
}

fn messages(verdict: &Verdict) -> String {
    let lines = verdict.report.diagnostics.iter().map(|d| {
        let action = d.agent_action.as_ref().map(|a| a.instruction.as_str());
        format!("{} {} {}", d.id, d.message, action.unwrap_or_default())
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// Los diagnósticos bloqueantes de `argus diff` como `(id, archivo)`.
fn diff_errors(root: &Path) -> Vec<(String, String)> {
    let output = Command::new(env!("CARGO_BIN_EXE_argus"))
        .args(["diff", ".", "--format", "agent"])
        .current_dir(root)
        .env("ARGUS_CACHE_DIR", "off")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let all = report["diagnostics"].as_array().unwrap().iter();
    all.filter(|d| d["severity"] == "error")
        .map(|d| {
            (
                d["id"].as_str().unwrap().to_owned(),
                d["file"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn lines(prefix: &str, count: usize, indent: &str) -> String {
    (0..count)
        .map(|i| format!("{indent}{prefix}{i} = a + {i}\n"))
        .collect()
}

const CLEAN_RUN: &str = "def run(a: int) -> int:\n    return a + 1\n";
const KEEP: &str = "def keep(a: int) -> int:\n    return a * 2\n";

#[test]
fn deleting_a_clean_namesake_does_not_excuse_the_problems_of_a_new_function() {
    let root = project(
        "r6_namesake",
        &[("a.py", &format!("{KEEP}\n\n{CLEAN_RUN}"))],
    );
    write(&root, "a.py", KEEP);
    let dirty = "def run(a, b, c, d, e, f, g):\n    try:\n        return eval(a)\n    except Exception:\n        pass\n";
    let verdict = gate(&root, "b.py", dirty);
    let found = ids(&verdict);
    for id in ["ARGUS-BLOAT-003", "ARGUS-SEC-002", "ARGUS-SEC-001"] {
        assert!(found.contains(&id), "{id}: {}", messages(&verdict));
    }
    write(&root, "b.py", dirty);
    assert!(diff_errors(&root).contains(&("ARGUS-SEC-002".into(), "b.py".into())));
}

const LEGACY: &str = "def legacy(x):\n    return eval(x)\n\n\ndef handle(req):\n    body = req.body\n    return len(body)\n";

#[test]
fn deleting_a_function_with_eval_does_not_excuse_another_eval() {
    let root = project("r6_eval_trade", &[("m.py", LEGACY)]);
    let traded = "def handle(req):\n    body = req.body\n    return len(body)\n\n\ndef run_shell(cmd):\n    exec(cmd)\n";
    assert_eq!(ids(&gate(&root, "m.py", traded)), ["ARGUS-SEC-002"]);
    let inside = "def handle(req):\n    body = req.body\n    return eval(body)\n";
    assert_eq!(ids(&gate(&root, "m.py", inside)), ["ARGUS-SEC-002"]);
    let renamed = LEGACY.replace("legacy", "antiguo");
    assert!(!gate(&root, "m.py", &renamed).blocked);
}

fn callback(route: &str, ifs: usize, indent: &str) -> String {
    let branches: String = (0..ifs)
        .map(|i| format!("{indent}  if (x === {i}) {{ total += {i}; }}\n"))
        .collect();
    format!("{indent}app.get('{route}', (x) => {{\n{indent}  let total = 0;\n{branches}{indent}  return total;\n{indent}}});\n")
}

const UTIL: &str = "export function util(a) {\n  return a + 1;\n}\n";

#[test]
fn reordering_or_wrapping_anonymous_callbacks_is_not_new() {
    let (a, b) = (callback("/a", 14, ""), callback("/b", 16, ""));
    let root = project("r6_anon", &[("app.js", &format!("{a}\n{b}\n{UTIL}"))]);
    for proposed in [
        format!("{b}\n{a}\n{UTIL}"),
        format!("{b}\n{UTIL}\n{a}"),
        format!(
            "export function routes() {{\n{}\n{}}}\n\n{UTIL}",
            callback("/a", 14, "  "),
            callback("/b", 16, "  ")
        ),
    ] {
        let verdict = gate(&root, "app.js", &proposed);
        assert!(!verdict.blocked, "{}\n{proposed}", messages(&verdict));
    }
    let worse = format!("{}\n{b}\n{UTIL}", callback("/a", 17, ""));
    assert_eq!(ids(&gate(&root, "app.js", &worse)), ["ARGUS-BLOAT-004"]);
}

#[test]
fn a_method_that_becomes_a_module_function_keeps_its_length_preexisting() {
    let method = format!(
        "class A:\n    def procesar(self, a):\n{}        return a\n\n\nclass B:\n    pass\n",
        lines("g", 82, "        ")
    );
    let root = project("r6_dedent", &[("m.py", &method)]);
    let function = format!(
        "class A:\n    pass\n\n\ndef procesar(a):\n{}    return a\n\n\nclass B:\n    pass\n",
        lines("g", 82, "    ")
    );
    let verdict = gate(&root, "m.py", &function);
    assert!(!verdict.blocked, "{}", messages(&verdict));
    let longer = function.replace(
        "    return a\n",
        &format!("{}    return a\n", lines("h", 5, "    ")),
    );
    assert_eq!(ids(&gate(&root, "m.py", &longer)), ["ARGUS-BLOAT-002"]);
    let body: String = (0..72).map(|i| format!("    x += {i};\n")).collect();
    let ts = format!(
        "export class Calc {{\n  run(x: number): number {{\n{body}    return x;\n  }}\n}}\n"
    );
    let ts_root = project("r6_dedent_ts", &[("m.ts", &ts)]);
    let free = format!("export class Calc {{}}\n\nexport function run(x: number): number {{\n{body}  return x;\n}}\n");
    let verdict = gate(&ts_root, "m.ts", &free);
    assert!(!verdict.blocked, "{}", messages(&verdict));
}

#[test]
fn a_function_moved_into_a_class_of_the_same_file_keeps_its_length_preexisting() {
    let function = format!(
        "import os\n\n\ndef procesar(a):\n{}    return a\n",
        lines("g", 70, "    ")
    );
    let root = project("r6_into_class", &[("app/a.py", &function)]);
    let wrapped = format!("import os\n\n\nclass Procesador:\n    @staticmethod\n    def procesar(a):\n{}        return a\n", lines("g", 70, "        "));
    let verdict = gate(&root, "app/a.py", &wrapped);
    assert!(!verdict.blocked, "{}", messages(&verdict));
}

#[test]
fn fixing_a_syntax_error_and_breaking_another_function_is_new() {
    let base = "def a(x):\n    return x +\n\n\ndef b(y):\n    if y > 1:\n        return y * 2\n    return 0\n";
    let root = project("r6_syntax_trade", &[("m.py", base)]);
    let traded = "def a(x):\n    return x + 1\n\n\ndef b(y):\n    if y >\n        return y * 2\n    return 0\n";
    assert_eq!(ids(&gate(&root, "m.py", traded)), ["ARGUS-SYNTAX-001"]);
}

#[test]
fn an_object_key_named_class_does_not_change_the_identity_of_a_function() {
    let body: String = (0..72).map(|i| format!("  x += {i}\n")).collect();
    let base = format!(
        "const attrs = {{ class: 'btn' }}\n\nexport function render(x) {{\n{body}  return x\n}}\n"
    );
    let root = project("r6_class_key", &[("m.js", &base)]);
    let renamed = base.replace("{ class: 'btn' }", "{ className: 'btn' }");
    let verdict = gate(&root, "m.js", &renamed);
    assert!(!verdict.blocked, "{}", messages(&verdict));
}

const NORMALIZA: &str = "def normaliza(texto):\n    limpio = texto.strip().lower()\n    partes = [p for p in limpio.split() if p]\n    if not partes:\n        return ''\n    return ' '.join(partes)\n";

#[test]
fn renaming_both_copies_of_a_previous_duplicate_is_allowed() {
    let a = format!("{KEEP}\n\n{NORMALIZA}");
    let b = NORMALIZA.replace("normaliza", "normaliza_b");
    let root = project("r6_dup_rename", &[("a.py", &a), ("b.py", &b)]);
    let renamed = |text: &str| text.replace("texto", "entrada").replace("partes", "trozos");
    let verdict = gate(&root, "a.py", &renamed(&a));
    assert!(!verdict.blocked, "{}", messages(&verdict));
    write(&root, "a.py", &renamed(&a));
    let verdict = gate(&root, "b.py", &renamed(&b));
    assert!(!verdict.blocked, "{}", messages(&verdict));
    write(&root, "b.py", &renamed(&b));
    assert!(diff_errors(&root).is_empty(), "{:?}", diff_errors(&root));
}

#[test]
fn moving_a_function_that_was_already_duplicated_is_allowed() {
    let a = format!("{KEEP}\n\n{NORMALIZA}");
    let c = NORMALIZA.replace("normaliza", "normaliza_c");
    let root = project("r6_dup_move", &[("app/a.py", &a), ("app/c.py", &c)]);
    write(&root, "app/a.py", KEEP);
    let verdict = gate(&root, "app/b.py", NORMALIZA);
    assert!(!verdict.blocked, "{}", messages(&verdict));
    let copy = NORMALIZA.replace("normaliza", "otra");
    write(&root, "app/b.py", NORMALIZA);
    assert_eq!(ids(&gate(&root, "app/d.py", &copy)), ["ARGUS-DUP-001"]);
}

#[test]
fn migrating_a_module_from_js_to_ts_keeps_its_problems_preexisting() {
    let js: String = (0..85)
        .map(|i| format!("export function f{i}(x) {{\n  return x + {i};\n}}\n\n"))
        .collect();
    let root = project("r6_js_to_ts", &[("src/a.js", &js)]);
    fs::remove_file(root.join("src/a.js")).unwrap();
    let ts = js.replace("(x) {", "(x: number): number {");
    let verdict = gate(&root, "src/a.ts", &ts);
    assert!(!verdict.blocked, "{}", messages(&verdict));
    write(&root, "src/a.ts", &ts);
    assert!(diff_errors(&root).is_empty(), "{:?}", diff_errors(&root));
}
