use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use thiserror::Error;

/// Cooperative cancellation handle checked periodically by symbolic and rewrite loops.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    /// Creates an active, uncancelled token.
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    /// Signals cancellation to every clone of this token.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Returns `true` if cancellation has been requested (single relaxed atomic load).
    #[inline]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Execution budget guarding rewrite loops against runaway cost.
#[derive(Copy, Clone, Debug)]
pub struct Budget {
    /// Maximum rule application attempts before returning [`Interrupted::BudgetExceeded`].
    pub max_steps: u64,
    /// Optional wall-clock deadline.
    pub deadline: Option<Instant>,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_steps: 250_000,
            deadline: None,
        }
    }
}

/// Interruption / resource-limit errors returned across IR, rules, and simplifier crates.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum Interrupted {
    /// Computation was cooperatively cancelled via [`CancelToken`].
    #[error("computation cancelled")]
    Cancelled,
    /// Step, round, or arena node budget was exceeded.
    #[error("computation budget exceeded")]
    BudgetExceeded,
    /// Wall-clock deadline elapsed.
    #[error("computation timed out")]
    Timeout,
    /// Process memory budget was exceeded.
    #[error("memory limit exceeded")]
    MemoryLimit,
}

/// Active angle convention (ADR-0008).
///
/// Note: `CoreIR` always stores angles in radians; `Degree` controls lowering and display.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum AngleMode {
    /// Radians (default for CLI, MCP, and external APIs).
    #[default]
    Radian,
    /// Degrees (`° = π/180`; default for the desktop UI).
    Degree,
}

/// Active mathematical domain (ADR-0008).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum DomainMode {
    /// Real numbers `ℝ` (default).
    #[default]
    Real,
    /// Complex numbers `ℂ`.
    Complex,
}

/// Evaluation context shared by lowering, simplification, and evaluation.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct EvalContext {
    /// Active angle mode (`Radian` by default in engine/API).
    pub angle: AngleMode,
    /// Active mathematical domain (`Real` by default).
    pub domain: DomainMode,
    /// Requested guaranteed significant decimal digits.
    pub digits: u32,
}

impl Default for EvalContext {
    fn default() -> Self {
        Self {
            angle: AngleMode::Radian,
            domain: DomainMode::Real,
            digits: 20,
        }
    }
}
