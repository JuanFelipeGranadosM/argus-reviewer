//! Clases de un archivo: sirven para nombrar sus métodos (`A.procesar`) y no confundir dos métodos
//! con el mismo nombre en clases distintas.

use super::sig::Sig;
use super::{python, Class};
use crate::arena::Language;
use crate::syntax::SyntaxKind::*;

/// Tope de tokens entre `class` y la llave que abre su cuerpo (`extends`, genéricos, `implements`).
const MAX_HEADER: usize = 256;

/// Nombre de una clase anónima (`const A = class { ... }`).
const ANONYMOUS_CLASS: &str = "<clase>";

pub(super) fn find(sig: &Sig, language: Language) -> Vec<Class> {
    (0..sig.len())
        .filter(|&i| sig.is(i, KwClass))
        .filter_map(|i| match language {
            Language::Python => python_class(sig, i),
            Language::JavaScript | Language::TypeScript => script_class(sig, i),
        })
        .collect()
}

fn python_class(sig: &Sig, i: usize) -> Option<Class> {
    if !sig.is(i + 1, Ident) {
        return None;
    }
    let colon = python::header_colon(sig, i + 2)?;
    let last = python::suite_end(sig, colon);
    Some(Class {
        name: sig.text(i + 1).to_owned(),
        span: sig.span(i, last),
    })
}

fn script_class(sig: &Sig, i: usize) -> Option<Class> {
    let named = sig.is(i + 1, Ident) && !sig.is_word(i + 1, "extends");
    let name = if named {
        sig.text(i + 1)
    } else {
        ANONYMOUS_CLASS
    };
    let mut j = i + 1;
    for _ in 0..MAX_HEADER {
        match sig.kind(j)? {
            LBrace => {
                let last = sig.close_of(j)?;
                return Some(Class {
                    name: name.to_owned(),
                    span: sig.span(i, last),
                });
            }
            LParen | LBracket => j = sig.close_of(j)?,
            Semicolon => return None,
            _ => {}
        }
        j += 1;
    }
    None
}
