#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::path::{Path, PathBuf};

use argus_reviewer::arena::{
    FileId, FileRecord, Imported, Language, ProjectArena, ScopeKind, SymbolData, SymbolKind,
};
use argus_reviewer::binder::bind;
use argus_reviewer::lexer::lex_file;
use argus_reviewer::parser::parse;

fn bound(file: &str, source: &str) -> (ProjectArena, FileId) {
    let path = Path::new(file);
    let language = Language::from_path(path).unwrap();
    let lexed = lex_file(source, language, path).unwrap();
    let parsed = parse(source, &lexed, language, path);
    assert_eq!(parsed.errors, [], "{source}");
    let mut arena = ProjectArena::default();
    let id = arena
        .add_file(FileRecord {
            path: PathBuf::from(file),
            language,
            text: source.to_owned(),
        })
        .unwrap();
    bind(&mut arena, id, &parsed.cst, source, language).unwrap();
    (arena, id)
}

/// El símbolo `name` declarado en un ámbito del tipo `scope`.
fn symbol<'a>(
    arena: &'a ProjectArena,
    file: FileId,
    name: &str,
    scope: ScopeKind,
) -> &'a SymbolData {
    arena
        .file_symbols(file)
        .map(|(_, s)| s)
        .find(|s| arena.name(s.name) == name && arena.scope(s.scope).unwrap().kind == scope)
        .ok_or_else(|| format!("falta {name} en {scope:?}"))
        .unwrap()
}

fn unresolved(arena: &ProjectArena, file: FileId) -> Vec<&str> {
    let mut names: Vec<&str> = arena
        .file_references(file)
        .iter()
        .filter(|r| r.symbol.is_none())
        .map(|r| arena.name(r.name))
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

const PYTHON: &str = "\
import os, sys as system
from .modelos import Pedido, calcular as calc
x = 1

def outer(a, b=x):
    total = 0
    def inner():
        nonlocal total
        total += a
        return os.path
    unused = 5
    for i in range(3):
        pass
    return inner

class K:
    y = 2
    def m(self):
        return y

def g():
    global contador
    contador = [n for n in range(10) if (m := n)]
    return m
";

#[test]
fn python_locals_closures_and_legb() {
    let (arena, file) = bound("a.py", PYTHON);
    use ScopeKind::{Class, Function, Module};
    assert_eq!(symbol(&arena, file, "os", Module).reads, 1);
    assert_eq!(symbol(&arena, file, "system", Module).reads, 0);
    assert_eq!(
        symbol(&arena, file, "calc", Module).kind,
        SymbolKind::Import
    );
    assert_eq!(symbol(&arena, file, "x", Module).reads, 1);
    assert_eq!(symbol(&arena, file, "a", Function).reads, 1);
    let total = symbol(&arena, file, "total", Function);
    assert_eq!((total.reads, total.writes), (1, 2));
    assert_eq!(symbol(&arena, file, "inner", Function).reads, 1);
    assert_eq!(symbol(&arena, file, "unused", Function).reads, 0);
    assert!(symbol(&arena, file, "i", Function).flags.unpacked);
    assert_eq!(symbol(&arena, file, "y", Class).reads, 0);
    assert_eq!(symbol(&arena, file, "contador", Module).writes, 1);
    assert_eq!(symbol(&arena, file, "m", Function).reads, 1);
    assert_eq!(symbol(&arena, file, "n", ScopeKind::Comprehension).reads, 2);
    assert_eq!(unresolved(&arena, file), ["range", "y"]);
}

#[test]
fn python_imports_become_edges() {
    let (arena, file) = bound("a.py", PYTHON);
    let edges = arena.file_imports(file);
    let specifiers: Vec<&str> = edges.iter().map(|e| e.specifier.as_str()).collect();
    assert_eq!(specifiers, ["os", "sys", ".modelos"]);
    let from = &edges[2];
    let names: Vec<&str> = from
        .names
        .iter()
        .map(|n| match n.imported {
            Imported::Named(name) => arena.name(name),
            _ => "?",
        })
        .collect();
    assert_eq!(names, ["Pedido", "calcular"]);
    assert!(from.names.iter().all(|n| n.local.is_some()));
}

#[test]
fn python_patterns_type_params_and_dunder_all() {
    let source = "\
from .a import publico, privado
__all__ = ['publico']

def f[T](cmd: T) -> T:
    match cmd:
        case Punto(x=0, y=yy) | [yy, *_]:
            return yy
        case {'k': Color.ROJO, **resto} as todo:
            return resto, todo
    return cmd
";
    let (arena, file) = bound("a.py", source);
    use ScopeKind::{Function, Module, TypeParams};
    assert_eq!(symbol(&arena, file, "publico", Module).reads, 1);
    assert_eq!(symbol(&arena, file, "privado", Module).reads, 0);
    assert_eq!(symbol(&arena, file, "T", TypeParams).reads, 2);
    assert_eq!(symbol(&arena, file, "yy", Function).reads, 1);
    assert_eq!(symbol(&arena, file, "resto", Function).reads, 1);
    assert_eq!(symbol(&arena, file, "todo", Function).reads, 1);
    assert_eq!(unresolved(&arena, file), ["Color", "Punto"]);
}

const TYPESCRIPT: &str = "import React, { useState, type FC as Componente } from 'react';
import * as api from './api';
import { sinUso } from './util';
export const total = (items: Item[]): number => items.reduce((s, i) => s + i.precio, 0);
var izada = 1;
function usaIzada() { return izada + tarde; }
let tarde = 2;
const { a, b: renombrado, ...resto } = api.datos();
for (const k of Object.keys(resto)) { console.log(k); }
let contador = 0;
contador++;
class Pantalla extends Base<Props> implements Vista {
  render() { const [v, setV] = useState(0); return <Lista.Item valor={v} />; }
}
interface Props { cb: Componente; }
type Item = { precio: number };
export default function App() { return <Pantalla />; }
try { usaIzada(); } catch (e) {}
";

#[test]
fn javascript_hoisting_blocks_patterns_and_types() {
    let (arena, file) = bound("a.tsx", TYPESCRIPT);
    use ScopeKind::{Function, Module};
    assert_eq!(symbol(&arena, file, "React", Module).reads, 2);
    assert_eq!(symbol(&arena, file, "useState", Module).reads, 1);
    assert_eq!(symbol(&arena, file, "Componente", Module).reads, 1);
    assert_eq!(symbol(&arena, file, "api", Module).reads, 1);
    assert_eq!(symbol(&arena, file, "sinUso", Module).reads, 0);
    assert!(symbol(&arena, file, "total", Module).flags.exported);
    assert_eq!(symbol(&arena, file, "izada", Module).reads, 1);
    assert_eq!(symbol(&arena, file, "tarde", Module).reads, 1);
    assert_eq!(symbol(&arena, file, "a", Module).reads, 0);
    assert!(symbol(&arena, file, "a", Module).flags.rest_sibling);
    assert_eq!(symbol(&arena, file, "renombrado", Module).reads, 0);
    assert_eq!(symbol(&arena, file, "resto", Module).reads, 1);
    let contador = symbol(&arena, file, "contador", Module);
    assert_eq!((contador.reads, contador.writes), (1, 2));
    assert_eq!(symbol(&arena, file, "Pantalla", Module).reads, 1);
    assert_eq!(symbol(&arena, file, "setV", Function).reads, 0);
    assert_eq!(symbol(&arena, file, "Props", Module).reads, 1);
    assert_eq!(symbol(&arena, file, "Item", Module).reads, 1);
    assert!(symbol(&arena, file, "App", Module).flags.exported);
    assert_eq!(symbol(&arena, file, "s", Function).reads, 1);
    assert_eq!(
        unresolved(&arena, file),
        ["Base", "Lista", "Object", "Vista", "cb", "console", "number", "precio"]
    );
}

#[test]
fn javascript_imports_exports_and_require_become_edges() {
    let source = "import def, { a as b } from './a.js';
export { c } from '../c';
export * from './d';
const e = require('./e');
const f = await import('./f');
console.log(def, b, e, f);
";
    let (arena, file) = bound("a.mjs", source);
    let edges = arena.file_imports(file);
    let specifiers: Vec<&str> = edges.iter().map(|e| e.specifier.as_str()).collect();
    assert_eq!(specifiers, ["./a.js", "../c", "./d", "./e", "./f"]);
    assert_eq!(edges[0].names.len(), 2);
    assert!(matches!(edges[0].names[0].imported, Imported::Default));
    assert!(edges[2].star);
    assert!(edges[1].names.iter().all(|n| n.local.is_none()));
}
