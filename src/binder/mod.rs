//! Binder (Fase 2, pasada 1): construye el árbol de ámbitos de un archivo sobre su CST y liga cada
//! lectura y escritura de un nombre con su símbolo.
//!
//! Funciona en dos tiempos. El recorrido de cada lenguaje solo anota declaraciones y usos
//! ([`Occurrence`]); al terminar se crean los símbolos y se resuelven los usos. Así el orden del texto no
//! importa: el hoisting de `var`/`function` y una función de Python que lee un global definido más abajo
//! se resuelven igual que el resto.

mod javascript;
pub(crate) mod python;

use std::collections::HashMap;

use crate::arena::{
    ArenaError, FileId, Imported, Language, NameId, ProjectArena, ScopeData, ScopeId, ScopeKind,
    SymbolFlags, SymbolKind,
};
use crate::cst::{Cst, Element, Node};
use crate::syntax::{TextRange, Token};

/// Liga `cst` (el árbol de `file`) y guarda en `arena` sus ámbitos, símbolos, referencias e imports.
pub fn bind(
    arena: &mut ProjectArena,
    file: FileId,
    cst: &Cst,
    source: &str,
    language: Language,
) -> Result<(), ArenaError> {
    let start = Start::of(arena);
    let mut binder = Binder::new(arena, file, source, language == Language::Python);
    let root = cst.root();
    let module = binder.push_scope(ScopeKind::Module, root.range());
    match language {
        Language::Python => python::bind_file(&mut binder, root),
        Language::JavaScript | Language::TypeScript => javascript::bind_file(&mut binder, root),
    }
    binder.finish(start, module)
}

#[derive(Copy, Clone, Debug)]
enum Role {
    Declare(SymbolKind, SymbolFlags),
    Read,
    Write,
    ReadWrite,
}

#[derive(Copy, Clone, Debug)]
struct Occurrence {
    scope: ScopeId,
    name: NameId,
    range: TextRange,
    role: Role,
}

/// `global x` y `nonlocal x` de Python: el nombre pertenece a otro ámbito.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum Redirect {
    Global,
    Nonlocal,
}

/// Un import pendiente de saber qué símbolo local liga cada nombre (índice de su [`Occurrence`]).
struct PendingImport {
    specifier: String,
    range: TextRange,
    names: Vec<(Imported, Option<usize>, TextRange)>,
    star: bool,
}

/// Tamaño de las tablas antes de ligar el archivo: sus filas son las que vienen detrás.
struct Start {
    scopes: u32,
    symbols: u32,
    references: u32,
    imports: u32,
}

impl Start {
    fn of(arena: &ProjectArena) -> Self {
        let len = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        Self {
            scopes: len(arena.scopes.len()),
            symbols: len(arena.symbols.len()),
            references: len(arena.references.len()),
            imports: len(arena.imports.len()),
        }
    }
}

pub(crate) struct Binder<'a> {
    arena: &'a mut ProjectArena,
    file: FileId,
    source: &'a str,
    stack: Vec<ScopeId>,
    occurrences: Vec<Occurrence>,
    redirects: HashMap<(ScopeId, NameId), Redirect>,
    imports: Vec<PendingImport>,
    /// En Python toda escritura declara (LEGB); en JS solo las declaraciones explícitas.
    python: bool,
    /// Primer error de capacidad: a partir de él el binder deja de anotar y `bind` lo devuelve.
    error: Option<ArenaError>,
    /// Marcas que reciben las declaraciones del contexto actual (`export ...`, `declare ...`).
    /// `exported` no atraviesa ámbitos: lo de dentro de una función exportada no se exporta.
    context: SymbolFlags,
    saved: Vec<SymbolFlags>,
    /// Exportaciones que no son declaraciones marcadas (`export { a as b }`, `export default`).
    exports: Vec<NameId>,
    opaque_exports: bool,
}

impl<'a> Binder<'a> {
    fn new(arena: &'a mut ProjectArena, file: FileId, source: &'a str, python: bool) -> Self {
        Self {
            arena,
            file,
            source,
            stack: Vec::new(),
            occurrences: Vec::new(),
            redirects: HashMap::new(),
            imports: Vec::new(),
            python,
            error: None,
            context: SymbolFlags::default(),
            saved: Vec::new(),
            exports: Vec::new(),
            opaque_exports: false,
        }
    }

    fn text(&self, range: TextRange) -> &'a str {
        range.slice(self.source)
    }

    fn intern(&mut self, text: &str) -> Option<NameId> {
        match self.arena.names.intern(text) {
            Ok(id) => Some(id),
            Err(err) => {
                self.error.get_or_insert(err);
                None
            }
        }
    }

    fn scope(&self) -> ScopeId {
        self.stack.last().copied().unwrap_or(ScopeId(0))
    }

    fn push_scope(&mut self, kind: ScopeKind, range: TextRange) -> ScopeId {
        let data = ScopeData {
            kind,
            parent: self.stack.last().copied(),
            file: self.file,
            range,
        };
        match self.arena.add_scope(data) {
            Ok(id) => {
                self.stack.push(id);
                self.saved.push(self.context);
                self.context.exported = false;
                id
            }
            Err(err) => {
                self.error.get_or_insert(err);
                self.scope()
            }
        }
    }

    fn pop_scope(&mut self) {
        if self.stack.len() > 1 {
            self.stack.pop();
            if let Some(context) = self.saved.pop() {
                self.context = context;
            }
        }
    }

    /// El ámbito abierto más interno que cumple `wanted` (el módulo si ninguno lo cumple).
    fn nearest(&self, wanted: impl Fn(ScopeKind) -> bool) -> ScopeId {
        self.stack
            .iter()
            .rev()
            .copied()
            .find(|&s| self.arena.scope(s).is_some_and(|d| wanted(d.kind)))
            .unwrap_or_else(|| self.stack.first().copied().unwrap_or(ScopeId(0)))
    }

    fn note(&mut self, scope: ScopeId, range: TextRange, role: Role) -> Option<usize> {
        let name = self.intern(self.text(range))?;
        self.occurrences.push(Occurrence {
            scope,
            name,
            range,
            role,
        });
        Some(self.occurrences.len() - 1)
    }

    fn declare(&mut self, range: TextRange, kind: SymbolKind, flags: SymbolFlags) -> Option<usize> {
        self.declare_in(self.scope(), range, kind, flags)
    }

    fn declare_in(
        &mut self,
        scope: ScopeId,
        range: TextRange,
        kind: SymbolKind,
        flags: SymbolFlags,
    ) -> Option<usize> {
        let flags = SymbolFlags {
            exported: flags.exported || self.context.exported,
            ambient: flags.ambient || self.context.ambient,
            ..flags
        };
        self.note(scope, range, Role::Declare(kind, flags))
    }

    fn read(&mut self, range: TextRange) {
        self.note(self.scope(), range, Role::Read);
    }

    fn write(&mut self, range: TextRange) {
        self.note(self.scope(), range, Role::Write);
    }

    fn read_write(&mut self, range: TextRange) {
        self.note(self.scope(), range, Role::ReadWrite);
    }

    /// Un uso de `name` que no está en el texto con ese nombre (`__all__ = ["x"]`).
    fn read_name(&mut self, name: &str, range: TextRange) {
        if let Some(name) = self.intern(name) {
            self.occurrences.push(Occurrence {
                scope: self.scope(),
                name,
                range,
                role: Role::Read,
            });
        }
    }

    fn redirect(&mut self, range: TextRange, redirect: Redirect) {
        if let Some(name) = self.intern(self.text(range)) {
            self.redirects.insert((self.scope(), name), redirect);
        }
    }

    fn import(&mut self, pending: PendingImport) {
        self.imports.push(pending);
    }

    fn export_name(&mut self, name: &str) {
        if let Some(name) = self.intern(name) {
            self.exports.push(name);
        }
    }
}

/// Tokens significativos hijos directos de `node`.
fn tokens(node: Node<'_>) -> impl Iterator<Item = Token> + '_ {
    node.children().filter_map(|e| match e {
        Element::Token(t) if !t.kind.is_trivia() && !t.range.is_empty() => Some(t),
        _ => None,
    })
}

mod finish;
