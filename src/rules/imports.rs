//! Imports relativos rotos: la ruta no lleva a ningún archivo o el módulo no exporta el nombre que se
//! importa. Los paquetes instalados y los alias no se comprueban (dependen del entorno), ni los imports
//! dentro de un `try`, que suelen ser opcionales a propósito.

use super::{grouped, FileContext, Rule};
use crate::arena::Imported;
use crate::modules::{FileSemantic, ImportCheck};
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

/// Lo que el archivo importa sin que exista, con las erratas probables de cada grupo.
#[derive(Default)]
struct Broken {
    unresolved: Vec<(u32, String)>,
    missing: Vec<(u32, String)>,
    path_fixes: Vec<String>,
    name_fixes: Vec<String>,
}

fn broken(ctx: &FileContext, semantic: &FileSemantic) -> Broken {
    let arena = &semantic.arena;
    let mut found = Broken::default();
    for (edge, status) in semantic.edges() {
        let ImportCheck::Resolved { missing, hints } = status else {
            if let ImportCheck::Unresolved { hint } = status {
                let line = ctx.lines.line(edge.range.start);
                found.unresolved.push((line, edge.specifier.clone()));
                if let Some(hint) = hint {
                    found
                        .path_fixes
                        .push(format!("`{}` → `{hint}`", edge.specifier));
                }
            }
            continue;
        };
        for (&i, hint) in missing.iter().zip(hints) {
            let Some(name) = edge.names.get(i) else {
                continue;
            };
            let imported = match name.imported {
                Imported::Named(id) => arena.name(id),
                Imported::Default => "default",
                Imported::Namespace | Imported::Module => continue,
            };
            let line = ctx.lines.line(name.range.start);
            let specifier = &edge.specifier;
            found
                .missing
                .push((line, format!("{imported}` de `{specifier}")));
            if let Some(hint) = hint {
                let fix = format!("`{imported}` → `{hint}` (de `{specifier}`)");
                found.name_fixes.push(fix);
            }
        }
    }
    found
}

pub(super) fn check(ctx: &FileContext, out: &mut Vec<Diagnostic>) {
    let Some(semantic) = ctx.semantic else {
        return;
    };
    let Broken {
        unresolved,
        missing,
        path_fixes,
        name_fixes,
    } = broken(ctx, semantic);
    let action = AgentAction::new(
        "fix_import_path",
        with_typos(
            "Corregir la ruta de cada import indicado (relativa al archivo) o crear el módulo que falta.",
            path_fixes,
        ),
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
        with_typos(
            "Importar cada nombre indicado del módulo que lo define, corregir la errata o exportarlo desde el módulo importado.",
            name_fixes,
        ),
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

/// `base` con las erratas probables que se encontraron, si hay alguna.
fn with_typos(base: &str, mut fixes: Vec<String>) -> String {
    fixes.sort();
    fixes.dedup();
    if fixes.is_empty() {
        return base.to_owned();
    }
    format!("{base} Erratas probables: {}.", fixes.join("; "))
}
