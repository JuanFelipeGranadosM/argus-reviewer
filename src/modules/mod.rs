//! Modelo semántico de un archivo para las reglas: su arena ligada y el estado de cada import frente
//! al disco (si el módulo relativo existe y exporta lo que se importa de él).

mod hints;
mod importers;
mod index;
pub mod resolve;

use std::collections::HashSet;
use std::path::Path;

pub use index::{exports_of_source, ModuleExports, ModuleIndex};
use resolve::Target;

use crate::arena::{FileId, FileRecord, ImportEdge, Imported, Language, ProjectArena, SymbolKind};
use crate::binder::bind;
use crate::cst::Cst;
use crate::lexer::Lexed;
use crate::parser::{parse, ParseError};
use crate::syntax::{SyntaxKind, TextRange};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ImportCheck {
    /// Paquete instalado, alias o import protegido por un `try`: no se comprueba.
    Unchecked,
    /// Ruta relativa que no lleva a ningún archivo; `hint`, la vecina de nombre parecido que sí existe.
    Unresolved { hint: Option<String> },
    /// El módulo existe; `missing` indexa `ImportEdge::names` con los que no exporta y `hints` tiene,
    /// para cada uno, el nombre parecido que sí exporta.
    Resolved {
        missing: Vec<usize>,
        hints: Vec<Option<String>>,
    },
}

pub struct FileSemantic {
    pub arena: ProjectArena,
    pub file: FileId,
    pub cst: Cst,
    /// El parser no encontró errores: con errores, un uso perdido en un nodo roto haría parecer
    /// muerto un símbolo vivo.
    pub clean: bool,
    /// Un elemento por cada `arena.file_imports(file)`, en el mismo orden.
    pub imports: Vec<ImportCheck>,
    /// Imports de módulo de Python sin leer aquí que otro archivo importa de este: se reexportan.
    pub reexported: HashSet<String>,
    /// Errores de recuperación del parser (los del lexer van aparte, en `Lexed::errors`).
    pub parse_errors: Vec<ParseError>,
}

impl FileSemantic {
    pub fn edges(&self) -> impl Iterator<Item = (&ImportEdge, &ImportCheck)> {
        self.arena.file_imports(self.file).iter().zip(&self.imports)
    }
}

/// Parsea y liga `source` (el contenido de `path`) y comprueba sus imports con `index`.
pub fn analyze(
    path: &Path,
    source: &str,
    lexed: &Lexed,
    language: Language,
    index: &mut ModuleIndex,
) -> Option<FileSemantic> {
    let parsed = parse(source, lexed, language, path);
    let mut arena = ProjectArena::default();
    let file = arena
        .add_file(FileRecord {
            path: path.to_path_buf(),
            language,
            text: String::new(),
        })
        .ok()?;
    bind(&mut arena, file, &parsed.cst, source, language).ok()?;
    let guarded = guarded_ranges(&parsed.cst);
    let imports = arena
        .file_imports(file)
        .iter()
        .map(|edge| {
            if guarded.iter().any(|g| g.contains_range(edge.range)) {
                return ImportCheck::Unchecked;
            }
            check(&arena, edge, path, language, index)
        })
        .collect();
    let reexported = reexported(&arena, file, path, language, index);
    Some(FileSemantic {
        arena,
        file,
        cst: parsed.cst,
        clean: parsed.errors.is_empty() && lexed.errors.is_empty(),
        imports,
        reexported,
        parse_errors: parsed.errors,
    })
}

fn reexported(
    arena: &ProjectArena,
    file: FileId,
    path: &Path,
    language: Language,
    index: &mut ModuleIndex,
) -> HashSet<String> {
    let module_scope = arena.semantics(file).and_then(|s| s.module_scope);
    let Some(module) = path.file_stem().and_then(|s| s.to_str()) else {
        return HashSet::new();
    };
    if language != Language::Python {
        return HashSet::new();
    }
    arena
        .file_symbols(file)
        .filter(|(_, s)| s.kind == SymbolKind::Import && s.reads == 0)
        .filter(|(_, s)| Some(s.scope) == module_scope)
        .map(|(_, s)| arena.name(s.name))
        .filter(|name| index.imported_elsewhere(module, name))
        .map(str::to_owned)
        .collect()
}

/// Bloques `try`: un import dentro suele ser opcional a propósito (`except ImportError`).
fn guarded_ranges(cst: &Cst) -> Vec<TextRange> {
    cst.root()
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::TryStmt)
        .map(|n| n.range())
        .collect()
}

/// Atributos que todo módulo de Python tiene sin definirlos (`__doc__`, `__name__`, `__file__`...).
fn is_module_attribute(name: &str) -> bool {
    name.len() > 4 && name.starts_with("__") && name.ends_with("__")
}

fn check(
    arena: &ProjectArena,
    edge: &ImportEdge,
    path: &Path,
    language: Language,
    index: &mut ModuleIndex,
) -> ImportCheck {
    let target = match language {
        Language::Python => resolve::python(path, &edge.specifier),
        Language::JavaScript | Language::TypeScript => resolve::javascript(path, &edge.specifier),
    };
    let python = language == Language::Python;
    let pool = target.clone();
    let lookup = &mut *index;
    let mut present: Box<dyn FnMut(&str) -> bool + '_> = match target {
        Target::External | Target::Opaque => return ImportCheck::Unchecked,
        Target::Missing => {
            let hint = hints::specifier(path, &edge.specifier, language);
            return ImportCheck::Unresolved { hint };
        }
        Target::Source(file) => {
            Box::new(move |name| lookup.exports(&file).is_none_or(|e| e.has(name)))
        }
        Target::Package { dir, init } => Box::new(move |name| {
            let in_init = init
                .as_deref()
                .is_some_and(|f| lookup.exports(f).is_none_or(|e| e.has(name)));
            in_init || resolve::python_module(&dir.join(name)) != Target::Missing
        }),
    };
    let missing: Vec<usize> = edge
        .names
        .iter()
        .enumerate()
        .filter(|(_, n)| {
            imported_name(arena, n.imported)
                .is_some_and(|name| !(python && is_module_attribute(name)) && !present(name))
        })
        .map(|(i, _)| i)
        .collect();
    drop(present);
    let importable = if missing.is_empty() {
        Vec::new()
    } else {
        hints::importable(&pool, index)
    };
    let hints = missing
        .iter()
        .map(|&i| {
            let name = edge
                .names
                .get(i)
                .and_then(|n| imported_name(arena, n.imported))?;
            let found = crate::similar::closest(name, importable.iter().map(String::as_str))?;
            (name != "default").then(|| found.to_owned())
        })
        .collect();
    ImportCheck::Resolved { missing, hints }
}

/// El nombre que se importa (`default` para el import por defecto); `None` si se importa el módulo
/// entero.
fn imported_name(arena: &ProjectArena, imported: Imported) -> Option<&str> {
    match imported {
        Imported::Default => Some("default"),
        Imported::Named(name) => Some(arena.name(name)),
        Imported::Namespace | Imported::Module => None,
    }
}
