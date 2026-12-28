//! Reglas de código explicable: ARGUS-STYLE-003, 004 y 005 y ARGUS-SOUP-002 y 003.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::path::Path;

use argus_reviewer::arena::Language;
use argus_reviewer::config::Config;
use argus_reviewer::lexer::lex_file;
use argus_reviewer::modules::{analyze, ModuleIndex};
use argus_reviewer::reporters::{Diagnostic, Severity};
use argus_reviewer::rules::{check, FileContext};

fn found(file: &str, source: &str, id: &str) -> Vec<Diagnostic> {
    let path = Path::new(file);
    let language = Language::from_path(path).unwrap();
    let lexed = lex_file(source, language, path).unwrap();
    let mut index = ModuleIndex::new(Vec::new());
    let semantic = analyze(path, source, &lexed, language, &mut index);
    let config = Config::default();
    let ctx =
        FileContext::new(file, source, &lexed, language, &config).with_semantic(semantic.as_ref());
    let mut diagnostics = check(&ctx);
    diagnostics.retain(|d| d.id == id);
    assert!(diagnostics
        .iter()
        .all(|d| d.severity == Severity::Suggestion));
    diagnostics
}

fn instruction(diagnostic: &Diagnostic) -> &str {
    &diagnostic.agent_action.as_ref().unwrap().instruction
}

fn lines(diagnostics: &[Diagnostic]) -> Vec<u32> {
    diagnostics
        .iter()
        .flat_map(|d| d.agent_action.as_ref().unwrap().lines.clone())
        .collect()
}

/// El código que propone ARGUS-STYLE-003 para el cuerpo de una función.
fn js_return(body: &str) -> Vec<String> {
    returned("a.ts", &format!("function f(a, b) {{\n{body}\n}}\n"))
}

fn py_return(body: &str) -> Vec<String> {
    let body: String = body.lines().map(|l| format!("    {l}\n")).collect();
    returned("a.py", &format!("def f(a, b):\n{body}"))
}

fn returned(file: &str, source: &str) -> Vec<String> {
    found(file, source, "ARGUS-STYLE-003")
        .iter()
        .map(|d| instruction(d).split('`').nth(1).unwrap().to_owned())
        .collect()
}

#[test]
fn a_boolean_if_returns_its_condition_keeping_the_value() {
    let js = [
        (
            "if (a === b) return true; else return false;",
            "return a === b;",
        ),
        (
            "if (a === b) {\n  return false;\n}\nreturn true;",
            "return a !== b;",
        ),
        ("if (a) return true;\nreturn false;", "return Boolean(a);"),
        ("if (!a) return true;\nreturn false;", "return !a;"),
        ("if (!a) return false;\nreturn true;", "return Boolean(a);"),
        ("if (a < b) return false\nreturn true", "return !(a < b)"),
        (
            "if (a && b > 1) return true;\nreturn false;",
            "return Boolean(a && b > 1);",
        ),
        (
            "if (a > 0 && b > 1) return true;\nreturn false;",
            "return a > 0 && b > 1;",
        ),
        (
            "if (a !== 1 && b) return false;\nreturn true;",
            "return a === 1 || !b;",
        ),
        (
            "if (a >> b) return true;\nreturn false;",
            "return Boolean(a >> b);",
        ),
        (
            "if (!a && !b) return false;\nreturn true;",
            "return Boolean(a || b);",
        ),
    ];
    for (body, code) in js {
        assert_eq!(js_return(body), [code], "{body}");
    }
    let python = [
        (
            "if a is None:\n    return False\nreturn True",
            "return a is not None",
        ),
        (
            "if a not in b:\n    return True\nelse:\n    return False",
            "return a not in b",
        ),
        ("if a:\n    return True\nreturn False", "return bool(a)"),
        (
            "if a and b:\n    return False\nreturn True",
            "return not a or not b",
        ),
        (
            "if a < b < 3:\n    return False\nreturn True",
            "return not (a < b < 3)",
        ),
    ];
    for (body, code) in python {
        assert_eq!(py_return(body), [code], "{body}");
    }
}

#[test]
fn a_boolean_if_is_kept_when_it_says_more_or_follows_a_pattern() {
    let js = [
        "if (a) {\n  // Solo los activos cuentan.\n  return true;\n}\nreturn false;",
        "if (a) return false;\nif (b) return false;\nreturn true;",
        "if (a) return true;\nelse if (b) return false;\nreturn true;",
        "if (a) return true;\nreturn true;",
        "if (a) { log(); return true; }\nreturn false;",
        "if (a) return true;\nreturn null;",
        "if (a, b) return true;\nreturn false;",
        "if (a &&\n  b) return true;\nreturn false;",
    ];
    for body in js {
        assert_eq!(js_return(body), [""; 0], "{body}");
    }
    let elif = "if a:\n    return True\nelif b:\n    return False\nreturn True";
    assert_eq!(py_return(elif), [""; 0]);
}

#[test]
fn a_pyramid_becomes_early_exits() {
    let js = "\
function f(a) {
  if (a.active) {
    if (a.verified) {
      if (a.debt > 0) {
        return pay(a);
      } else {
        return null;
      }
    } else {
      return false;
    }
  } else {
    throw new Error('x');
  }
}
";
    let pyramid = found("a.js", js, "ARGUS-STYLE-004");
    assert_eq!(lines(&pyramid), [2, 3, 4]);
    let text = instruction(&pyramid[0]);
    for guard in [
        "línea 2, `if (!a.active) throw new Error('x');`",
        "línea 3, `if (!a.verified) return false;`",
        "línea 4, `if (!(a.debt > 0)) return null;`",
    ] {
        assert!(text.contains(guard), "{text}");
    }

    let python = "\
def f(rows):
    for row in rows:
        if row.ok:
            total = row.total
            if total is not None:
                if row.kind == 'x':
                    save(row)
";
    let pyramid = found("a.py", python, "ARGUS-STYLE-004");
    assert_eq!(lines(&pyramid), [3, 5, 6]);
    assert!(instruction(&pyramid[0]).contains("línea 5, `if total is None:` y dentro `continue`"));
}

#[test]
fn a_pyramid_that_cannot_be_inverted_is_left_alone() {
    // Algo se ejecuta después: salir antes se lo saltaría.
    let after =
        "function f(a) {\n if (a) {\n  if (a.b) {\n   if (a.c) { g(); }\n  }\n }\n h();\n}\n";
    let two = "function f(a) {\n if (a) {\n  if (a.b) { g(); }\n }\n}\n";
    let work = "function f(a) {\n if (a) {\n  if (a.b) {\n   if (a.c) { g(); }\n   else { h(); k(); }\n  }\n }\n}\n";
    for source in [after, two, work] {
        assert!(
            found("a.js", source, "ARGUS-STYLE-004").is_empty(),
            "{source}"
        );
    }
}

#[test]
fn echo_comments_repeat_the_next_line_and_nothing_else() {
    let echo = "\
function f(users) {
  // Initialize the result array
  const result = [];

  // Loop through the users
  for (const user of users) {
    // Push the user to the result
    result.push(user);
  }
  // Devolver result
  return result;
}
";
    assert_eq!(lines(&found("a.js", echo, "ARGUS-SOUP-002")), [2, 5, 7, 10]);

    let useful = "\
function f(users, limit) {
  // Return early: the caller retries
  if (!users) return null;
  // Get the users sorted by last login
  const rows = sort(users);
  // Check users before the limit, the API rejects empty lists
  if (users.length > limit) return rows;
  // ── GET /users ──
  const users2 = get('/users');
  // Users
  const users3 = users;
  // TODO: return rows
  // Return rows
  return rows;
}
";
    assert!(found("a.js", useful, "ARGUS-SOUP-002").is_empty());
}

#[test]
fn dense_lines_pack_too_many_steps() {
    let dense = "\
const a = x ? 1 : y ? 2 : 3;
const f = (d) => { const t = d.map(g); const u = t.filter(h); return u; };
const g2 = rows.filter((r) => r.ok).map((r) => r.items.find((i) => i.main));
";
    assert_eq!(lines(&found("a.js", dense, "ARGUS-STYLE-005")), [1, 2, 3]);
    let python = "x = 1 if a else 2 if b else 3\ny = [c for a in m for b in a for c in b]\n";
    assert_eq!(lines(&found("a.py", python, "ARGUS-STYLE-005")), [1, 2]);

    let clear = "\
const a = x
  ? 1
  : y
    ? 2
    : 3;
const names = rows.filter((r) => r.ok).map((r) => r.name);
const props = { onOpen: () => {}, onClose: () => {}, onSave: () => {} };
if (!a) { log(a); return; }
";
    assert!(found("a.js", clear, "ARGUS-STYLE-005").is_empty());
}

#[test]
fn history_comments_tell_how_the_code_was() {
    let js = "\
// Extracted from index.js (Phase 7)
const a = 1;
// El orden se elige. Antes era fijo por vencidos.
const b = 2;
/**
 * Lo que antes hacía la ruta en su proceso.
 */
const c = 3;
// Sin firma no se guarda. Antes esta
// pantalla lo permitía.
const d = 4;
// Se quitó porque nadie lo usaba.
const e = 5;
// Previously, this returned null.
const f = 6;
// ANTES habia una lista fija.
const g = 7;
";
    let found_js = found("a.js", js, "ARGUS-SOUP-003");
    assert_eq!(lines(&found_js), [1, 3, 6, 9, 12, 14, 16]);
    assert!(
        found_js[0]
            .message
            .contains("`Antes era fijo por vencidos.`"),
        "{}",
        found_js[0].message
    );
    let python = "# We used to sort here, but the caller does it.\nx = 1\n";
    assert_eq!(lines(&found("a.py", python, "ARGUS-SOUP-003")), [1]);
}

#[test]
fn comments_about_order_runtime_or_reasons_are_not_history() {
    let present = "\
// Antes de guardar se validaba la firma
const a = 1;
// Antes se valida el token; después se guarda
const b = 2;
// El archivo ya no existe si otro proceso lo borró
const c = 3;
// La camioneta no se movió en todo el día
const d = 4;
// Invalidar antes haría que una petición fallida tirara la caché
const e = 5;
// Solo pisos o estructuras (usuario, 2026-11-27: no hay otra opción)
const f = 6;
// The flag used to enable the cache
const g = 7;
// Previously sent emails are skipped
const h = 8;
// { estado: POR_VALIDAR } (antes, en curso si estaba abierta)
const i = 9;
// Movida a movida, el conjunto no se ve
const j = 10;
// TODO: antes era una lista
const k = 11;
";
    assert!(found("a.js", present, "ARGUS-SOUP-003").is_empty());
}
