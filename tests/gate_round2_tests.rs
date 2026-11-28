//! Correcciones de la ronda 2 de revisión de la puerta (D19): problemas nuevos fuera de las líneas
//! tocadas, renombrados que mejoran, clones que traen sus auxiliares y archivos que parecen generados.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::path::{Path, PathBuf};

use argus_reviewer::config::Config;
use argus_reviewer::gate::{apply_edit, check, Proposal, Verdict};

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
    verdict.report.diagnostics.iter().map(|d| d.id).collect()
}

fn edited(root: &Path, path: &str, old: &str, new: &str) -> Verdict {
    let current = fs::read_to_string(root.join(path)).unwrap();
    gate(root, path, &apply_edit(&current, old, new, false).unwrap())
}

const JS: &str = "export function f(a) {\n  if (a) {\n    return 1;\n  }\n  return 2;\n}\n\nexport function g(b) {\n  return b + 1;\n}\n\nexport function h(c) {\n  return c * 2;\n}\n";
const PY: &str =
    "def f(a):\n    return (a +\n            1)\n\n\ndef g(b):\n    return b + 1\n\n\ndef h(c):\n    return c * 2\n";

#[test]
fn an_unclosed_group_reported_on_an_untouched_line_is_new() {
    let root = project("r2_syntax", &[("m.js", JS), ("m.py", PY)]);
    let js = edited(&root, "m.js", "    return 1;\n  }\n", "    return 1;\n");
    assert_eq!(ids(&js), ["ARGUS-SYNTAX-001"]);
    assert_eq!(js.preexisting, 0);
    let py = edited(&root, "m.py", "            1)\n", "            1\n");
    assert_eq!(ids(&py), ["ARGUS-SYNTAX-001"]);
    let py = edited(&root, "m.py", "    return (a +\n", "    return [(a +\n");
    assert!(py.blocked);
}

#[test]
fn uncommenting_a_long_function_is_new() {
    let body: String = (0..84).map(|i| format!("  values.push({i});\n")).collect();
    let base = format!(
        "export const A = 1;\n/*\nexport function big(values) {{\n{body}}}\n*/\nexport const B = 2;\n"
    );
    let root = project("r2_uncomment", &[("lib.js", &base)]);
    let proposed = base
        .replace("/*\n", "// restaurado\n")
        .replace("}\n*/\n", "}\n// fin\n");
    let verdict = gate(&root, "lib.js", &proposed);
    assert_eq!(ids(&verdict), ["ARGUS-BLOAT-002"]);
    assert_eq!(verdict.preexisting, 0);
}

const TOTAL: &str = "def total(items, factor):\n    acc = 0\n    for item in items:\n        if item.price > 0:\n            acc += item.price * factor\n        else:\n            acc -= 1\n    return round(acc, 2)\n";

#[test]
fn turning_an_earlier_function_into_a_copy_of_a_later_one_is_new() {
    let first = "def first(values, scale):\n    return [v * scale for v in values]\n\n\n";
    let root = project("r2_dup_order", &[("m.py", &format!("{first}{TOTAL}"))]);
    let copy = TOTAL
        .replace("total(items, factor)", "first(rows, k)")
        .replace("items", "rows")
        .replace("item", "r")
        .replace("factor", "k")
        .replace("acc", "out");
    let verdict = gate(&root, "m.py", &format!("{copy}\n\n{TOTAL}"));
    assert_eq!(ids(&verdict), ["ARGUS-DUP-001"]);
}

fn long_function(name: &str, lines: usize) -> String {
    let body: String = (0..lines).map(|i| format!("    total += {i}\n")).collect();
    format!("def {name}(a, b):\n    total = a + b\n{body}    return total\n")
}

#[test]
fn renaming_and_shortening_a_long_function_is_allowed() {
    let base = format!("import os\n\n\n{}", long_function("procesar", 98));
    let root = project("r2_rename_shrink", &[("svc.py", &base)]);
    let shorter = format!("import os\n\n\n{}", long_function("procesar_pedido", 88));
    let verdict = gate(&root, "svc.py", &shorter);
    assert!(!verdict.blocked, "{:?}", ids(&verdict));
    assert!(verdict.preexisting >= 1);
    let longer = format!("import os\n\n\n{}", long_function("procesar_pedido", 108));
    assert!(gate(&root, "svc.py", &longer).blocked);
}

const TOTAL_TS: &str = "(lineas: { precio: number; cantidad: number }[]): number {\n  let total = 0;\n  for (const linea of lineas) {\n    if (linea.cantidad > 0) {\n      total += linea.precio * linea.cantidad;\n    }\n  }\n  return Math.round(total * (1 + IVA) * 100) / 100;\n}\n";

#[test]
fn a_copy_that_brings_its_own_constants_or_helpers_is_a_clone() {
    let util = format!("const IVA = 0.21;\n\nexport function totalConIva{TOTAL_TS}");
    let root = project("r2_bound", &[("src/util.ts", &util)]);
    let copy = format!("const IVA = 0.21;\n\nexport function totalFactura{TOTAL_TS}");
    assert_eq!(ids(&gate(&root, "src/b.ts", &copy)), ["ARGUS-DUP-001"]);
    let same_name = format!("const IVA = 0.16;\n\nexport function totalConIva{TOTAL_TS}");
    let verdict = gate(&root, "src/c.ts", &same_name);
    assert!(!verdict.blocked, "mismo protocolo en cada módulo");
}

#[test]
fn pytest_cases_that_only_change_literals_are_not_duplicates() {
    let case = |name: &str, text: &str| {
        format!("def {name}():\n    result = parse(\"{text}\")\n    assert result.name == \"a\"\n    assert result.size == 2\n    assert result.items == [1, 2]\n    assert result.ok\n    assert not result.errors\n")
    };
    let root = project("r2_pytest", &[]);
    let two = format!(
        "{}\n\n{}",
        case("test_parse_simple", "a b"),
        case("test_parse_spaces", "  a   b ")
    );
    assert!(!gate(&root, "tests/test_parse.py", &two).blocked);
    let exact = format!(
        "{}\n\n{}",
        case("test_parse_simple", "a b"),
        case("test_parse_again", "a b")
    );
    assert!(gate(&root, "tests/test_parse.py", &exact).blocked);
}

#[test]
fn a_copy_with_a_docstring_or_annotations_is_still_a_clone() {
    let root = project("r2_docstring", &[("util.py", TOTAL)]);
    let documented = TOTAL.replace(
        "def total(items, factor):\n",
        "def total(items, factor):\n    \"\"\"Suma los precios.\"\"\"\n",
    );
    assert!(ids(&gate(&root, "svc.py", &documented)).contains(&"ARGUS-DUP-001"));
    let annotated = TOTAL.replace(
        "def total(items, factor):",
        "def total(items: list[Item], *, factor: float) -> dict[str, float]:",
    );
    let annotated = annotated.replace("*, ", "");
    assert!(ids(&gate(&root, "svc2.py", &annotated)).contains(&"ARGUS-DUP-001"));
}

#[test]
fn ordinary_comments_do_not_mark_a_file_as_generated() {
    let root = project("r2_markers", &[("util.py", TOTAL)]);
    for header in [
        "# Do not edit without updating the tests.\n",
        "# Totals generated by the checkout flow.\n",
    ] {
        let verdict = gate(&root, "svc.py", &format!("{header}{TOTAL}"));
        assert!(ids(&verdict).contains(&"ARGUS-DUP-001"), "{header}");
    }
    for header in ["# Code generated by tool. DO NOT EDIT.\n", "# @generated\n"] {
        assert!(!gate(&root, "gen.py", &format!("{header}{TOTAL}")).blocked);
    }
}

#[test]
fn long_comment_lines_or_deep_indentation_do_not_make_a_file_generated() {
    let root = project("r2_generated", &[]);
    let body: String = (0..84).map(|i| format!("  t += {i};\n")).collect();
    let padding: String = (0..90)
        .map(|_| format!("// {}\n", "x".repeat(300)))
        .collect();
    let padded =
        format!("export function larga() {{\n  let t = 0;\n{body}  return t;\n}}\n{padding}");
    assert_eq!(ids(&gate(&root, "mitad.js", &padded)), ["ARGUS-BLOAT-002"]);
    let nested: String = (0..120)
        .map(|depth| format!("{}def f{depth}():\n", "    ".repeat(depth)))
        .collect();
    let verdict = gate(&root, "nuevo.py", &nested);
    assert_eq!(verdict.report.summary.files_scanned, 1);
}

#[test]
fn using_declarations_are_valid_typescript() {
    let root = project("r2_using", &[]);
    let source = "export async function leer(ruta: string): Promise<string> {\n  await using fh = await abrir(ruta);\n  using res = getRes();\n  for (using x of y) {}\n  for (await using z of w) {}\n  using(res);\n  return fh.texto();\n}\n";
    let verdict = gate(&root, "leer.ts", source);
    assert!(!verdict.blocked, "{:?}", ids(&verdict));
}
