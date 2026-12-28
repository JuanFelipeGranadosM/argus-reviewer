#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use argus_reviewer::arena::Language;
use argus_reviewer::clones::{self, fnv1a, CloneIndex};
use argus_reviewer::config::Config;
use argus_reviewer::lexer::lex_file;
use argus_reviewer::reporters::{Diagnostic, Report, Severity};
use argus_reviewer::rules::{self, FileContext};
use argus_reviewer::scan::{clone_index, diff, scan};

const DUP: &str = "ARGUS-DUP-001";

fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    for (path, text) in files {
        write(&root, path, text);
    }
    root
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn dups(report: &Report) -> Vec<&Diagnostic> {
    report.diagnostics.iter().filter(|d| d.id == DUP).collect()
}

fn instruction(d: &Diagnostic) -> &str {
    &d.agent_action.as_ref().unwrap().instruction
}

const PY_ORIGINAL: &str = "\
def total_price(items, tax):
    subtotal = 0
    for item in items:
        if item.active:
            subtotal += item.price * item.quantity
    discount = compute_discount(subtotal)
    return round((subtotal - discount) * (1 + tax), 2)
";

const PY_RENAMED: &str = "\
def sum_cost(rows, rate):
    # Mismo cuerpo con otros nombres locales.
    acc = 0
    for row in rows:
        if row.active:
            acc += row.price * row.quantity
    off = compute_discount(acc)
    return round((acc - off) * (1 + rate), 2)
";

const PY_OTHER_LITERALS: &str = "\
def sum_cost(rows, rate):
    acc = 0
    for row in rows:
        if row.active:
            acc += row.price * row.quantity
    off = compute_discount(acc)
    return round((acc - off) * (2 + rate), 4)
";

const PY_OTHER_CALL: &str = "\
def sum_cost(rows, rate):
    acc = 0
    for row in rows:
        if row.active:
            acc += row.price * row.quantity
    off = compute_tax(acc)
    return round((acc - off) * (1 + rate), 2)
";

#[test]
fn renamed_python_function_is_a_clone_and_the_first_is_not_marked() {
    let root = project(
        "clones_py_renamed",
        &[
            ("a.py", PY_ORIGINAL),
            ("b.py", &format!("\n\n{PY_RENAMED}")),
        ],
    );
    let report = scan(&root, &Config::default()).unwrap();
    let found = dups(&report);
    assert_eq!(found.len(), 1, "{found:?}");
    let d = found[0];
    assert_eq!((d.file.as_str(), d.line_start, d.line_end), ("b.py", 3, 10));
    assert_eq!(d.severity, Severity::Error);
    assert_eq!(d.metric, 1);
    let action = d.agent_action.as_ref().unwrap();
    assert_eq!(action.kind, "reuse_existing");
    assert_eq!(action.lines, (3..=10).collect::<Vec<u32>>());
    assert_eq!(
        action.instruction,
        "Borrar sum_cost (línea 3) y usar total_price de a.py:1, que hace lo mismo."
    );
    assert_eq!(
        d.message,
        "1 función duplicada: `sum_cost` (igual que `total_price` en a.py:1)."
    );
}

#[test]
fn a_different_literal_is_a_type_2_clone() {
    let root = project(
        "clones_py_literals",
        &[("a.py", PY_ORIGINAL), ("b.py", PY_OTHER_LITERALS)],
    );
    let report = scan(&root, &Config::default()).unwrap();
    let found = dups(&report);
    assert_eq!(found.len(), 1);
    assert!(found[0].message.contains("salvo literales"), "{found:?}");
    assert!(instruction(found[0]).starts_with(
        "Borrar sum_cost (línea 1) y usar total_price de a.py:1, que hace lo mismo salvo por los literales"
    ));
}

#[test]
fn a_different_body_or_free_name_is_not_a_clone() {
    let different = "\
def total_price(items, tax):
    subtotal = 0
    for item in items:
        if item.active:
            subtotal -= item.price * item.quantity
    discount = compute_discount(subtotal)
    return round((subtotal - discount) * (1 + tax), 2)
";
    let root = project(
        "clones_py_different",
        &[
            ("a.py", PY_ORIGINAL),
            ("b.py", PY_OTHER_CALL),
            ("c.py", different),
        ],
    );
    let report = scan(&root, &Config::default()).unwrap();
    assert!(dups(&report).is_empty(), "{:?}", dups(&report));
}

#[test]
fn small_functions_are_not_units() {
    let small = "\
class Punto:
    def x(self):
        return self._x

    def y(self):
        return self._x

    def norma(self, otro):
        dx = self.a - otro.a
        return dx * dx
";
    let copy = small.replace("Punto", "Vector");
    let root = project("clones_small", &[("a.py", small), ("b.py", &copy)]);
    let report = scan(&root, &Config::default()).unwrap();
    assert!(dups(&report).is_empty(), "{:?}", dups(&report));
}

const TS_ORIGINAL: &str = "\
export function totalPrice(items: Item[], tax: number): number {
  let subtotal = 0;
  for (const item of items) {
    if (item.active) {
      subtotal += item.price * item.quantity;
    }
  }
  const discount = computeDiscount(subtotal);
  return Math.round((subtotal - discount) * (1 + tax) * 100) / 100;
}
";

const TS_RENAMED: &str = "\
// Copia con otros nombres.
export function sumCost(rows: Item[], rate: number): number {
  let acc = 0;
  for (const row of rows) {
    if (row.active) {
      acc += row.price * row.quantity;
    }
  }
  const off = computeDiscount(acc);
  return Math.round((acc - off) * (1 + rate) * 100) / 100;
}
";

#[test]
fn renamed_typescript_function_is_a_clone() {
    let root = project(
        "clones_ts",
        &[("src/a.ts", TS_ORIGINAL), ("src/b.ts", TS_RENAMED)],
    );
    let report = scan(&root, &Config::default()).unwrap();
    let found = dups(&report);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].file, "src/b.ts");
    assert_eq!(
        instruction(found[0]),
        "Borrar sumCost (línea 2) y usar totalPrice de src/a.ts:1, que hace lo mismo."
    );
}

#[test]
fn an_original_without_export_is_asked_to_be_exported() {
    let private = TS_ORIGINAL.replacen("export ", "", 1);
    let copy = TS_RENAMED.replacen("export ", "", 1);
    let root = project(
        "clones_ts_private",
        &[("src/a.ts", &private), ("src/b.ts", &copy)],
    );
    let report = scan(&root, &Config::default()).unwrap();
    let found = dups(&report);
    assert_eq!(found.len(), 1, "{found:?}");
    let text = instruction(found[0]);
    assert!(
        text.starts_with("Borrar sumCost (línea 2) y usar totalPrice de src/a.ts:1"),
        "{text}"
    );
    assert!(text.contains("totalPrice no lleva `export`"), "{text}");
}

#[test]
fn code_outside_tests_is_the_original_and_tests_are_not_imported() {
    let root = project(
        "clones_test_original",
        &[
            ("tests/test_precios.py", PY_ORIGINAL),
            ("zz/b.py", PY_RENAMED),
        ],
    );
    let report = scan(&root, &Config::default()).unwrap();
    let found = dups(&report);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].file, "tests/test_precios.py");
    assert!(instruction(found[0]).contains("de zz/b.py:1"));

    let root = project(
        "clones_test_original_both",
        &[
            ("tests/test_a.py", PY_ORIGINAL),
            ("tests/test_b.py", PY_RENAMED),
        ],
    );
    let report = scan(&root, &Config::default()).unwrap();
    let found = dups(&report);
    assert_eq!(found.len(), 1, "{found:?}");
    let text = instruction(found[0]);
    assert!(text.contains("que es un archivo de tests"), "{text}");
    assert!(
        text.contains("mover total_price a un módulo de apoyo"),
        "{text}"
    );
}

#[test]
fn block_arrows_and_methods_are_units_and_expression_arrows_are_not() {
    let body = "{\n    let acc = 0;\n    for (const row of rows) {\n      if (row.active) {\n        acc += row.price * row.quantity;\n      }\n    }\n    return Math.round(acc * (1 + rate) * 100) / 100;\n  }";
    let arrows = format!(
        "export const a = (rows: Item[], rate: number) => {body};\nexport const b = (xs: Item[], r: number) => {};\n",
        body.replace("rows", "xs").replace("rate", "r")
    );
    let methods = format!(
        "class C {{\n  uno(rows: Item[], rate: number) {body}\n  dos(rows: Item[], rate: number) {body}\n}}\n"
    );
    let expression = "export const f = (rows: Item[]) =>\n  rows\n    .filter((r) => r.active)\n    .map((r) => r.price * r.quantity)\n    .reduce((a, b) => a + b, 0);\n";
    let root = project(
        "clones_ts_shapes",
        &[
            ("arrows.ts", &arrows),
            ("methods.ts", &methods),
            ("x.ts", expression),
            ("y.ts", expression),
        ],
    );
    let report = scan(&root, &Config::default()).unwrap();
    let found: Vec<(&str, &str)> = dups(&report)
        .iter()
        .map(|d| (d.file.as_str(), instruction(d)))
        .collect();
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(found[0].0, "arrows.ts");
    assert!(found[0].1.contains("usar a de arrows.ts:1"), "{found:?}");
    assert_eq!(found[1].0, "methods.ts");
    let methods = found[1].1;
    assert!(
        methods.starts_with(
            "Sustituir el cuerpo del método uno (línea 2) por una llamada a a de arrows.ts:1"
        ),
        "{found:?}"
    );
    assert!(methods.contains("método dos (línea 11)"), "{found:?}");
}

#[test]
fn same_file_copies_point_to_the_first_and_nested_copies_are_not_repeated() {
    let outer = |name: &str| {
        let inner = PY_ORIGINAL
            .replace("total_price", "calcular")
            .replace('\n', "\n    ");
        format!("def {name}(pedidos):\n    {inner}\n    return [calcular(p, 0.21) for p in pedidos]\n\n")
    };
    let text = format!("{}{}{}", outer("uno"), outer("dos"), outer("tres"));
    let root = project("clones_same_file", &[("m.py", &text)]);
    let report = scan(&root, &Config::default()).unwrap();
    let found = dups(&report);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].metric, 2);
    assert_eq!(
        instruction(found[0]),
        "Borrar dos (línea 12) y usar uno de m.py:1, que hace lo mismo. \
         Borrar tres (línea 23) y usar uno de m.py:1, que hace lo mismo."
    );
}

#[test]
fn order_and_output_are_deterministic() {
    let files = [
        ("z.py", PY_RENAMED),
        ("a/b.py", PY_ORIGINAL),
        ("m.py", PY_OTHER_LITERALS),
    ];
    let root = project("clones_order", &files);
    let first = scan(&root, &Config::default()).unwrap();
    let again = scan(&root, &Config::default()).unwrap();
    assert_eq!(first, again);
    let found: Vec<&str> = dups(&first).iter().map(|d| d.file.as_str()).collect();
    assert_eq!(found, ["m.py", "z.py"]);
    assert!(instruction(dups(&first)[1]).contains("de a/b.py:1, que hace lo mismo."));
}

#[test]
fn fnv1a_matches_the_reference_vectors() {
    assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    assert_eq!(fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
}

#[test]
fn a_proposal_is_checked_against_the_rest_of_the_project() {
    let root = project(
        "clones_proposal",
        &[("lib/util.py", PY_ORIGINAL), ("app.py", "x = 1\n")],
    );
    let config = Config::default();
    let index = clone_index(&root, &config).unwrap();
    assert_eq!(index.len(), 1);
    let source = format!("x = 1\n\n{PY_RENAMED}");
    let lexed = lex_file(&source, Language::Python, Path::new("app.py")).unwrap();
    let units = clones::fingerprints(&source, &lexed, Language::Python);
    let matches = index.matches(&units, "app.py");
    assert_eq!(matches.len(), 1);
    let site = matches[0].unwrap();
    assert_eq!((site.display.as_str(), site.line), ("lib/util.py", 1));
    assert!(index.matches(&units, "lib/util.py")[0].is_none());
    let ctx = FileContext::new("app.py", &source, &lexed, Language::Python, &config)
        .with_clones(Some(&index));
    let found: Vec<Diagnostic> = rules::check(&ctx)
        .into_iter()
        .filter(|d| d.id == DUP)
        .collect();
    assert_eq!(found.len(), 1);
    assert_eq!(
        instruction(&found[0]),
        "Borrar sum_cost (línea 3) y usar total_price de lib/util.py:1, que hace lo mismo."
    );
    let empty = CloneIndex::new();
    let alone = FileContext::new("app.py", &source, &lexed, Language::Python, &config)
        .with_clones(Some(&empty));
    assert!(rules::check(&alone).iter().all(|d| d.id != DUP));
}

#[test]
fn the_rule_can_be_turned_off() {
    let root = project(
        "clones_off",
        &[
            ("a.py", PY_ORIGINAL),
            ("b.py", PY_RENAMED),
            (".argus.toml", "[rules]\n\"ARGUS-DUP-001\" = \"off\"\n"),
        ],
    );
    let config = Config::discover(&root, None).unwrap();
    assert!(dups(&scan(&root, &config).unwrap()).is_empty());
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

#[test]
fn diff_reports_only_new_copies() {
    let root = project(
        "clones_diff",
        &[
            ("a.py", PY_ORIGINAL),
            ("old.py", PY_RENAMED),
            ("b.py", "x = 1\n"),
        ],
    );
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    write(&root, "old.py", &format!("y = 2\n{PY_RENAMED}"));
    write(&root, "b.py", &format!("x = 1\n\n{PY_OTHER_LITERALS}"));
    let report = diff(&root, &Config::default(), "main").unwrap();
    let found: Vec<(&str, u32)> = dups(&report)
        .iter()
        .map(|d| (d.file.as_str(), d.line_start))
        .collect();
    assert_eq!(found, [("b.py", 3)]);
    let incremental = report.summary.incremental.unwrap();
    assert!(incremental.preexisting_issues >= 1);
}

/// `ARGUS_CLONE_DIR=<carpeta> cargo test --test clone_tests corpus -- --ignored --nocapture` cuenta
/// los ARGUS-DUP-001 de una carpeta y muestra uno de cada `ARGUS_CLONE_EVERY` (por defecto 25).
#[test]
#[ignore = "necesita ARGUS_CLONE_DIR"]
fn corpus() {
    let Ok(dir) = std::env::var("ARGUS_CLONE_DIR") else {
        return;
    };
    let report = scan(Path::new(&dir), &Config::default()).unwrap();
    let found = dups(&report);
    let copies: u32 = found.iter().map(|d| d.metric).sum();
    println!(
        "archivos: {}, con duplicadas: {}, funciones duplicadas: {copies}",
        report.summary.files_scanned,
        found.len()
    );
    let every = std::env::var("ARGUS_CLONE_EVERY")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(25);
    for d in found.iter().step_by(every) {
        println!("  {} {}", d.file, instruction(d));
    }
}

#[test]
fn line_endings_do_not_change_the_fingerprints() {
    let source = "const TPL = `uno\ndos`;\n\nexport function pinta(filas) {\n  const salida = [];\n  for (const fila of filas) {\n    if (fila.activa) {\n      salida.push(`<li>\n        ${fila.nombre}\n      </li>`);\n    }\n  }\n  return salida.join(TPL);\n}\n";
    let units = |text: &str| {
        clones::source_units(text, Path::new("a.js"), "a.js", Language::JavaScript)
            .iter()
            .map(|u| (u.hash, u.shape, u.body, u.exact, u.context))
            .collect::<Vec<_>>()
    };
    assert!(!units(source).is_empty());
    assert_eq!(units(source), units(&source.replace('\n', "\r\n")));
}
