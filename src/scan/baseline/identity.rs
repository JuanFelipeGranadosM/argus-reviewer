//! Identidad: a qué función de la base corresponde cada función de la versión nueva.
//!
//! Es generosa a propósito. Un emparejamiento de más solo puede hacer que se excuse lo que la función
//! de la base ya tenía (la misma regla, sin empeorar), nunca algo nuevo: la excusa la decide
//! [`super::split`] con los diagnósticos de la base, no la identidad.

use std::cmp::Reverse;

use super::entities::Entity;

/// Para cada función de `new`, la de `base` que es su versión anterior, una a una: por el nombre con
/// su clase; por quedar entera sin tocar en su sitio (con el alineamiento de líneas de
/// [`crate::gate::lines::align`]); por el texto (movida dentro del archivo, sangrada, renombrada o
/// anónima); por el nombre sin la clase (de método a función del módulo, o al revés); y, con el
/// alineamiento, por la mayoría de sus líneas sin tocar o por el sitio que ocupa (una función
/// reescrita en el lugar de otra). Entre varias con el mismo nombre decide [`Pairs::homonyms`].
pub(crate) fn correspond(
    base: &[Entity],
    new: &[Entity],
    alignment: Option<&[(u32, bool)]>,
) -> Vec<Option<usize>> {
    let mut pairs = Pairs {
        found: vec![None; new.len()],
        taken: vec![false; base.len()],
    };
    pairs.homonyms(new, base, alignment, |n, b| {
        n.name.is_some() && n.name == b.name
    });
    if let Some(alignment) = alignment {
        pairs.best(new, base, |n, b| {
            let kept = kept_lines(n, b, alignment);
            (kept == n.len()).then_some(kept)
        });
    }
    pairs.by(new, base, |n, b| n.hash == b.hash);
    pairs.homonyms(new, base, alignment, |n, b| {
        n.simple().is_some() && n.simple() == b.simple()
    });
    if let Some(alignment) = alignment {
        pairs.best(new, base, |n, b| {
            let kept = kept_lines(n, b, alignment);
            (kept * 2 >= n.len()).then_some(kept)
        });
        pairs.best(new, base, |n, b| overlap(n, b, alignment));
    }
    pairs.found
}

/// Entre las funciones de `candidates` (de otro archivo), aquella de la que `function` es la versión
/// movida: la del mismo texto, la del mismo nombre con su clase o la del mismo nombre sin ella.
pub(crate) fn find(candidates: &[&Entity], function: &Entity) -> Option<usize> {
    let named = |same: &dyn Fn(&Entity) -> bool| candidates.iter().position(|c| same(c));
    named(&|c| c.hash == function.hash)
        .or_else(|| named(&|c| function.name.is_some() && c.name == function.name))
        .or_else(|| named(&|c| function.simple().is_some() && c.simple() == function.simple()))
}

struct Pairs {
    found: Vec<Option<usize>>,
    taken: Vec<bool>,
}

impl Pairs {
    /// Empareja las que cumplen `same`, un mismo nombre. Solo la clase cualifica el nombre, así que un
    /// archivo puede tener muchas homónimas (el `handleSubmit` de cada componente, el `cell` de cada
    /// columna): primero las del mismo texto o con la mayoría de sus líneas sin tocar, después las que
    /// conservan alguna y, si no queda otra pista, en el orden del archivo.
    fn homonyms(
        &mut self,
        new: &[Entity],
        base: &[Entity],
        alignment: Option<&[(u32, bool)]>,
        same: impl Fn(&Entity, &Entity) -> bool,
    ) {
        let kept = |n: &Entity, b: &Entity| alignment.map_or(0, |a| kept_lines(n, b, a));
        self.best(new, base, |n, b| {
            let kept = same(n, b).then(|| kept(n, b))?;
            (n.hash == b.hash || kept * 2 >= n.len()).then_some(kept)
        });
        self.best(new, base, |n, b| {
            let kept = same(n, b).then(|| kept(n, b))?;
            (kept > 0).then_some(kept)
        });
        self.by(new, base, same);
    }

    /// Empareja las funciones libres que cumplan `same`, en el orden de los dos archivos.
    fn by(&mut self, new: &[Entity], base: &[Entity], same: impl Fn(&Entity, &Entity) -> bool) {
        self.assign(new, base, |n, b| same(n, b).then_some(()));
    }

    /// Empareja las funciones libres por `score`, de mayor a menor: a igualdad, con la más pequeña de
    /// la base.
    fn best(
        &mut self,
        new: &[Entity],
        base: &[Entity],
        score: impl Fn(&Entity, &Entity) -> Option<u32>,
    ) {
        self.assign(new, base, |n, b| score(n, b).map(|s| (s, Reverse(b.len()))));
    }

    /// Reparte las parejas de mayor a menor `rank` entre todas las funciones libres, no función a
    /// función: así ninguna se queda con la que corresponde mejor a otra posterior.
    fn assign<R: Ord>(
        &mut self,
        new: &[Entity],
        base: &[Entity],
        rank: impl Fn(&Entity, &Entity) -> Option<R>,
    ) {
        let mut ranked: Vec<(Reverse<R>, usize, usize)> = Vec::new();
        for (at, function) in new.iter().enumerate().filter(|&(at, _)| self.free(at)) {
            let options = base.iter().enumerate().filter(|&(j, _)| self.unused(j));
            ranked.extend(options.filter_map(|(j, b)| Some((Reverse(rank(function, b)?), at, j))));
        }
        ranked.sort();
        for (_, at, j) in ranked {
            if !self.free(at) || !self.unused(j) {
                continue;
            }
            if let (Some(slot), Some(taken)) = (self.found.get_mut(at), self.taken.get_mut(j)) {
                *slot = Some(j);
                *taken = true;
            }
        }
    }

    fn free(&self, at: usize) -> bool {
        self.found.get(at).is_some_and(Option::is_none)
    }

    fn unused(&self, at: usize) -> bool {
        self.taken.get(at).is_some_and(|taken| !taken)
    }
}

/// Líneas de `new` que la edición no tocó y que en la base caen dentro de `base`.
fn kept_lines(new: &Entity, base: &Entity, alignment: &[(u32, bool)]) -> u32 {
    let count = (new.lines.0..=new.lines.1)
        .filter_map(|line| alignment.get(usize::try_from(line.checked_sub(1)?).ok()?))
        .filter(|&&(old, same)| same && base.contains(old))
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// Cuántas líneas de `base` caen en el tramo de la base que `new` sustituye, si alguna. Una línea
/// añadida apunta a la de la base que la sigue y, según el orden del borrado y la inserción, la función
/// reescrita queda justo antes o justo después de la original.
fn overlap(new: &Entity, base: &Entity, alignment: &[(u32, bool)]) -> Option<u32> {
    let olds: Vec<u32> = (new.lines.0..=new.lines.1)
        .filter_map(|line| alignment.get(usize::try_from(line.checked_sub(1)?).ok()?))
        .map(|&(old, _)| old)
        .collect();
    let first = olds.iter().min()?.saturating_sub(1);
    let last = *olds.iter().max()?;
    let (from, to) = (first.max(base.lines.0), last.min(base.lines.1));
    (from <= to).then(|| to - from + 1)
}
