//! Forma normalizada de una unidad y su huella FNV-1a de 64 bits.
//!
//! La huella se calcula sobre el texto de los tokens y unas etiquetas fijas, nunca sobre el
//! discriminante de [`SyntaxKind`]: así no cambia al reordenar el enum ni entre versiones de argus.

use std::collections::{BTreeMap, BTreeSet};

use super::keys::{self, Role};
use crate::arena::Language;
use crate::binder::python::fstring::{self, Part};
use crate::syntax::{SyntaxKind, Token};

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Separa piezas en el flujo que se resume: `0xFF` no aparece en ningún texto UTF-8.
const SEPARATOR: u8 = 0xFF;

struct Fnv(u64);

impl Fnv {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(FNV_PRIME);
        }
    }

    /// Un `\r\n` cuenta como `\n`: la huella de un literal multilínea no depende de los finales de
    /// línea con los que git haya dejado el archivo.
    fn piece(&mut self, tag: u8, bytes: &[u8]) {
        self.write(&[tag]);
        for line in bytes.split_inclusive(|&b| b == b'\n') {
            match line.strip_suffix(b"\r\n") {
                Some(text) => {
                    self.write(text);
                    self.write(b"\n");
                }
                None => self.write(line),
            }
        }
        self.write(&[SEPARATOR]);
    }
}

/// FNV-1a de 64 bits de `bytes`.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hasher = Fnv(FNV_OFFSET);
    hasher.write(bytes);
    hasher.0
}

pub(super) struct Normalized<'s> {
    /// Huella Tipo-2: literales reducidos a su clase.
    pub hash: u64,
    /// La huella Tipo-2 con las funciones y constantes del módulo α-renombradas: no cambia si una
    /// copia renombra las auxiliares que se trae. Sin nombres del módulo, es igual a `hash`.
    pub shape: u64,
    /// Huella del texto de los literales, en orden: entre dos unidades con la misma forma, distingue
    /// una copia exacta de una que solo difiere en literales.
    pub exact: u64,
    pub tokens: usize,
    /// Usa algún nombre que define el propio módulo.
    pub bound: bool,
    /// Las funciones y constantes del módulo que usa, en el orden de su α-renombrado en `shape`.
    pub helpers: Vec<&'s str>,
}

/// Clase a la que se reduce un literal o un token de estructura de Python.
fn class(kind: SyntaxKind) -> Option<&'static str> {
    use SyntaxKind::*;
    Some(match kind {
        Int | Float | Imaginary => "num",
        String | FString => "str",
        TemplateNoSub => "tpl",
        TemplateHead => "tpl(",
        TemplateMiddle => "tpl|",
        TemplateTail => "tpl)",
        Regex => "re",
        JsxText => "jsx",
        LogicalNewline => "NEWLINE",
        Indent => "INDENT",
        Dedent => "DEDENT",
        _ => return None,
    })
}

fn is_structure(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::LogicalNewline | SyntaxKind::Indent | SyntaxKind::Dedent
    )
}

/// Cómo se tratan los nombres de una unidad al normalizarla.
pub(super) struct Names<'a> {
    /// Ligados por la propia unidad: se α-renombran.
    pub locals: &'a BTreeSet<&'a str>,
    /// Definidos en el nivel superior del módulo: son de este archivo, no del de otra copia.
    pub module: &'a BTreeSet<&'a str>,
    /// Los de `module` que no son clases: en la forma se α-renombran. Una clase se conserva, porque
    /// dos funciones que solo difieren en qué excepción lanzan no hacen lo mismo.
    pub helpers: &'a BTreeSet<&'a str>,
    /// El nombre de la unidad, que no forma parte de su huella.
    pub unit: Option<&'a str>,
    pub language: Language,
}

/// Las tres huellas en curso y los nombres vistos.
struct Pieces<'s> {
    hasher: Fnv,
    shape: Fnv,
    exact: Fnv,
    renamed: BTreeMap<&'s str, u32>,
    helpers: BTreeMap<&'s str, u32>,
    bound: bool,
}

impl<'s> Pieces<'s> {
    /// Un nombre: α-renombrado si es local y no es un atributo ni una clave (`free`); si no, tal cual,
    /// salvo en la forma las auxiliares del módulo.
    fn name(&mut self, text: &'s str, free: bool, names: &Names) {
        if free && names.locals.contains(text) {
            let order = order_of(&mut self.renamed, text);
            self.hasher.piece(b'L', &order);
            self.shape.piece(b'L', &order);
            return;
        }
        self.bound |= free && names.module.contains(text);
        self.hasher.piece(b'T', text.as_bytes());
        if free && names.helpers.contains(text) {
            self.shape.piece(b'M', &order_of(&mut self.helpers, text));
        } else {
            self.shape.piece(b'T', text.as_bytes());
        }
    }

    /// Un literal se reduce a su clase. De un f-string cuentan además los tokens de sus campos, como
    /// fuera de él (`f"{grant(u)}"` y `f"{not u}"` no hacen lo que `f"{u}"`), y su texto exacto es
    /// el esqueleto sin las expresiones: renombrar una variable local no cambia los literales.
    fn literal(&mut self, kind: SyntaxKind, class: &str, text: &'s str, names: &Names) {
        self.hasher.piece(b'C', class.as_bytes());
        self.shape.piece(b'C', class.as_bytes());
        if is_structure(kind) {
            return;
        }
        if kind != SyntaxKind::FString {
            self.exact.piece(b'T', text.as_bytes());
            return;
        }
        let fields = fstring::fields(text);
        self.exact.piece(b'T', fields.skeleton.as_bytes());
        for piece in fields.pieces {
            let token = text.get(piece.from..piece.to).unwrap_or_default();
            match piece.part {
                Part::Name { attribute } => self.name(token, !attribute, names),
                Part::Word | Part::Sign => {
                    self.hasher.piece(b'T', token.as_bytes());
                    self.shape.piece(b'T', token.as_bytes());
                }
                Part::Literal(class) => {
                    self.hasher.piece(b'C', class.as_bytes());
                    self.shape.piece(b'C', class.as_bytes());
                    self.exact.piece(b'T', token.as_bytes());
                }
            }
        }
    }
}

/// Normaliza `tokens` (solo significativos): los nombres locales pasan a su orden de primera
/// aparición, los literales a su clase y el resto (palabras clave, operadores, atributos, claves de
/// argumentos y nombres libres) se conserva tal cual. Si un nombre libre lo define el propio módulo,
/// la unidad queda ligada a él ([`Normalized::bound`]). El nombre de la unidad en su cabecera (antes
/// del primer `(`) no forma parte de la huella: dos copias con distinto nombre son el mismo clon.
pub(super) fn normalize<'s>(tokens: &[Token], source: &'s str, names: &Names) -> Normalized<'s> {
    let roles = keys::roles(tokens, names.language);
    let mut pieces = Pieces {
        hasher: Fnv(FNV_OFFSET),
        shape: Fnv(FNV_OFFSET),
        exact: Fnv(FNV_OFFSET),
        renamed: BTreeMap::new(),
        helpers: BTreeMap::new(),
        bound: false,
    };
    let mut previous = None;
    let mut in_header = true;
    let mut counted = 0;
    for (token, role) in tokens.iter().zip(roles) {
        let text = token.text(source);
        let member = matches!(previous, Some(SyntaxKind::Dot | SyntaxKind::QuestionDot));
        in_header &= token.kind != SyntaxKind::LParen;
        previous = Some(token.kind);
        if in_header && Some(text) == names.unit {
            continue;
        }
        counted += 1;
        if role == Role::Shorthand {
            for piece in [text, ":"] {
                pieces.hasher.piece(b'T', piece.as_bytes());
                pieces.shape.piece(b'T', piece.as_bytes());
            }
        }
        match class(token.kind) {
            Some(class) => pieces.literal(token.kind, class, text, names),
            None => {
                let free = token.kind == SyntaxKind::Ident && !member && role != Role::Key;
                pieces.name(text, free, names);
            }
        }
    }
    Normalized {
        hash: pieces.hasher.0,
        shape: pieces.shape.0,
        exact: pieces.exact.0,
        tokens: counted,
        bound: pieces.bound,
        helpers: in_order(pieces.helpers),
    }
}

fn in_order(seen: BTreeMap<&str, u32>) -> Vec<&str> {
    let mut named: Vec<(u32, &str)> = seen.into_iter().map(|(name, at)| (at, name)).collect();
    named.sort_unstable();
    named.into_iter().map(|(_, name)| name).collect()
}

/// El orden de primera aparición de `text` entre los nombres de `seen`.
fn order_of<'a>(seen: &mut BTreeMap<&'a str, u32>, text: &'a str) -> [u8; 4] {
    let next = u32::try_from(seen.len()).unwrap_or(u32::MAX);
    seen.entry(text).or_insert(next).to_le_bytes()
}
