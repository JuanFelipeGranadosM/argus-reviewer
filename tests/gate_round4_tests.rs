//! Correcciones de la ronda 4 de revisión de la puerta (D19): el original de una copia entre archivos
//! cambiados es el que ya estaba en la base, un renombrado solo hereda el problema de una función que
//! ya no existe, los `eval` y capturas vacías se identifican por su función, y los clones que renombran
//! o retocan las auxiliares que se traen, las flechas sin paréntesis y los métodos que no usan `self`.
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

fn lines_py(name: &str, count: usize, text: &str) -> String {
    let body: String = (0..count)
        .map(|i| format!("    {text}{i} = a + {i}\n"))
        .collect();
    format!("def {name}(a):\n{body}    return a\n")
}

const TOTAL: &str = "def total(items, factor):\n    s = 0\n    for it in items:\n        if it > 0:\n            s += it * factor\n        else:\n            s -= 1\n    return s\n";

#[test]
fn a_new_copy_is_new_even_if_the_original_file_also_changed() {
    let root = project("r4_dup_both_changed", &[("svc.py", TOTAL)], true);
    write(&root, "svc.py", &format!("import os\n{TOTAL}"));
    write(&root, "otro.py", TOTAL);
    let errors = diff_errors(&root);
    assert_eq!(errors, [("ARGUS-DUP-001".into(), "otro.py".into())]);
    let (_, human) = argus(&["diff", ".", "--format", "human"], &root, "");
    assert!(human.contains("igual que `total` en svc.py:2"), "{human}");
    assert!(stop(&root).contains("ARGUS-DUP-001 otro.py"));
}

#[test]
fn an_arrow_without_parentheses_does_not_hide_a_copy() {
    let util = "export function totales(lineas) {\n  const activas = lineas.filter((l) => l.activa);\n  let total = 0;\n  for (const l of activas) {\n    total += l.precio * l.cantidad;\n  }\n  return Math.round(total * 100) / 100;\n}\n";
    let root = project("r4_arrow_parens", &[("src/util.js", util)], false);
    let copy = util.replace("totales", "otros").replace("(l) =>", "l =>");
    assert_eq!(ids(&gate(&root, "src/b.js", &copy)), ["ARGUS-DUP-001"]);
}

#[test]
fn shortening_one_function_does_not_let_another_grow_past_the_budget() {
    let base = format!(
        "{}\n\n{}",
        lines_py("grande", 128, "g"),
        lines_py("pequena", 55, "p")
    );
    let root = project("r4_swap_long", &[("m.py", &base)], true);
    let extra: String = (0..45).map(|i| format!("    q{i} = a * {i}\n")).collect();
    let pequena =
        lines_py("pequena", 55, "p").replace("    return a\n", &format!("{extra}    return a\n"));
    let proposed = format!("{}\n\n{pequena}", lines_py("grande", 60, "g"));
    let verdict = gate(&root, "m.py", &proposed);
    assert_eq!(ids(&verdict), ["ARGUS-BLOAT-002"], "{}", messages(&verdict));
    assert!(messages(&verdict).contains("`pequena`"));
    write(&root, "m.py", &proposed);
    assert!(stop(&root).contains("ARGUS-BLOAT-002"));
    assert_eq!(
        diff_errors(&root),
        [("ARGUS-BLOAT-002".into(), "m.py".into())]
    );
}

const IVA: &str = "def _redondea(valor):\n    return round(valor, 2)\n\n\ndef total_con_iva(lineas):\n    total = 0\n    for linea in lineas:\n        if linea.cantidad > 0:\n            total += linea.precio * linea.cantidad\n    return _redondea(total * 1.21)\n";

#[test]
fn retouching_or_renaming_the_helpers_a_copy_brings_does_not_hide_it() {
    let root = project("r4_bound_helpers", &[("util.py", IVA)], false);
    let variants = [
        IVA.replace(
            "(valor):\n    return round(valor, 2)",
            "(v):\n    return round(v, 2)",
        ),
        IVA.replace(
            "(valor):\n",
            "(valor):\n    \"\"\"Redondea a céntimos.\"\"\"\n",
        ),
        IVA.replace(
            "def _redondea(valor):",
            "def _redondea(valor: float) -> float:",
        ),
        IVA.replace("_redondea", "_centimos"),
        IVA.replace("_redondea", "_centimos")
            .replace("total_con_iva", "importe")
            .replace("linea", "l"),
    ];
    for (at, copy) in variants.iter().enumerate() {
        let verdict = gate(&root, &format!("factura{at}.py"), copy);
        assert_eq!(ids(&verdict), ["ARGUS-DUP-001"], "{copy}");
        assert!(!messages(&verdict).contains("salvo literales"), "{copy}");
    }
    let own_helper = IVA.replace("round(valor, 2)", "round(valor, 4)");
    assert!(!gate(&root, "propia.py", &own_helper).blocked);
}

#[test]
fn renaming_a_module_constant_does_not_hide_a_ts_copy() {
    let body = "(lineas: Linea[]): number {\n  let total = 0;\n  for (const linea of lineas) {\n    if (linea.cantidad > 0) {\n      total += linea.precio * linea.cantidad;\n    }\n  }\n  return Math.round(total * (1 + IVA) * 100) / 100;\n}\n";
    let util = format!("const IVA = 0.21;\n\nexport function totalConIva{body}");
    let root = project("r4_bound_const", &[("src/util.ts", &util)], false);
    let copy = util
        .replace("IVA", "TASA_IVA")
        .replace("totalConIva", "totalFactura");
    assert_eq!(ids(&gate(&root, "src/c.ts", &copy)), ["ARGUS-DUP-001"]);
    let other = util
        .replace("0.21", "0.10")
        .replace("IVA", "TASA")
        .replace("totalConIva", "totalFactura");
    assert!(!gate(&root, "src/d.ts", &other).blocked);
}

const PRECIOS: &str = "def total_pedido(items, descuento):\n    total = 0\n    for item in items:\n        if item.cantidad > 0:\n            total += item.precio * item.cantidad\n    if descuento:\n        total -= total * descuento\n    return round(total, 2)\n";

#[test]
fn prose_in_the_header_does_not_mark_a_file_as_generated() {
    let root = project("r4_prose_header", &[("util/precios.py", PRECIOS)], false);
    let copy = PRECIOS.replace("total_pedido", "calc");
    for header in [
        "\"\"\"Exporta los pedidos a CSV. The output file is generated in the reports folder.\"\"\"\n",
        "# Helpers to parse auto-generated invoice numbers.\n",
        "\"\"\"Do not edit this file without updating the tests.\"\"\"\n",
        "\"\"\"Totales. Do not modify, the tests depend on it.\"\"\"\n",
        "\"\"\"Utilidades.\n\nNOTE: do not modify, see ADR-12.\n\"\"\"\n",
    ] {
        let verdict = gate(&root, "app/x.py", &format!("{header}\n{copy}"));
        assert_eq!(ids(&verdict), ["ARGUS-DUP-001"], "{header}");
    }
    let original = format!("\"\"\"Prices for auto-generated orders.\"\"\"\n\n{PRECIOS}");
    let root = project(
        "r4_prose_original",
        &[("util/precios.py", &original)],
        false,
    );
    assert_eq!(ids(&gate(&root, "app/x.py", &copy)), ["ARGUS-DUP-001"]);
    for header in [
        "# This file is automatically generated. DO NOT EDIT.\n",
        "# DO NOT EDIT THIS FILE\n",
    ] {
        assert!(
            !gate(&root, "gen.py", &format!("{header}{copy}")).blocked,
            "{header}"
        );
    }
}

#[test]
fn moving_an_eval_or_an_empty_catch_to_another_function_is_new() {
    let base = "def a(x):\n    return eval(x)\n\n\ndef b(y):\n    return len(y)\n";
    let root = project("r4_eval_move", &[("m.py", base)], false);
    let moved = base
        .replace("return eval(x)", "return int(x)")
        .replace("return len(y)", "return eval(y)");
    assert_eq!(ids(&gate(&root, "m.py", &moved)), ["ARGUS-SEC-002"]);
    let ts = "export function a(x: string): number {\n  try {\n    return JSON.parse(x);\n  } catch (e) {}\n  return 0;\n}\n\nexport function b(y: string): number {\n  try {\n    return Number(y);\n  } catch (e) {\n    throw e;\n  }\n}\n";
    let root = project("r4_catch_move", &[("m.ts", ts)], false);
    let moved = ts
        .replace(
            "  } catch (e) {}\n  return 0;",
            "  } catch (e) {\n    throw e;\n  }\n  return 0;",
        )
        .replace(
            "  } catch (e) {\n    throw e;\n  }\n}",
            "  } catch (e) {}\n  return 1;\n}",
        );
    assert_eq!(ids(&gate(&root, "m.ts", &moved)), ["ARGUS-SEC-001"]);
}

#[test]
fn renaming_a_function_keeps_its_eval_and_its_parameters_preexisting() {
    let evals =
        "def leer(texto):\n    datos = texto.strip()\n    return eval(datos)\n\n\nleer('1')\n";
    let root = project("r4_eval_rename", &[("m.py", evals)], false);
    let renamed = evals.replace("leer", "interpretar");
    let verdict = gate(&root, "m.py", &renamed);
    assert!(!verdict.blocked, "{}", messages(&verdict));
    let base = "def procesar(a, b, c, d, e, f):\n    return a + b + c + d + e + f\n\n\nprocesar(1, 2, 3, 4, 5, 6)\n";
    let root = project("r4_params_rename", &[("m.py", base)], false);
    let only_def = base.replace("def procesar(", "def calcular(");
    assert!(!gate(&root, "m.py", &only_def).blocked);
    let everywhere = base.replace("procesar", "calcular");
    assert!(!gate(&root, "m.py", &everywhere).blocked);
    let shrunk_and_grown =
        "def procesar(a, b):\n    return a + b\n\n\ndef otra(a, b, c, d, e, f):\n    return a\n";
    assert_eq!(
        ids(&gate(&root, "m.py", shrunk_and_grown)),
        ["ARGUS-BLOAT-003"]
    );
}

const VALIDAR: &str = "def _log(msg):\n    print(msg)\n\n\nclass A:\n    def validar(self, cookie, request):\n        if cookie.version > 0 and request.unverifiable:\n            _log(\"   third-party cookie\")\n            return False\n        if cookie.secure and not request.is_secure:\n            _log(\"   secure cookie\")\n            return False\n        return True\n\n\nclass B:\n    def validar(self, cookie, request):\n        if cookie.version > 0 and request.unverifiable:\n            _log(\"   third-party RFC 2965 cookie\")\n            return False\n        if cookie.secure and not request.is_secure:\n            _log(\"   secure cookie only\")\n            return False\n        return True\n";

#[test]
fn renaming_the_helper_of_preexisting_duplicates_is_allowed() {
    let root = project("r4_dup_helper_rename", &[("m.py", VALIDAR)], false);
    let renamed = VALIDAR.replace("_log", "_traza");
    let verdict = gate(&root, "m.py", &renamed);
    assert!(!verdict.blocked, "{}", messages(&verdict));
    assert!(verdict.preexisting >= 1);
    let third = renamed.replace("class B:", "class C:\n    def validar(self, cookie, request):\n        if cookie.version > 1 and request.unverifiable:\n            _traza(\"   otra\")\n            return False\n        if cookie.secure and not request.is_secure:\n            _traza(\"   otra mas\")\n            return False\n        return True\n\n\nclass B:");
    assert_eq!(ids(&gate(&root, "m.py", &third)), ["ARGUS-DUP-001"]);
}

#[test]
fn an_async_js_function_is_not_a_method() {
    let api = "export async function obtenerA(url: string) {\n  const respuesta = await fetch(url, { headers: { accept: \"application/json\" } });\n  if (!respuesta.ok) {\n    throw new Error(`HTTP ${respuesta.status}`);\n  }\n  const datos = await respuesta.json();\n  return datos.items.filter((item: { activo: boolean }) => item.activo);\n}\n";
    let root = project("r4_async_js", &[], false);
    let both = format!("{api}\n{}", api.replace("obtenerA", "obtenerB"));
    let verdict = gate(&root, "src/api.ts", &both);
    assert_eq!(ids(&verdict), ["ARGUS-DUP-001"]);
    assert!(
        messages(&verdict).contains("Borrar obtenerB"),
        "{}",
        messages(&verdict)
    );
}

#[test]
fn long_string_constants_do_not_hide_the_code_next_to_them() {
    let prompts: String = (0..14)
        .map(|i| {
            format!(
                "PROMPT_{i} = \"{}\"\n",
                "texto de la instrucción ".repeat(14)
            )
        })
        .collect();
    let source = format!("{prompts}\n\ndef ejecutar(expr):\n    return eval(expr)\n");
    let root = project("r4_prompts", &[], false);
    assert_eq!(
        ids(&gate(&root, "app/prompts.py", &source)),
        ["ARGUS-SEC-002"]
    );
}

#[test]
fn a_module_function_copied_as_a_method_that_ignores_self_is_a_copy() {
    let root = project("r4_self", &[("util/precios.py", PRECIOS)], false);
    let body = PRECIOS
        .replace("\n", "\n    ")
        .replace("(items,", "(self, items,");
    let method = format!("class Pedido:\n    {}", body.trim_end());
    let verdict = gate(&root, "app/pedido.py", &format!("{method}\n"));
    assert_eq!(ids(&verdict), ["ARGUS-DUP-001"]);
    assert!(messages(&verdict).contains("Sustituir el cuerpo del método"));
    let uses_self = method.replace("if descuento:", "if self.descuento:");
    assert!(!gate(&root, "app/otro.py", &format!("{uses_self}\n")).blocked);
}

#[test]
fn hand_written_code_in_hidden_or_build_named_folders_is_checked() {
    let root = project("r4_hidden", &[("app/a.py", "x = 1\n")], false);
    let code = "def run(cmd):\n    return eval(cmd)\n";
    for path in [
        ".github/scripts/run.py",
        "src/build/run.py",
        "lib/target/run.py",
    ] {
        assert_eq!(ids(&gate(&root, path, code)), ["ARGUS-SEC-002"], "{path}");
    }
    for path in ["build/run.py", "node_modules/x/run.py", ".venv/x/run.py"] {
        assert!(!gate(&root, path, code).blocked, "{path}");
    }
}

#[test]
fn the_move_hint_only_appears_for_a_copy_from_another_file() {
    let root = project("r4_move_hint", &[("util/precios.py", PRECIOS)], true);
    let twice = format!("{TOTAL}\n\n{}", TOTAL.replace("def total(", "def otro("));
    let file = root.join("app/nuevo.py");
    let same_file = pre(&root, file.to_str().unwrap(), &twice);
    assert!(
        same_file.contains("deny") && !same_file.contains("Si estás moviendo"),
        "{same_file}"
    );
    let copy = PRECIOS.replace("total_pedido", "calc");
    let elsewhere = pre(&root, file.to_str().unwrap(), &copy);
    assert!(elsewhere.contains("Si estás moviendo"), "{elsewhere}");
}

#[test]
fn outside_git_a_marker_in_a_subfolder_neither_moves_the_root_nor_switches_off_the_gate() {
    let root = std::env::temp_dir().join("argus_r4_loose_root");
    let _ = fs::remove_dir_all(&root);
    write(&root, "package.json", "{}");
    write(&root, "util.py", PRECIOS);
    write(&root, "pkg/pyproject.toml", "[project]\nname = 'pkg'\n");
    let copy = PRECIOS.replace("total_pedido", "calc");
    let file = root.join("pkg").join("x.py");
    let after_marker = pre(&root, file.to_str().unwrap(), &copy);
    let config = root.join("pkg2").join(".argus.toml");
    let switch_off = pre(&root, config.to_str().unwrap(), "[gate]\nenabled = false\n");
    let _ = fs::remove_dir_all(&root);
    assert!(after_marker.contains("ARGUS-DUP-001"), "{after_marker}");
    assert!(switch_off.contains("deny"), "{switch_off}");
}
