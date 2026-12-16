//! Isolated compute worker subprocess, MXP1 stdio server, OS resource guards, and
//! fault-tolerant supervisor for MathRix (ADR-0006, Sprint 1 Contract v1.1 §8.1).
//!
//! Safety boundary:
//! - Only [`os::alloc`], [`os::windows`], and [`os::unix`] are permitted to contain `unsafe`
//!   blocks, each documented with an explicit `// SAFETY:` invariant.
//! - [`client`], [`eval`], and [`server`] enforce `#[forbid(unsafe_code)]`.

pub mod os;

#[forbid(unsafe_code)]
pub mod client;
#[forbid(unsafe_code)]
pub mod eval;
#[forbid(unsafe_code)]
pub mod server;

pub use client::{CANCEL_GRACE_PERIOD, CancelHandle, Limits, Supervisor, WorkerHandle, WorkerKind};
pub use eval::{SessionState, run_diff, run_eval, run_solve, run_verify};
pub use server::run_stdio_worker;
