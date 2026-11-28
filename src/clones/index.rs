//! Índice de huellas de un proyecto: dónde aparece cada cuerpo normalizado.

use std::collections::{BTreeMap, BTreeSet};

use super::{Unit, ANONYMOUS};

/// Carpetas de código de terceros copiado en el proyecto: su copia nunca es el original que se
/// recomienda usar.
const VENDORED: &[&str] = &[
    "_vendor",
    "vendor",
    "vendored",
    "third_party",
    "site-packages",
    "node_modules",
];

/// Una unidad en un archivo, identificado por su ruta mostrada.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Site {
    pub display: String,
    pub line: u32,
    pub end_line: u32,
    pub name: String,
    /// Huella Tipo-2 ([`Unit::hash`]).
    pub hash: u64,
    /// [`Unit::shape`].
    pub shape: u64,
    /// [`Unit::body`].
    pub body: u64,
    /// Huella de los literales ([`Unit::exact`]).
    pub exact: u64,
    pub exported: bool,
    /// [`Unit::bound`].
    pub bound: bool,
    /// [`Unit::context`].
    pub context: u64,
    /// [`Unit::method`].
    pub method: bool,
}

impl Site {
    fn new(display: &str, unit: &Unit) -> Self {
        Self {
            display: display.to_owned(),
            line: unit.line,
            end_line: unit.end_line,
            name: unit.name.clone(),
            hash: unit.hash,
            shape: unit.shape,
            body: unit.body,
            exact: unit.exact,
            exported: unit.exported,
            bound: unit.bound,
            context: unit.context,
            method: unit.method,
        }
    }

    pub fn is_anonymous(&self) -> bool {
        self.name == ANONYMOUS
    }

    /// Un test de pytest o unittest (`test*` en un `.py`). Dos tests que solo cambian los literales
    /// son casos distintos de la misma prueba, y sus parámetros serían fixtures: no se piden unir.
    fn is_python_test(&self) -> bool {
        self.name.starts_with("test") && self.display.to_ascii_lowercase().ends_with(".py")
    }

    /// Preferencia como original, de más a menos: código propio antes que copiado de terceros, fuera
    /// de los tests antes que en ellos, con nombre antes que anónimo, exportado antes que privado;
    /// después, por ruta y línea.
    fn rank(&self) -> (bool, bool, bool, bool, &str, u32) {
        let vendored = self.display.split('/').any(|part| VENDORED.contains(&part));
        let anonymous = self.is_anonymous();
        (
            vendored,
            super::is_test_path(&self.display),
            anonymous,
            !self.exported,
            &self.display,
            self.line,
        )
    }
}

/// Si `original` puede citarse como el original de `duplicate`: dos funciones anónimas no se pueden
/// reutilizar la una a la otra, y dos con el mismo nombre que usan definiciones distintas de su propio
/// módulo en archivos distintos son la implementación de un mismo protocolo en cada módulo
/// (`getregentry` con el `Codec` de cada `encodings/*.py`), no una copia. Si lo que usan de su módulo
/// es igual (la copia se trajo sus auxiliares y constantes), sí es una copia. Dos unidades que solo
/// coinciden en su forma ([`Unit::shape`]) llaman a auxiliares con otro nombre: son copia solo si lo
/// que usan de su módulo es igual.
fn comparable(duplicate: &Site, original: &Site) -> bool {
    let renamed = duplicate.hash != original.hash && duplicate.context != original.context;
    let anonymous = duplicate.is_anonymous() && original.is_anonymous();
    let protocol = duplicate.bound
        && original.bound
        && duplicate.display != original.display
        && duplicate.name == original.name
        && duplicate.context != original.context;
    let cases = duplicate.is_python_test()
        && original.is_python_test()
        && duplicate.exact != original.exact;
    !renamed && !anonymous && !protocol && !cases
}

/// De los candidatos a original de `duplicate`, el mejor con sus mismos literales o, si no hay, el
/// mejor ([`Site::rank`]).
fn pick<'s>(candidates: &[&'s Site], duplicate: &Site) -> Option<&'s Site> {
    let mut usable: Vec<&Site> = candidates
        .iter()
        .copied()
        .filter(|c| comparable(duplicate, c))
        .collect();
    usable.sort_by(|a, b| a.rank().cmp(&b.rank()));
    let same = usable.iter().find(|s| s.exact == duplicate.exact);
    same.or_else(|| usable.first()).copied()
}

/// Una unidad cuyo cuerpo ya existía en `original`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Duplicate {
    pub duplicate: Site,
    pub original: Site,
}

impl Duplicate {
    /// Copia exacta salvo nombres locales; si no, difiere en algún literal.
    pub fn same_literals(&self) -> bool {
        self.duplicate.exact == self.original.exact
    }
}

/// Cada huella con sus apariciones, ordenadas por ruta mostrada y línea.
#[derive(Clone, Debug, Default)]
pub struct CloneIndex {
    by_hash: BTreeMap<u64, Vec<Site>>,
    /// Las unidades cuya forma difiere de su huella (usan auxiliares de su módulo), por forma.
    by_shape: BTreeMap<u64, Vec<Site>>,
    units: usize,
    /// Archivos que cambian a la vez (`argus diff`), con las huellas que ya tenían en la base.
    changed: BTreeMap<String, BTreeSet<u64>>,
}

impl CloneIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, display: &str, units: &[Unit]) {
        for unit in units {
            let site = Site::new(display, unit);
            if unit.shape != unit.hash {
                sorted_insert(self.by_shape.entry(unit.shape).or_default(), site.clone());
            }
            sorted_insert(self.by_hash.entry(unit.hash).or_default(), site);
            self.units += 1;
        }
    }

    /// Marca un archivo que cambia a la vez que otros, con las unidades de su versión base (ninguna
    /// si es nuevo): entre dos archivos cambiados, el original de una copia es la unidad que ya estaba
    /// en la base y, si estaban las dos o ninguna, la de mejor rango ([`CloneIndex::duplicates_of`]).
    pub fn mark_changed(&mut self, display: &str, base: &[Unit]) {
        let hashes = self.changed.entry(display.to_owned()).or_default();
        hashes.extend(base.iter().map(|u| u.hash));
    }

    /// Si la unidad de huella `hash` de `display` ya estaba en la base; siempre, si el archivo no
    /// cambia.
    fn existed(&self, display: &str, hash: u64) -> bool {
        self.changed
            .get(display)
            .is_none_or(|hashes| hashes.contains(&hash))
    }

    /// Unidades indexadas.
    pub fn len(&self) -> usize {
        self.units
    }

    pub fn is_empty(&self) -> bool {
        self.units == 0
    }

    /// Para cada unidad de `units`, su primera aparición en un archivo distinto de `excluding`
    /// (la versión indexada del propio archivo no cuenta: es la que se va a reemplazar). Se prefiere
    /// la primera con los mismos literales.
    pub fn matches<'i>(&'i self, units: &[Unit], excluding: &str) -> Vec<Option<&'i Site>> {
        units
            .iter()
            .map(|unit| {
                pick(
                    &self.elsewhere(unit, excluding),
                    &Site::new(excluding, unit),
                )
            })
            .collect()
    }

    /// Apariciones del cuerpo de `unit` fuera de `excluding`, en orden: las de su huella y, si usa
    /// auxiliares de su módulo, las de su forma con otra huella.
    fn elsewhere(&self, unit: &Unit, excluding: &str) -> Vec<&Site> {
        let same = self.by_hash.get(&unit.hash).into_iter().flatten();
        let shaped = (unit.shape != unit.hash)
            .then(|| self.by_shape.get(&unit.shape))
            .flatten()
            .into_iter()
            .flatten()
            .filter(|s| s.hash != unit.hash);
        same.chain(shaped)
            .filter(|s| s.display != excluding)
            .collect()
    }

    /// Escaneo completo: en cada huella repetida, la mejor aparición ([`Site::rank`]) no se marca y
    /// las demás son duplicadas de la mejor anterior con sus mismos literales o, si no la hay, de la
    /// mejor anterior. Después, lo mismo en cada forma repetida entre huellas distintas, sin volver a
    /// marcar una aparición. Agrupadas por archivo.
    pub fn duplicates(&self) -> BTreeMap<String, Vec<Duplicate>> {
        let mut by_file: BTreeMap<String, Vec<Duplicate>> = BTreeMap::new();
        for sites in self.by_hash.values() {
            ranked_duplicates(sites, |_, _| true, &mut by_file);
        }
        for sites in self.by_shape.values() {
            let marked: BTreeSet<(String, u32, u32)> = by_file
                .values()
                .flatten()
                .map(|d| site_key(&d.duplicate))
                .collect();
            let fresh = |site: &Site, earlier: &Site| {
                site.hash != earlier.hash && !marked.contains(&site_key(site))
            };
            ranked_duplicates(sites, fresh, &mut by_file);
        }
        for found in by_file.values_mut() {
            outermost(found);
        }
        by_file
    }

    /// Un archivo contra el resto del proyecto (modo incremental y puerta): una unidad es duplicada
    /// si su cuerpo existe en otro archivo o antes en el mismo. Lo que ya existe es el original, y entre
    /// los candidatos se prefiere uno con los mismos literales. De otro archivo marcado como cambiado
    /// solo cuenta una aparición de mejor rango.
    pub fn duplicates_of(&self, display: &str, units: &[Unit]) -> Vec<Duplicate> {
        let mut found = Vec::new();
        for (at, unit) in units.iter().enumerate() {
            let shaped = unit.shape != unit.hash;
            let before: Vec<Site> = units
                .get(..at)
                .unwrap_or_default()
                .iter()
                .filter(|u| u.hash == unit.hash || (shaped && u.shape == unit.shape))
                .map(|u| Site::new(display, u))
                .collect();
            let duplicate = Site::new(display, unit);
            let old = self.existed(display, unit.hash);
            let mut candidates = self.elsewhere(unit, display);
            candidates.retain(|s| {
                let earlier = self.existed(&s.display, s.hash);
                let unchanged = !self.changed.contains_key(&s.display);
                unchanged || (earlier && !old) || (earlier == old && s.rank() < duplicate.rank())
            });
            candidates.extend(&before);
            if let Some(original) = pick(&candidates, &duplicate).cloned() {
                found.push(Duplicate {
                    duplicate,
                    original,
                });
            }
        }
        outermost(&mut found);
        found
    }
}

fn sorted_insert(sites: &mut Vec<Site>, site: Site) {
    let at = sites.partition_point(|s| s < &site);
    sites.insert(at, site);
}

fn site_key(site: &Site) -> (String, u32, u32) {
    (site.display.clone(), site.line, site.end_line)
}

/// Marca en `by_file` cada aparición de `sites` salvo la mejor ([`Site::rank`]) como duplicada de una
/// anterior que admita `admits(aparición, anterior)` ([`pick`]).
fn ranked_duplicates(
    sites: &[Site],
    admits: impl Fn(&Site, &Site) -> bool,
    by_file: &mut BTreeMap<String, Vec<Duplicate>>,
) {
    let mut ranked: Vec<&Site> = sites.iter().collect();
    ranked.sort_by(|a, b| a.rank().cmp(&b.rank()));
    let mut found = Vec::new();
    for (at, site) in ranked.iter().enumerate().skip(1) {
        let earlier: Vec<&Site> = ranked
            .get(..at)
            .unwrap_or_default()
            .iter()
            .copied()
            .filter(|earlier| admits(site, earlier))
            .collect();
        if let Some(original) = pick(&earlier, site) {
            found.push(Duplicate {
                duplicate: (*site).clone(),
                original: original.clone(),
            });
        }
    }
    for duplicate in found {
        let file = by_file
            .entry(duplicate.duplicate.display.clone())
            .or_default();
        file.push(duplicate);
    }
}

/// Ordena por línea y quita las duplicadas anidadas en otra duplicada: borrar la externa ya las
/// borra.
fn outermost(found: &mut Vec<Duplicate>) {
    found.sort_by(|a, b| {
        let key = |d: &Duplicate| (d.duplicate.line, std::cmp::Reverse(d.duplicate.end_line));
        key(a).cmp(&key(b))
    });
    let mut kept: Vec<Duplicate> = Vec::with_capacity(found.len());
    for duplicate in found.drain(..) {
        let inside = kept.iter().any(|outer| {
            outer.duplicate.line <= duplicate.duplicate.line
                && duplicate.duplicate.end_line <= outer.duplicate.end_line
        });
        if !inside {
            kept.push(duplicate);
        }
    }
    *found = kept;
}
