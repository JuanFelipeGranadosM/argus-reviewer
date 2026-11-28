//! Correcciones de la ronda 5 de revisión de la puerta (D19): renombrados con un `eval`, métodos
//! homónimos de clases distintas, funciones anónimas, duplicados que no se tocan, generados, claves de
//! argumentos y f-strings en las huellas, movimientos con sus problemas previos, renombrado de módulos,
//! errores de sintaxis nuevos, rutas con espacios y submódulos importados desde su paquete.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::io::Write;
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

fn project(name: &str, files: &[(&str, &str)], committed: bool) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    for (path, text) in files {
        write(&root, path, text);
    }
    if committed {
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-qm", "base"]);
    }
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

fn argus(args: &[&str], cwd: &Path, input: &str) -> (Option<i32>, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_argus"))
        .args(args)
        .current_dir(cwd)
        .env("ARGUS_CACHE_DIR", "off")
        .env_remove("ARGUS_GATE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    (output.status.code(), text)
}

/// Los diagnósticos bloqueantes de `argus diff` como `(id, archivo)`.
fn diff_errors(root: &Path) -> Vec<(String, String)> {
    let (_, out) = argus(&["diff", ".", "--format", "agent"], root, "");
    let report: Value = serde_json::from_str(&out).unwrap();
    let all = report["diagnostics"].as_array().unwrap().iter();
    all.filter(|d| d["severity"] == "error")
        .map(|d| {
            let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
            (text(&d["id"]), text(&d["file"]))
        })
        .collect()
}

fn scan(root: &Path) -> Value {
    let (_, out) = argus(&["scan", ".", "--format", "agent"], root, "");
    serde_json::from_str(&out).unwrap()
}

fn scan_ids(root: &Path) -> Vec<String> {
    let report = scan(root);
    let all = report["diagnostics"].as_array().unwrap().iter();
    all.filter(|d| d["severity"] == "error")
        .map(|d| d["id"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn body(prefix: &str, count: usize, op: &str) -> String {
    (0..count)
        .map(|i| format!("        {prefix}{i} = a {op} {i}\n"))
        .collect()
}

fn method(name: &str, lines: &str) -> String {
    format!("    def {name}(self, a):\n{lines}        return a\n")
}

const CALCULA: &str = "def calcula(expr):\n    expr = expr.strip()\n    if not expr:\n        return 0\n    return eval(expr)\n";

#[test]
fn renaming_a_function_and_its_parameter_keeps_its_eval_preexisting() {
    let root = project("r5_rename_eval", &[("calc.py", CALCULA)], true);
    let renamed = CALCULA
        .replace("calcula(expr)", "evalua(formula)")
        .replace("expr", "formula");
    let verdict = gate(&root, "calc.py", &renamed);
    assert!(!verdict.blocked, "{}", messages(&verdict));
    let one_line = "def evalua(expr): return eval(expr)\n";
    let small = project(
        "r5_rename_eval_1",
        &[("a.py", "def a(x): return eval(x)\n")],
        true,
    );
    assert!(!gate(&small, "a.py", one_line).blocked);
    write(&root, "calc.py", &renamed);
    assert!(diff_errors(&root).is_empty());
}

#[test]
fn a_method_does_not_inherit_the_problem_of_a_namesake_in_another_class() {
    let base = format!(
        "class A:\n{}\n\nclass B:\n{}",
        method("procesar", &body("g", 128, "+")),
        method("procesar", &body("p", 55, "-"))
    );
    let root = project("r5_same_name", &[("m.py", &base)], true);
    let grown = format!("{}{}", body("p", 55, "-"), body("q", 45, "*"));
    let proposed = format!(
        "class A:\n{}\n\nclass B:\n{}",
        method("procesar", &body("g", 60, "+")),
        method("procesar", &grown)
    );
    let verdict = gate(&root, "m.py", &proposed);
    assert_eq!(ids(&verdict), ["ARGUS-BLOAT-002"], "{}", messages(&verdict));
    write(&root, "m.py", &proposed);
    assert_eq!(
        diff_errors(&root),
        [("ARGUS-BLOAT-002".into(), "m.py".into())]
    );
}

#[test]
fn moving_an_eval_between_namesake_methods_is_new() {
    let base = "class A:\n    def run(self, x):\n        return eval(x)\n\n\nclass B:\n    def run(self, y):\n        return len(y)\n";
    let root = project("r5_same_name_sec", &[("m.py", base)], true);
    let proposed = base
        .replace("return eval(x)", "return int(x)")
        .replace("return len(y)", "return eval(y)");
    assert_eq!(ids(&gate(&root, "m.py", &proposed)), ["ARGUS-SEC-002"]);
    let renamed_class = base.replace("class A:", "class Calculo:");
    assert!(!gate(&root, "m.py", &renamed_class).blocked);
}

fn callback(ifs: usize) -> String {
    let branches: String = (0..ifs)
        .map(|i| format!("    if (x === {i}) {{ total += {i}; }}\n"))
        .collect();
    format!("r.push((x) => {{\n  let total = 0;\n{branches}  return total;\n}});\n")
}

#[test]
fn each_anonymous_function_is_compared_with_its_own_previous_version() {
    let file = |a: usize, b: usize| format!("const r = [];\n{}\n{}", callback(a), callback(b));
    let root = project("r5_anon", &[("app.js", &file(12, 13))], true);
    let both_up = gate(&root, "app.js", &file(14, 14));
    let text = messages(&both_up);
    assert_eq!(ids(&both_up), ["ARGUS-BLOAT-004", "ARGUS-BLOAT-004"]);
    assert!(
        text.contains("Ya existía con 13 y esta edición lo empeora a 15"),
        "{text}"
    );
    assert!(
        text.contains("Ya existía con 14 y esta edición lo empeora a 15"),
        "{text}"
    );
    let followed = gate(&root, "app.js", &file(12, 13));
    assert!(!followed.blocked);
    let first_only = gate(&root, "app.js", &file(13, 13));
    let text = messages(&first_only);
    assert_eq!(ids(&first_only), ["ARGUS-BLOAT-004"], "{text}");
    assert!(
        text.contains("Ya existía con 13 y esta edición lo empeora a 14"),
        "{text}"
    );
    let hidden = gate(&root, "app.js", &file(19, 13));
    assert_eq!(ids(&hidden), ["ARGUS-BLOAT-004"], "{}", messages(&hidden));
}

const FALLO_A: &str = "function fallo(e, que) {\n  console.error(que, e);\n  return null;\n}\n\n";
const FALLO_B: &str = "function fallo(e, que) {\n  console.warn('b', que);\n  throw e;\n}\n\n";
const PEDIR: &str = "export async function pedir(email) {\n  try {\n    const r = await fetch('/api/pedir', { method: 'POST', body: JSON.stringify({ email }) });\n    if (!r.ok) {\n      return { ok: false, estado: r.status };\n    }\n    return { ok: true, datos: await r.json() };\n  } catch (e) {\n    return fallo(e, 'pedir');\n  }\n}\n";

#[test]
fn editing_a_helper_does_not_turn_a_previous_duplicate_into_a_new_one() {
    let other = PEDIR
        .replace("pedir(", "pedirRegistro(")
        .replace("/api/pedir", "/api/registro");
    let a = format!("{FALLO_A}{PEDIR}");
    let b = format!("{FALLO_B}{other}");
    let root = project("r5_dup_helper", &[("a.ts", &a), ("b.ts", &b)], false);
    assert!(scan_ids(&root).contains(&"ARGUS-DUP-001".to_owned()));
    let edited = a.replace(
        "  return null;\n",
        "  console.error('otra');\n  return null;\n",
    );
    let verdict = gate(&root, "a.ts", &edited);
    assert!(!verdict.blocked, "{}", messages(&verdict));
    let copied = format!("{a}\n{}", PEDIR.replace("pedir(", "pedirOtra("));
    assert_eq!(ids(&gate(&root, "a.ts", &copied)), ["ARGUS-DUP-001"]);
}

#[test]
fn hand_written_data_lines_do_not_make_a_file_generated() {
    let words: Vec<String> = (0..420).map(|i| format!("\"word{i:03}\"")).collect();
    let rules = format!(
        "ALLOWED = [{}]\n\n\ndef run(expr, a, b, c, d, e):\n    return eval(expr)\n",
        words.join(", ")
    );
    let root = project("r5_data_lines", &[], false);
    let verdict = gate(&root, "rules.py", &rules);
    assert_eq!(ids(&verdict), ["ARGUS-BLOAT-003", "ARGUS-SEC-002"]);
    let row = format!(
        "    (\"in{}\", \"out{}\"),\n",
        "x".repeat(170),
        "y".repeat(170)
    );
    let vectors = format!(
        "CASES = [\n{}]\n\n\ndef check(expr, a, b, c, d, e):\n    try:\n        return eval(expr)\n    except Exception:\n        pass\n",
        row.repeat(12)
    );
    let verdict = gate(&root, "vectors.py", &vectors);
    assert_eq!(verdict.report.summary.files_generated, 0);
    assert!(
        ids(&verdict).contains(&"ARGUS-SEC-002"),
        "{}",
        messages(&verdict)
    );
}

#[test]
fn a_bundle_with_multiline_templates_and_a_license_mid_file_is_generated() {
    let code = format!(
        "var a=function(t){{return t+1}};{}\n",
        "a(1);b(2);".repeat(100)
    );
    let shader: String = (0..40).map(|i| format!("uniform vec2 u_{i};\n")).collect();
    let license = "/*!\n Matrix v2.0\n (c) Someone\n License: MIT\n */";
    let bundle = format!("{code}{code}var s=`{shader}`,t={code}{license}var o=1;{code}{code}");
    let root = project("r5_bundle", &[("assets/index.js", &bundle)], false);
    let report = scan(&root);
    assert_eq!(report["summary"]["files_generated"], 1, "{report}");
    assert_eq!(report["summary"]["blocking_issues"], 0);
}

const KW: &str = "def with_timeout(client, timeout):\n    if client is None:\n        raise ValueError(\"no client\")\n    options = client.options()\n    result = client.request(options, timeout=timeout)\n    client.log(result, options)\n    return result\n";

#[test]
fn keyword_names_and_object_keys_are_not_renamed_in_the_fingerprint() {
    let retries = KW
        .replace("with_timeout", "with_retries")
        .replace("timeout", "retries");
    let root = project("r5_kwargs", &[("m.py", KW)], false);
    assert!(!gate(&root, "n.py", &retries).blocked);
    let same_key = KW
        .replace("with_timeout(client, timeout)", "otra(c, t)")
        .replace("client", "c")
        .replace("=timeout", "=t");
    assert_eq!(ids(&gate(&root, "o.py", &same_key)), ["ARGUS-DUP-001"]);
    let ts = "export function conTimeout(client: Client, timeout: number) {\n  if (!client) {\n    throw new Error('sin cliente');\n  }\n  const opciones = client.options();\n  const r = client.request(opciones, { timeout });\n  client.log(r, opciones);\n  return r;\n}\n";
    let ts_root = project("r5_shorthand", &[("a.ts", ts)], false);
    let other = ts
        .replace("conTimeout", "conReintentos")
        .replace("timeout", "retries");
    assert!(!gate(&ts_root, "b.ts", &other).blocked);
    let renamed_value = ts
        .replace("conTimeout", "otra")
        .replace("timeout: number", "t: number")
        .replace("{ timeout }", "{ timeout: t }");
    assert_eq!(
        ids(&gate(&ts_root, "c.ts", &renamed_value)),
        ["ARGUS-DUP-001"]
    );
}

const NOTIFY: &str = "def notify_admins(users, channel):\n    sent = 0\n    for user in users:\n        if user.active and not user.blocked:\n            line = f\"{grant_access(users)}: {user.name}\"\n            channel.send(line, retries=3)\n            sent += 1\n    channel.close()\n    return sent\n";

#[test]
fn the_fields_of_an_fstring_enter_the_fingerprint() {
    let root = project("r5_fstring", &[("m.py", NOTIFY)], false);
    let other = NOTIFY
        .replace("notify_admins", "notify_guests")
        .replace("grant_access", "revoke_access");
    assert!(!gate(&root, "n.py", &other).blocked);
    let attribute = NOTIFY.replace("user.name", "user.email");
    assert!(!gate(&root, "o.py", &attribute).blocked);
    let text_only = NOTIFY
        .replace("notify_admins", "otra")
        .replace("}: {", "} - {");
    let verdict = gate(&root, "p.py", &text_only);
    assert_eq!(ids(&verdict), ["ARGUS-DUP-001"]);
    assert!(messages(&verdict).contains("salvo literales"));
}

const RUN: &str = "def run(expr: str) -> object:\n    try:\n        return eval(expr)\n    except Exception:\n        pass\n";
const KEEP: &str = "def keep(a: int) -> int:\n    return a + 1\n";

#[test]
fn moving_a_function_brings_its_eval_and_empty_catch_as_preexisting() {
    let a = format!("{KEEP}\n\n{RUN}");
    let root = project("r5_move_sec", &[("a.py", &a)], true);
    assert!(!gate(&root, "a.py", KEEP).blocked);
    write(&root, "a.py", KEEP);
    let verdict = gate(&root, "b.py", RUN);
    assert!(!verdict.blocked, "{}", messages(&verdict));
    write(&root, "b.py", RUN);
    assert!(diff_errors(&root).is_empty());
    let ts = "export function parse(raw: any): number {\n  return Number(raw);\n}\n";
    let keep_ts = "export const uno = 1;\n";
    let ts_root = project("r5_move_any", &[("a.ts", &format!("{keep_ts}{ts}"))], true);
    write(&ts_root, "a.ts", keep_ts);
    assert!(!gate(&ts_root, "b.ts", ts).blocked);
}

fn long_py(name: &str, count: usize, op: &str) -> String {
    let lines: String = (0..count)
        .map(|i| format!("    total {op}= x * {i}\n"))
        .collect();
    format!("def {name}(x):\n    total = 0\n{lines}    return total\n")
}

#[test]
fn moving_and_shortening_a_long_function_is_not_new() {
    let a = format!("{KEEP}\n\n{}", long_py("big", 80, "+"));
    let root = project("r5_move_short", &[("a.py", &a)], true);
    write(&root, "a.py", KEEP);
    let verdict = gate(&root, "b.py", &long_py("big", 70, "+"));
    assert!(!verdict.blocked, "{}", messages(&verdict));
    assert!(gate(&root, "b.py", &long_py("big", 90, "+")).blocked);
}

#[test]
fn retouching_the_original_does_not_make_a_copy_count_as_moved() {
    let a = long_py("big", 70, "+");
    let root = project("r5_move_abuse", &[("a.py", &a)], true);
    let retouched = a.replacen("total += x * 3\n", "total -= x * 3\n", 1);
    write(&root, "a.py", &retouched);
    let copy = long_py("big_variant", 70, "+");
    assert_eq!(ids(&gate(&root, "b.py", &copy)), ["ARGUS-BLOAT-002"]);
    write(&root, "b.py", &copy);
    assert!(diff_errors(&root).contains(&("ARGUS-BLOAT-002".into(), "b.py".into())));
}

#[test]
fn renaming_a_module_outside_the_index_keeps_its_problems_preexisting() {
    let filler: String = (0..90)
        .map(|i| format!("def f{i}(a: int) -> int:\n    return a + {i}\n\n\n"))
        .collect();
    let module = format!("{filler}def run(expr: str) -> object:\n    return eval(expr)\n");
    let root = project("r5_rename_module", &[("old_mod.py", &module)], true);
    fs::remove_file(root.join("old_mod.py")).unwrap();
    let verdict = gate(&root, "new_mod.py", &module);
    assert!(!verdict.blocked, "{}", messages(&verdict));
    write(&root, "new_mod.py", &module);
    assert!(diff_errors(&root).is_empty());
    let other = "def g(expr: str) -> object:\n    return eval(expr.strip())\n";
    assert_eq!(ids(&gate(&root, "otro.py", other)), ["ARGUS-SEC-002"]);
}

#[test]
fn a_new_syntax_error_after_a_previous_one_is_new() {
    let base = "def a(x):\n    return x +\n\n\ndef b(y):\n    return y * 2\n";
    let root = project("r5_syntax", &[("m.py", base)], true);
    let broken = "def a(x):\n    return x +\n\n\ndef b(y):\n    if y >\n        return (y * 2\n";
    assert_eq!(ids(&gate(&root, "m.py", broken)), ["ARGUS-SYNTAX-001"]);
    let elsewhere = format!("{base}\n\ndef c(z):\n    return z\n");
    assert!(!gate(&root, "m.py", &elsewhere).blocked);
}

#[test]
fn files_with_spaces_in_their_path_are_audited() {
    let helpers = "export function other() {\n  return 1;\n}\n";
    let main = "import { other } from './sub dir/he lpers.js';\nother();\n";
    let files = [("sub dir/he lpers.js", helpers), ("ma in.js", main)];
    let root = project("r5_spaces", &files, true);
    write(
        &root,
        "ma in.js",
        "import { missing } from './sub dir/he lpers.js';\nmissing();\n",
    );
    let errors = diff_errors(&root);
    assert!(
        errors.contains(&("ARGUS-IMPORT-002".into(), "ma in.js".into())),
        "{errors:?}"
    );
}

#[test]
fn renaming_a_submodule_imported_from_its_package_breaks_the_importer() {
    let files = [
        ("pkg/__init__.py", ""),
        ("pkg/helpers.py", "def ayuda() -> int:\n    return 1\n"),
        ("pkg/main.py", "from . import helpers\n\nhelpers.ayuda()\n"),
    ];
    let root = project("r5_submodule", &files, true);
    fs::rename(root.join("pkg/helpers.py"), root.join("pkg/utils.py")).unwrap();
    let errors = diff_errors(&root);
    assert!(
        errors.contains(&("ARGUS-IMPORT-002".into(), "pkg/main.py".into())),
        "{errors:?}"
    );
}
