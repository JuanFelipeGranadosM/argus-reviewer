//! Correcciones de la ronda 3 de revisión de la puerta (D19): duplicados previos que se renombran o
//! reordenan, firmas en varias líneas, funciones movidas entre archivos (también en `argus diff` y el
//! `Stop`), clones que se traen su contexto, tipos o forma, flujos NTFS y JSX como valor de atributo.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use argus_reviewer::config::Config;
use argus_reviewer::gate::{check, Proposal, Verdict};
use argus_reviewer::reporters::Severity;
use serde_json::{json, Value};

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

/// Los bloqueantes: los avisos (ARGUS-TYPE-003) no deciden nada aquí.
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

fn pre(root: &Path, file: &str, content: &str) -> String {
    let event: Value = json!({
        "cwd": root,
        "hook_event_name": "PreToolUse",
        "tool_name": "Write",
        "tool_input": { "file_path": file, "content": content },
    });
    argus(&["hook", "claude", "pre"], root, &event.to_string()).1
}

fn stop(root: &Path) -> String {
    let event = json!({ "cwd": root, "hook_event_name": "Stop" });
    argus(&["hook", "claude", "stop"], root, &event.to_string()).1
}

fn long_py(name: &str, lines: usize) -> String {
    let body: String = (0..lines).map(|i| format!("    total += {i}\n")).collect();
    format!("def {name}(a: int, b: int) -> int:\n    total = a + b\n{body}    return total\n")
}

const SUMA: &str = "def suma_pos(items, factor):\n    acc = 0\n    for item in items:\n        if item.price > 0:\n            acc += item.price * factor\n        else:\n            acc -= 1\n    return round(acc, 2)\n";

#[test]
fn renaming_or_reordering_a_preexisting_duplicate_is_allowed() {
    let copy = SUMA.replace("suma_pos(", "suma_pos2(");
    let base = format!("{SUMA}\n\n{copy}");
    let root = project("r3_dup_rename", &[("m.py", &base)], false);
    let renamed = base.replacen("def suma_pos(", "def sumar_positivos(", 1);
    let verdict = gate(&root, "m.py", &renamed);
    assert!(!verdict.blocked, "{}", messages(&verdict));
    assert_eq!(verdict.preexisting, 1);
    let reordered = format!("{copy}\n\n{SUMA}");
    assert!(!gate(&root, "m.py", &reordered).blocked);
    let third = format!("{base}\n\n{}", SUMA.replace("suma_pos(", "suma_pos3("));
    assert_eq!(ids(&gate(&root, "m.py", &third)), ["ARGUS-DUP-001"]);
}

#[test]
fn two_new_files_with_the_same_function_are_one_duplicate_in_diff() {
    let root = project("r3_dup_mutual", &[("base.py", "x = 1\n")], true);
    write(&root, "a.py", SUMA);
    write(&root, "b.py", SUMA);
    let (_, out) = argus(&["diff", ".", "--format", "agent"], &root, "");
    let report: Value = serde_json::from_str(&out).unwrap();
    let dups: Vec<&Value> = report["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["id"] == "ARGUS-DUP-001")
        .collect();
    assert_eq!(dups.len(), 1, "{out}");
    assert_eq!(dups[0]["file"], "b.py");
}

#[test]
fn growing_a_multiline_signature_is_new() {
    let params = |n: usize| -> String { (0..n).map(|i| format!("    p{i},\n")).collect() };
    let base = format!("def build(\n{}):\n    return p0\n", params(6));
    let root = project("r3_params", &[("m.py", &base)], false);
    let grown = format!("def build(\n{}):\n    return p0\n", params(9));
    let verdict = gate(&root, "m.py", &grown);
    assert_eq!(ids(&verdict), ["ARGUS-BLOAT-003"]);
    assert!(messages(&verdict).contains("Ya existía con 6"));
}

const IVA: &str = "def _redondea(valor):\n    return round(valor, 2)\n\n\ndef total_con_iva(lineas):\n    total = 0\n    for linea in lineas:\n        if linea.cantidad > 0:\n            total += linea.precio * linea.cantidad\n    return _redondea(total * 1.21)\n";

#[test]
fn a_copy_that_brings_its_helpers_with_the_same_name_is_a_clone() {
    let root = project("r3_bound_copy", &[("util.py", IVA)], false);
    assert_eq!(ids(&gate(&root, "factura.py", IVA)), ["ARGUS-DUP-001"]);
    let own_helper = IVA.replace("round(valor, 2)", "round(valor, 4)");
    assert!(!gate(&root, "factura2.py", &own_helper).blocked);
}

#[test]
fn growing_a_long_function_after_an_unrelated_edit_is_new() {
    let base = format!("import os\n\n\n{}\n\nX = 1\n", long_py("procesar", 70));
    let root = project("r3_grow_after_edit", &[("m.py", &base)], true);
    write(&root, "m.py", &base.replace("X = 1", "X = 2"));
    let notes: String = (0..40).map(|i| format!("    total += {i}\n")).collect();
    let grown = base
        .replace("X = 1", "X = 2")
        .replace("    total += 10\n", &format!("    total += 10\n{notes}"));
    assert_eq!(ids(&gate(&root, "m.py", &grown)), ["ARGUS-BLOAT-002"]);
}

#[test]
fn a_moved_long_function_passes_stop_and_diff() {
    let base = format!(
        "{}\n\ndef otra(x):\n    return x\n",
        long_py("procesar", 90)
    );
    let root = project("r3_move_stop", &[("svc.py", &base)], true);
    write(&root, "svc.py", "def otra(x):\n    return x\n");
    let moved = long_py("procesar", 90);
    assert!(!gate(&root, "pedidos.py", &moved).blocked);
    write(&root, "pedidos.py", &moved);
    assert!(!stop(&root).contains("block"), "{}", stop(&root));
    let (code, out) = argus(&["diff", ".", "--format", "human"], &root, "");
    assert_eq!(code, Some(0), "{out}");
    let copy = format!("{base}\n");
    write(&root, "svc.py", &copy);
    assert!(gate(&root, "pedidos2.py", &moved).blocked);
}

#[test]
fn local_annotations_and_match_captures_are_renamed() {
    let util = "def nombres(usuarios):\n    salida: list[str] = []\n    for usuario in usuarios:\n        if usuario.activo and usuario.nombre:\n            salida.append(usuario.nombre.strip().title())\n    salida.sort()\n    return salida\n";
    let root = project("r3_alpha", &[("util.py", util)], false);
    let copy = util.replace("nombres", "activos").replace("salida", "res");
    assert_eq!(ids(&gate(&root, "svc.py", &copy)), ["ARGUS-DUP-001"]);
    let matcher = "def punto(valor):\n    match valor:\n        case {\"x\": x, \"y\": y}:\n            return x + y + x * y\n        case [primero, *resto]:\n            return primero + len(resto) + primero\n    return 0\n";
    let root = project("r3_match", &[("util.py", matcher)], false);
    let copy = matcher
        .replace("punto", "otro")
        .replace("primero", "cabeza")
        .replace("resto", "cola")
        .replace("x", "a")
        .replace("y", "b");
    assert_eq!(ids(&gate(&root, "svc.py", &copy)), ["ARGUS-DUP-001"]);
}

const TOTAL_TS: &str = "export function totalLineas(lineas: Linea[], tasa: number) {\n  let total = 0;\n  for (const linea of lineas) {\n    if (linea.activa && linea.cantidad > 0) {\n      total += linea.precio * linea.cantidad * tasa;\n    }\n  }\n  return Math.round(total * 100) / 100;\n}\n";

#[test]
fn types_and_the_shape_of_a_js_unit_do_not_hide_a_copy() {
    let root = project("r3_ts_shapes", &[("src/util.ts", TOTAL_TS)], false);
    let body = TOTAL_TS.split_once(") {").unwrap().1;
    let typed = TOTAL_TS
        .replace("totalLineas", "otra")
        .replace("tasa: number)", "tasa: number): number")
        .replace("Linea[]", "ReadonlyArray<Linea>");
    let untyped = format!("export function otra(lineas, tasa) {{{body}");
    let arrow = format!("export const otra = (lineas, tasa) => {{{body}");
    let method = format!("export class Caja {{\n  otra(lineas, tasa) {{{body}}}\n");
    for (path, copy) in [
        ("src/b.ts", typed),
        ("src/c.js", untyped),
        ("src/d.js", arrow),
        ("src/e.js", method),
    ] {
        let verdict = gate(&root, path, &copy);
        assert_eq!(ids(&verdict), ["ARGUS-DUP-001"], "{path}");
    }
}

#[test]
fn a_new_long_function_does_not_take_the_place_of_a_shortened_one() {
    let base = format!("{}\n\n{}", long_py("procesar", 98), long_py("ayuda", 5));
    let root = project("r3_launder", &[("m.py", &base)], false);
    let exportar = long_py("exportar", 90).replace("+=", "-=");
    let proposed = format!(
        "{}\n\n{}\n\n{exportar}",
        long_py("procesar", 60),
        long_py("ayuda", 5)
    );
    assert_eq!(ids(&gate(&root, "m.py", &proposed)), ["ARGUS-BLOAT-002"]);
    let renamed = format!("{}\n\n{}", long_py("pedido", 90), long_py("ayuda", 5));
    assert!(!gate(&root, "m.py", &renamed).blocked);
}

#[test]
fn moving_an_any_to_another_function_is_new() {
    let base = "export function a(x: any): number {\n  return 1;\n}\n\nexport function b(y: string): number {\n  return 2;\n}\n";
    let root = project("r3_any", &[("m.ts", base)], false);
    let moved = base
        .replace("x: any", "x: string")
        .replace("y: string", "y: any");
    assert_eq!(ids(&gate(&root, "m.ts", &moved)), ["ARGUS-TYPE-002"]);
    let renamed = base.replace("function a(", "function a2(");
    assert!(!gate(&root, "m.ts", &renamed).blocked);
}

#[test]
fn a_duplicated_method_gets_an_applicable_instruction() {
    let pedido = "class Pedido:\n    def __init__(self, id, cliente, total, estado, creado):\n        self.id = id\n        self.cliente = cliente\n        self.total = total\n        self.estado = estado\n        self.creado = creado\n";
    let root = project("r3_method", &[("models/pedido.py", pedido)], false);
    let factura = pedido.replace("Pedido", "Factura");
    let verdict = gate(&root, "models/factura.py", &factura);
    assert_eq!(ids(&verdict), ["ARGUS-DUP-001"]);
    assert!(messages(&verdict).contains("Un método no se importa"));
}

#[test]
fn a_jsx_element_can_be_an_attribute_value() {
    let root = project("r3_jsx", &[], false);
    let verdict = gate(
        &root,
        "a.tsx",
        "export const a = <a b=<span /> c=<i>x</i> />;\n",
    );
    assert!(!verdict.blocked, "{}", messages(&verdict));
}

#[test]
fn outside_git_a_moved_long_function_says_why_it_blocks() {
    let root = std::env::temp_dir().join("argus_r3_loose_move");
    let _ = fs::remove_dir_all(&root);
    write(
        &root, "m.py", "x = 1
",
    );
    let file = root.join("nuevo.py");
    let out = pre(&root, file.to_str().unwrap(), &long_py("procesar", 90));
    let _ = fs::remove_dir_all(&root);
    assert!(
        out.contains("deny") && out.contains("Fuera de un repositorio git"),
        "{out}"
    );
}

#[cfg(windows)]
#[test]
fn ntfs_stream_names_do_not_skip_the_gate() {
    let root = project("r3_streams", &[("a.py", "x = 1\n")], true);
    let config = root.join(".argus.toml::$DATA");
    let off = "[gate]\nenabled = false\n";
    assert!(pre(&root, config.to_str().unwrap(), off).contains("deny"));
    let long = root.join("nuevo.py::$DATA");
    assert!(pre(&root, long.to_str().unwrap(), &long_py("procesar", 90)).contains("deny"));
    let hidden = root.join("a.py:oculto");
    assert!(pre(&root, hidden.to_str().unwrap(), "x = 2\n").contains("flujos alternativos"));
    let marker = root.join("pkg").join(".git::$DATA");
    assert!(pre(&root, marker.to_str().unwrap(), "gitdir: x\n").contains("deny"));
}
