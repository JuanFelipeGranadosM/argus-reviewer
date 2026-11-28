//! Las funciones de una versión de un archivo: las entidades a las que se atribuyen sus diagnósticos
//! y que se emparejan con las de la base ([`super::identity`]).

use std::path::Path;

use crate::arena::Language;
use crate::clones::fnv1a;
use crate::lexer::lex_file;
use crate::structure;
use crate::syntax::LineIndex;

/// Una función de una versión de un archivo.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Entity {
    /// Con su clase (`A.procesar`); `None` si es anónima.
    pub name: Option<String>,
    /// Primera y última línea, inclusivas.
    pub lines: (u32, u32),
    /// Huella de su texto: cada línea sin sangría, sin las vacías y sin el nombre de la función.
    /// No cambia al moverla, sangrarla o renombrarla.
    pub hash: u64,
}

impl Entity {
    /// El nombre sin la clase: `procesar` para `A.procesar`.
    pub(crate) fn simple(&self) -> Option<&str> {
        let name = self.name.as_deref()?;
        name.rsplit('.').next()
    }

    pub(crate) fn len(&self) -> u32 {
        self.lines.1 - self.lines.0 + 1
    }

    pub(crate) fn contains(&self, line: u32) -> bool {
        self.lines.0 <= line && line <= self.lines.1
    }
}

/// Las funciones de `text` como contenido de `path`, en el orden del esqueleto (las anidadas siguen a
/// la que las contiene); ninguna si no se puede lexear.
pub(crate) fn entities(text: &str, path: &Path, language: Language) -> Vec<Entity> {
    let Ok(lexed) = lex_file(text, language, path) else {
        return Vec::new();
    };
    let outline = structure::outline(text, &lexed, language);
    let lines = LineIndex::new(text);
    outline
        .functions
        .iter()
        .map(|function| {
            let (start, end) = (function.span.start as usize, function.span.end as usize);
            let body = text.get(start..end).unwrap_or_default();
            let body = match &function.name {
                Some(name) => body.replacen(name.as_str(), "", 1),
                None => body.to_owned(),
            };
            let normalized: Vec<&str> = body
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect();
            let first = lines.line(function.span.start);
            let last = lines.line(function.span.end.saturating_sub(1)).max(first);
            Entity {
                name: outline.qualified_name(function),
                lines: (first, last),
                hash: fnv1a(normalized.join("\n").as_bytes()),
            }
        })
        .collect()
}

/// La función más interna que contiene todas las líneas de `(start, end)`; `None` si ninguna (el
/// nivel del módulo).
pub(crate) fn innermost(entities: &[Entity], (start, end): (u32, u32)) -> Option<usize> {
    entities
        .iter()
        .enumerate()
        .filter(|(_, e)| e.contains(start) && e.contains(end))
        .min_by_key(|(_, e)| e.len())
        .map(|(at, _)| at)
}

/// La función que empieza en `line` (la más externa si hay varias).
pub(crate) fn starting_at(entities: &[Entity], line: u32) -> Option<usize> {
    entities
        .iter()
        .enumerate()
        .filter(|(_, e)| e.lines.0 == line)
        .max_by_key(|(_, e)| e.len())
        .map(|(at, _)| at)
}
