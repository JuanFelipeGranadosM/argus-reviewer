//! Los diagnósticos de una versión base, atribuidos a su entidad: el archivo (reglas por archivo), el
//! nivel del módulo o la función más interna que los contiene.

use super::entities::{innermost, Entity};
use super::{pair, worsened, PER_FILE_RULES, SITE_RULE};
use crate::reporters::Diagnostic;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Owner {
    File,
    Module,
    Function(usize),
}

struct Entry {
    rule: &'static str,
    owner: Owner,
    metric: u32,
    items: Vec<String>,
    used: bool,
}

/// Lo que la base tenía, para excusar cada problema previo una sola vez.
pub(super) struct Pool {
    entries: Vec<Entry>,
    /// Sitios de [`SITE_RULE`] por entidad.
    sites: Vec<(&'static str, Owner)>,
    /// Pares de ARGUS-DUP-001: línea de la copia, archivo y línea del original.
    pairs: Vec<(u32, String, u32)>,
    /// Primera línea de cada función de la base.
    starts: Vec<u32>,
}

impl Pool {
    pub(super) fn new(base: &[Diagnostic], entities: &[Entity]) -> Self {
        let owner_of = |start: u32, end: u32| {
            innermost(entities, (start, end)).map_or(Owner::Module, Owner::Function)
        };
        let mut pool = Self {
            entries: Vec::with_capacity(base.len()),
            sites: Vec::new(),
            pairs: Vec::new(),
            starts: entities.iter().map(|e| e.lines.0).collect(),
        };
        for diagnostic in base {
            if diagnostic.id == SITE_RULE {
                let sites = sites(diagnostic).into_iter();
                pool.sites
                    .extend(sites.map(|line| (diagnostic.id, owner_of(line, line))));
            }
            if diagnostic.id == super::DUPLICATE_RULE {
                pool.pairs
                    .extend(diagnostic.items.iter().filter_map(|i| pair(i)));
            }
            let owner = if PER_FILE_RULES.contains(&diagnostic.id) {
                Owner::File
            } else {
                owner_of(diagnostic.line_start, diagnostic.line_end)
            };
            pool.entries.push(Entry {
                rule: diagnostic.id,
                owner,
                metric: diagnostic.metric,
                items: diagnostic.items.clone(),
                used: false,
            });
        }
        pool
    }

    /// Excusa `diagnostic` con un problema libre de la misma regla y la misma entidad, con sus
    /// elementos y una métrica igual o mayor (la menor de ellas). Si no lo hay pero la entidad tenía
    /// uno menor, el mensaje dice cuánto tenía.
    pub(super) fn take(&mut self, diagnostic: &mut Diagnostic, owner: Owner) -> bool {
        let found = self
            .entries
            .iter_mut()
            .filter(|e| !e.used && e.metric >= diagnostic.metric && same(e, diagnostic, owner))
            .min_by_key(|e| e.metric);
        if let Some(entry) = found {
            entry.used = true;
            return true;
        }
        self.worsen(diagnostic, owner);
        false
    }

    /// Si la entidad tenía un problema menor de la misma regla, lo cita en el mensaje.
    pub(super) fn worsen(&self, diagnostic: &mut Diagnostic, owner: Owner) {
        let magnitude =
            owner != Owner::File || diagnostic.items.is_empty() || diagnostic.id == SITE_RULE;
        let previous = self
            .entries
            .iter()
            .filter(|e| e.metric > 0 && e.metric < diagnostic.metric)
            .filter(|e| e.rule == diagnostic.id && e.owner == owner)
            .filter(|e| diagnostic.id == SITE_RULE || contains(e, diagnostic))
            .map(|e| e.metric)
            .max();
        if let Some(previous) = previous.filter(|_| magnitude) {
            worsened(diagnostic, previous);
        }
    }

    /// Sitios de `rule` que la base tenía en `owner`.
    pub(super) fn sites(&self, rule: &str, owner: Owner) -> u32 {
        let count = self
            .sites
            .iter()
            .filter(|&&(r, o)| r == rule && o == owner)
            .count();
        u32::try_from(count).unwrap_or(u32::MAX)
    }

    /// Primera línea de la función `at` de la base.
    pub(super) fn line_of(&self, at: usize) -> Option<u32> {
        self.starts.get(at).copied()
    }

    /// La base tenía la función de la línea `copy` como copia del original de `file` en `line` o,
    /// si los dos son de este archivo (`here`), al revés: reordenarlas cambia cuál es la copia.
    pub(super) fn had_pair(&self, copy: u32, (file, line): (&str, u32), here: bool) -> bool {
        self.pairs.iter().any(|(c, f, l)| {
            f == file && ((*c == copy && *l == line) || (here && *c == line && *l == copy))
        })
    }
}

fn same(entry: &Entry, diagnostic: &Diagnostic, owner: Owner) -> bool {
    entry.rule == diagnostic.id && entry.owner == owner && contains(entry, diagnostic)
}

/// En las reglas por archivo, los elementos del diagnóstico (imports, nombres) estaban todos en la
/// base: cambiar un problema por otro distinto no pasa por el que ya existía.
fn contains(entry: &Entry, diagnostic: &Diagnostic) -> bool {
    entry.owner != Owner::File || diagnostic.items.iter().all(|i| entry.items.contains(i))
}

/// Las líneas que cita un diagnóstico: sus sitios o, si no los enumera, su primera línea.
pub(super) fn sites(diagnostic: &Diagnostic) -> Vec<u32> {
    match diagnostic.agent_action.as_ref().map(|a| a.lines.clone()) {
        Some(lines) if !lines.is_empty() => lines,
        _ => vec![diagnostic.line_start],
    }
}
