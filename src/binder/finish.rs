//! Segundo tiempo del binder: crear los símbolos de las declaraciones y resolver los usos.

use super::{Binder, Occurrence, Redirect, Role, Start};
use crate::arena::{
    Access, ArenaError, FileSemantics, ImportEdge, ImportedName, NameId, Reference, ScopeId,
    ScopeKind, SymbolFlags, SymbolId, SymbolKind,
};

impl Binder<'_> {
    pub(super) fn finish(mut self, start: Start, module: ScopeId) -> Result<(), ArenaError> {
        if let Some(err) = self.error.take() {
            return Err(err);
        }
        let occurrences = std::mem::take(&mut self.occurrences);
        let mut declared: Vec<Option<SymbolId>> = vec![None; occurrences.len()];
        for (slot, occurrence) in declared.iter_mut().zip(&occurrences) {
            *slot = self.declaration(occurrence, module)?;
        }
        for (occurrence, symbol) in occurrences.iter().zip(&declared) {
            let (access, symbol) = match occurrence.role {
                Role::Declare(..) => (Access::Write, *symbol),
                Role::Read => (Access::Read, self.resolve(occurrence, module)),
                Role::Write => (Access::Write, symbol.or(self.resolve(occurrence, module))),
                Role::ReadWrite => (
                    Access::ReadWrite,
                    symbol.or(self.resolve(occurrence, module)),
                ),
            };
            self.arena.add_reference(Reference {
                scope: occurrence.scope,
                name: occurrence.name,
                range: occurrence.range,
                access,
                symbol,
            })?;
        }
        for pending in std::mem::take(&mut self.imports) {
            let names = pending
                .names
                .iter()
                .map(|&(imported, at, range)| ImportedName {
                    imported,
                    local: at.and_then(|i| declared.get(i).copied().flatten()),
                    range,
                })
                .collect();
            self.arena.add_import(ImportEdge {
                file: self.file,
                specifier: pending.specifier,
                range: pending.range,
                names,
                star: pending.star,
            })?;
        }
        let (exports, opaque_exports) = self.exports(&start, module);
        let end = super::Start::of(self.arena);
        self.arena.set_semantics(
            self.file,
            FileSemantics {
                module_scope: Some(module),
                scopes: start.scopes..end.scopes,
                symbols: start.symbols..end.symbols,
                references: start.references..end.references,
                imports: start.imports..end.imports,
                exports,
                opaque_exports,
            },
        );
        Ok(())
    }

    /// El símbolo que crea la ocurrencia, si declara. En Python toda escritura liga el nombre en su
    /// ámbito, salvo que un `global` lo mande al módulo o un `nonlocal` a una función que lo contiene.
    fn declaration(
        &mut self,
        occurrence: &Occurrence,
        module: ScopeId,
    ) -> Result<Option<SymbolId>, ArenaError> {
        let (kind, flags) = match occurrence.role {
            Role::Declare(kind, flags) => (kind, flags),
            Role::Write | Role::ReadWrite if self.python => {
                (SymbolKind::Variable, SymbolFlags::default())
            }
            _ => return Ok(None),
        };
        let scope = match self.redirect_of(occurrence.scope, occurrence.name) {
            Some(Redirect::Global) => module,
            Some(Redirect::Nonlocal) => return Ok(None),
            None => occurrence.scope,
        };
        let id = self
            .arena
            .declare(scope, occurrence.name, kind, occurrence.range, flags)?;
        Ok(Some(id))
    }

    /// Lo que el archivo exporta. En Python, todo nombre ligado en el módulo; un `__getattr__` de
    /// módulo, un `import *` o el uso de `globals()` lo vuelven opaco. En JS, las declaraciones
    /// marcadas más las listas; `export *`, `export =` y CommonJS (`module`, `exports`) lo vuelven opaco.
    fn exports(&mut self, start: &Start, module: ScopeId) -> (Vec<NameId>, bool) {
        let mut names = std::mem::take(&mut self.exports);
        let mut opaque = self.opaque_exports;
        let symbols = self.arena.symbols.get(start.symbols as usize..);
        for symbol in symbols
            .unwrap_or_default()
            .iter()
            .filter(|s| s.scope == module)
        {
            if self.python || symbol.flags.exported {
                names.push(symbol.name);
            }
            opaque |= self.python && self.arena.name(symbol.name) == "__getattr__";
        }
        let dynamic: &[&str] = if self.python {
            &["globals"]
        } else {
            &["module", "exports"]
        };
        let references = self.arena.references.get(start.references as usize..);
        opaque |= references
            .unwrap_or_default()
            .iter()
            .any(|r| r.symbol.is_none() && dynamic.contains(&self.arena.name(r.name)));
        let imports = self.arena.imports.get(start.imports as usize..);
        opaque |= self.python && imports.unwrap_or_default().iter().any(|e| e.star);
        names.sort_unstable();
        names.dedup();
        (names, opaque)
    }

    fn redirect_of(&self, scope: ScopeId, name: NameId) -> Option<Redirect> {
        self.redirects.get(&(scope, name)).copied()
    }

    /// Busca el nombre desde el ámbito del uso hacia fuera. En Python los ámbitos de clase no se ven
    /// desde lo que anidan (métodos, comprensiones), como en LEGB.
    fn resolve(&self, occurrence: &Occurrence, module: ScopeId) -> Option<SymbolId> {
        let name = occurrence.name;
        let mut current = Some(occurrence.scope);
        match self.redirect_of(occurrence.scope, name) {
            Some(Redirect::Global) => return self.arena.lookup(module, name),
            Some(Redirect::Nonlocal) => {
                current = self.parent(occurrence.scope);
            }
            None => {
                if let Some(found) = self.arena.lookup(occurrence.scope, name) {
                    return Some(found);
                }
                current = current.and_then(|s| self.parent(s));
            }
        }
        while let Some(scope) = current {
            let hidden = self.python
                && self
                    .arena
                    .scope(scope)
                    .is_some_and(|d| d.kind == ScopeKind::Class);
            if !hidden {
                if let Some(found) = self.arena.lookup(scope, name) {
                    return Some(found);
                }
            }
            current = self.parent(scope);
        }
        None
    }

    fn parent(&self, scope: ScopeId) -> Option<ScopeId> {
        self.arena.scope(scope).and_then(|d| d.parent)
    }
}
