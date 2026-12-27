#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const LONG_LINES: usize = 70;

fn long_function(extra: &str) -> String {
    let body: String = (0..LONG_LINES)
        .map(|i| format!("  total += {i};\n"))
        .collect();
    format!("export function larga() {{\n  let total = 0;\n{extra}{body}  return total;\n}}\n")
}

const GUARD: &str = "export function guarda() {\n  try { a(); } catch {}\n}\n";

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args([
            "-c",
            "user.name=argus",
            "-c",
            "user.email=argus@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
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

/// Repositorio con un commit en `main`: una función larga y una captura vacía que ya existían.
fn repo(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    write(
        &root,
        "src/app.ts",
        &format!("{}{GUARD}", long_function("")),
    );
    write(
        &root,
        "src/ok.py",
        "def suma(a: int, b: int) -> int:\n    return a + b\n",
    );
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    root
}

/// El agente desplaza todo con un import, alarga la función larga, añade otra captura vacía y crea
/// un archivo con `eval`. También aparecen archivos que no deben auditarse.
fn agent_edits(root: &Path) {
    let app = format!(
        "import 'y';\n{}{GUARD}export function otra() {{\n  try {{ b(); }} catch {{}}\n}}\n",
        long_function("  total += 1;\n")
    );
    write(root, "src/app.ts", &app);
    write(
        root,
        "src/nuevo.ts",
        "export const f = (x: string) => eval(x);\n",
    );
    write(root, "node_modules/dep/index.ts", "eval('1');\n");
    write(root, ".cache/tmp.ts", "eval('1');\n");
}

fn argus_diff(root: &Path, extra: &[&str]) -> (Option<i32>, Value) {
    let output: Output = Command::new(env!("CARGO_BIN_EXE_argus"))
        .arg("diff")
        .arg(root)
        .args(["--format", "agent"])
        .args(extra)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    let json = serde_json::from_slice(&output.stdout)
        .map_err(|err| format!("{err}: {stderr}"))
        .unwrap();
    (output.status.code(), json)
}

fn found(json: &Value) -> Vec<(String, String, u64)> {
    json["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            let file = d["file"].as_str().unwrap().to_owned();
            let id = d["id"].as_str().unwrap().to_owned();
            (file, id, d["line_start"].as_u64().unwrap())
        })
        .collect()
}

fn owned(items: &[(&str, &str, u64)]) -> Vec<(String, String, u64)> {
    items
        .iter()
        .map(|&(f, i, l)| (f.to_owned(), i.to_owned(), l))
        .collect()
}

#[test]
fn only_new_or_worse_problems_are_listed() {
    let root = repo("diff_new");
    agent_edits(&root);
    let (code, json) = argus_diff(&root, &[]);
    assert_eq!(code, Some(1));
    assert_eq!(
        found(&json),
        owned(&[
            ("src/app.ts", "ARGUS-BLOAT-002", 2),
            ("src/app.ts", "ARGUS-SEC-001", 81),
            ("src/nuevo.ts", "ARGUS-SEC-002", 1),
        ])
    );
    let diff = &json["summary"]["incremental"];
    assert_eq!(diff["base"], "HEAD");
    assert_eq!(diff["files_changed"], 2);
    assert_eq!(diff["preexisting_issues"], 1);
    assert_eq!(json["summary"]["files_scanned"], 2);
}

#[test]
fn shifting_code_does_not_report_old_problems() {
    let root = repo("diff_shift");
    let app = fs::read_to_string(root.join("src/app.ts")).unwrap();
    write(&root, "src/app.ts", &format!("// cabecera\n\n{app}"));
    let (code, json) = argus_diff(&root, &[]);
    assert_eq!(code, Some(0), "{json}");
    assert!(found(&json).is_empty());
    assert_eq!(json["summary"]["incremental"]["preexisting_issues"], 2);
}

#[test]
fn a_clean_tree_reports_nothing() {
    let root = repo("diff_clean");
    let (code, json) = argus_diff(&root, &[]);
    assert_eq!(code, Some(0));
    assert_eq!(json["summary"]["incremental"]["files_changed"], 0);
    assert!(found(&json).is_empty());
}

#[test]
fn base_branch_covers_every_commit_of_the_branch() {
    let root = repo("diff_branch");
    git(&root, &["switch", "-q", "-c", "feature"]);
    agent_edits(&root);
    fs::remove_dir_all(root.join("node_modules")).unwrap();
    fs::remove_dir_all(root.join(".cache")).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "cambios"]);
    assert!(found(&argus_diff(&root, &[]).1).is_empty());
    let (code, json) = argus_diff(&root, &["--base", "main"]);
    assert_eq!(code, Some(1));
    assert_eq!(found(&json).len(), 3);
    assert_eq!(json["summary"]["incremental"]["base"], "main");
}

#[test]
fn outside_a_repository_is_a_tool_failure() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("diff_no_repo");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_argus"))
        .arg("diff")
        .arg(&dir)
        .env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
}

/// Un módulo largo con un callback anónimo de `branches` ramas tras `before` constantes.
fn router(before: usize, branches: usize) -> String {
    let constants = |prefix: &str, count: usize| -> String {
        (0..count)
            .map(|i| format!("const {prefix}{i} = {i};\n"))
            .collect()
    };
    let body: String = (0..branches)
        .map(|i| format!("  if (req.q{i}) {{ total += {i}; }}\n"))
        .collect();
    format!(
        "{}router.get('/a', (req, res) => {{\n  let total = 0;\n{body}  res.json(total);\n}});\n{}",
        constants("a", before),
        constants("z", 600)
    )
}

/// Con `core.autocrlf` la base sale de git en LF y el árbol de trabajo está en CRLF (así queda un
/// `git worktree add` en Windows): la función anónima movida y recortada sigue siendo la de la base.
#[test]
fn crlf_working_copy_pairs_anonymous_functions_with_an_lf_base() {
    let root = repo("diff_crlf");
    git(&root, &["config", "core.autocrlf", "true"]);
    write(&root, "src/router.js", &router(5, 70));
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "router"]);
    for ending in ["\r\n", "\n"] {
        write(
            &root,
            "src/router.js",
            &router(20, 55).replace('\n', ending),
        );
        let (code, json) = argus_diff(&root, &[]);
        assert_eq!(code, Some(0), "{ending:?}: {json}");
        assert_eq!(json["summary"]["incremental"]["preexisting_issues"], 2);
    }
    write(
        &root,
        "src/router.js",
        &router(20, 75).replace('\n', "\r\n"),
    );
    let (code, json) = argus_diff(&root, &[]);
    assert_eq!(code, Some(1), "empeorar sigue bloqueando: {json}");
}

/// Un componente con un manejador local `enviar` de `lines` sentencias: varios en un archivo comparten
/// el nombre completo, porque solo la clase lo cualifica.
fn form(component: &str, lines: usize) -> String {
    let body: String = (0..lines)
        .map(|i| format!("    guardar('{component}', {i});\n"))
        .collect();
    format!("export function {component}() {{\n  const enviar = () => {{\n{body}  }};\n  return enviar;\n}}\n")
}

fn commit(root: &Path, path: &str, text: &str) {
    write(root, path, text);
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "caso"]);
}

/// `handleSubmit` de `MachineryModals.jsx` en JFLEETPRO: dos manejadores homónimos y una edición ajena.
#[test]
fn homonymous_functions_keep_their_own_problems() {
    let root = repo("diff_homonyms");
    let base = format!(
        "export const a = 1;\n{}{}",
        form("Alta", 70),
        form("Baja", 5)
    );
    commit(&root, "src/modales.js", &base);
    write(
        &root,
        "src/modales.js",
        &base.replace("const a = 1;", "const a = 2;"),
    );
    let (code, json) = argus_diff(&root, &[]);
    assert_eq!(code, Some(0), "{json}");
    assert_eq!(json["summary"]["incremental"]["preexisting_issues"], 1);

    let inserted = format!("{}{base}", form("Nueva", 3));
    write(&root, "src/modales.js", &inserted);
    let (code, json) = argus_diff(&root, &[]);
    assert_eq!(code, Some(0), "una homónima nueva delante: {json}");

    let grown = format!(
        "export const a = 1;\n{}{}",
        form("Alta", 70),
        form("Baja", 65)
    );
    write(&root, "src/modales.js", &grown);
    let (code, json) = argus_diff(&root, &[]);
    assert_eq!(code, Some(1), "la otra homónima sí empeora: {json}");
    assert_eq!(json["diagnostics"].as_array().unwrap().len(), 1, "{json}");
}

/// `AssignmentsTable.jsx` en JFLEETPRO: columnas con un método `cell` cada una, dos de ellas iguales.
#[test]
fn old_clones_between_homonymous_methods_stay_old() {
    let root = repo("diff_homonym_clones");
    let copied = "  {\n    cell: (info) => {\n      const fila = info.row.original;\n      \
                  const nombre = fila.nombre || fila.alias || 'sin nombre';\n      \
                  const estado = fila.activo ? 'activo' : 'inactivo';\n      \
                  return render(nombre, estado, fila.id, info.column.id);\n    },\n  },\n";
    let small = "  {\n    cell: (info) => {\n      return info.id;\n    },\n  },\n";
    let base = format!(
        "export const clase = 'a';\nexport const columnas = [\n{copied}{copied}{small}];\n"
    );
    commit(&root, "src/tabla.js", &base);
    write(&root, "src/tabla.js", &base.replace("'a'", "'b'"));
    let (code, json) = argus_diff(&root, &[]);
    assert_eq!(code, Some(0), "{json}");
    assert_eq!(json["summary"]["incremental"]["preexisting_issues"], 1);

    let third = base.replace("];", &format!("{copied}];"));
    write(&root, "src/tabla.js", &third);
    let (code, json) = argus_diff(&root, &[]);
    assert_eq!(code, Some(1), "una tercera copia es nueva: {json}");
}
