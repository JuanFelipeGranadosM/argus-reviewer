//! `argus hook claude format` (`PostToolUse`): pasa el formateador que declara el proyecto por el
//! archivo recién escrito, y sin formateador declarado no hace nada. Un Prettier simulado en
//! `node_modules` registra sus argumentos y marca el archivo; falla si el archivo contiene `ROMPE`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::json;

const FAKE_PRETTIER: &str = r#"const fs = require('fs');
const args = process.argv.slice(2);
const file = args[args.length - 1];
const text = fs.readFileSync(file, 'utf8');
if (text.includes('ROMPE')) { console.error('[error] SyntaxError: Unexpected token (1:5)'); process.exit(2); }
fs.writeFileSync(file, '// formateado ' + args.slice(0, -1).join(' ') + '\n' + text);
"#;

const CODE: &str = "export const a = 1;\n";

fn project(name: &str, package: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("package.json"), package).unwrap();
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

fn install_prettier(dir: &Path) {
    let package = dir.join("node_modules").join("prettier");
    fs::create_dir_all(&package).unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"name":"prettier","bin":"./cli.cjs"}"#,
    )
    .unwrap();
    fs::write(package.join("cli.cjs"), FAKE_PRETTIER).unwrap();
}

fn written(root: &Path, path: &str, text: &str) -> PathBuf {
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, text).unwrap();
    file
}

fn post(root: &Path, file: &Path, env: &[(&str, &str)]) -> Output {
    let event = json!({
        "session_id": "fmt",
        "cwd": root,
        "hook_event_name": "PostToolUse",
        "tool_name": "Write",
        "tool_input": { "file_path": file, "content": "" },
    });
    let mut command = Command::new(env!("CARGO_BIN_EXE_argus"));
    command
        .args(["hook", "claude", "format"])
        .current_dir(root)
        .env("ARGUS_CACHE_DIR", "off")
        .env_remove("ARGUS_GATE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in env {
        command.env(key, value);
    }
    let mut child = command.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(event.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(output.stdout.is_empty(), "el hook no responde al agente");
    output
}

const DECLARES: &str = r#"{"name":"app","devDependencies":{"prettier":"^3.0.0"}}"#;

#[test]
fn a_project_that_declares_prettier_gets_the_file_formatted() {
    let root = project("fmt_declared", DECLARES);
    install_prettier(&root);
    let file = written(&root, "src/a.ts", CODE);
    post(&root, &file, &[]);
    let text = fs::read_to_string(&file).unwrap();
    assert!(
        text.starts_with("// formateado --write --ignore-unknown\n"),
        "{text}"
    );
    assert!(text.ends_with(CODE));
}

#[test]
fn without_a_declared_formatter_the_file_is_left_alone() {
    let root = project("fmt_undeclared", r#"{"name":"app"}"#);
    install_prettier(&root);
    let file = written(&root, "src/a.ts", CODE);
    post(&root, &file, &[]);
    assert_eq!(fs::read_to_string(&file).unwrap(), CODE);
}

#[test]
fn a_workspace_uses_the_prettier_its_root_declares() {
    let root = project("fmt_workspace", DECLARES);
    install_prettier(&root);
    fs::write(
        root.join("src").join("package.json"),
        r#"{"name":"server"}"#,
    )
    .unwrap();
    let file = written(&root, "src/services/a.ts", CODE);
    post(&root, &file, &[]);
    assert!(fs::read_to_string(&file)
        .unwrap()
        .starts_with("// formateado"));
}

#[test]
fn a_formatter_that_fails_only_warns_and_leaves_the_file() {
    let root = project("fmt_fails", DECLARES);
    install_prettier(&root);
    let broken = "const ROMPE = ;\n";
    let file = written(&root, "src/a.ts", broken);
    let output = post(&root, &file, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Prettier no formateó src/a.ts"), "{stderr}");
    assert!(stderr.contains("SyntaxError"), "{stderr}");
    assert_eq!(fs::read_to_string(&file).unwrap(), broken);
}

#[test]
fn argus_gate_off_also_switches_off_the_formatter() {
    let root = project("fmt_off", DECLARES);
    install_prettier(&root);
    let file = written(&root, "src/a.ts", CODE);
    post(&root, &file, &[("ARGUS_GATE", "off")]);
    assert_eq!(fs::read_to_string(&file).unwrap(), CODE);
}

#[test]
fn python_files_are_not_given_to_prettier() {
    let root = project("fmt_python", DECLARES);
    install_prettier(&root);
    let code = "def a():\n    return 1\n";
    let file = written(&root, "src/a.py", code);
    post(&root, &file, &[]);
    assert_eq!(fs::read_to_string(&file).unwrap(), code);
}

#[test]
fn dependencies_and_excluded_folders_are_not_formatted() {
    let root = project("fmt_excluded", DECLARES);
    install_prettier(&root);
    fs::write(
        root.join(".argus.toml"),
        "[general]\nexclude = [\"generado\"]\n",
    )
    .unwrap();
    let vendored = written(&root, "node_modules/lib/index.js", CODE);
    let generated = written(&root, "generado/api.ts", CODE);
    post(&root, &vendored, &[]);
    post(&root, &generated, &[]);
    assert_eq!(fs::read_to_string(&vendored).unwrap(), CODE);
    assert_eq!(fs::read_to_string(&generated).unwrap(), CODE);
}

#[test]
fn a_declared_prettier_that_is_not_installed_is_reported() {
    let root = project("fmt_missing", DECLARES);
    let file = written(&root, "src/a.ts", CODE);
    let output = post(&root, &file, &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("no está instalado"), "{stderr}");
    assert_eq!(fs::read_to_string(&file).unwrap(), CODE);
}
