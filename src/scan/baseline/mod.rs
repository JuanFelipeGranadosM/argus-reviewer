//! Qué problemas introduce un cambio: los diagnósticos de la versión nueva que la base no tenía.
//!
//! Se separan dos preguntas. La identidad ([`identity`]) dice a qué función de la base corresponde
//! cada función nueva: la del mismo nombre, la renombrada, la sangrada, la que pasó de método a
//! función, la anónima del mismo texto o, a través de [`Elsewhere`], la movida desde otro archivo.
//! Es generosa. La excusa es estricta: un diagnóstico nuevo es previo solo si la función que le
//! corresponde tenía en la base un diagnóstico de la misma regla con una métrica igual o mayor. Sin
//! función correspondiente, es nuevo. Así, un error de identidad solo puede excusar lo que la base ya
//! tenía.
//!
//! Las reglas de un diagnóstico por archivo se emparejan con el archivo de la base (la misma regla,
//! sus elementos contenidos y una métrica que no crece). Dos se miran por dentro: los `any` de
//! ARGUS-TYPE-002, sitio a sitio en la función de cada uno, y los pares de ARGUS-DUP-001, que son
//! previos si la base ya tenía como clones las funciones que corresponden a la copia y al original.

mod entities;
mod identity;
mod pool;

pub(crate) use entities::{entities, innermost, starting_at, Entity};
pub(crate) use identity::{correspond, find};

use std::collections::BTreeMap;
use std::path::Path;

use self::pool::{Owner, Pool};
use crate::arena::Language;
use crate::gate::lines;
use crate::reporters::Diagnostic;

/// Reglas que emiten como mucho un diagnóstico por archivo: su entidad es el archivo.
pub(crate) const PER_FILE_RULES: &[&str] = &[
    "ARGUS-BLOAT-001",
    "ARGUS-SOUP-001",
    "ARGUS-TYPE-002",
    "ARGUS-TYPE-003",
    "ARGUS-DEAD-001",
    "ARGUS-DEAD-002",
    "ARGUS-IMPORT-001",
    "ARGUS-IMPORT-002",
    "ARGUS-DUP-001",
];

/// Regla por archivo cuyos sitios (`agent_action.lines`) se atribuyen a la función que los contiene.
const SITE_RULE: &str = "ARGUS-TYPE-002";

const DUPLICATE_RULE: &str = "ARGUS-DUP-001";

/// Las dos versiones de un archivo.
pub(crate) struct Version<'a> {
    pub path: &'a Path,
    pub display: &'a str,
    pub language: Language,
    /// El texto de la base; `None` si el archivo es nuevo.
    pub base: Option<&'a str>,
    pub text: &'a str,
}

/// La función de la base, en otro archivo, de la que una función nueva es la versión movida.
pub(crate) struct Moved {
    /// Archivo e índice de la función en la base: dos funciones nuevas movidas desde la misma
    /// comparten sus problemas, no los duplican.
    pub key: (String, usize),
    pub entities: Vec<Entity>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Lo que la comparación de un archivo necesita del resto del proyecto; solo se pide si hace falta.
pub(crate) trait Elsewhere {
    /// La función movida desde otro archivo de la que `function` es la versión nueva.
    fn moved(&mut self, function: &Entity) -> Option<Moved>;

    /// Si la base ya tenía como clones la función que corresponde a la copia (`copy`, una de `new`) y
    /// la que corresponde al original (`original`: ruta mostrada y línea).
    fn had_pair(
        &mut self,
        version: &Version,
        new: &[Entity],
        copy: usize,
        original: (&str, u32),
    ) -> bool;
}

/// Sin historia: nada viene de otro archivo y ningún par de clones existía fuera de la base.
pub(crate) struct Nowhere;

impl Elsewhere for Nowhere {
    fn moved(&mut self, _: &Entity) -> Option<Moved> {
        None
    }

    fn had_pair(&mut self, _: &Version, _: &[Entity], _: usize, _: (&str, u32)) -> bool {
        false
    }
}

/// Separa `current` (los diagnósticos de `version.text`) en nuevos o empeorados y cuenta los que ya
/// existían en `base` (los de `version.base`).
pub(crate) fn split(
    version: &Version,
    current: Vec<Diagnostic>,
    base: &[Diagnostic],
    elsewhere: &mut dyn Elsewhere,
) -> (Vec<Diagnostic>, usize) {
    let by_function = current.iter().any(|d| d.id != "ARGUS-BLOAT-001");
    let parse = |text: &str| {
        if by_function {
            entities(text, version.path, version.language)
        } else {
            Vec::new()
        }
    };
    let new = parse(version.text);
    let old = version.base.map(parse).unwrap_or_default();
    let alignment = version
        .base
        .filter(|_| by_function)
        .map(|b| lines::align(b, version.text));
    let mut matching = Matching {
        version,
        corr: correspond(&old, &new, alignment.as_deref()),
        new,
        own: Pool::new(base, &old),
        moved: BTreeMap::new(),
        origin: BTreeMap::new(),
        elsewhere,
    };
    let mut current = current;
    current.sort_by_key(|d| d.metric);
    let (mut fresh, mut preexisting) = (Vec::new(), 0);
    for mut diagnostic in current {
        if matching.excused(&mut diagnostic) {
            preexisting += 1;
        } else {
            fresh.push(diagnostic);
        }
    }
    (fresh, preexisting)
}

struct Matching<'v, 'e> {
    version: &'v Version<'v>,
    new: Vec<Entity>,
    /// La función de la base de cada función nueva ([`correspond`]).
    corr: Vec<Option<usize>>,
    own: Pool,
    /// Problemas de la base de las funciones movidas desde otro archivo, por función.
    moved: BTreeMap<(String, usize), Pool>,
    /// La función movida de la que viene cada función nueva sin pareja en su archivo, ya buscada.
    origin: BTreeMap<usize, Option<(String, usize)>>,
    elsewhere: &'e mut dyn Elsewhere,
}

impl Matching<'_, '_> {
    /// El diagnóstico ya existía. Si no, y empeora uno previo, su mensaje lo dice.
    fn excused(&mut self, diagnostic: &mut Diagnostic) -> bool {
        if diagnostic.id == DUPLICATE_RULE {
            return self.duplicates_existed(diagnostic);
        }
        if diagnostic.id == SITE_RULE {
            return self.sites_existed(diagnostic);
        }
        if PER_FILE_RULES.contains(&diagnostic.id) {
            return self.own.take(diagnostic, Owner::File);
        }
        let owner = innermost(&self.new, (diagnostic.line_start, diagnostic.line_end));
        match owner.map(|at| self.base_of(at)) {
            None => self.own.take(diagnostic, Owner::Module),
            Some(Some(Base::Own(at))) => self.own.take(diagnostic, Owner::Function(at)),
            Some(Some(Base::Moved(key))) => match self.moved.get_mut(&key) {
                Some(pool) => pool.take(diagnostic, Owner::Function(key.1)),
                None => false,
            },
            Some(None) => false,
        }
    }

    /// La función de la base de la función nueva `at`: en su archivo o movida desde otro.
    fn base_of(&mut self, at: usize) -> Option<Base> {
        if let Some(own) = self.corr.get(at).copied().flatten() {
            return Some(Base::Own(own));
        }
        if let Some(found) = self.origin.get(&at) {
            return found.clone().map(Base::Moved);
        }
        let moved = self.new.get(at).and_then(|f| self.elsewhere.moved(f));
        let key = moved.map(|moved| {
            let key = moved.key.clone();
            self.moved
                .entry(key.clone())
                .or_insert_with(|| Pool::new(&moved.diagnostics, &moved.entities));
            key
        });
        self.origin.insert(at, key.clone());
        key.map(Base::Moved)
    }

    /// ARGUS-TYPE-002: cada función tiene como mucho los sitios que tenía la suya en la base.
    fn sites_existed(&mut self, diagnostic: &mut Diagnostic) -> bool {
        let mut counts: BTreeMap<Option<usize>, u32> = BTreeMap::new();
        for line in pool::sites(diagnostic) {
            *counts
                .entry(innermost(&self.new, (line, line)))
                .or_default() += 1;
        }
        let mut fits = true;
        for (owner, count) in counts {
            let had = match owner.map(|at| self.base_of(at)) {
                None => self.own.sites(diagnostic.id, Owner::Module),
                Some(Some(Base::Own(at))) => self.own.sites(diagnostic.id, Owner::Function(at)),
                Some(Some(Base::Moved(key))) => self
                    .moved
                    .get(&key)
                    .map_or(0, |pool| pool.sites(diagnostic.id, Owner::Function(key.1))),
                Some(None) => 0,
            };
            fits &= count <= had;
        }
        if !fits {
            self.own.worsen(diagnostic, Owner::File);
        }
        fits
    }

    /// ARGUS-DUP-001: cada par de clones ya estaba en la base del archivo, entre las funciones que
    /// corresponden a la copia y al original, o en la historia ([`Elsewhere::had_pair`]).
    fn duplicates_existed(&mut self, diagnostic: &Diagnostic) -> bool {
        let pairs: Vec<(u32, String, u32)> =
            diagnostic.items.iter().filter_map(|i| pair(i)).collect();
        !pairs.is_empty()
            && pairs.iter().all(|(copy, file, line)| {
                let Some(at) = starting_at(&self.new, *copy) else {
                    return false;
                };
                self.paired_in_base(at, file, *line)
                    || self
                        .elsewhere
                        .had_pair(self.version, &self.new, at, (file, *line))
            })
    }

    /// La base del archivo tenía el par: su copia es la función que corresponde a la nueva y su
    /// original, el mismo (de otro archivo) o el que corresponde al nuevo (del mismo).
    fn paired_in_base(&self, at: usize, file: &str, line: u32) -> bool {
        let base_line = |at: usize| {
            let old = self.corr.get(at).copied().flatten()?;
            self.own.line_of(old)
        };
        let Some(copy) = base_line(at) else {
            return false;
        };
        let here = file == self.version.display;
        let original = if here {
            starting_at(&self.new, line).and_then(base_line)
        } else {
            Some(line)
        };
        original.is_some_and(|original| self.own.had_pair(copy, (file, original), here))
    }
}

/// Dónde está la versión base de una función nueva.
enum Base {
    Own(usize),
    Moved((String, usize)),
}

/// Un par de ARGUS-DUP-001 en sus elementos: `línea de la copia \t archivo del original \t línea`.
pub(crate) fn pair(item: &str) -> Option<(u32, String, u32)> {
    let mut parts = item.splitn(3, '\t');
    let copy = parts.next()?.parse().ok()?;
    let file = parts.next()?.to_owned();
    let line = parts.next()?.parse().ok()?;
    Some((copy, file, line))
}

/// Un problema previo que la edición empeora: el agente debe saber que basta con no pasar del valor
/// que ya tenía.
pub(super) fn worsened(diagnostic: &mut Diagnostic, previous: u32) {
    let now = diagnostic.metric;
    diagnostic.message = format!(
        "{} Ya existía con {previous} y esta edición lo empeora a {now}.",
        diagnostic.message.trim_end()
    );
    if let Some(action) = diagnostic.agent_action.as_mut() {
        let mut ideal = action.instruction.chars();
        let ideal: String = ideal
            .next()
            .map(|first| first.to_lowercase().chain(ideal).collect())
            .unwrap_or_default();
        action.instruction = format!(
            "Basta con no pasar de {previous}, lo que había antes de esta edición; mejor aún: {ideal}"
        );
    }
}

#[cfg(test)]
mod tests;
