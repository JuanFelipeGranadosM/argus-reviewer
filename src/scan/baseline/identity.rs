//! Identidad: a qué función de la base corresponde cada función de la versión nueva.
//!
//! Es generosa a propósito. Un emparejamiento de más solo puede hacer que se excuse lo que la función
//! de la base ya tenía (la misma regla, sin empeorar), nunca algo nuevo: la excusa la decide
//! [`super::split`] con los diagnósticos de la base, no la identidad.

use super::entities::Entity;

/// Para cada función de `new`, la de `base` que es su versión anterior, una a una: por el nombre con
/// su clase; por quedar entera sin tocar en su sitio (con el alineamiento de líneas de
/// [`crate::gate::lines::align`]); por el texto (movida dentro del archivo, sangrada, renombrada o
/// anónima); por el nombre sin la clase (de método a función del módulo, o al revés); y, con el
/// alineamiento, por la mayoría de sus líneas sin tocar o por el sitio que ocupa (una función
/// reescrita en el lugar de otra).
pub(crate) fn correspond(
    base: &[Entity],
    new: &[Entity],
    alignment: Option<&[(u32, bool)]>,
) -> Vec<Option<usize>> {
    let mut pairs = Pairs {
        found: vec![None; new.len()],
        taken: vec![false; base.len()],
    };
    pairs.by(new, base, |n, b| n.name.is_some() && n.name == b.name);
    if let Some(alignment) = alignment {
        pairs.best(new, base, |n, b| {
            let kept = kept_lines(n, b, alignment);
            (kept == n.len()).then_some(kept)
        });
    }
    pairs.by(new, base, |n, b| n.hash == b.hash);
    pairs.by(new, base, |n, b| {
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
    /// Empareja cada función nueva aún libre con la primera de la base libre que cumpla `same`.
    fn by(&mut self, new: &[Entity], base: &[Entity], same: impl Fn(&Entity, &Entity) -> bool) {
        self.best(new, base, |n, b| same(n, b).then_some(0));
    }

    /// Empareja cada función nueva aún libre con la función libre de la base de mayor `score`: a
    /// igualdad, la más pequeña y después la primera.
    fn best(
        &mut self,
        new: &[Entity],
        base: &[Entity],
        score: impl Fn(&Entity, &Entity) -> Option<u32>,
    ) {
        for (at, function) in new.iter().enumerate() {
            if self.found.get(at).copied().flatten().is_some() {
                continue;
            }
            let chosen = base
                .iter()
                .enumerate()
                .filter(|(j, _)| !self.taken.get(*j).copied().unwrap_or(true))
                .filter_map(|(j, b)| score(function, b).map(|s| (s, b.len(), j)))
                .max_by_key(|&(s, len, j)| (s, std::cmp::Reverse(len), std::cmp::Reverse(j)))
                .map(|(_, _, j)| j);
            if let Some(j) = chosen {
                if let Some(slot) = self.found.get_mut(at) {
                    *slot = Some(j);
                }
                if let Some(taken) = self.taken.get_mut(j) {
                    *taken = true;
                }
            }
        }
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
