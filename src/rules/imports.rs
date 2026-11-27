//! Imports relativos rotos: la ruta no lleva a ningún archivo o el módulo no exporta el nombre que se
//! importa. Los paquetes instalados y los alias no se comprueban (dependen del entorno), ni los imports
//! dentro de un `try`, que suelen ser opcionales a propósito.

use super::{grouped, FileContext, Rule};
use crate::arena::Imported;
use crate::modules::ImportCheck;
use crate::reporters::{AgentAction, Diagnostic, Severity};

pub(super) const UNRESOLVED_IMPORT: Rule = Rule {
    id: "ARGUS-IMPORT-001",
    name: "unresolved-import",
    severity: Severity::Error,
};

pub(super) const MISSING_EXPORT: Rule = Rule {
    id: "ARGUS-IMPORT-002",
    name: "missing-export",
    severity: Severity::Error,
};

pub(super) fn check(ctx: &FileContext, out: &mut Vec<Diagnostic>) {
    let Some(semantic) = ctx.semantic else {
        return;
    };
    let arena = &semantic.arena;
    let mut unresolved = Vec::new();
    let mut missing = Vec::new();
    for (edge, status) in semantic.edges() {
        match status {
            ImportCheck::Unchecked => {}
            ImportCheck::Unresolved => {
                unresolved.push((ctx.lines.line(edge.range.start), edge.specifier.clone()));
            }
            ImportCheck::Resolved { missing: names } => {
                for name in names.iter().filter_map(|&i| edge.names.get(i)) {
                    let imported = match name.imported {
                        Imported::Named(id) => arena.name(id),
                        Imported::Default => "default",
                        Imported::Namespace | Imported::Module => continue,
                    };
                    let line = ctx.lines.line(name.range.start);
                    missing.push((line, format!("{imported}` de `{}", edge.specifier)));
                }
            }
        }
    }
    let action = AgentAction::new(
        "fix_import_path",
        "Corregir la ruta de cada import indicado (relativa al archivo) o crear el módulo que falta.",
    );
    grouped(
        ctx,
        &UNRESOLVED_IMPORT,
        unresolved,
        (
            "import relativo no lleva a ningún archivo",
            "imports relativos no llevan a ningún archivo",
        ),
        action,
        out,
    );
    let action = AgentAction::new(
        "fix_import_name",
        "Importar cada nombre indicado del módulo que lo define, corregir la errata o exportarlo desde el módulo importado.",
    );
    grouped(
        ctx,
        &MISSING_EXPORT,
        missing,
        (
            "nombre importado que su módulo no exporta",
            "nombres importados que su módulo no exporta",
        ),
        action,
        out,
    );
}
