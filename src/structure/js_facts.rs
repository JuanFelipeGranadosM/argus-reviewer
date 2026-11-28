//! Hechos de JavaScript/TypeScript que no son funciones: capturas de errores, `any` explícito,
//! evaluación dinámica de código y puntos de decisión para la complejidad.

use super::sig::Sig;
use super::{Catch, Outline};
use crate::syntax::SyntaxKind::*;

pub(super) fn collect(sig: &Sig, i: usize, typescript: bool, outline: &mut Outline) {
    match sig.kind(i) {
        Some(KwCatch) if after_dot(sig, i) => outline.catches.extend(promise_catch(sig, i)),
        Some(KwCatch) => outline.catches.extend(catch_clause(sig, i)),
        Some(Ident) if typescript && is_explicit_any(sig, i) => {
            outline.explicit_any.push(sig.span(i, i));
        }
        Some(Ident) if is_dynamic_eval(sig, i) => outline.dynamic_evals.push(sig.span(i, i)),
        _ => {}
    }
}

/// Cuenta `if`, bucles, `case`, `catch`, `&&`, `||`, `??` (y sus asignaciones) y el `?` ternario.
/// Un `??` o `||` con un literal de respaldo (`r.a ?? ''`) es un valor por defecto, como `?.` o un
/// parámetro con valor por defecto, y no cuenta.
pub(super) fn is_decision(sig: &Sig, i: usize) -> bool {
    if after_dot(sig, i) {
        return false;
    }
    match sig.kind(i) {
        Some(KwIf | KwFor | KwWhile | KwCase | KwCatch | AmpAmp | AmpAmpEq) => true,
        Some(PipePipe | QuestionQuestion | PipePipeEq | QuestionQuestionEq) => {
            !sig.literal_fallback(i, js_literal)
        }
        Some(Question) => !matches!(
            sig.kind(i + 1),
            Some(Colon | RParen | Comma | Eq | RBracket)
        ),
        _ => false,
    }
}

fn js_literal(kind: crate::syntax::SyntaxKind, text: &str) -> bool {
    matches!(
        kind,
        Int | Float | String | TemplateNoSub | KwNull | KwTrue | KwFalse
    ) || (kind == Ident && text == "undefined")
}

/// Tokens hacia atrás en los que se busca el paréntesis de la llamada que recibe una función.
const CALL_LOOKBACK: usize = 400;

/// La función que empieza en `first` es un argumento de una llamada: justo tras su `(` o tras una
/// coma de primer nivel dentro de él, y ese `(` sigue a lo que se llama (`f(`, `a.b(`, `g()(`, `h<T>(`).
pub(super) fn is_call_argument(sig: &Sig, first: usize) -> bool {
    let Some(before) = first.checked_sub(1) else {
        return false;
    };
    let open = match sig.kind(before) {
        Some(LParen) => Some(before),
        Some(Comma) => (before.saturating_sub(CALL_LOOKBACK)..before)
            .rev()
            .find(|&k| {
                matches!(sig.kind(k), Some(LParen | LBracket | LBrace))
                    && sig.close_of(k).is_some_and(|close| close > first)
            })
            .filter(|&k| sig.is(k, LParen)),
        _ => None,
    };
    open.and_then(|open| open.checked_sub(1))
        .is_some_and(|callee| matches!(sig.kind(callee), Some(Ident | RParen | RBracket | Gt)))
}

fn after_dot(sig: &Sig, i: usize) -> bool {
    matches!(sig.prev(i), Some(Dot | QuestionDot))
}

/// `catch (e) { }` sin nada dentro. Un comentario cuenta como explicación y no se marca.
fn catch_clause(sig: &Sig, i: usize) -> Option<Catch> {
    let mut j = i + 1;
    if sig.is(j, LParen) {
        j = sig.close_of(j)? + 1;
    }
    if !sig.is(j, LBrace) {
        return None;
    }
    let close = sig.close_of(j)?;
    let silent = close == j + 1 && sig.between(j, close).trim().is_empty();
    Some(Catch {
        span: sig.span(i, close),
        silent,
    })
}

/// `.catch(() => {})` o `.catch(function () {})`: la promesa rechazada se traga en silencio.
fn promise_catch(sig: &Sig, i: usize) -> Option<Catch> {
    if !sig.is(i + 1, LParen) {
        return None;
    }
    let close = sig.close_of(i + 1)?;
    let rbrace = close.checked_sub(1)?;
    let lbrace = rbrace.checked_sub(1)?;
    let empty_block = sig.is(lbrace, LBrace)
        && sig.close_of(lbrace) == Some(rbrace)
        && sig.between(lbrace, rbrace).trim().is_empty();
    let silent = empty_block && matches!(sig.prev(lbrace), Some(FatArrow | RParen));
    Some(Catch {
        span: sig.span(i, close),
        silent,
    })
}

/// `any` en posición de tipo: `x: any`, `as any`, `Array<any>`, `A | any`, `type T = any`. No se
/// marca un nombre `any` (`{ any: 1 }`, `(a, any) => ...`) ni una propiedad `x.any`: tras una coma
/// solo es tipo dentro de `<...>` o `[...]`, o si sigue un operador de tipos.
fn is_explicit_any(sig: &Sig, i: usize) -> bool {
    if !sig.is_word(i, "any") || after_dot(sig, i) {
        return false;
    }
    let type_follows = matches!(sig.kind(i + 1), Some(Gt | RBracket | LBracket | Pipe | Amp));
    match sig.prev(i) {
        Some(Colon | Lt | Pipe | Amp | FatArrow | Eq) => true,
        Some(Comma) => type_follows,
        Some(Ident) => i.checked_sub(1).is_some_and(|p| sig.is_word(p, "as")),
        _ => false,
    }
}

/// Receptores globales desde los que `eval` y `Function` siguen siendo los del lenguaje.
const GLOBAL_RECEIVERS: &[&str] = &["window", "globalThis", "self", "global"];

/// `eval(...)` y `Function(...)` (con `new` o sin él), que ejecutan texto como código, también
/// llamados desde el objeto global (`globalThis.eval(s)`), de forma indirecta (`(0, eval)(s)`) o
/// guardados en otro nombre (`const g = eval`). El método `eval` de otro objeto no lo es.
fn is_dynamic_eval(sig: &Sig, i: usize) -> bool {
    if !(sig.is_word(i, "eval") || sig.is_word(i, "Function")) {
        return false;
    }
    let global = after_dot(sig, i)
        && i.checked_sub(2)
            .is_some_and(|r| GLOBAL_RECEIVERS.iter().any(|g| sig.is_word(r, g)));
    if after_dot(sig, i) && !global {
        return false;
    }
    let indirect = sig.prev(i) == Some(Comma) && sig.is(i + 1, RParen) && sig.is(i + 2, LParen);
    let alias = sig.prev(i) == Some(Eq) && !sig.is(i + 1, LParen) && !sig.is(i + 1, Dot);
    sig.is(i + 1, LParen) || indirect || alias
}
