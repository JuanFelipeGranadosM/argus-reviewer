#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use argus_reviewer::config::Config;
use argus_reviewer::context::{
    context, render_agent, render_human, ContextMap, FileMap, ProjectMap,
};
use argus_reviewer::scan::scan;
use serde_json::Value;

const UTIL_PY: &str = "\
import os


def slugify(text: str, *, sep: str = \"-\") -> str:
    return sep.join(text.split())


async def fetch(url, **kwargs):
    def inner(x):
        return x
    return inner(url)


def _private(a):
    return a


class Repo:
    def get(self, key):
        if key:
            return key
        return None
";

const MODULE_TS: &str = "\
import { x } from \"./x\";

export function suma(a: number, b: number): number {
  return a + b;
}

export const doble = (n: number) => n * 2;
const interna = async (s: string) => s.trim();
function privada(a, b, c, d, e, f) { return a; }
export default class Servicio {
  metodo(q: string) { return q; }
}
export { privada as publica, interna };
export type { Tipo } from \"./tipos\";
describe(\"x\", () => { it(\"y\", () => {}); });
";

fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("context")
        .join(name);
    let _ = fs::remove_dir_all(&root);
    for (path, text) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    root
}

fn file_map(root: &Path, file: &str, config: &Config, max_lines: usize) -> FileMap {
    match context(root, &root.join(file), config, max_lines).unwrap() {
        ContextMap::File(map) => map,
        ContextMap::Project(_) => panic!("se esperaba el mapa de un archivo"),
    }
}

fn project_map(root: &Path, config: &Config, max_lines: usize) -> ProjectMap {
    match context(root, root, config, max_lines).unwrap() {
        ContextMap::Project(map) => map,
        ContextMap::File(_) => panic!("se esperaba el mapa de un proyecto"),
    }
}

fn names(map: &FileMap) -> Vec<&str> {
    map.functions
        .iter()
        .map(|f| f.name.as_deref().unwrap_or("?"))
        .collect()
}

/// Muchas funciones exportadas de una línea, y una larga al final.
fn many_helpers(count: usize) -> String {
    let mut text: String = (0..count)
        .map(|i| format!("def ayuda_{i:02}(a, b):\n    return a + b\n\n\n"))
        .collect();
    text.push_str("def larga(a):\n");
    text.push_str(&"    a += 1\n".repeat(80));
    text.push_str("    return a\n");
    text
}

#[test]
fn python_file_lists_functions_methods_and_exports() {
    let root = project("python", &[("util.py", UTIL_PY)]);
    let map = file_map(&root, "util.py", &Config::default(), 60);
    assert_eq!(map.path, "util.py");
    assert_eq!(map.language, "python");
    assert_eq!(map.lines, 13, "líneas de código, sin blancas ni imports");
    assert_eq!(map.budget.file_lines, 320);
    assert_eq!(map.exports, ["slugify", "fetch", "Repo"]);
    assert_eq!(names(&map), ["slugify", "fetch", "_private", "get"]);
    let slugify = &map.functions[0];
    assert_eq!(slugify.params, ["text", "sep"]);
    assert_eq!((slugify.line_start, slugify.line_end), (4, 5));
    assert!(slugify.exported);
    assert!(!map.functions[2].exported);
    let get = &map.functions[3];
    assert!(!get.exported, "un método no es una exportación del módulo");
    assert_eq!(get.params, ["key"]);
    assert_eq!(get.complexity, 2);
    assert_eq!(map.functions_over_budget, 0);
}

#[test]
fn over_budget_matches_bloat_rules() {
    let root = project("budget", &[("util.py", UTIL_PY)]);
    let text =
        "[budgets]\nmax_function_lines = 3\nmax_cyclomatic_complexity = 1\nmax_parameters = 1\n";
    let config = Config::parse(text, Path::new("t")).unwrap();
    let map = file_map(&root, "util.py", &config, 60);
    let get = map
        .functions
        .iter()
        .find(|f| f.name.as_deref() == Some("get"));
    let metrics: Vec<&str> = get.unwrap().exceeds.iter().map(|e| e.metric).collect();
    assert_eq!(metrics, ["lines", "complexity"]);
    let flagged: usize = map.functions.iter().map(|f| f.exceeds.len()).sum();
    let report = scan(&root, &config).unwrap();
    let bloat = report
        .diagnostics
        .iter()
        .filter(|d| {
            matches!(
                d.id,
                "ARGUS-BLOAT-002" | "ARGUS-BLOAT-003" | "ARGUS-BLOAT-004"
            )
        })
        .count();
    assert_eq!(flagged, bloat);
    let human = render_human(&ContextMap::File(map));
    assert!(
        human.contains("SOBRE PRESUPUESTO: líneas 4>3, cc 2>1"),
        "{human}"
    );
}

#[test]
fn typescript_file_resolves_export_forms() {
    let root = project("typescript", &[("m.ts", MODULE_TS)]);
    let map = file_map(&root, "m.ts", &Config::default(), 60);
    assert_eq!(map.language, "typescript");
    assert_eq!(
        map.exports,
        [
            "suma",
            "doble",
            "default (Servicio)",
            "publica",
            "interna",
            "Tipo"
        ]
    );
    assert_eq!(
        names(&map),
        ["suma", "doble", "interna", "privada", "metodo", "?"]
    );
    let exported: Vec<bool> = map.functions.iter().map(|f| f.exported).collect();
    assert_eq!(exported, [true, true, true, true, false, false]);
    let privada = &map.functions[3];
    assert_eq!(privada.exported_as.as_deref(), Some("publica"));
    assert_eq!(privada.params.len(), 6);
    assert!(privada.over_budget);
    assert_eq!(map.functions_over_budget, 1);
}

#[test]
fn folder_ranks_pressure_and_indexes_reusable_helpers() {
    let big: String = (0..18).map(|i| format!("x{i} = {i}\n")).collect();
    let root = project(
        "folder",
        &[
            ("util.py", UTIL_PY),
            ("big.py", &big),
            ("web/m.ts", MODULE_TS),
            (
                "tests/test_util.py",
                "def test_slugify():\n    assert True\n",
            ),
            ("web/m.spec.ts", "export function ayuda() {}\n"),
        ],
    );
    let config = Config::parse("[budgets]\nmax_file_lines = 16\n", Path::new("t")).unwrap();
    let map = project_map(&root, &config, 60);
    assert_eq!(map.files_analyzed, 5);
    let pressure: Vec<(&str, u32)> = map
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.lines))
        .collect();
    assert_eq!(
        pressure,
        [("big.py", 18), ("util.py", 13), ("web/m.ts", 11)]
    );
    assert!(map.files[0].over_budget);
    assert!(!map.files[1].over_budget);
    let helpers: Vec<String> = map
        .helpers
        .iter()
        .map(|h| format!("{}:{} {}", h.path, h.line, h.name))
        .collect();
    assert_eq!(
        helpers,
        [
            "util.py:4 slugify",
            "util.py:8 fetch",
            "web/m.ts:3 suma",
            "web/m.ts:7 doble",
            "web/m.ts:8 interna",
            "web/m.ts:9 privada",
        ]
    );
    assert_eq!(map.helpers[5].exported_as.as_deref(), Some("publica"));
    assert_eq!((map.omitted_files, map.omitted_helpers), (0, 0));
}

#[test]
fn max_lines_trims_project_and_reports_omissions() {
    let root = project("trim_project", &[("ayudas.py", &many_helpers(30))]);
    let map = project_map(&root, &Config::default(), 10);
    let human = render_human(&ContextMap::Project(map.clone()));
    let lines: Vec<&str> = human.lines().collect();
    assert_eq!(lines.len(), 10, "{human}");
    assert_eq!(map.helpers.len() + map.files.len(), 6);
    assert_eq!(map.files.len() + map.omitted_files, 1);
    assert_eq!(map.helpers.len() + map.omitted_helpers, 31);
    let last = lines.last().unwrap();
    assert!(last.starts_with('…'), "{last}");
    assert!(last.contains(&format!("{} auxiliares", map.omitted_helpers)));
}

#[test]
fn max_lines_trims_file_keeping_over_budget_functions() {
    let root = project("trim_file", &[("ayudas.py", &many_helpers(30))]);
    let map = file_map(&root, "ayudas.py", &Config::default(), 6);
    assert_eq!(map.functions.len(), 3);
    assert_eq!(map.omitted_functions, 28);
    assert_eq!(names(&map), ["ayuda_00", "ayuda_01", "larga"]);
    let human = render_human(&ContextMap::File(map));
    assert_eq!(human.lines().count(), 6, "{human}");
    assert!(human.ends_with("… 28 funciones omitidas; amplía con --max-lines"));
}

#[test]
fn output_is_deterministic() {
    let files = [
        ("util.py", UTIL_PY),
        ("web/m.ts", MODULE_TS),
        ("ayudas.py", &many_helpers(12) as &str),
    ];
    let root = project("deterministic", &files);
    let config = Config::default();
    let first = context(&root, &root, &config, 20).unwrap();
    for _ in 0..3 {
        let again = context(&root, &root, &config, 20).unwrap();
        assert_eq!(again, first);
        assert_eq!(render_human(&again), render_human(&first));
        assert_eq!(render_agent(&again).unwrap(), render_agent(&first).unwrap());
    }
    let json: Value = serde_json::from_str(&render_agent(&first).unwrap()).unwrap();
    assert_eq!(json["kind"], "project");
    assert!(json["helpers"].is_array());
}

#[test]
fn cli_prints_agent_json_and_fails_on_missing_path() {
    let root = project("cli", &[("m.ts", MODULE_TS)]);
    let bin = env!("CARGO_BIN_EXE_argus");
    let output = Command::new(bin)
        .args(["contexto", "m.ts", "--format", "agent", "--max-lines", "5"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["kind"], "file");
    assert_eq!(json["path"], "m.ts");
    assert_eq!(json["functions"].as_array().unwrap().len(), 2);
    assert_eq!(json["omitted_functions"], 4);
    let missing = Command::new(bin)
        .args(["contexto", "no-existe.py"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("no existe la ruta"));
}
