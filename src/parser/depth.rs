//! Tope de recursión del parser.

use super::{Completed, Parser};
use crate::syntax::SyntaxKind;

/// Niveles de recursión de la gramática (expresiones, sentencias, tipos, JSX) antes de tratar lo que
/// queda como un nodo `Error`: acota la pila del parser y la profundidad del árbol, que recorren
/// recursivamente las fases siguientes. El código real no pasa de unas decenas.
const MAX_DEPTH: u32 = 400;

impl Parser<'_> {
    /// Entra en un nivel de recursión. Pasado [`MAX_DEPTH`] no entra: consume como `Error` el grupo
    /// que se abre aquí (o el token actual) y lo devuelve, y el llamador no debe llamar a
    /// [`Parser::leave`].
    pub(crate) fn enter(&mut self) -> Option<Completed> {
        if self.depth < MAX_DEPTH {
            self.depth += 1;
            return None;
        }
        self.error("anidamiento demasiado profundo");
        let m = self.start();
        let end = self.close_of(self.pos).unwrap_or(self.pos);
        while self.pos <= end && self.pos < self.tokens.len() {
            self.bump();
        }
        Some(m.complete(self, SyntaxKind::Error))
    }

    pub(crate) fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    /// `f` dentro de un nivel de recursión ([`Parser::enter`]).
    pub(crate) fn nested<T>(
        &mut self,
        deep: impl FnOnce(Completed) -> T,
        f: impl FnOnce(&mut Self) -> T,
    ) -> T {
        if let Some(error) = self.enter() {
            return deep(error);
        }
        let found = f(self);
        self.leave();
        found
    }
}
