//! Ronda 6 de revisión de la puerta (D19), lo que no depende de la identidad: qué archivo cuenta como
//! generado (solo el código minificado, medido sin cadenas ni comentarios), los campos de los
//! f-strings en la huella de clones y las formas indirectas de `eval`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::path::{Path, PathBuf};

use argus_reviewer::config::Config;
use argus_reviewer::gate::{check, Proposal, Verdict};
use argus_reviewer::reporters::Severity;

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

fn analyzed(verdict: &Verdict) -> bool {
    verdict.report.summary.files_generated == 0 && verdict.report.summary.files_scanned == 1
}

#[test]
fn an_i18n_object_with_identifier_keys_is_analyzed() {
    let root = project("r6_i18n", &[]);
    let keys: String = (0..14)
        .map(|i| {
            format!(
                "  clave{i}: \"{} ({i})\",\n",
                "texto de interfaz ".repeat(18)
            )
        })
        .collect();
    let es = format!("export const es = {{\n{keys}}};\n\nexport function t(key) {{\n  return es[key] ?? eval(key);\n}}\n");
    let verdict = gate(&root, "es.js", &es);
    assert!(analyzed(&verdict));
    assert_eq!(ids(&verdict), ["ARGUS-SEC-002"]);
}

#[test]
fn one_long_hand_written_line_does_not_make_a_file_generated() {
    let root = project("r6_one_line", &[("tipo.js", "export const Tipo = {};\n")]);
    let entries: Vec<String> = (0..300).map(|i| format!("K{i}: Tipo.V{i}")).collect();
    let map = format!(
        "import {{ Tipo }} from './tipo.js';\nexport const MAPA = {{ {} }};\nexport function run(code) {{ return eval(code); }}\n",
        entries.join(", ")
    );
    let verdict = gate(&root, "map.js", &map);
    assert!(analyzed(&verdict), "{}", messages(&verdict));
    assert_eq!(ids(&verdict), ["ARGUS-SEC-002"]);
    let minified = format!("/*! licencia */\n{}\n", "var a=1;".repeat(2_000));
    assert_eq!(
        gate(&root, "vendor.js", &minified)
            .report
            .summary
            .files_generated,
        1
    );
}

fn long_function(language: &str) -> String {
    if language == "py" {
        let body: String = (0..120)
            .map(|i| format!("    total += x * {i}\n"))
            .collect();
        return format!("def procesar(x):\n    total = 0\n{body}    eval(x)\n    return total\n");
    }
    let body: String = (0..84).map(|i| format!("  total += x * {i};\n")).collect();
    format!("export function calcular(x: number): number {{\n  let total = 0;\n{body}  eval('x');\n  return total;\n}}\n")
}

#[test]
fn long_strings_and_trailing_comments_do_not_make_code_lines_long() {
    let root = project("r6_long_strings", &[]);
    let blob = "QUJD".repeat(7_000);
    let comments = long_function("py").replacen(
        "    total = 0\n",
        &format!("    total = 0  # {}\n", "x".repeat(60_000)),
        1,
    );
    let icons: String = (0..3)
        .map(|i| format!("ICONO_{i} = base64.b64decode(\"{blob}\")\n"))
        .collect();
    let python = format!("import base64\n\n{icons}\n\n{}", long_function("py"));
    let svg: String = (0..3)
        .map(|i| format!("export const Icono{i} = () => <svg viewBox=\"0 0 24 24\"><path d=\"{blob}\" /></svg>;\n"))
        .collect();
    let tsx = format!("{svg}\n{}", long_function("ts"));
    for (path, text) in [
        ("m.py", comments),
        ("iconos.py", python),
        ("iconos.tsx", tsx),
    ] {
        let verdict = gate(&root, path, &text);
        assert!(analyzed(&verdict), "{path}");
        let found = ids(&verdict);
        assert!(found.contains(&"ARGUS-BLOAT-002"), "{path}: {found:?}");
        assert!(found.contains(&"ARGUS-SEC-002"), "{path}: {found:?}");
    }
}

const SHOW: &str = "def show_enabled(user, count):\n    if user is None:\n        raise ValueError(\"no user\")\n    name = user.name.strip()\n    line = f\"{name}: {count} items\"\n    user.log(line)\n    return line\n";

#[test]
fn the_expressions_of_fstring_fields_enter_the_fingerprint() {
    let root = project("r6_fstring_ops", &[("m.py", SHOW)]);
    for field in [
        "not count",
        "-count",
        "count()",
        "count[0]",
        "count * 2",
        "count == 0",
        "count!r",
    ] {
        let other = SHOW
            .replace("show_enabled", "show_other")
            .replace("{count}", &format!("{{{field}}}"));
        let verdict = gate(&root, "n.py", &other);
        assert!(!verdict.blocked, "{field}: {}", messages(&verdict));
    }
    let method = SHOW
        .replace("show_enabled", "show_other")
        .replace("{name}", "{user.name()}");
    let original = SHOW.replace("{name}", "{user.name}");
    let methods = project("r6_fstring_call", &[("m.py", &original)]);
    assert!(!gate(&methods, "n.py", &method).blocked);
    let same = SHOW.replace("show_enabled", "show_copy");
    assert_eq!(ids(&gate(&root, "o.py", &same)), ["ARGUS-DUP-001"]);
}

#[test]
fn renaming_the_locals_of_an_fstring_keeps_its_literals_equal() {
    let root = project("r6_fstring_exact", &[("m.py", SHOW)]);
    let renamed = SHOW
        .replace("show_enabled(user, count)", "describe(u, n)")
        .replace("if user is", "if u is")
        .replace("name = user.name", "nm = u.name")
        .replace("{name}: {count}", "{nm}: {n}")
        .replace("user.log", "u.log");
    let verdict = gate(&root, "n.py", &renamed);
    let text = messages(&verdict);
    assert_eq!(ids(&verdict), ["ARGUS-DUP-001"], "{text}");
    assert!(!text.contains("salvo literales"), "{text}");
    assert!(!text.contains("valores que cambian"), "{text}");
}

#[test]
fn eval_through_the_global_object_an_alias_or_an_indirect_call_is_dynamic_eval() {
    let root = project("r6_eval_forms", &[]);
    for (i, body) in [
        "return window.eval(s);",
        "return globalThis.eval(s);",
        "return self.eval(s);",
        "return (0, eval)(s);",
        "return Function(s)();",
        "const g = eval;\n  return g(s);",
    ]
    .iter()
    .enumerate()
    {
        let ts = format!("export function f(s: string): unknown {{\n  {body}\n}}\n");
        assert_eq!(
            ids(&gate(&root, &format!("j{i}.ts"), &ts)),
            ["ARGUS-SEC-002"],
            "{body}"
        );
    }
    let method =
        "export function f(m: Record<string, () => number>): number {\n  return m.eval();\n}\n";
    assert!(!gate(&root, "m.ts", method).blocked);
    for (i, body) in [
        "import builtins\n\n\ndef f(s: str) -> object:\n    return builtins.eval(s)\n",
        "def f(s: str) -> object:\n    g = eval\n    return g(s)\n",
        "def f(s: str) -> object:\n    return __builtins__.exec(s)\n",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(
            ids(&gate(&root, &format!("p{i}.py"), body)),
            ["ARGUS-SEC-002"],
            "{body}"
        );
    }
    let model = "def f(model: object) -> object:\n    return model.eval()\n";
    assert!(!gate(&root, "model.py", model).blocked);
}
