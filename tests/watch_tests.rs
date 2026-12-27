//! `argus watch` sin terminal: escribe una línea por novedad en stdout.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(60);
const CLEAN: &str = "export function f(x) {\n  return x;\n}\n";
const EVAL: &str = "export function f(x) {\n  return eval(x);\n}\n";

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

fn repo(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    fs::write(root.join("src/a.js"), CLEAN).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "base"]);
    root
}

/// El proceso que vigila; se cierra al terminar el test, también si falla.
struct Watch {
    child: Child,
    lines: Receiver<String>,
}

impl Watch {
    fn start(root: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_argus"))
            .arg("watch")
            .arg(root)
            .env("ARGUS_CACHE_DIR", "off")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let (send, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in output.lines().map_while(Result::ok) {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        Self { child, lines }
    }

    /// Las líneas hasta el total de la siguiente revisión, incluido.
    fn round(&self) -> String {
        let mut text = String::new();
        loop {
            let line = self.lines.recv_timeout(LIMIT).expect("sin revisión");
            text.push_str(&line);
            text.push('\n');
            if line.starts_with("[ ") {
                return text;
            }
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn problems_appear_and_are_solved_as_files_are_saved() {
    let root = repo("watch_saves");
    let watch = Watch::start(&root);
    assert!(watch.round().starts_with("[ OK ] 0 errores"));

    fs::write(root.join("src/a.js"), EVAL).unwrap();
    let found = watch.round();
    assert!(
        found.contains("+ nuevo ARGUS-SEC-002 src/a.js:2"),
        "{found}"
    );
    assert!(found.contains("[ XX ] 1 errores"), "{found}");

    fs::write(root.join("src/nuevo.js"), EVAL.replace('f', "g")).unwrap();
    let found = watch.round();
    assert!(found.contains("src/nuevo.js"), "un archivo nuevo: {found}");
    assert!(
        !found.contains("src/a.js"),
        "lo ya dicho no se repite: {found}"
    );

    fs::write(root.join("src/a.js"), CLEAN).unwrap();
    let found = watch.round();
    assert!(
        found.contains("- resuelto ARGUS-SEC-002 src/a.js"),
        "{found}"
    );
}

#[test]
fn a_commit_does_not_count_as_solving_problems() {
    let root = repo("watch_commit");
    fs::write(root.join("src/a.js"), EVAL).unwrap();
    let watch = Watch::start(&root);
    assert!(watch.round().contains("+ nuevo ARGUS-SEC-002"));
    git(&root, &["commit", "-q", "-a", "-m", "eval"]);
    let after = watch.round();
    assert!(after.contains("= la base ha cambiado"), "{after}");
    assert!(!after.contains("resuelto"), "{after}");
}

#[test]
fn outside_a_repository_it_fails_instead_of_waiting() {
    let output = Command::new(env!("CARGO_BIN_EXE_argus"))
        .arg("watch")
        .arg(std::env::temp_dir())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
}
