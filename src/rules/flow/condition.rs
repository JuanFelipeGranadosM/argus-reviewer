//! Condiciones de un `if` reescritas como valor o negadas, sin cambiar lo que valen.

use crate::arena::Language;
use crate::cst::{Element, Node};
use crate::syntax::SyntaxKind::{
    self, AmpAmp, AttributeExpr, Bang, BinaryExpr, CallExpr, CompareExpr, Eq, EqEq, EqEqEq, Gt,
    KwAnd, KwIn, KwInstanceof, KwIs, KwNot, KwOr, Literal, Lt, LtEq, NameExpr, NonNullExpr, NotEq,
    NotEqEq, ParenExpr, PipePipe, SequenceExpr, SubscriptExpr, UnaryExpr,
};

/// Funciones de JS que siempre devuelven un booleano.
const JS_PREDICATES: &[&str] = &[
    "Boolean",
    "Array.isArray",
    "Number.isFinite",
    "Number.isInteger",
    "Number.isNaN",
    "Object.is",
];

const PYTHON_PREDICATES: &[&str] = &["bool", "isinstance", "issubclass", "callable", "hasattr"];

/// Una condición más larga nunca cabe en la línea que se propone: no se recorre su árbol.
const MAX_CONDITION: u32 = 400;

/// Una expresión lista para escribir; `boolean` si solo puede valer verdadero o falso.
struct Expression {
    text: String,
    boolean: bool,
}

#[derive(Copy, Clone)]
pub(super) struct Condition<'a> {
    node: Node<'a>,
    source: &'a str,
    language: Language,
}

impl<'a> Condition<'a> {
    pub(super) fn new(node: Node<'a>, source: &'a str, language: Language) -> Self {
        Self {
            node,
            source,
            language,
        }
    }

    fn python(self) -> bool {
        self.language == Language::Python
    }

    fn at(self, node: Node<'a>) -> Self {
        Self { node, ..self }
    }

    fn text(self) -> &'a str {
        self.node.text(self.source)
    }

    /// La expresión de dentro de los paréntesis redundantes.
    fn bare(self) -> Self {
        let mut found = self;
        while found.node.kind() == ParenExpr {
            let Some(inner) = found.node.child_nodes().next() else {
                break;
            };
            found = found.at(inner);
        }
        found
    }

    /// El booleano que devuelve `if (condición) return true; return false;`, o su negado.
    pub(super) fn as_value(self, negated: bool) -> Option<String> {
        let bare = self.bare();
        if bare.node.kind() == SequenceExpr {
            return None;
        }
        let value = if negated {
            bare.negation()
        } else {
            Expression {
                text: bare.text().to_owned(),
                boolean: bare.is_boolean(),
            }
        };
        Some(match (value.boolean, self.python()) {
            (true, _) => value.text,
            (false, true) => format!("bool({})", value.text),
            (false, false) => format!("Boolean({})", value.text),
        })
    }

    /// Una condición que se cumple justo cuando esta no.
    pub(super) fn negated(self) -> String {
        self.bare().negation().text
    }

    fn negation(self) -> Expression {
        if let Some(inner) = self.negand() {
            let inner = self.at(inner).bare();
            return Expression {
                text: inner.text().to_owned(),
                boolean: inner.is_boolean(),
            };
        }
        if let Some(expression) = self.de_morgan() {
            return expression;
        }
        if let Some(text) = self.opposite_comparison() {
            return Expression {
                text,
                boolean: true,
            };
        }
        let simple = matches!(
            self.node.kind(),
            NameExpr | Literal | CallExpr | AttributeExpr | SubscriptExpr | NonNullExpr
        );
        let text = self.text();
        let text = match (self.python(), simple) {
            (true, true) => format!("not {text}"),
            (true, false) => format!("not ({text})"),
            (false, true) => format!("!{text}"),
            (false, false) => format!("!({text})"),
        };
        Expression {
            text,
            boolean: true,
        }
    }

    /// El operando de `!x` o `not x`.
    fn negand(self) -> Option<Node<'a>> {
        let not = if self.python() { KwNot } else { Bang };
        (self.node.kind() == UnaryExpr && self.node.token(not).is_some())
            .then(|| self.node.child_nodes().next())
            .flatten()
    }

    /// Tokens del operador de un nodo binario.
    fn operator(self) -> Vec<SyntaxKind> {
        self.node
            .children()
            .filter_map(|child| match child {
                Element::Token(token) if !token.kind.is_trivia() => Some(token.kind),
                _ => None,
            })
            .collect()
    }

    /// `a === b` → `a !== b`. Las de orden no: con `NaN`, `!(a < b)` no es `a >= b`.
    fn opposite_comparison(self) -> Option<String> {
        if !matches!(self.node.kind(), BinaryExpr | CompareExpr) {
            return None;
        }
        let opposite = match self.operator().as_slice() {
            [EqEqEq] => "!==",
            [NotEqEq] => "===",
            [EqEq] => "!=",
            [NotEq] => "==",
            [KwIs] => "is not",
            [KwIs, KwNot] => "is",
            [KwIn] if self.python() => "not in",
            [KwNot, KwIn] => "in",
            _ => return None,
        };
        let mut sides = self.node.child_nodes();
        let (left, right) = (sides.next()?, sides.next()?);
        let chained = left.kind() == CompareExpr;
        (!chained).then(|| {
            let (left, right) = (left.text(self.source), right.text(self.source));
            format!("{left} {opposite} {right}")
        })
    }

    /// `a !== 1 && b` → `a === 1 || !b`. Con `&&` y `||` mezclados se queda en `!(...)`: repartir la
    /// negación obligaría a añadir paréntesis. Solo es booleana si lo son todas las partes: la negada de
    /// `!a && !b` es `a || b`.
    fn de_morgan(self) -> Option<Expression> {
        let operator = self.logical()?;
        let opposite = match operator {
            AmpAmp => "||",
            PipePipe => "&&",
            KwAnd => "or",
            _ => "and",
        };
        let mut sides = Vec::new();
        let mut rest = self;
        while rest.logical() == Some(operator) {
            let mut operands = rest.node.child_nodes();
            let (left, right) = (operands.next()?, operands.next()?);
            sides.push(rest.at(right).bare());
            rest = rest.at(left);
        }
        sides.push(rest.bare());
        if sides.iter().any(|side| side.logical().is_some()) {
            return None;
        }
        let (texts, booleans): (Vec<String>, Vec<bool>) = sides
            .iter()
            .rev()
            .map(|side| side.negation())
            .map(|negated| (negated.text, negated.boolean))
            .unzip();
        Some(Expression {
            text: texts.join(&format!(" {opposite} ")),
            boolean: booleans.into_iter().all(|boolean| boolean),
        })
    }

    fn logical(self) -> Option<SyntaxKind> {
        if self.node.kind() != BinaryExpr {
            return None;
        }
        match self.operator().as_slice() {
            [operator @ (AmpAmp | PipePipe | KwAnd | KwOr)] => Some(*operator),
            _ => None,
        }
    }

    fn is_boolean(self) -> bool {
        if self.node.range().len() > MAX_CONDITION {
            return false;
        }
        match self.node.kind() {
            ParenExpr => self.bare().node.kind() != ParenExpr && self.bare().is_boolean(),
            UnaryExpr => self.negand().is_some(),
            CompareExpr => true,
            BinaryExpr => match self.operator().as_slice() {
                [AmpAmp | PipePipe | KwAnd | KwOr] => self
                    .node
                    .child_nodes()
                    .all(|side| self.at(side).is_boolean()),
                [EqEq | NotEq | EqEqEq | NotEqEq | Lt | LtEq | Gt | KwIn | KwInstanceof] => true,
                [Gt, Eq] => true,
                _ => false,
            },
            Literal => matches!(self.text(), "true" | "false" | "True" | "False"),
            CallExpr => {
                let known = if self.python() {
                    PYTHON_PREDICATES
                } else {
                    JS_PREDICATES
                };
                let callee = self.node.child_nodes().next();
                callee.is_some_and(|c| known.contains(&c.text(self.source)))
            }
            _ => false,
        }
    }
}
