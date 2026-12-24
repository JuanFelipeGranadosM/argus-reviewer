//! La puerta previa a la escritura (`argus check`): deniega lo que una edición introduce o empeora y
//! deja pasar lo que ya existía.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use argus_reviewer::config::Config;
use argus_reviewer::gate::{apply_edit, apply_edits, check, Edit, GateError, Proposal, Verdict};
use serde_json::Value;

const OK_PY: &str = "def suma(a: int, b: int) -> int:\n    return a + b\n";

fn long_function(name: &str, lines: usize) -> String {
    let body: String = (0..lines).map(|i| format!("  total += {i};\n")).collect();
    format!("export function {name}() {{\n  let total = 0;\n{body}  return total;\n}}\n")
}

fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    for (path, text) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    root
}

fn gate(root: &Path, path: &str, content: &str) -> Verdict {
    gate_with(root, path, content, &Config::default())
}

fn gate_with(root: &Path, path: &str, content: &str, config: &Config) -> Verdict {
    let proposal = Proposal {
        path: Path::new(path),
        content,
    };
    check(root, config, &proposal).unwrap()
}

fn ids(verdict: &Verdict) -> Vec<(&'static str, u32)> {
    verdict
        .report
        .diagnostics
        .iter()
        .map(|d| (d.id, d.line_start))
        .collect()
}

#[test]
fn a_clean_edit_is_allowed() {
    let root = project("gate_clean", &[("src/ok.py", OK_PY)]);
    let proposed = format!("{OK_PY}\n\ndef resta(a: int, b: int) -> int:\n    return a - b\n");
    let verdict = gate(&root, "src/ok.py", &proposed);
    assert!(!verdict.blocked, "{:?}", ids(&verdict));
    assert!(verdict.report.diagnostics.is_empty());
    let summary = verdict.report.summary.gate.unwrap();
    assert_eq!(
        (summary.path.as_str(), summary.blocked),
        ("src/ok.py", false)
    );
}

#[test]
fn a_new_long_function_is_blocked() {
    let root = project("gate_bloat", &[("src/app.ts", &long_function("corta", 3))]);
    let proposed = format!(
        "{}{}",
        long_function("corta", 3),
        long_function("larga", 70)
    );
    let verdict = gate(&root, "src/app.ts", &proposed);
    assert!(verdict.blocked);
    assert_eq!(ids(&verdict), [("ARGUS-BLOAT-002", 8)]);
    assert!(verdict.report.diagnostics[0].agent_action.is_some());
    assert!(verdict.report.summary.gate.unwrap().blocked);
}

#[test]
fn an_existing_problem_that_does_not_worsen_is_not_blocking() {
    let base = long_function("larga", 70);
    let root = project("gate_preexisting", &[("src/app.ts", &base)]);
    let shifted =
        format!("// cabecera\n\n{base}export const doble = (x: number): number => x * 2;\n");
    let verdict = gate(&root, "src/app.ts", &shifted);
    assert!(!verdict.blocked, "{:?}", ids(&verdict));
    assert_eq!(verdict.preexisting, 1);
    assert_eq!(verdict.report.summary.gate.unwrap().preexisting_issues, 1);
    let longer = base.replace("  return total;", "  total += 1;\n  return total;");
    let verdict = gate(&root, "src/app.ts", &longer);
    assert_eq!(ids(&verdict), [("ARGUS-BLOAT-002", 1)]);
}

#[test]
fn a_long_file_that_grows_is_blocked_and_one_that_does_not_is_allowed() {
    let base: String = (0..410).map(|i| format!("valor_{i} = {i}\n")).collect();
    let root = project("gate_long_file", &[("datos.py", &base)]);
    let grown = format!("{base}valor_extra = 1\n");
    let verdict = gate(&root, "datos.py", &grown);
    assert!(verdict.blocked);
    assert_eq!(ids(&verdict), [("ARGUS-BLOAT-001", 1)]);
    let edited = base.replace("valor_7 = 7\n", "valor_7 = 70\n");
    let verdict = gate(&root, "datos.py", &edited);
    assert!(!verdict.blocked, "{:?}", ids(&verdict));
    assert_eq!(verdict.preexisting, 1);
}

#[test]
fn a_new_file_has_an_empty_base() {
    let root = project("gate_new_file", &[("src/ok.py", OK_PY)]);
    let verdict = gate(&root, "src/nuevo/larga.ts", &long_function("larga", 70));
    assert!(verdict.blocked);
    assert_eq!(ids(&verdict), [("ARGUS-BLOAT-002", 1)]);
    assert_eq!(
        verdict.report.summary.gate.unwrap().path,
        "src/nuevo/larga.ts"
    );
    let absolute = root.join("src").join("otro.py");
    let verdict = gate(&root, absolute.to_str().unwrap(), OK_PY);
    assert!(!verdict.blocked);
    assert_eq!(verdict.report.summary.files_scanned, 1);
    assert_eq!(verdict.report.summary.gate.unwrap().path, "src/otro.py");
}

#[test]
fn unsupported_excluded_and_disabled_files_are_allowed() {
    let long = long_function("larga", 70);
    let root = project("gate_skipped", &[("src/ok.py", OK_PY)]);
    for path in ["notas.md", "node_modules/dep/index.ts", ".cache/x.ts"] {
        let verdict = gate(&root, path, &long);
        assert!(!verdict.blocked, "{path}");
        assert_eq!(verdict.report.summary.files_scanned, 0, "{path}");
    }
    let config = Config::parse("[gate]\nenabled = false\n", Path::new("t")).unwrap();
    assert!(!gate_with(&root, "src/larga.ts", &long, &config).blocked);
    let config = Config::parse("[general]\nlanguages = [\"python\"]\n", Path::new("t")).unwrap();
    assert!(!gate_with(&root, "src/larga.ts", &long, &config).blocked);
}

#[test]
fn crlf_and_bom_are_preserved_and_compared_line_by_line() {
    let base = format!("\u{feff}{}", long_function("larga", 70)).replace('\n', "\r\n");
    let root = project("gate_crlf", &[("src/app.ts", &base)]);
    let edited = apply_edit(&base, "  total += 3;\r\n", "  total += 30;\r\n", false).unwrap();
    assert!(edited.starts_with('\u{feff}') && edited.contains("total += 30;\r\n"));
    let verdict = gate(&root, "src/app.ts", &edited);
    assert!(!verdict.blocked, "{:?}", ids(&verdict));
    assert_eq!(verdict.preexisting, 1);
    let grown = apply_edit(
        &base,
        "  return total;",
        "  total += 1;\r\n  return total;",
        false,
    );
    assert!(gate(&root, "src/app.ts", &grown.unwrap()).blocked);
}

#[test]
fn edits_follow_claude_code_semantics() {
    let text = "a = 1\nb = 1\n";
    assert_eq!(
        apply_edit(text, "a = 1", "a = 2", false).unwrap(),
        "a = 2\nb = 1\n"
    );
    assert!(matches!(
        apply_edit(text, "c = 1", "c = 2", false),
        Err(GateError::EditNotFound)
    ));
    assert!(matches!(
        apply_edit(text, "= 1", "= 2", false),
        Err(GateError::EditAmbiguous { count: 2 })
    ));
    assert_eq!(
        apply_edit(text, "= 1", "= 3", true).unwrap(),
        "a = 3\nb = 3\n"
    );
    assert_eq!(apply_edit("", "", "nuevo\n", false).unwrap(), "nuevo\n");
    assert!(matches!(
        apply_edit(text, "", "x", false),
        Err(GateError::EmptyEdit)
    ));
}

#[test]
fn multi_edits_apply_in_order_and_name_the_failing_one() {
    let edit = |old: &str, new: &str, replace_all: bool| Edit {
        old: old.into(),
        new: new.into(),
        replace_all,
    };
    let text = "x = 1\ny = 2\n";
    let edits = [
        edit("x = 1", "x = 10", false),
        edit("x = 10", "z = 0", false),
    ];
    assert_eq!(apply_edits(text, &edits).unwrap(), "z = 0\ny = 2\n");
    let broken = [edit("y = 2", "y = 3", false), edit("y = 2", "y = 4", false)];
    let err = apply_edits(text, &broken).unwrap_err();
    assert!(matches!(err, GateError::InEdit { index: 2, .. }));
    assert!(err.to_string().starts_with("edición 2: "));
    let parsed: Edit = serde_json::from_str(r#"{"old_string": "a", "new_string": "b"}"#).unwrap();
    assert_eq!(parsed, edit("a", "b", false));
}

fn argus_check(root: &Path, path: &str, stdin: &str, extra: &[&str]) -> (Option<i32>, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_argus"))
        .arg("check")
        .arg(path)
        .arg("--root")
        .arg(root)
        .args(extra)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    (output.status.code(), text)
}

#[test]
fn the_cli_reports_the_verdict_with_exit_codes() {
    let root = project("gate_cli", &[("src/ok.py", OK_PY)]);
    let agent = ["--format", "agent"];
    let (code, out) = argus_check(&root, "src/ok.py", OK_PY, &agent);
    assert_eq!(code, Some(0), "{out}");
    let json: Value = serde_json::from_str(&out).unwrap();
    let gate = &json["summary"]["gate"];
    assert_eq!(gate["path"], "src/ok.py");
    assert_eq!(gate["blocked"], false);
    assert_eq!(gate["preexisting_issues"], 0);
    assert!(json["summary"].get("incremental").is_none());
    let (code, out) = argus_check(&root, "src/larga.ts", &long_function("larga", 70), &agent);
    assert_eq!(code, Some(1), "{out}");
    let json: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(json["summary"]["gate"]["blocked"], true);
    assert_eq!(json["diagnostics"][0]["id"], "ARGUS-BLOAT-002");
    assert!(json["diagnostics"][0]["agent_action"]["instruction"].is_string());
    let (code, out) = argus_check(&root, "src/larga.ts", &long_function("larga", 70), &[]);
    assert_eq!(code, Some(1));
    assert!(out.contains("ARGUS-BLOAT-002"), "{out}");
    assert!(out.contains("Edición denegada"), "{out}");
    let missing = root.join("no-existe");
    let (code, _) = argus_check(&missing, "a.py", OK_PY, &agent);
    assert_eq!(code, Some(2));
}

#[test]
fn scan_output_does_not_carry_a_gate_summary() {
    let root = project("gate_scan", &[("src/ok.py", OK_PY)]);
    let output = Command::new(env!("CARGO_BIN_EXE_argus"))
        .args(["scan", root.to_str().unwrap(), "--format", "agent"])
        .output()
        .unwrap();
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(json["summary"].get("gate").is_none());
}

fn dups(verdict: &Verdict) -> Vec<(&'static str, u32)> {
    let mut found = ids(verdict);
    found.retain(|(id, _)| *id == "ARGUS-DUP-001");
    found
}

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

#[test]
fn a_function_copied_from_another_file_is_blocked() {
    let root = project(
        "gate_dup_other",
        &[("util/num.py", NORMALIZA), ("app/main.py", OK_PY)],
    );
    let verdict = gate(&root, "app/main.py", &format!("{OK_PY}\n\n{ESCALA}"));
    assert!(verdict.blocked, "{:?}", ids(&verdict));
    assert_eq!(dups(&verdict), [("ARGUS-DUP-001", 5)]);
    let diagnostic = &verdict.report.diagnostics[0];
    assert!(
        diagnostic.message.contains("util/num.py:1"),
        "{}",
        diagnostic.message
    );
    let action = diagnostic.agent_action.as_ref().unwrap();
    assert_eq!(action.kind, "reuse_existing");
    assert!(
        action.instruction.contains("normaliza"),
        "{}",
        action.instruction
    );
}

#[test]
fn a_function_copied_within_the_same_file_is_blocked() {
    let root = project("gate_dup_same", &[("num.py", NORMALIZA)]);
    let verdict = gate(&root, "num.py", &format!("{NORMALIZA}\n\n{ESCALA}"));
    assert!(verdict.blocked, "{:?}", ids(&verdict));
    assert_eq!(dups(&verdict), [("ARGUS-DUP-001", 11)]);
    assert!(verdict.report.diagnostics[0].message.contains("num.py:1"));
}

#[test]
fn the_indexed_version_of_the_same_file_is_not_an_original() {
    let root = project("gate_dup_self", &[("num.py", NORMALIZA)]);
    let edited = NORMALIZA.replace("total = sum(valores)", "total = sum(valores)  # suma");
    let verdict = gate(&root, "num.py", &format!("{OK_PY}\n\n{edited}"));
    assert!(!verdict.blocked, "{:?}", ids(&verdict));
    assert!(verdict.report.diagnostics.is_empty());
}

#[test]
fn an_existing_duplicate_that_is_not_touched_does_not_block() {
    let root = project(
        "gate_dup_old",
        &[
            ("a.py", NORMALIZA),
            ("b.py", &format!("{ESCALA}\n\n{OK_PY}")),
        ],
    );
    let proposed = format!("{ESCALA}\n\n{OK_PY}\n\ndef uno() -> int:\n    return 1\n");
    let verdict = gate(&root, "b.py", &proposed);
    assert!(!verdict.blocked, "{:?}", ids(&verdict));
    assert!(dups(&verdict).is_empty());
    let config = Config::parse(
        "[rules]
\"ARGUS-STYLE-002\" = \"off\"
",
        Path::new("t"),
    )
    .unwrap();
    assert_eq!(gate_with(&root, "b.py", &proposed, &config).preexisting, 1);
}

/// El archivo del disco en CRLF y la propuesta en LF (un `Write` en un árbol con `core.autocrlf`): la
/// función anónima que se mueve y recorta sigue siendo la de antes.
#[test]
fn a_lf_write_over_a_crlf_file_keeps_the_previous_problems() {
    let router = |before: usize, lines: usize| {
        let body: String = (0..lines).map(|i| format!("  total += {i};\n")).collect();
        let constants = |prefix: &str, count: usize| -> String {
            (0..count)
                .map(|i| format!("const {prefix}{i} = {i};\n"))
                .collect()
        };
        format!(
            "{}router.get('/a', (req, res) => {{\n  let total = 0;\n{body}  res.json(total);\n}});\n{}",
            constants("a", before),
            constants("z", 600)
        )
    };
    let current = router(5, 70).replace('\n', "\r\n");
    let root = project("gate_crlf_base", &[("src/router.js", &current)]);
    let verdict = gate(&root, "src/router.js", &router(10, 60));
    assert!(!verdict.blocked, "{:?}", ids(&verdict));
    assert_eq!(verdict.preexisting, 2);
}
