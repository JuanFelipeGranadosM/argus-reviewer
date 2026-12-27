//! Avance de una auditoría. El análisis solo actualiza contadores y no sabe si alguien los mira: quien
//! los dibuja ([`crate::console`]) los lee desde otro hilo, así que mostrar el progreso no puede cambiar
//! el informe ni su orden.

use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::reporters::{Diagnostic, Severity};

/// Una etapa de `argus scan` o `argus diff`.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum Phase {
    Git,
    Walk,
    Index,
    Analyze,
    Clones,
    Importers,
}

impl Phase {
    /// Las etapas de `argus scan`, en orden.
    pub const SCAN: &'static [Self] = &[Self::Walk, Self::Analyze, Self::Clones];
    /// Las etapas de `argus diff`, en orden.
    pub const DIFF: &'static [Self] = &[
        Self::Git,
        Self::Walk,
        Self::Index,
        Self::Analyze,
        Self::Importers,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Git => "Leer cambios",
            Self::Walk => "Recorrer",
            Self::Index => "Indexar",
            Self::Analyze => "Analizar",
            Self::Clones => "Buscar clones",
            Self::Importers => "Importadores",
        }
    }
}

/// Una etapa empezada; `total` es 0 si no se cuenta por archivos.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct Step {
    pub phase: Phase,
    pub done: usize,
    pub total: usize,
}

/// El estado en un instante.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Snapshot {
    /// Las etapas empezadas; la última es la que está en curso.
    pub steps: Vec<Step>,
    /// El último archivo terminado de la etapa en curso.
    pub current: String,
    pub errors: usize,
    pub warnings: usize,
    pub suggestions: usize,
}

#[derive(Debug, Default)]
pub struct Progress {
    state: Mutex<Snapshot>,
}

impl Progress {
    pub fn snapshot(&self) -> Snapshot {
        self.lock().clone()
    }

    /// Empieza `phase`, que da por terminada la anterior.
    pub(crate) fn start(&self, phase: Phase, total: usize) {
        let mut state = self.lock();
        state.current.clear();
        state.steps.push(Step {
            phase,
            done: 0,
            total,
        });
    }

    /// Un archivo más de la etapa en curso.
    pub(crate) fn tick(&self, display: &str) {
        let mut state = self.lock();
        display.clone_into(&mut state.current);
        if let Some(step) = state.steps.last_mut() {
            step.done += 1;
        }
    }

    pub(crate) fn found(&self, diagnostics: &[Diagnostic]) {
        let mut state = self.lock();
        for diagnostic in diagnostics {
            match diagnostic.severity {
                Severity::Error => state.errors += 1,
                Severity::Warning => state.warnings += 1,
                Severity::Suggestion => state.suggestions += 1,
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, Snapshot> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
