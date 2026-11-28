//! Renombrados que git no ve: el agente borra un módulo y escribe otro con el mismo contenido (o casi)
//! con `Write`, sin pasar por el índice. Para git son un borrado y un archivo nuevo sin seguimiento;
//! para la puerta y `argus diff`, el archivo nuevo se compara con la base del borrado, como un
//! renombrado de `git diff -M`, y sus problemas previos (longitud del módulo, `eval`, duplicados)
//! no cuentan como nuevos.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::arena::Language;
use crate::gate::lines;
use crate::git::{Change, Repo};

/// Parte mínima de las líneas del mayor de los dos archivos que deben coincidir, en porcentaje: el
/// umbral de similitud por defecto de `git diff -M`.
const MIN_SIMILARITY: usize = 50;

/// Enlaza cada archivo nuevo sin seguimiento de `changes` con el archivo borrado desde `base` más
/// parecido: le pone su ruta como `base_path` y las líneas que cambian respecto a él.
pub(crate) fn link(repo: &Repo, base: &str, changes: &mut [Change]) {
    if !changes.iter().any(|c| c.base_path.is_none()) {
        return;
    }
    let Ok(deleted) = repo.deleted(base) else {
        return;
    };
    let wanted: Vec<&str> = deleted.iter().map(String::as_str).collect();
    let Ok(mut texts) = repo.read_all(base, &wanted) else {
        return;
    };
    for change in changes.iter_mut().filter(|c| c.base_path.is_none()) {
        let Ok(text) = fs::read_to_string(repo.root().join(&change.path)) else {
            continue;
        };
        let Some((old, before)) = best(&texts, &change.path, &text) else {
            continue;
        };
        change.lines = Some(lines::touched(&before, &text));
        change.base_path = Some(old.clone());
        texts.remove(&old);
    }
}

/// La ruta y el texto en `HEAD` del archivo borrado del que `path` (relativa a la raíz, con `/`)
/// parece un renombrado, si lo hay: lo que la puerta usa como versión actual de un archivo que aún no
/// existe.
pub(crate) fn previous(repo: &Repo, path: &str, proposed: &str) -> Option<(String, String)> {
    let deleted = repo.deleted("HEAD").ok()?;
    let wanted: Vec<&str> = deleted.iter().map(String::as_str).collect();
    let texts = repo.read_all("HEAD", &wanted).ok()?;
    best(&texts, path, proposed)
}

/// Python, o JavaScript y TypeScript juntos: migrar `a.js` a `a.ts` (o `.jsx` a `.tsx`) es renombrar
/// el mismo módulo.
fn family(path: &str) -> Option<bool> {
    Language::from_path(Path::new(path)).map(|language| language == Language::Python)
}

/// El borrado de la misma familia de lenguajes con más líneas en común con `text`, si llega a
/// [`MIN_SIMILARITY`].
fn best(texts: &BTreeMap<String, String>, path: &str, text: &str) -> Option<(String, String)> {
    let family_of = family(path)?;
    let mine = multiset(text);
    texts
        .iter()
        .filter(|(old, _)| family(old) == Some(family_of))
        .map(|(old, before)| (similarity(&mine, &multiset(before)), old, before))
        .filter(|(score, _, _)| *score >= MIN_SIMILARITY)
        .max_by_key(|(score, old, _)| (*score, std::cmp::Reverse(*old)))
        .map(|(_, old, before)| (old.clone(), before.clone()))
}

fn multiset(text: &str) -> BTreeMap<&str, usize> {
    let mut lines = BTreeMap::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        *lines.entry(line).or_insert(0) += 1;
    }
    lines
}

/// Porcentaje de líneas en común sobre las del mayor de los dos.
fn similarity(a: &BTreeMap<&str, usize>, b: &BTreeMap<&str, usize>) -> usize {
    let size = |m: &BTreeMap<&str, usize>| m.values().sum::<usize>();
    let common: usize = a
        .iter()
        .map(|(line, &n)| n.min(b.get(line).copied().unwrap_or(0)))
        .sum();
    let larger = size(a).max(size(b));
    if larger == 0 {
        return 0;
    }
    common * 100 / larger
}
