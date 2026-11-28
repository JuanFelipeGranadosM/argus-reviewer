#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use argus_reviewer::config::Config;
use argus_reviewer::reporters::Report;
use argus_reviewer::scan::scan;

fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    for (path, text) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    root
}

/// Diagnósticos de código muerto e imports de `file`, como `(id, mensaje)`.
fn semantic(report: &Report, file: &str) -> Vec<(String, String)> {
    report
        .diagnostics
        .iter()
        .filter(|d| d.file == file && (d.id.contains("-DEAD-") || d.id.contains("-IMPORT-")))
        .map(|d| (d.id.to_owned(), d.message.clone()))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn owned(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|&(id, m)| (id.to_owned(), m.to_owned()))
        .collect()
}

const SERVICIO: &str = "\
import os
import sys  # noqa
from typing import TYPE_CHECKING
from .modelos import Pedido, Factura
from .faltante import algo
from . import modelos, inexistente, auxiliar
from .tipos import Protocol
try:
    from .opcional import extra
except ImportError:
    extra = None
if TYPE_CHECKING:
    from .modelos import calcular

def total(p: 'calcular', ancho: int) -> str:
    usado = 1
    sin_leer = 2
    a, b = (1, 2)
    _ignorada = 3
    with open('x') as f:
        pass
    print(algo, Factura, modelos, inexistente, auxiliar, extra, Protocol, __doc__)
    return f'{Pedido!r:>{ancho}}' * usado
";

#[test]
fn python_dead_code_and_broken_relative_imports() {
    let root = project(
        "semantic_python",
        &[
            ("pkg/__init__.py", "from .modelos import Pedido\n"),
            (
                "pkg/modelos.py",
                "class Pedido:\n    pass\n\ndef calcular() -> int:\n    return 1\n",
            ),
            ("pkg/auxiliar.py", "X = 1\n"),
            ("pkg/tipos.py", "from typing import Any, Protocol\n"),
            ("pkg/servicio.py", SERVICIO),
        ],
    );
    let report = scan(&root, &Config::default()).unwrap();
    assert_eq!(semantic(&report, "pkg/__init__.py"), []);
    assert_eq!(
        semantic(&report, "pkg/tipos.py"),
        owned(&[("ARGUS-DEAD-001", "1 import sin uso: `Any`.")])
    );
    assert_eq!(
        semantic(&report, "pkg/servicio.py"),
        owned(&[
            ("ARGUS-DEAD-001", "1 import sin uso: `os`."),
            (
                "ARGUS-DEAD-002",
                "1 variable local que se asigna y nunca se lee: `sin_leer`."
            ),
            (
                "ARGUS-IMPORT-001",
                "1 import relativo no lleva a ningún archivo: `.faltante`."
            ),
            (
                "ARGUS-IMPORT-002",
                "2 nombres importados que su módulo no exporta: `Factura` de `.modelos`, `inexistente` de `.`."
            ),
        ])
    );
}

const APP: &str = "\
import api, { datos, falta, type Tipo } from './api.js';
import { cualquiera } from './barrel';
import util from './util';
import './estilos.css';
import { nada } from './no-existe';
import React from 'react';
export function usa(t: Tipo) {
  const sinUso = 1;
  return [api, datos, falta, cualquiera, util, nada, t];
}
function muerta() {}
";

#[test]
fn typescript_dead_code_and_broken_relative_imports() {
    let root = project(
        "semantic_typescript",
        &[
            (
                "src/api.ts",
                "export const datos = 1;\nexport default function api() {}\nexport type Tipo = string;\n",
            ),
            ("src/barrel.ts", "export * from './api';\n"),
            ("src/util.js", "module.exports = { x: 1 };\n"),
            ("src/estilos.css", "p {}\n"),
            ("src/app.ts", APP),
            ("src/script.js", "function global() {}\nvar compartida = 1;\n"),
        ],
    );
    let report = scan(&root, &Config::default()).unwrap();
    assert_eq!(
        semantic(&report, "src/app.ts"),
        owned(&[
            ("ARGUS-DEAD-001", "1 import sin uso: `React`."),
            (
                "ARGUS-DEAD-002",
                "2 declaraciones que nada lee: `sinUso`, `muerta`."
            ),
            (
                "ARGUS-IMPORT-001",
                "1 import relativo no lleva a ningún archivo: `./no-existe`."
            ),
            (
                "ARGUS-IMPORT-002",
                "1 nombre importado que su módulo no exporta: `falta` de `./api.js`."
            ),
        ])
    );
    for file in [
        "src/api.ts",
        "src/barrel.ts",
        "src/util.js",
        "src/script.js",
    ] {
        assert_eq!(semantic(&report, file), [], "{file}");
    }
}

/// Recuento de las reglas semánticas sobre una carpeta real, para revisar falsos positivos:
/// `ARGUS_SCAN_DIR=<carpeta> cargo test --test semantic_tests corpus -- --ignored --nocapture`.
/// Instrucción de cada diagnóstico de import de `file`, por regla.
fn import_instructions(report: &Report, file: &str) -> BTreeMap<String, String> {
    report
        .diagnostics
        .iter()
        .filter(|d| d.file == file && d.id.contains("-IMPORT-"))
        .filter_map(|d| {
            Some((
                d.id.to_owned(),
                d.agent_action.as_ref()?.instruction.clone(),
            ))
        })
        .collect()
}

#[test]
fn broken_imports_propose_the_likely_typo() {
    let root = project(
        "semantic_typos",
        &[
            ("web/utils/format.ts", "export function formatDate(d: Date) { return d; }\n"),
            (
                "web/main.ts",
                "import { fomat } from './utils/fomat';\nimport { formatDat, nada } from './utils/format';\nconsole.log(fomat, formatDat, nada);\n",
            ),
            ("py/pedidos.py", "def crear_pedido():\n    return 1\n"),
            (
                "py/app.py",
                "from .pedido import x\nfrom .pedidos import crear_pedidos\nprint(x, crear_pedidos)\n",
            ),
        ],
    );
    let report = scan(&root, &Config::default()).unwrap();
    let web = import_instructions(&report, "web/main.ts");
    assert!(
        web["ARGUS-IMPORT-001"].ends_with("Erratas probables: `./utils/fomat` → `./utils/format`."),
        "{web:?}"
    );
    assert!(
        web["ARGUS-IMPORT-002"]
            .ends_with("Erratas probables: `formatDat` → `formatDate` (de `./utils/format`)."),
        "{web:?}"
    );
    let py = import_instructions(&report, "py/app.py");
    assert!(
        py["ARGUS-IMPORT-001"].contains("`.pedido` → `.pedidos`"),
        "{py:?}"
    );
    assert!(
        py["ARGUS-IMPORT-002"].contains("`crear_pedidos` → `crear_pedido` (de `.pedidos`)"),
        "{py:?}"
    );
}

#[test]
#[ignore = "necesita ARGUS_SCAN_DIR"]
fn corpus() {
    let Ok(dir) = std::env::var("ARGUS_SCAN_DIR") else {
        return;
    };
    let report = scan(Path::new(&dir), &Config::default()).unwrap();
    let mut by_rule: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for d in &report.diagnostics {
        if d.id.contains("-DEAD-") || d.id.contains("-IMPORT-") {
            let lines = d
                .agent_action
                .as_ref()
                .map(|a| a.lines.clone())
                .unwrap_or_default();
            by_rule
                .entry(d.id)
                .or_default()
                .push(format!("{} {lines:?} {}", d.file, d.message));
        }
    }
    let limit = std::env::var("ARGUS_SCAN_SHOW")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(15);
    println!("archivos: {}", report.summary.files_scanned);
    for (id, items) in &by_rule {
        println!("== {id}: {}", items.len());
        for item in items.iter().take(limit) {
            println!("  {item}");
        }
    }
}
