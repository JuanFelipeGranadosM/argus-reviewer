//! Tablas del binder (Fase 2): ámbitos, símbolos, referencias e imports de cada archivo.
//!
//! Invariante: el binder añade las tablas de un archivo de una vez y de forma contigua, así que
//! [`FileSemantics`] puede guardar los tramos de cada archivo en lugar de recorrer todo el proyecto.

use std::collections::HashMap;
use std::ops::Range;

use super::{ArenaError, FileId, NameId, ProjectArena, ScopeId, SymbolId};
use crate::syntax::TextRange;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum ScopeKind {
    Module,
    Class,
    Function,
    Block,
    Comprehension,
    /// Ámbito de los parámetros de tipo de PEP 695 (`def f[T]`), visible desde los ámbitos anidados.
    TypeParams,
}

#[derive(Copy, Clone, Debug)]
pub struct ScopeData {
    pub kind: ScopeKind,
    pub parent: Option<ScopeId>,
    pub file: FileId,
    pub range: TextRange,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum SymbolKind {
    Variable,
    Parameter,
    Function,
    Class,
    Import,
    /// Tipos de TypeScript: `interface`, `type`, `enum` y `namespace`.
    Type,
    TypeParameter,
}

/// Cómo se declaró un símbolo, para que las reglas descarten los usos legítimos de no leerlo.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct SymbolFlags {
    pub exported: bool,
    /// Destino de un desempaquetado (`a, b = f()`): ignorar una parte es habitual.
    pub unpacked: bool,
    /// Declaración ambiental de TypeScript (`declare`) o de un `.d.ts`.
    pub ambient: bool,
    /// Hermano de un `...resto` en un patrón de objeto: se nombra para excluirlo del resto.
    pub rest_sibling: bool,
    /// `import x as x` o `from m import x as x`: reexportación explícita en Python.
    pub reexport: bool,
}

#[derive(Copy, Clone, Debug)]
pub struct SymbolData {
    pub name: NameId,
    pub scope: ScopeId,
    pub kind: SymbolKind,
    /// Primera declaración.
    pub range: TextRange,
    pub reads: u32,
    pub writes: u32,
    pub flags: SymbolFlags,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Access {
    Read,
    Write,
    ReadWrite,
}

#[derive(Copy, Clone, Debug)]
pub struct Reference {
    pub scope: ScopeId,
    pub name: NameId,
    pub range: TextRange,
    pub access: Access,
    /// `None` si el nombre no se declara en el archivo (builtins, globales del entorno).
    pub symbol: Option<SymbolId>,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Imported {
    /// `import x from` en JS.
    Default,
    /// `import * as ns` en JS.
    Namespace,
    /// `{ x }` en JS o `from m import x` en Python.
    Named(NameId),
    /// `import a.b` en Python: liga el módulo, no un nombre de él.
    Module,
}

#[derive(Copy, Clone, Debug)]
pub struct ImportedName {
    pub imported: Imported,
    pub local: Option<SymbolId>,
    pub range: TextRange,
}

/// Un `import`, `from ... import`, `require(...)` o `export ... from` de un archivo.
#[derive(Clone, Debug)]
pub struct ImportEdge {
    pub file: FileId,
    /// Ruta tal como se escribió (`./a`, `.modelos`, `os.path`).
    pub specifier: String,
    pub range: TextRange,
    pub names: Vec<ImportedName>,
    /// `export * from` o `from m import *`: importa nombres que no se conocen aquí.
    pub star: bool,
}

/// Tramos de las tablas que pertenecen a un archivo.
#[derive(Clone, Debug, Default)]
pub struct FileSemantics {
    pub module_scope: Option<ScopeId>,
    pub scopes: Range<u32>,
    pub symbols: Range<u32>,
    pub references: Range<u32>,
    pub imports: Range<u32>,
    /// Nombres que otro archivo puede importar de este (`default` para `export default`).
    pub exports: Vec<NameId>,
    /// Exporta nombres que no se ven en el texto (`export *`, CommonJS, `__getattr__` de módulo):
    /// no se puede afirmar que un nombre falte.
    pub opaque_exports: bool,
}

fn next_id(len: usize, table: &'static str) -> Result<u32, ArenaError> {
    u32::try_from(len).map_err(|_| ArenaError::Full(table))
}

impl ProjectArena {
    pub fn add_scope(&mut self, data: ScopeData) -> Result<ScopeId, ArenaError> {
        let id = ScopeId(next_id(self.scopes.len(), "scopes")?);
        self.scopes.push(data);
        Ok(id)
    }

    /// Declara `name` en `scope`; si ya existe, devuelve el símbolo existente (redeclaraciones).
    pub fn declare(
        &mut self,
        scope: ScopeId,
        name: NameId,
        kind: SymbolKind,
        range: TextRange,
        flags: SymbolFlags,
    ) -> Result<SymbolId, ArenaError> {
        if let Some(&id) = self.bindings.get(&(scope, name)) {
            return Ok(id);
        }
        let id = SymbolId(next_id(self.symbols.len(), "symbols")?);
        self.symbols.push(SymbolData {
            name,
            scope,
            kind,
            range,
            reads: 0,
            writes: 0,
            flags,
        });
        self.bindings.insert((scope, name), id);
        Ok(id)
    }

    pub fn lookup(&self, scope: ScopeId, name: NameId) -> Option<SymbolId> {
        self.bindings.get(&(scope, name)).copied()
    }

    pub fn add_reference(&mut self, reference: Reference) -> Result<(), ArenaError> {
        next_id(self.references.len(), "references")?;
        if let Some(symbol) = reference
            .symbol
            .and_then(|s| self.symbols.get_mut(s.0 as usize))
        {
            match reference.access {
                Access::Read => symbol.reads += 1,
                Access::Write => symbol.writes += 1,
                Access::ReadWrite => {
                    symbol.reads += 1;
                    symbol.writes += 1;
                }
            }
        }
        self.references.push(reference);
        Ok(())
    }

    pub fn add_import(&mut self, edge: ImportEdge) -> Result<(), ArenaError> {
        next_id(self.imports.len(), "imports")?;
        self.imports.push(edge);
        Ok(())
    }

    pub fn scope(&self, id: ScopeId) -> Option<&ScopeData> {
        self.scopes.get(id.0 as usize)
    }

    pub fn symbol(&self, id: SymbolId) -> Option<&SymbolData> {
        self.symbols.get(id.0 as usize)
    }

    pub fn symbol_mut(&mut self, id: SymbolId) -> Option<&mut SymbolData> {
        self.symbols.get_mut(id.0 as usize)
    }

    pub fn name(&self, id: NameId) -> &str {
        self.names.resolve(id).unwrap_or_default()
    }

    pub fn semantics(&self, file: FileId) -> Option<&FileSemantics> {
        self.file_semantics.get(file.0 as usize)
    }

    pub(crate) fn set_semantics(&mut self, file: FileId, semantics: FileSemantics) {
        let at = file.0 as usize;
        if self.file_semantics.len() <= at {
            self.file_semantics.resize(at + 1, FileSemantics::default());
        }
        if let Some(slot) = self.file_semantics.get_mut(at) {
            *slot = semantics;
        }
    }

    /// Símbolos de un archivo con su ID, en orden de declaración.
    pub fn file_symbols(&self, file: FileId) -> impl Iterator<Item = (SymbolId, &SymbolData)> {
        let range = self.semantics(file).map_or(0..0, |s| s.symbols.clone());
        let symbols = self
            .symbols
            .get(range.start as usize..range.end as usize)
            .unwrap_or_default();
        symbols
            .iter()
            .zip(range)
            .map(|(data, id)| (SymbolId(id), data))
    }

    pub fn file_imports(&self, file: FileId) -> &[ImportEdge] {
        let range = self.semantics(file).map_or(0..0, |s| s.imports.clone());
        self.imports
            .get(range.start as usize..range.end as usize)
            .unwrap_or_default()
    }

    pub fn file_references(&self, file: FileId) -> &[Reference] {
        let range = self.semantics(file).map_or(0..0, |s| s.references.clone());
        self.references
            .get(range.start as usize..range.end as usize)
            .unwrap_or_default()
    }
}

/// Índice `(ámbito, nombre) -> símbolo` que mantiene [`ProjectArena::declare`].
pub(super) type Bindings = HashMap<(ScopeId, NameId), SymbolId>;
