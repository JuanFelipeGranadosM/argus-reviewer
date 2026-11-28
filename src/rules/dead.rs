//! Código muerto que deja a la vista el binder: imports que nada lee y declaraciones locales que se
//! escriben y nunca se leen. Un diagnóstico por archivo con todos los sitios.
//!
//! Solo se marca lo que es seguro borrar: con errores de sintaxis, en archivos de declaraciones, en los
//! `__init__.py` (que importan para reexportar) o si el archivo lee variables por su nombre en tiempo
//! de ejecución (`locals()`, `eval`) no se emite nada.

use std::collections::HashSet;

use super::{grouped, FileContext, Rule};
use crate::arena::{Language, ScopeKind, SymbolData, SymbolKind};
use crate::modules::FileSemantic;
use crate::reporters::{AgentAction, Diagnostic, Severity};
use crate::syntax::SyntaxKind;

pub(super) const UNUSED_IMPORT: Rule = Rule {
    id: "ARGUS-DEAD-001",
    name: "unused-import",
    severity: Severity::Warning,
};

pub(super) const UNUSED_VARIABLE: Rule = Rule {
    id: "ARGUS-DEAD-002",
    name: "unused-variable",
    severity: Severity::Warning,
};

const PYTHON_DYNAMIC: &[&str] = &["locals", "vars", "eval", "exec"];
const JS_DYNAMIC: &[&str] = &["eval"];

pub(super) fn check(ctx: &FileContext, out: &mut Vec<Diagnostic>) {
    let Some(semantic) = ctx.semantic.filter(|s| s.clean) else {
        return;
    };
    if declaration_file(ctx.file) || dynamic(ctx.language, semantic) {
        return;
    }
    let mentioned = mentioned_words(ctx);
    let arena = &semantic.arena;
    let parameters: HashSet<&str> = arena
        .file_symbols(semantic.file)
        .filter(|(_, s)| s.kind == SymbolKind::Parameter)
        .map(|(_, s)| arena.name(s.name))
        .collect();
    let kept_lines = kept_lines(ctx);
    let module = is_module(semantic);
    let init = is_package_init(ctx.file);
    let mut imports = Vec::new();
    let mut variables = Vec::new();
    for (_, symbol) in arena.file_symbols(semantic.file) {
        let flags = symbol.flags;
        if symbol.reads > 0 || flags.exported || flags.ambient || flags.reexport {
            continue;
        }
        let name = arena.name(symbol.name);
        let line = ctx.lines.line(symbol.range.start);
        if symbol.kind == SymbolKind::Import {
            let used_elsewhere = mentioned.contains(name) || parameters.contains(name);
            let attribute = arena.scope(symbol.scope).map(|s| s.kind) == Some(ScopeKind::Class);
            let reexported = semantic.reexported.contains(name);
            let kept = kept_lines.contains(&line) || is_dunder(name) || attribute || reexported;
            if !init && !used_elsewhere && !kept {
                imports.push((line, name.to_owned()));
            }
        } else if is_local(ctx.language, semantic, symbol, module) && !name.starts_with('_') {
            variables.push((line, name.to_owned()));
        }
    }
    unused_imports(ctx, imports, out);
    unused_variables(ctx, variables, out);
}

/// Líneas con un `# noqa` (sin códigos o con `F401`) o un `pylint: disable=unused-import`: la forma
/// habitual de conservar un import por sus efectos.
fn kept_lines(ctx: &FileContext) -> HashSet<u32> {
    if ctx.language != Language::Python {
        return HashSet::new();
    }
    ctx.comments
        .iter()
        .filter(|c| {
            let text = c.text.to_ascii_lowercase();
            let noqa = text
                .find("noqa")
                .map(|at| text.get(at + 4..).unwrap_or_default());
            let bare = noqa.is_some_and(|rest| !rest.trim_start().starts_with(':'));
            bare || (noqa.is_some() && text.contains("f401")) || text.contains("unused-import")
        })
        .map(|c| c.line)
        .collect()
}

/// `__version__`, `__doc__`: importarlos fija el atributo del módulo, no es para leerlo.
fn is_dunder(name: &str) -> bool {
    name.len() > 4 && name.starts_with("__") && name.ends_with("__")
}

fn declaration_file(file: &str) -> bool {
    [".d.ts", ".d.mts", ".d.cts"]
        .iter()
        .any(|ext| file.ends_with(ext))
}

fn is_package_init(file: &str) -> bool {
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    name.starts_with("__init__.")
}

/// Alguna referencia sin declarar a una función que lee variables por su nombre.
fn dynamic(language: Language, semantic: &FileSemantic) -> bool {
    let names = match language {
        Language::Python => PYTHON_DYNAMIC,
        Language::JavaScript | Language::TypeScript => JS_DYNAMIC,
    };
    let arena = &semantic.arena;
    arena
        .file_references(semantic.file)
        .iter()
        .any(|r| r.symbol.is_none() && names.contains(&arena.name(r.name)))
}

/// Un script de JS comparte su ámbito de módulo con el resto de la página; un módulo (ES o
/// CommonJS) no: lo que no exporta ni lee nadie está muerto.
fn is_module(semantic: &FileSemantic) -> bool {
    let arena = &semantic.arena;
    let exports = arena
        .semantics(semantic.file)
        .is_some_and(|s| !s.exports.is_empty() || s.opaque_exports);
    exports || !arena.file_imports(semantic.file).is_empty()
}

fn is_local(
    language: Language,
    semantic: &FileSemantic,
    symbol: &SymbolData,
    module: bool,
) -> bool {
    let flags = symbol.flags;
    if flags.unpacked || flags.rest_sibling {
        return false;
    }
    let scope = semantic.arena.scope(symbol.scope).map(|s| s.kind);
    match language {
        Language::Python => {
            symbol.kind == SymbolKind::Variable && scope == Some(ScopeKind::Function)
        }
        Language::JavaScript | Language::TypeScript => {
            let kind = matches!(
                symbol.kind,
                SymbolKind::Variable | SymbolKind::Function | SymbolKind::Class | SymbolKind::Type
            );
            let scope = match scope {
                Some(ScopeKind::Function | ScopeKind::Block) => true,
                Some(ScopeKind::Module) => module,
                _ => false,
            };
            kind && scope
        }
    }
}

/// Palabras que aparecen en cadenas y comentarios: anotaciones diferidas (`x: "Pedido"`), comentarios
/// de tipo y JSDoc (`{@link Pedido}`) usan un import sin que el binder vea una lectura.
fn mentioned_words<'a>(ctx: &FileContext<'a>) -> HashSet<&'a str> {
    let in_strings = ctx.language == Language::Python;
    ctx.lexed
        .tokens
        .iter()
        .filter(|t| t.kind == SyntaxKind::Comment || (in_strings && t.kind == SyntaxKind::String))
        .flat_map(|t| {
            t.text(ctx.source)
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        })
        .filter(|w| !w.is_empty())
        .collect()
}

fn unused_imports(ctx: &FileContext, found: Vec<(u32, String)>, out: &mut Vec<Diagnostic>) {
    let instruction = match ctx.language {
        Language::Python => {
            "Borrar los imports indicados. Si uno se mantiene a propósito (efectos al importar o reexportación), escribirlo como `import x as x` o listarlo en `__all__`."
        }
        Language::JavaScript | Language::TypeScript => {
            "Borrar los imports indicados. Si uno se importa solo por sus efectos, dejar `import './modulo'` sin nombres; si se reexporta, usar `export { x } from`."
        }
    };
    let action = AgentAction::new("remove_unused_imports", instruction);
    grouped(
        ctx,
        &UNUSED_IMPORT,
        found,
        ("import sin uso", "imports sin uso"),
        action,
        out,
    );
}

fn unused_variables(ctx: &FileContext, found: Vec<(u32, String)>, out: &mut Vec<Diagnostic>) {
    let (one, many) = match ctx.language {
        Language::Python => (
            "variable local que se asigna y nunca se lee",
            "variables locales que se asignan y nunca se leen",
        ),
        Language::JavaScript | Language::TypeScript => {
            ("declaración que nada lee", "declaraciones que nada lee")
        }
    };
    let action = AgentAction::new(
        "remove_unused_variables",
        "Borrar las declaraciones indicadas y conservar las llamadas con efectos (`f()` en lugar de `x = f()`). Si se ignora a propósito una parte de un desempaquetado, nombrarla `_`.",
    );
    grouped(ctx, &UNUSED_VARIABLE, found, (one, many), action, out);
}
