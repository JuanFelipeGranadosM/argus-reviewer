//! Formatos de salida del mapa: texto denso de una entrada por línea, o JSON para el harness.

use super::{near_budget, Budget, ContextMap, FileMap, FunctionInfo, Helper, ProjectMap};

pub fn render_agent(map: &ContextMap) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(map)
}

pub fn render_human(map: &ContextMap) -> String {
    let lines = match map {
        ContextMap::File(file) => file_lines(file),
        ContextMap::Project(project) => project_lines(project),
    };
    lines.join("\n")
}

fn budget_text(budget: &Budget) -> String {
    format!(
        "presupuesto: archivo {} líneas, función {} líneas, cc {}, {} parámetros",
        budget.file_lines, budget.function_lines, budget.complexity, budget.parameters
    )
}

fn file_lines(map: &FileMap) -> Vec<String> {
    let total = map.functions.len() + map.omitted_functions;
    let mut out = vec![
        format!(
            "archivo {} ({}): {}/{} líneas{}; {}, {} sobre presupuesto; {}",
            map.path,
            map.language,
            map.lines,
            map.budget.file_lines,
            pressure_mark(map.lines, map.budget.file_lines),
            count(total as u64, "función", "funciones"),
            map.functions_over_budget,
            budget_text(&map.budget),
        ),
        if map.exports.is_empty() {
            "exporta: ninguna".to_owned()
        } else {
            format!("exporta: {}", map.exports.join(", "))
        },
    ];
    out.extend(map.functions.iter().map(function_line));
    if map.omitted_functions > 0 {
        out.push(format!(
            "… {} funciones omitidas; amplía con --max-lines",
            map.omitted_functions
        ));
    }
    out
}

fn pressure_mark(lines: u32, max: u32) -> &'static str {
    if lines > max {
        " SOBRE PRESUPUESTO"
    } else if near_budget(lines, max) {
        " cerca del límite"
    } else {
        ""
    }
}

fn signature(name: Option<&str>, params: &[String]) -> String {
    format!("{}({})", name.unwrap_or("(anónima)"), params.join(", "))
}

fn function_line(function: &FunctionInfo) -> String {
    let mut line = format!(
        "L{}-{} {} {}, cc {}",
        function.line_start,
        function.line_end,
        signature(function.name.as_deref(), &function.params),
        count(function.lines, "línea", "líneas"),
        function.complexity
    );
    match (&function.exported_as, function.exported) {
        (Some(alias), _) => line.push_str(&format!(", exportada como {alias}")),
        (None, true) => line.push_str(", exportada"),
        (None, false) => {}
    }
    if !function.exceeds.is_empty() {
        let excess: Vec<String> = function
            .exceeds
            .iter()
            .map(|e| format!("{} {}>{}", metric_label(e.metric), e.value, e.max))
            .collect();
        line.push_str("; SOBRE PRESUPUESTO: ");
        line.push_str(&excess.join(", "));
    }
    line
}

fn metric_label(metric: &str) -> &str {
    match metric {
        "lines" => "líneas",
        "parameters" => "parámetros",
        "complexity" => "cc",
        other => other,
    }
}

fn project_lines(map: &ProjectMap) -> Vec<String> {
    let mut out = vec![format!(
        "proyecto {}: {} archivos analizados; {}",
        map.path,
        map.files_analyzed,
        budget_text(&map.budget)
    )];
    out.push(format!(
        "archivos cerca o por encima del presupuesto ({}):",
        map.files.len() + map.omitted_files
    ));
    for file in &map.files {
        let mut line = format!(
            "{} {}/{} líneas{}",
            file.path,
            file.lines,
            map.budget.file_lines,
            pressure_mark(file.lines, map.budget.file_lines)
        );
        if file.functions_over_budget > 0 {
            line.push_str(&format!(
                "; {} sobre presupuesto",
                count(file.functions_over_budget as u64, "función", "funciones")
            ));
        }
        out.push(line);
    }
    out.push(format!(
        "auxiliares exportadas reutilizables ({}):",
        map.helpers.len() + map.omitted_helpers
    ));
    out.extend(map.helpers.iter().map(helper_line));
    if map.omitted_files + map.omitted_helpers > 0 {
        out.push(format!(
            "… omitidos {} archivos y {} auxiliares; amplía con --max-lines",
            map.omitted_files, map.omitted_helpers
        ));
    }
    out
}

fn helper_line(helper: &Helper) -> String {
    let alias = helper
        .exported_as
        .as_ref()
        .map(|alias| format!(" como {alias}"))
        .unwrap_or_default();
    format!(
        "{}:{} {}{alias}",
        helper.path,
        helper.line,
        signature(Some(&helper.name), &helper.params)
    )
}

/// `1 línea`, `3 líneas`.
fn count(n: impl Into<u64>, one: &str, many: &str) -> String {
    let n = n.into();
    format!("{n} {}", if n == 1 { one } else { many })
}
