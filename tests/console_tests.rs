//! El progreso va a stderr y nunca cambia lo que sale por stdout.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn project(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("a.ts"),
        "export const f = (x: string) => eval(x);\n",
    )
    .unwrap();
    fs::write(root.join("b.py"), "import os\n").unwrap();
    root
}

fn scan(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_argus"))
        .arg("scan")
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn stdout_is_the_same_with_any_progress() {
    let root = project("console_stdout");
    for format in ["agent", "human"] {
        let quiet = scan(&root, &["--format", format, "--progress", "never"]);
        for progress in ["auto", "always"] {
            let shown = scan(&root, &["--format", format, "--progress", progress]);
            assert_eq!(shown.stdout, quiet.stdout, "{format} {progress}");
            assert_eq!(shown.status.code(), Some(1));
        }
    }
}

#[test]
fn without_a_terminal_progress_is_silent_unless_asked() {
    let root = project("console_stderr");
    assert!(scan(&root, &[]).stderr.is_empty());
    let always = String::from_utf8(scan(&root, &["--progress", "always"]).stderr).unwrap();
    assert!(always.contains("argus: Analizar (2 archivos)"), "{always}");
    assert!(always.contains("BLOQUEADO"), "{always}");
    assert!(!always.contains('\x1b'), "{always}");
}
