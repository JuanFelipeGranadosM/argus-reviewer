//! Presupuestos por función de `[budgets]`: longitud, número de parámetros y complejidad ciclomática.

use super::{FileContext, Rule};
use crate::reporters::{AgentAction, Diagnostic, Severity};
use crate::structure::Function;
use crate::syntax::{SyntaxKind, TextRange};

pub(super) const FUNCTION_TOO_LONG: Rule = Rule {
    id: "ARGUS-BLOAT-002",
    name: "function-too-long",
    severity: Severity::Error,
};

pub(super) const TOO_MANY_PARAMETERS: Rule = Rule {
    id: "ARGUS-BLOAT-003",
    name: "too-many-parameters",
    severity: Severity::Error,
};

pub(super) const HIGH_COMPLEXITY: Rule = Rule {
    id: "ARGUS-BLOAT-004",
    name: "high-complexity",
    severity: Severity::Error,
};

/// Líneas de una función: primera y última, y las propias, que son las que mide ARGUS-BLOAT-002.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FunctionLines {
    pub span: (u32, u32),
    pub own: u32,
}

/// Una entrada por función de `ctx.outline.functions`, en el mismo orden.
pub fn function_lines(ctx: &FileContext) -> Vec<FunctionLines> {
    let functions = &ctx.outline.functions;
    let spans: Vec<(u32, u32)> = functions.iter().map(|f| ctx.line_span(f.span)).collect();
    functions
        .iter()
        .zip(&spans)
        .enumerate()
        .map(|(index, (function, &span))| {
            let inner = functions
                .iter()
                .zip(&spans)
                .skip(index + 1)
                .take_while(|(other, _)| contains(function, other))
                .map(|(_, &span)| span);
            FunctionLines {
                span,
                own: own_lines(span, inner, |range| ctx.code.in_span(range)),
            }
        })
        .collect()
}

pub(super) fn check(ctx: &FileContext, out: &mut Vec<Diagnostic>) {
    for (function, measured) in ctx.outline.functions.iter().zip(function_lines(ctx)) {
        let lines = measured.span;
        length(ctx, function, (lines, measured.own), out);
        parameters(ctx, function, lines, out);
        complexity(ctx, function, lines, out);
    }
}

fn contains(outer: &Function, inner: &Function) -> bool {
    outer.span.start <= inner.span.start && inner.span.end <= outer.span.end
}

/// Líneas de código (`count`) de `lines` que no son interiores a una función anidada. La primera y la
/// última línea de cada anidada siguen contando, porque comparten línea con el código que la llama
/// (`it('...', () => {` y `});`).
fn own_lines(
    (start, end): (u32, u32),
    inner: impl Iterator<Item = (u32, u32)>,
    count: impl Fn((u32, u32)) -> u32,
) -> u32 {
    let mut interiors: Vec<(u32, u32)> = inner
        .filter(|&(s, e)| e > s + 1)
        .map(|(s, e)| (s + 1, e - 1))
        .collect();
    interiors.sort_unstable();
    let (mut covered, mut reach) = (0, 0);
    for (s, e) in interiors {
        let s = s.max(reach + 1);
        if e >= s {
            covered += count((s, e));
            reach = e;
        }
    }
    count((start, end)).saturating_sub(covered)
}

/// `` `nombre` `` o «La función anónima de la línea N», para encabezar los mensajes.
/// Cómo se nombra la función dentro de una frase; al empezarla, con [`capitalized`].
fn subject(function: &Function, line: u32) -> String {
    function.name.as_ref().map_or_else(
        || format!("la función anónima de la línea {line}"),
        |name| format!("`{name}`"),
    )
}

/// La función que mide un diagnóstico, con su clase (`A.procesar`): dos métodos homónimos de clases
/// distintas son problemas distintos al emparejar con la base. Vacío si es anónima.
fn identity(ctx: &FileContext, function: &Function) -> Vec<String> {
    ctx.outline.qualified_name(function).into_iter().collect()
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// Cuenta las líneas propias: un `describe(...)` que solo agrupa pruebas no es una función larga.
fn length(
    ctx: &FileContext,
    function: &Function,
    (lines, count): ((u32, u32), u32),
    out: &mut Vec<Diagnostic>,
) {
    let max = ctx.budgets.max_function_lines;
    if count <= max {
        return;
    }
    let who = subject(function, lines.0);
    let action = AgentAction::new(
        "extract_function",
        format!(
            "Extraer los bloques cohesivos de {who} a funciones con nombre propio hasta dejarla en {max} líneas o menos."
        ),
    )
    .with_symbol(function.name.clone());
    let message = format!(
        "{} tiene {count} líneas de código propias, sin blancas, comentarios, docstring ni funciones anidadas; el presupuesto es {max}.",
        capitalized(&who)
    );
    let diagnostic = FUNCTION_TOO_LONG.diagnostic(ctx.file, lines, message, Some(action));
    out.push(
        diagnostic
            .with_metric(count)
            .with_items(identity(ctx, function)),
    );
}

fn parameters(
    ctx: &FileContext,
    function: &Function,
    lines: (u32, u32),
    out: &mut Vec<Diagnostic>,
) {
    let max = ctx.budgets.max_parameters;
    let count = u32::try_from(function.params.len()).unwrap_or(u32::MAX);
    if count <= max || function.argument {
        return;
    }
    let who = subject(function, lines.0);
    let action = AgentAction::new(
        "introduce_parameter_object",
        if ctx.language == crate::arena::Language::Python {
            "Agrupar los parámetros relacionados en una dataclass o un TypedDict, o dividir la función."
        } else {
            "Agrupar los parámetros relacionados en un objeto con su interfaz o tipo, o dividir la función."
        },
    )
    .with_symbol(function.name.clone());
    let message = format!(
        "{} recibe {count} parámetros; el máximo es {max}.",
        capitalized(&who)
    );
    let header = (
        lines.0,
        ctx.line_span(TextRange::new(function.span.start, function.params_end))
            .1,
    );
    let diagnostic = TOO_MANY_PARAMETERS.diagnostic(ctx.file, header, message, Some(action));
    out.push(
        diagnostic
            .with_metric(count)
            .with_items(identity(ctx, function)),
    );
}

fn complexity(
    ctx: &FileContext,
    function: &Function,
    lines: (u32, u32),
    out: &mut Vec<Diagnostic>,
) {
    let max = ctx.budgets.max_cyclomatic_complexity;
    let value = function.complexity;
    if value <= max {
        return;
    }
    let who = subject(function, lines.0);
    let component = function
        .name
        .as_deref()
        .is_some_and(|name| name.starts_with(|c: char| c.is_ascii_uppercase()))
        && (ctx.file.ends_with(".tsx") || ctx.file.ends_with(".jsx"));
    let instruction = if component {
        format!(
            "Extraer a subcomponentes los bloques `{{cond && …}}` y los ternarios que pintan secciones distintas de {who}, y llevar las clases y estilos condicionales a un mapa o a una función con nombre, hasta {max} o menos."
        )
    } else {
        format!(
            "Reducir las ramas de {who} con retornos tempranos, condiciones extraídas a funciones con nombre o una tabla de despacho, hasta {max} o menos."
        )
    };
    let action =
        AgentAction::new("reduce_complexity", instruction).with_symbol(function.name.clone());
    let message = format!(
        "{} tiene complejidad ciclomática {value} ({}); el máximo es {max}.",
        capitalized(&who),
        breakdown(ctx, function)
    );
    let diagnostic = HIGH_COMPLEXITY.diagnostic(ctx.file, lines, message, Some(action));
    out.push(
        diagnostic
            .with_metric(value)
            .with_items(identity(ctx, function)),
    );
}

/// Cómo se nombra cada punto de decisión en el desglose: singular y plural.
fn decision_label(kind: SyntaxKind) -> (&'static str, &'static str) {
    use SyntaxKind::*;
    match kind {
        Question => ("ternario", "ternarios"),
        AmpAmp | AmpAmpEq => ("`&&`", "`&&`"),
        PipePipe | PipePipeEq => ("`||`", "`||`"),
        QuestionQuestion | QuestionQuestionEq => ("`??`", "`??`"),
        KwAnd => ("`and`", "`and`"),
        KwOr => ("`or`", "`or`"),
        KwIf | KwElif => ("`if`", "`if`"),
        KwFor | KwWhile => ("bucle", "bucles"),
        KwCase => ("`case`", "`case`"),
        KwCatch | KwExcept => ("captura", "capturas"),
        _ => ("rama", "ramas"),
    }
}

/// Lo que se contó: `1 + 8 ternarios + 3 `&&`` y las líneas con más ramas, para saber qué cortar.
fn breakdown(ctx: &FileContext, function: &Function) -> String {
    let mut kinds: Vec<(&str, &str, u32)> = Vec::new();
    let mut lines: Vec<(u32, u32)> = Vec::new();
    for &(kind, offset) in &function.decisions {
        let (one, many) = decision_label(kind);
        match kinds.iter_mut().find(|(label, _, _)| *label == one) {
            Some(entry) => entry.2 += 1,
            None => kinds.push((one, many, 1)),
        }
        let line = ctx.line_span(TextRange::new(offset, offset)).0;
        match lines.iter_mut().find(|(l, _)| *l == line) {
            Some(entry) => entry.1 += 1,
            None => lines.push((line, 1)),
        }
    }
    kinds.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(b.0)));
    let mut text = String::from("1");
    for (one, many, count) in kinds {
        let label = if count == 1 { one } else { many };
        text.push_str(&format!(" + {count} {label}"));
    }
    lines.retain(|(_, count)| *count > 1);
    lines.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let busiest: Vec<String> = lines
        .iter()
        .take(3)
        .map(|(line, count)| format!("{line} ({count})"))
        .collect();
    if !busiest.is_empty() {
        text.push_str(&format!("; más ramas en las líneas {}", busiest.join(", ")));
    }
    text
}
