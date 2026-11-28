//! Hechos de un archivo para el mapa: líneas, exportaciones y métricas por función, calculadas con el
//! mismo esqueleto estructural y el mismo recuento de líneas que las reglas.

use std::collections::BTreeMap;

use super::exports::ModuleTokens;
use super::{Excess, FunctionInfo};
use crate::arena::Language;
use crate::config::{Budgets, Config};
use crate::lexer::Lexed;
use crate::rules::{function_lines, FileContext, FunctionLines};
use crate::structure::Function;

pub(super) struct FileFacts {
    pub(super) lines: u32,
    pub(super) exports: Vec<String>,
    pub(super) functions: Vec<FunctionInfo>,
}

pub(super) fn analyze(
    display: &str,
    source: &str,
    lexed: &Lexed,
    language: Language,
    config: &Config,
) -> FileFacts {
    let ctx = FileContext::new(display, source, lexed, language, config);
    let module = ModuleTokens::new(source, lexed, language);
    let declared = module.exports();
    let mut exported_as: BTreeMap<&str, &str> = BTreeMap::new();
    let mut exports: Vec<String> = Vec::new();
    for export in &declared {
        if !export.local.is_empty() {
            exported_as
                .entry(export.local.as_str())
                .or_insert(export.exported.as_str());
        }
        let shown = match (export.exported.as_str(), export.local.as_str()) {
            ("default", local) if !local.is_empty() => format!("default ({local})"),
            (exported, _) => exported.to_owned(),
        };
        if !exports.contains(&shown) {
            exports.push(shown);
        }
    }
    let functions = ctx
        .outline
        .functions
        .iter()
        .zip(function_lines(&ctx))
        .filter_map(|(function, measured)| {
            let export = function
                .name
                .as_deref()
                .filter(|_| module.module_level(function.span.start))
                .and_then(|name| exported_as.get(name).map(|&alias| (name, alias)));
            let alias = export
                .filter(|(name, alias)| name != alias)
                .map(|(_, alias)| alias.to_owned());
            info(function, measured, &ctx.budgets).map(|mut info| {
                info.exported = export.is_some();
                info.exported_as = alias;
                info
            })
        })
        .collect();
    FileFacts {
        lines: ctx.code.file(),
        exports,
        functions,
    }
}

/// `None` para una función anidada dentro del presupuesto: es un detalle de la que la contiene.
fn info(function: &Function, measured: FunctionLines, budgets: &Budgets) -> Option<FunctionInfo> {
    let params = u32::try_from(function.params.len()).unwrap_or(u32::MAX);
    let exceeds: Vec<Excess> = [
        ("lines", measured.own, budgets.max_function_lines),
        ("parameters", params, budgets.max_parameters),
        (
            "complexity",
            function.complexity,
            budgets.max_cyclomatic_complexity,
        ),
    ]
    .into_iter()
    .filter(|&(_, value, max)| value > max)
    .map(|(metric, value, max)| Excess { metric, value, max })
    .collect();
    if function.nested && exceeds.is_empty() {
        return None;
    }
    Some(FunctionInfo {
        name: function.name.clone(),
        line_start: measured.span.0,
        line_end: measured.span.1,
        params: function.params.iter().map(|p| p.name.clone()).collect(),
        lines: measured.own,
        complexity: function.complexity,
        exported: false,
        exported_as: None,
        over_budget: !exceeds.is_empty(),
        exceeds,
    })
}
