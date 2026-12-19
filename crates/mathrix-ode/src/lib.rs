#![forbid(unsafe_code)]

//! Reusable pure-Rust symbolic and adaptive numerical ODE solver (`MIT OR Apache-2.0`).
//!
//! Designed with zero GPL dependencies so downstream engineering applications (such as rocket
//! trajectory simulators) can depend on `mathrix-ode` directly alongside `mathrix-linalg` and
//! `mathrix-units`.
//!
//! Capabilities:
//! - **Numerical Dormand–Prince RK45 (`rk45`):** Adaptive 5(4) FSAL vector ODE solver
//!   [`integrate_rk45_system`] for general `N`-dimensional systems `dy/dt = f(t, y)` and
//!   [`integrate_rk45_expr`] for `CoreIR` scalar expressions `dy/dx = rhs(x, y)` with cooperative
//!   [`CancelToken`] and strict step/finiteness guards.
//! - **Symbolic ODE Solver (`dsolve`):**
//!   - 1st-order separable (`y' = f(x) * g(y)`, including power laws and logistic `y' = r*y*(1-y/K)`)
//!   - 1st-order linear (`a(x)*y' + b(x)*y = g(x)` via integrating factor)
//!   - 2nd-order constant-coefficient linear (`a*y'' + b*y' + c*y = d`, covering distinct real,
//!     repeated, and complex-conjugate characteristic roots)
//!   - Initial value problems (`y(x0) = y0`, `y'(x0) = v0`).

pub mod rk45;
pub mod symbolic;

use mathrix_ir::{Arena, BuiltinFn, CancelToken, ExprId, Func, Node, SymbolTable};
use mathrix_num::Rational;
use thiserror::Error;

pub use rk45::{
    Rk45Config, Rk45Solution, TrajectoryPoint, eval_core_f64, integrate_rk45_expr,
    integrate_rk45_system,
};
pub use symbolic::{InitialCondition, solve_ode};

/// Errors returned by symbolic or numerical ODE solvers.
#[derive(Clone, Debug, Error, PartialEq)]
pub enum OdeError {
    /// Cooperative cancellation requested via [`CancelToken`].
    #[error("ODE computation cancelled")]
    Cancelled,
    /// Invalid arguments passed to `dsolve(...)` or `rk45(...)`.
    #[error("invalid ODE arguments: {0}")]
    InvalidArgs(String),
    /// Symbolic ODE does not match a supported closed-form class.
    #[error("unsupported symbolic ODE: {0}")]
    Unsupported(String),
    /// Numerical RK45 solver exceeded its configured step budget.
    #[error("RK45 exceeded maximum step budget ({0} steps)")]
    MaxStepsExceeded(usize),
    /// Numerical step size shrunk below the configured minimum threshold.
    #[error("RK45 step size underflow at t = {0}")]
    StepSizeUnderflow(f64),
    /// Right-hand side produced `NaN` or infinity during numerical integration.
    #[error("RK45 encountered non-finite derivative at t = {0}")]
    NonFiniteDerivative(f64),
    /// Failed to allocate or build an arena node.
    #[error("IR construction error: {0}")]
    Arena(String),
}

/// Evaluates all embedded `dsolve(...)` and `rk45(...)` calls inside `expr`.
///
/// Must run **before** symbolic differentiation (`eval_diff_calls`) so `diff(y, x)` terms inside
/// `dsolve(...)` are preserved for the ODE solver rather than differentiated as free symbols.
pub fn eval_ode_calls(
    arena: &mut Arena,
    syms: &mut SymbolTable,
    expr: ExprId,
    cancel: &CancelToken,
) -> Result<ExprId, OdeError> {
    if cancel.is_cancelled() {
        return Err(OdeError::Cancelled);
    }

    match arena.get(expr).clone() {
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Str(_) => Ok(expr),
        Node::Add(xs) => {
            let mut changed = false;
            let mut out = Vec::with_capacity(xs.len());
            for id in xs {
                let next = eval_ode_calls(arena, syms, id, cancel)?;
                changed |= next != id;
                out.push(next);
            }
            if changed {
                arena.add(out).map_err(|e| OdeError::Arena(e.to_string()))
            } else {
                Ok(expr)
            }
        }
        Node::Mul(xs) => {
            let mut changed = false;
            let mut out = Vec::with_capacity(xs.len());
            for id in xs {
                let next = eval_ode_calls(arena, syms, id, cancel)?;
                changed |= next != id;
                out.push(next);
            }
            if changed {
                arena.mul(out).map_err(|e| OdeError::Arena(e.to_string()))
            } else {
                Ok(expr)
            }
        }
        Node::Pow(b, e) => {
            let nb = eval_ode_calls(arena, syms, b, cancel)?;
            let ne = eval_ode_calls(arena, syms, e, cancel)?;
            if nb != b || ne != e {
                arena
                    .pow(nb, ne)
                    .map_err(|e| OdeError::Arena(e.to_string()))
            } else {
                Ok(expr)
            }
        }
        Node::Rel(op, l, r) => {
            let nl = eval_ode_calls(arena, syms, l, cancel)?;
            let nr = eval_ode_calls(arena, syms, r, cancel)?;
            if nl != l || nr != r {
                arena
                    .rel(op, nl, nr)
                    .map_err(|e| OdeError::Arena(e.to_string()))
            } else {
                Ok(expr)
            }
        }
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut changed = false;
            let mut out = Vec::with_capacity(entries.len());
            for id in entries {
                let next = eval_ode_calls(arena, syms, id, cancel)?;
                changed |= next != id;
                out.push(next);
            }
            if changed {
                arena
                    .matrix(rows, cols, out)
                    .map_err(|e| OdeError::Arena(e.to_string()))
            } else {
                Ok(expr)
            }
        }
        Node::Apply(Func::Builtin(BuiltinFn::DSolve), args) => {
            eval_dsolve_call(arena, syms, &args, cancel)
        }
        Node::Apply(Func::Builtin(BuiltinFn::Rk45), args) => {
            eval_rk45_call(arena, syms, &args, cancel)
        }
        Node::Apply(func, args) => {
            let mut changed = false;
            let mut out = Vec::with_capacity(args.len());
            for id in args {
                let next = eval_ode_calls(arena, syms, id, cancel)?;
                changed |= next != id;
                out.push(next);
            }
            if changed {
                match func {
                    Func::Builtin(b) => arena
                        .apply_builtin(b, out)
                        .map_err(|e| OdeError::Arena(e.to_string())),
                    Func::User(u) => arena
                        .apply_user(u, out)
                        .map_err(|e| OdeError::Arena(e.to_string())),
                }
            } else {
                Ok(expr)
            }
        }
    }
}

fn eval_dsolve_call(
    arena: &mut Arena,
    syms: &mut SymbolTable,
    args: &[ExprId],
    cancel: &CancelToken,
) -> Result<ExprId, OdeError> {
    if args.len() < 3 || args.len() > 5 {
        return Err(OdeError::InvalidArgs(
            "dsolve expects (eq, y, x[, ic1[, ic2]])".to_owned(),
        ));
    }
    let eq = args[0];
    let Node::Symbol(y_sym) = arena.get(args[1]).clone() else {
        return Err(OdeError::InvalidArgs(
            "dsolve 2nd argument must be the dependent variable symbol (e.g. y)".to_owned(),
        ));
    };
    let Node::Symbol(x_sym) = arena.get(args[2]).clone() else {
        return Err(OdeError::InvalidArgs(
            "dsolve 3rd argument must be the independent variable symbol (e.g. x)".to_owned(),
        ));
    };
    let mut ics = Vec::new();
    for &ic_expr in &args[3..] {
        ics.push(symbolic::parse_initial_condition(
            arena, syms, ic_expr, y_sym,
        )?);
    }
    solve_ode(arena, syms, eq, y_sym, x_sym, &ics, cancel)
}

fn eval_rk45_call(
    arena: &mut Arena,
    syms: &SymbolTable,
    args: &[ExprId],
    cancel: &CancelToken,
) -> Result<ExprId, OdeError> {
    if args.len() != 6 {
        return Err(OdeError::InvalidArgs(
            "rk45 expects 6 arguments: rk45(rhs, x, y, x0, y0, x1)".to_owned(),
        ));
    }
    let rhs = args[0];
    let Node::Symbol(x_sym) = arena.get(args[1]).clone() else {
        return Err(OdeError::InvalidArgs(
            "rk45 2nd argument must be the independent variable symbol (e.g. x)".to_owned(),
        ));
    };
    let Node::Symbol(y_sym) = arena.get(args[2]).clone() else {
        return Err(OdeError::InvalidArgs(
            "rk45 3rd argument must be the dependent variable symbol (e.g. y)".to_owned(),
        ));
    };
    let empty: &[(mathrix_ir::SymbolId, f64)] = &[];
    let x0 = eval_core_f64(arena, syms, args[3], empty).ok_or_else(|| {
        OdeError::InvalidArgs("rk45 x0 must evaluate to a finite real".to_owned())
    })?;
    let y0 = eval_core_f64(arena, syms, args[4], empty).ok_or_else(|| {
        OdeError::InvalidArgs("rk45 y0 must evaluate to a finite real".to_owned())
    })?;
    let x1 = eval_core_f64(arena, syms, args[5], empty).ok_or_else(|| {
        OdeError::InvalidArgs("rk45 x1 must evaluate to a finite real".to_owned())
    })?;

    let sol = integrate_rk45_expr(
        arena,
        syms,
        rhs,
        x_sym,
        y_sym,
        x0,
        y0,
        x1,
        &Rk45Config::default(),
        cancel,
    )?;
    let y_final = sol
        .steps
        .last()
        .and_then(|pt| pt.y.first().copied())
        .ok_or_else(|| OdeError::InvalidArgs("empty RK45 trajectory".to_owned()))?;

    f64_to_exact_decimal_ir(arena, y_final)
}

fn f64_to_exact_decimal_ir(arena: &mut Arena, value: f64) -> Result<ExprId, OdeError> {
    const SCALE: i64 = 10_000_000_000;
    if !value.is_finite() {
        return Err(OdeError::NonFiniteDerivative(value));
    }
    // Snap near-integers within 1e-11 and emit a 10-decimal exact rational so CoreIR prints cleanly.
    let rounded_int = value.round();
    if (value - rounded_int).abs() < 1e-11 && rounded_int.abs() < 1e15 {
        return arena
            .int(rounded_int as i64)
            .map_err(|e| OdeError::Arena(e.to_string()));
    }
    let scaled = (value * (SCALE as f64)).round();
    if scaled.abs() < (i64::MAX as f64) * 0.5 {
        let rat = Rational::from_i64_pair(scaled as i64, SCALE)
            .map_err(|e| OdeError::Arena(e.to_string()))?;
        return arena.rat(rat).map_err(|e| OdeError::Arena(e.to_string()));
    }
    // Fallback for huge magnitudes (> 1e8).
    let s = format!("{value:.10e}");
    arena
        .str_lit(s.as_str())
        .map_err(|e| OdeError::Arena(e.to_string()))
}

#[cfg(test)]
mod adversarial_tests {
    use mathrix_ir::{
        Arena, CancelToken, DisplayOptions, EvalContext, SymbolTable, lower, to_display,
    };
    use mathrix_syntax::{ParseConfig, parse, print_code};

    use super::*;

    fn eval_dsolve(src: &str) -> Result<String, OdeError> {
        let parsed = parse(src, &ParseConfig::default());
        assert!(!parsed.ast.has_errors(), "parse failed for `{src}`");
        let mut arena = Arena::default();
        let mut syms = SymbolTable::new();
        let ctx = EvalContext::default();
        let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
        let cancel = CancelToken::new();
        let out = eval_ode_calls(&mut arena, &mut syms, id, &cancel)?;
        let disp = to_display(&arena, &syms, out, &DisplayOptions::default());
        Ok(print_code(&disp))
    }

    #[test]
    fn equilibrium_ivps_singular_ivp_and_partial_second_order_ics() {
        // Equilibrium IVPs: `y' = y^2, y(0) = 0` and `y' = y*(1 - y), y(0) = 0` -> exact `y = 0`!
        assert_eq!(
            eval_dsolve("dsolve(y' = y^2, y, x, y(0) = 0)").unwrap(),
            "y = 0"
        );
        assert_eq!(
            eval_dsolve("dsolve(y' = y*(1 - y), y, x, y(0) = 0)").unwrap(),
            "y = 0"
        );
        assert_eq!(
            eval_dsolve("dsolve(y' = y*(1 - y), y, x, y(0) = 1)").unwrap(),
            "y = 1"
        );

        // Singular 1st-order linear IVP `x*y' = y, y(0) = 0` has non-unique family `y = C1*x`
        // (must NOT collapse to `y = 0` via 0/0!), while `y(0) = 1` is incompatible -> Err!
        let non_uniq = eval_dsolve("dsolve(x*y' = y, y, x, y(0) = 0)").unwrap();
        assert!(
            non_uniq.contains("C1"),
            "x*y'=y, y(0)=0 must retain free parameter C1, got: {non_uniq}"
        );
        assert!(eval_dsolve("dsolve(x*y' = y, y, x, y(0) = 1)").is_err());

        // Incompatible IC order (`y'(0) = 1` on 1st-order ODE) MUST error, never silently drop!
        assert!(eval_dsolve("dsolve(y' = y, y, x, y'(0) = 1)").is_err());

        // Partial 2nd-order IC (`y'' + y = 0, y(0) = 2`) MUST eliminate C1 leaving ONLY C2!
        let partial = eval_dsolve("dsolve(y'' + y = 0, y, x, y(0) = 2)").unwrap();
        assert!(
            !partial.contains("C1") && partial.contains("C2") && partial.contains("2*cos(x)"),
            "partial 2nd-order IC must apply y(0)=2 without dropping it, got: {partial}"
        );
    }
}
