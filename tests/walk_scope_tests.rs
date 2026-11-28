//! Alcance del recorrido en un repositorio: lo que git ignora y las subcarpetas con su propio `.git`
//! (un worktree de otra rama, un repositorio anidado) no entran en `scan` ni en el índice de la puerta.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use argus_reviewer::config::Config;
use argus_reviewer::gate::{check, Proposal};
use argus_reviewer::scan::scan;

const ESCALA: &str = "def escala(xs: list[float]) -> list[float]:
    suma = sum(xs)
    if suma == 0:
        return [0.0 for _ in xs]
    salida = []
    for x in xs:
        salida.append(x / suma)
    return salida
";

const NORMALIZA: &str = "def normaliza(valores: list[float]) -> list[float]:
    total = sum(valores)
    if total == 0:
        return [0.0 for _ in valores]
    resultado = []
    for valor in valores:
        resultado.append(valor / total)
    return resultado
";

const BUNDLE: &str = "eval(codigo);\n";

fn repo(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    for (path, text) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let status = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&root)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    root
}

fn scanned(root: &Path) -> Vec<String> {
    let report = scan(root, &Config::default()).unwrap();
    let mut files: Vec<String> = report.diagnostics.iter().map(|d| d.file.clone()).collect();
    files.dedup();
    files
}

#[test]
fn files_git_ignores_are_not_scanned() {
    let root = repo(
        "walk_ignored",
        &[
            (".gitignore", "out/\n*.gen.js\n"),
            ("out/bundle.js", BUNDLE),
            ("src/api.gen.js", BUNDLE),
            ("src/app.js", BUNDLE),
        ],
    );
    assert_eq!(scanned(&root), ["src/app.js"]);
}

#[test]
fn an_ignored_folder_asked_for_directly_is_still_scanned() {
    let root = repo(
        "walk_ignored_root",
        &[(".gitignore", "out/\n"), ("out/bundle.js", BUNDLE)],
    );
    let report = scan(&root.join("out"), &Config::default()).unwrap();
    assert_eq!(report.summary.files_scanned, 1);
}

#[test]
fn a_worktree_inside_the_project_is_not_an_original_for_clones() {
    let root = repo(
        "walk_worktree",
        &[
            ("util/num.py", NORMALIZA),
            (".claude/worktrees/rama/.git", "gitdir: ../../../.git\n"),
            (".claude/worktrees/rama/util/num.py", ESCALA),
            ("nested/.git/HEAD", "ref: refs/heads/main\n"),
            ("nested/util/num.py", ESCALA),
        ],
    );
    let proposal = Proposal {
        path: Path::new("app/escala.py"),
        content: ESCALA,
    };
    let verdict = check(&root, &Config::default(), &proposal).unwrap();
    let originals: Vec<&str> = verdict
        .report
        .diagnostics
        .iter()
        .filter(|d| d.id == "ARGUS-DUP-001")
        .map(|d| d.message.as_str())
        .collect();
    assert_eq!(originals.len(), 1, "{originals:?}");
    assert!(originals[0].contains("util/num.py:1"), "{originals:?}");
    assert!(!originals[0].contains("worktrees"), "{originals:?}");
    assert!(!originals[0].contains("nested"), "{originals:?}");
}

#[test]
fn scanning_a_subfolder_uses_the_config_of_the_project() {
    let root = repo(
        "walk_subfolder_config",
        &[
            (".argus.toml", "[budgets]\nmax_function_lines = 3\n"),
            ("src/lib/num.py", NORMALIZA),
        ],
    );
    for path in [root.join("src").join("lib"), root.join("src/lib/num.py")] {
        let output = Command::new(env!("CARGO_BIN_EXE_argus"))
            .arg("scan")
            .arg(&path)
            .env("ARGUS_CACHE_DIR", "off")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(
            text.contains("ARGUS-BLOAT-002"),
            "{}: {text}",
            path.display()
        );
    }
}
