//! La puerta compara con el disco y con el último commit: lo que el archivo bajó dentro del turno
//! puede volver a subir mientras no pase de como estaba en el commit, que es lo que revisa el `Stop`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use argus_reviewer::config::Config;
use argus_reviewer::gate::{check, Proposal};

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
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn repo(name: &str, path: &str, text: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join(path), text).unwrap();
    git(&root, &["init", "-q"]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "base"]);
    root
}

/// Un archivo de `count` líneas de código.
fn statements(count: usize) -> String {
    (0..count)
        .map(|i| format!("export const v{i} = {i};\n"))
        .collect()
}

fn blocked(root: &Path, path: &str, content: &str) -> Vec<String> {
    let proposal = Proposal {
        path: Path::new(path),
        content,
    };
    let verdict = check(root, &Config::default(), &proposal).unwrap();
    verdict
        .report
        .diagnostics
        .iter()
        .map(|d| format!("{} {}", d.id, d.message))
        .collect()
}

#[test]
fn a_file_that_shrank_in_the_turn_may_grow_back_up_to_the_commit() {
    let root = repo("turn_base_regrow", "grande.ts", &statements(330));
    fs::write(root.join("grande.ts"), statements(328)).unwrap();
    assert!(blocked(&root, "grande.ts", &statements(330)).is_empty());
    let over = blocked(&root, "grande.ts", &statements(331));
    assert_eq!(over.len(), 1, "{over:?}");
    assert!(over[0].contains("Ya existía con 330"), "{over:?}");
}
