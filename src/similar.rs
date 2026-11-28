//! Parecido entre nombres, para proponer la errata más probable («¿quisiste decir…?»).

use std::collections::BTreeSet;

/// Distancia de edición por caracteres que cuenta como una sola errata el cambio de dos letras
/// vecinas (Damerau restringida): `utlis` está a 1 de `utils`.
pub fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let cell = |row: &[usize], k: usize| row.get(k).copied().unwrap_or(usize::MAX / 2);
    let mut before: Vec<usize> = Vec::new();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut row = Vec::with_capacity(b.len() + 1);
        row.push(i + 1);
        for (j, cb) in b.iter().enumerate() {
            let mut best = (cell(&previous, j + 1) + 1)
                .min(cell(&row, j) + 1)
                .min(cell(&previous, j) + usize::from(ca != cb));
            let swapped = i > 0 && j > 0 && a.get(i - 1) == Some(cb) && b.get(j - 1) == Some(ca);
            if swapped {
                best = best.min(cell(&before, j - 1) + 1);
            }
            row.push(best);
        }
        before = std::mem::replace(&mut previous, row);
    }
    previous.last().copied().unwrap_or_default()
}

/// El candidato que con más probabilidad se quiso escribir en lugar de `written`: el único a la menor
/// distancia, si esa distancia es una errata creíble para la longitud del nombre (ninguna letra hasta
/// 3, una hasta 6 y dos desde 7; las mayúsculas no cuentan). Si dos quedan igual de cerca no se
/// propone ninguno: una sugerencia dudosa lleva al agente a otro error.
pub fn closest<'a>(
    written: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let lower = written.to_lowercase();
    let allowed = match written.chars().count() {
        0..=3 => 0,
        4..=6 => 1,
        _ => 2,
    };
    let mut best: Option<(usize, &str)> = None;
    let mut tied = false;
    let mut seen = BTreeSet::new();
    for candidate in candidates {
        if candidate == written || !seen.insert(candidate) {
            continue;
        }
        let d = distance(&lower, &candidate.to_lowercase());
        match best {
            _ if d > allowed => {}
            Some((b, _)) if d > b => {}
            Some((b, _)) if d == b => tied = true,
            _ => {
                best = Some((d, candidate));
                tied = false;
            }
        }
    }
    best.filter(|_| !tied).map(|(_, c)| c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_distance_with_transpositions() {
        assert_eq!(distance("kitten", "sitting"), 3);
        assert_eq!(distance("", "abc"), 3);
        assert_eq!(distance("utlis", "utils"), 1);
        assert_eq!(distance("argus-dup-01", "argus-dup-001"), 1);
    }

    #[test]
    fn only_a_clear_typo_is_proposed() {
        assert_eq!(closest("fomat", ["format", "parse"]), Some("format"));
        assert_eq!(closest("Utils", ["utils"]), Some("utils"));
        assert_eq!(closest("abc", ["abd"]), None);
        assert_eq!(closest("getUser", ["getUsers", "getUserX"]), None);
        assert_eq!(
            closest("crearPedido", ["crearPedidos", "borrarPedido"]),
            Some("crearPedidos")
        );
    }
}
