use super::{apply_levels, FileContext, Rule, NAMES_IN_MESSAGE};
use crate::clones::{self, CloneIndex, Duplicate};
use crate::config::Config;
use crate::reporters::{AgentAction, Diagnostic, Severity};

pub(super) const DUPLICATE_FUNCTION: Rule = Rule {
    id: "ARGUS-DUP-001",
    name: "duplicate-function",
    severity: Severity::Error,
};

/// Con un índice completo del proyecto, compara el archivo con el resto (modo incremental y puerta).
pub(super) fn check(ctx: &FileContext, out: &mut Vec<Diagnostic>) {
    let Some(index) = ctx.clones else {
        return;
    };
    let units = clones::units(
        ctx.source,
        ctx.lexed,
        ctx.language,
        &ctx.outline,
        &ctx.lines,
    );
    out.extend(diagnostic(ctx.file, &index.duplicates_of(ctx.file, &units)));
}

/// Escaneo completo: un diagnóstico por archivo con duplicadas, con los niveles de `[rules]` aplicados.
pub fn project_duplicates(index: &CloneIndex, config: &Config) -> Vec<Diagnostic> {
    let mut out: Vec<Diagnostic> = index
        .duplicates()
        .iter()
        .filter_map(|(file, found)| diagnostic(file, found))
        .collect();
    apply_levels(config, &mut out);
    out
}

/// Los elementos son los pares (línea de la copia, archivo y línea del original): el modo incremental
/// excusa un par si la base ya tenía como clones las funciones que corresponden a las dos
/// ([`crate::scan::baseline`]), aunque desde entonces el cuerpo de ambas haya cambiado igual.
fn diagnostic(file: &str, found: &[Duplicate]) -> Option<Diagnostic> {
    let first = found.first()?;
    let last_line = found
        .iter()
        .map(|d| d.duplicate.end_line)
        .max()
        .unwrap_or(first.duplicate.end_line);
    let mut lines: Vec<u32> = found
        .iter()
        .flat_map(|d| d.duplicate.line..=d.duplicate.end_line)
        .collect();
    lines.sort_unstable();
    lines.dedup();
    let action = AgentAction::new("reuse_existing", instruction(found)).with_lines(lines);
    let count = u32::try_from(found.len()).unwrap_or(u32::MAX);
    let span = (first.duplicate.line, last_line);
    let diagnostic = DUPLICATE_FUNCTION.diagnostic(file, span, message(found), Some(action));
    let pairs: Vec<String> = found
        .iter()
        .map(|d| {
            let (copy, original) = (&d.duplicate, &d.original);
            format!("{}\t{}\t{}", copy.line, original.display, original.line)
        })
        .collect();
    Some(diagnostic.with_metric(count).with_items(pairs))
}

fn message(found: &[Duplicate]) -> String {
    let noun = if found.len() == 1 {
        "función duplicada"
    } else {
        "funciones duplicadas"
    };
    let mut cited = found
        .iter()
        .take(NAMES_IN_MESSAGE)
        .map(|d| {
            let original = &d.original;
            let literals = if d.same_literals() {
                ""
            } else {
                " salvo literales"
            };
            format!(
                "`{}` (igual que `{}` en {}:{}{literals})",
                d.duplicate.name, original.name, original.display, original.line
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    if found.len() > NAMES_IN_MESSAGE {
        cited.push_str(", …");
    }
    format!("{} {noun}: {cited}.", found.len())
}

fn instruction(found: &[Duplicate]) -> String {
    found.iter().map(step).collect::<Vec<_>>().join(" ")
}

/// Qué hacer con una duplicada. Si el original no se puede importar tal cual (es anónimo, un método,
/// un test o está en otra aplicación del monorepo), se pide extraerlo a una función compartida.
fn step(d: &Duplicate) -> String {
    let (copy, original) = (&d.duplicate, &d.original);
    let literals = if d.same_literals() {
        ""
    } else {
        " salvo por los literales: pasarle como argumentos los valores que cambian"
    };
    let here = if copy.is_anonymous() {
        format!("la función anónima de la línea {}", copy.line)
    } else {
        format!("{} (línea {})", copy.name, copy.line)
    };
    let subject = if copy.is_anonymous() {
        capitalized(&here)
    } else {
        format!("La función {here}")
    };
    if let Some(text) = shared(d, &here, &subject, literals) {
        return text;
    }
    let verb = if copy.is_anonymous() {
        "Sustituir"
    } else {
        "Borrar"
    };
    let export = if is_script(&original.display) && !original.exported {
        format!(
            " {} no lleva `export` en su definición: exportarla (o sacarla al nivel del módulo si está dentro de otra función) antes de importarla.",
            original.name
        )
    } else {
        String::new()
    };
    format!(
        "{verb} {here} y usar {} de {}:{}, que hace lo mismo{literals}.{export}",
        original.name, original.display, original.line
    )
}

/// La instrucción cuando el original no se puede importar tal cual.
fn shared(d: &Duplicate, here: &str, subject: &str, literals: &str) -> Option<String> {
    let (copy, original) = (&d.duplicate, &d.original);
    let at = format!("{}:{}", original.display, original.line);
    if original.is_anonymous() {
        return Some(format!(
            "{subject} repite el cuerpo de la función anónima de {at}{literals}: extraer ese cuerpo a una función con nombre y llamarla desde los dos sitios."
        ));
    }
    if original.method {
        let subject = if copy.method && !copy.is_anonymous() {
            format!("El método {here}")
        } else {
            subject.to_owned()
        };
        return Some(format!(
            "{subject} repite el método {} de {at}{literals}. Un método no se importa: extraer el cuerpo común a una función del módulo (o a una clase base o mixin compartida) y llamarla desde los dos sitios.",
            original.name
        ));
    }
    if clones::is_test_path(&original.display) {
        return Some(format!(
            "{subject} repite {} de {at}, que es un archivo de tests{literals}: no se importa código de un test; mover {} a un módulo de apoyo e importarla desde los dos.",
            original.name, original.name
        ));
    }
    if copy.method {
        return Some(format!(
            "Sustituir el cuerpo del método {here} por una llamada a {} de {at}, que hace lo mismo{literals}.",
            original.name
        ));
    }
    let app = other_app(&copy.display, &original.display)?;
    Some(format!(
        "{subject} hace lo mismo que {} de {at}{literals}, pero esa es de la aplicación {app}: mover la función a un paquete compartido e importarla desde las dos.",
        original.name
    ))
}

/// Un archivo de JS o TS, donde lo que no se exporta no se puede importar.
fn is_script(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    [".js", ".jsx", ".ts", ".tsx", ".mjs", ".cjs", ".mts", ".cts"]
        .iter()
        .any(|ext| path.ends_with(ext))
}

/// Carpetas de un monorepo cuyos hijos son aplicaciones o paquetes independientes.
const WORKSPACES: &[&str] = &["apps", "packages", "services"];

/// `apps/<nombre>` del original si es otra aplicación del monorepo que la de la copia.
fn other_app(copy: &str, original: &str) -> Option<String> {
    let app = |path: &str| -> Option<String> {
        let mut parts = path.split('/');
        let top = parts.next()?;
        let name = parts.next()?;
        (WORKSPACES.contains(&top) && parts.next().is_some()).then(|| format!("{top}/{name}"))
    };
    let (from, to) = (app(copy)?, app(original)?);
    (from != to).then_some(to)
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}
