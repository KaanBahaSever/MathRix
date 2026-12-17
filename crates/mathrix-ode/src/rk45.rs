//! Adaptive Dormand–Prince 5(4) (RK45) numerical ODE solver with FSAL reuse, cooperative
//! cancellation, and strict finiteness / step-budget safety guards.

use mathrix_ir::{
    Arena, BuiltinFn, CancelToken, Constant, ExprId, Func, Node, SymbolId, SymbolTable,
};

use crate::OdeError;

/// Configuration for the adaptive Dormand–Prince RK45 integrator.
#[derive(Clone, Debug, PartialEq)]
pub struct Rk45Config {
    /// Relative error tolerance (default: `1e-8`).
    pub rtol: f64,
    /// Absolute error tolerance (default: `1e-10`).
    pub atol: f64,
    /// Optional initial step magnitude (auto-estimated when `None`).
    pub h_init: Option<f64>,
    /// Minimum allowed step magnitude before returning [`OdeError::StepSizeUnderflow`].
    pub h_min: f64,
    /// Maximum allowed step magnitude.
    pub h_max: f64,
    /// Maximum total (accepted + rejected) step attempts before returning
    /// [`OdeError::MaxStepsExceeded`].
    pub max_steps: usize,
}

impl Default for Rk45Config {
    fn default() -> Self {
        Self {
            rtol: 1e-8,
            atol: 1e-10,
            h_init: None,
            h_min: 1e-14,
            h_max: f64::INFINITY,
            max_steps: 50_000,
        }
    }
}

/// A single accepted sample point `(t, y)` along an integrated ODE trajectory.
#[derive(Clone, Debug, PartialEq)]
pub struct TrajectoryPoint {
    /// Independent variable value.
    pub t: f64,
    /// Dependent state vector `y(t)`.
    pub y: Vec<f64>,
}

/// Output of an adaptive Dormand–Prince RK45 integration run.
#[derive(Clone, Debug, PartialEq)]
pub struct Rk45Solution {
    /// Accepted trajectory points from `t0` to `t1` inclusive.
    pub steps: Vec<TrajectoryPoint>,
    /// Number of accepted adaptive steps.
    pub accepted_steps: usize,
    /// Number of rejected step attempts.
    pub rejected_steps: usize,
}

impl Rk45Solution {
    /// Returns the final state vector `y(t1)`, if present.
    pub fn final_state(&self) -> Option<&[f64]> {
        self.steps.last().map(|p| p.y.as_slice())
    }
}

/// Integrates an `N`-dimensional first-order ODE system `dy/dt = f(t, y)` from `t0` to `t1` using
/// the Dormand–Prince 5(4) embedded Runge–Kutta method (FSAL).
///
/// Works for forward (`t1 > t0`), backward (`t1 < t0`), and zero-length (`t1 == t0`) spans, and
/// checks `cancel` on every step attempt.
pub fn integrate_rk45_system<F>(
    mut f: F,
    t0: f64,
    y0: &[f64],
    t1: f64,
    cfg: &Rk45Config,
    cancel: &CancelToken,
) -> Result<Rk45Solution, OdeError>
where
    F: FnMut(f64, &[f64], &mut [f64]) -> Result<(), OdeError>,
{
    // Exact Dormand-Prince 5(4) Butcher tableau constants.
    const C2: f64 = 1.0 / 5.0;
    const C3: f64 = 3.0 / 10.0;
    const C4: f64 = 4.0 / 5.0;
    const C5: f64 = 8.0 / 9.0;

    const A21: f64 = 1.0 / 5.0;
    const A31: f64 = 3.0 / 40.0;
    const A32: f64 = 9.0 / 40.0;
    const A41: f64 = 44.0 / 45.0;
    const A42: f64 = -56.0 / 15.0;
    const A43: f64 = 32.0 / 9.0;
    const A51: f64 = 19372.0 / 6561.0;
    const A52: f64 = -25360.0 / 2187.0;
    const A53: f64 = 64448.0 / 6561.0;
    const A54: f64 = -212.0 / 729.0;
    const A61: f64 = 9017.0 / 3168.0;
    const A62: f64 = -355.0 / 33.0;
    const A63: f64 = 46732.0 / 5247.0;
    const A64: f64 = 49.0 / 176.0;
    const A65: f64 = -5103.0 / 18656.0;

    // 5th-order weights (also 7th stage row for FSAL).
    const B1: f64 = 35.0 / 384.0;
    const B3: f64 = 500.0 / 1113.0;
    const B4: f64 = 125.0 / 192.0;
    const B5: f64 = -2187.0 / 6784.0;
    const B6: f64 = 11.0 / 84.0;

    // Embedded 5th - 4th order error estimator weights.
    const E1: f64 = 71.0 / 57600.0;
    const E3: f64 = -71.0 / 16695.0;
    const E4: f64 = 71.0 / 1920.0;
    const E5: f64 = -17_253.0 / 339_200.0;
    const E6: f64 = 22.0 / 525.0;
    const E7: f64 = -1.0 / 40.0;

    if !t0.is_finite() || !t1.is_finite() || y0.iter().any(|v| !v.is_finite()) {
        return Err(OdeError::InvalidArgs(
            "RK45 initial conditions and span must be finite".to_owned(),
        ));
    }
    if y0.is_empty() {
        return Err(OdeError::InvalidArgs(
            "RK45 state vector cannot be empty".to_owned(),
        ));
    }
    if cfg.rtol <= 0.0 || cfg.atol <= 0.0 || cfg.max_steps == 0 {
        return Err(OdeError::InvalidArgs(
            "RK45 tolerances and max_steps must be positive".to_owned(),
        ));
    }

    let n = y0.len();
    let mut steps = vec![TrajectoryPoint {
        t: t0,
        y: y0.to_vec(),
    }];
    let span = t1 - t0;
    if span == 0.0 {
        return Ok(Rk45Solution {
            steps,
            accepted_steps: 0,
            rejected_steps: 0,
        });
    }

    let dir = span.signum();
    let mut t = t0;
    let mut y = y0.to_vec();
    let mut k1 = vec![0.0; n];
    let mut k2 = vec![0.0; n];
    let mut k3 = vec![0.0; n];
    let mut k4 = vec![0.0; n];
    let mut k5 = vec![0.0; n];
    let mut k6 = vec![0.0; n];
    let mut k7 = vec![0.0; n];
    let mut y_tmp = vec![0.0; n];
    let mut y_next = vec![0.0; n];

    f(t, &y, &mut k1)?;
    check_finite(t, &k1)?;

    // Choose a conservative initial step size.
    let mut h_abs = cfg
        .h_init
        .map_or_else(
            || {
                let scale_y: f64 = y
                    .iter()
                    .map(|v| (v.abs() / (cfg.atol + cfg.rtol * v.abs())).powi(2))
                    .sum::<f64>()
                    .sqrt()
                    / (n as f64).sqrt();
                let scale_k: f64 = k1
                    .iter()
                    .zip(y.iter())
                    .map(|(kv, yv)| (kv.abs() / (cfg.atol + cfg.rtol * yv.abs())).powi(2))
                    .sum::<f64>()
                    .sqrt()
                    / (n as f64).sqrt();
                let est = if scale_y < 1e-5 || scale_k < 1e-5 {
                    1e-4
                } else {
                    0.01 * (scale_y / scale_k)
                };
                est.clamp(1e-6, (span.abs() * 0.1).max(1e-6))
            },
            f64::abs,
        )
        .min(cfg.h_max)
        .min(span.abs());

    let mut accepted_steps = 0usize;
    let mut rejected_steps = 0usize;

    while (t1 - t) * dir > 0.0 {
        if cancel.is_cancelled() {
            return Err(OdeError::Cancelled);
        }
        if accepted_steps + rejected_steps >= cfg.max_steps {
            return Err(OdeError::MaxStepsExceeded(cfg.max_steps));
        }

        let remaining = (t1 - t).abs();
        let last_step = h_abs >= remaining;
        if last_step {
            h_abs = remaining;
        }
        if !last_step && h_abs < cfg.h_min {
            return Err(OdeError::StepSizeUnderflow(t));
        }
        let h = dir * h_abs;

        // Stage 2
        for i in 0..n {
            y_tmp[i] = y[i] + h * A21 * k1[i];
        }
        f(t + C2 * h, &y_tmp, &mut k2)?;
        check_finite(t + C2 * h, &k2)?;

        // Stage 3
        for i in 0..n {
            y_tmp[i] = y[i] + h * (A31 * k1[i] + A32 * k2[i]);
        }
        f(t + C3 * h, &y_tmp, &mut k3)?;
        check_finite(t + C3 * h, &k3)?;

        // Stage 4
        for i in 0..n {
            y_tmp[i] = y[i] + h * (A41 * k1[i] + A42 * k2[i] + A43 * k3[i]);
        }
        f(t + C4 * h, &y_tmp, &mut k4)?;
        check_finite(t + C4 * h, &k4)?;

        // Stage 5
        for i in 0..n {
            y_tmp[i] = y[i] + h * (A51 * k1[i] + A52 * k2[i] + A53 * k3[i] + A54 * k4[i]);
        }
        f(t + C5 * h, &y_tmp, &mut k5)?;
        check_finite(t + C5 * h, &k5)?;

        // Stage 6
        for i in 0..n {
            y_tmp[i] =
                y[i] + h * (A61 * k1[i] + A62 * k2[i] + A63 * k3[i] + A64 * k4[i] + A65 * k5[i]);
        }
        f(t + h, &y_tmp, &mut k6)?;
        check_finite(t + h, &k6)?;

        // 5th-order candidate solution
        for i in 0..n {
            y_next[i] = y[i] + h * (B1 * k1[i] + B3 * k3[i] + B4 * k4[i] + B5 * k5[i] + B6 * k6[i]);
        }
        let t_next = if last_step { t1 } else { t + h };
        f(t_next, &y_next, &mut k7)?;
        check_finite(t_next, &k7)?;

        // RMS scaled error estimate
        let mut err_sq = 0.0;
        for i in 0..n {
            let err_i =
                h * (E1 * k1[i] + E3 * k3[i] + E4 * k4[i] + E5 * k5[i] + E6 * k6[i] + E7 * k7[i]);
            let sc = cfg.atol + cfg.rtol * y[i].abs().max(y_next[i].abs());
            let r = err_i / sc;
            err_sq += r * r;
        }
        let err = (err_sq / (n as f64)).sqrt();

        if !err.is_finite() {
            return Err(OdeError::NonFiniteDerivative(t_next));
        }

        if err <= 1.0 {
            accepted_steps += 1;
            t = t_next;
            y.copy_from_slice(&y_next);
            k1.copy_from_slice(&k7); // FSAL reuse!
            steps.push(TrajectoryPoint { t, y: y.clone() });
            if last_step {
                break;
            }
            let factor = if err == 0.0 {
                5.0
            } else {
                (0.9 * err.powf(-0.2)).clamp(0.2, 5.0)
            };
            h_abs = (h_abs * factor).min(cfg.h_max);
        } else {
            rejected_steps += 1;
            let factor = (0.9 * err.powf(-0.25)).clamp(0.1, 0.5);
            h_abs *= factor;
            if h_abs < cfg.h_min {
                return Err(OdeError::StepSizeUnderflow(t));
            }
        }
    }

    Ok(Rk45Solution {
        steps,
        accepted_steps,
        rejected_steps,
    })
}

fn check_finite(t: f64, vals: &[f64]) -> Result<(), OdeError> {
    if vals.iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err(OdeError::NonFiniteDerivative(t))
    }
}

/// Integrates a scalar `CoreIR` ODE `dy/dx = rhs(x, y)` from `(x0, y0)` to `x1`.
#[allow(clippy::too_many_arguments)]
pub fn integrate_rk45_expr(
    arena: &Arena,
    syms: &SymbolTable,
    rhs: ExprId,
    x_sym: SymbolId,
    y_sym: SymbolId,
    x0: f64,
    y0: f64,
    x1: f64,
    cfg: &Rk45Config,
    cancel: &CancelToken,
) -> Result<Rk45Solution, OdeError> {
    integrate_rk45_system(
        |t, y, dy| {
            let env = [(x_sym, t), (y_sym, y[0])];
            let val =
                eval_core_f64(arena, syms, rhs, &env).ok_or(OdeError::NonFiniteDerivative(t))?;
            dy[0] = val;
            Ok(())
        },
        x0,
        &[y0],
        x1,
        cfg,
        cancel,
    )
}

/// Lightweight, dependency-free `f64` evaluator for `CoreIR` expressions.
pub fn eval_core_f64(
    arena: &Arena,
    _syms: &SymbolTable,
    id: ExprId,
    env: &[(SymbolId, f64)],
) -> Option<f64> {
    eval_rec(arena, id, env, 0)
}

fn eval_rec(arena: &Arena, id: ExprId, env: &[(SymbolId, f64)], depth: u32) -> Option<f64> {
    if depth > 128 {
        return None;
    }
    let d = depth + 1;
    let val = match arena.get(id) {
        Node::Integer(n) => mathrix_num::Rational::from_integer(n.clone()).to_f64_lossy(),
        Node::Rational(r) => r.to_f64_lossy(),
        Node::Constant(Constant::Pi) => std::f64::consts::PI,
        Node::Constant(Constant::E) => std::f64::consts::E,
        Node::Constant(_)
        | Node::Str(_)
        | Node::Rel(_, _, _)
        | Node::Matrix { .. }
        | Node::Apply(Func::User(_), _) => return None,
        Node::Symbol(s) => env.iter().find_map(|&(k, v)| (k == *s).then_some(v))?,
        Node::Add(xs) => {
            let mut acc = 0.0;
            for &x in xs {
                acc += eval_rec(arena, x, env, d)?;
            }
            acc
        }
        Node::Mul(xs) => {
            let mut acc = 1.0;
            for &x in xs {
                acc *= eval_rec(arena, x, env, d)?;
            }
            acc
        }
        Node::Pow(b, e) => {
            let bv = eval_rec(arena, *b, env, d)?;
            let ev = eval_rec(arena, *e, env, d)?;
            if bv < 0.0 && (ev - ev.round()).abs() < 1e-12 {
                bv.powi(ev.round() as i32)
            } else {
                bv.powf(ev)
            }
        }
        Node::Apply(Func::Builtin(func), args) => {
            if args.is_empty() {
                return None;
            }
            let a0 = eval_rec(arena, args[0], env, d)?;
            match func {
                BuiltinFn::Abs => a0.abs(),
                BuiltinFn::Sin => a0.sin(),
                BuiltinFn::Cos => a0.cos(),
                BuiltinFn::Tan => a0.tan(),
                BuiltinFn::Cot => {
                    let s = a0.sin();
                    if s == 0.0 {
                        return None;
                    }
                    a0.cos() / s
                }
                BuiltinFn::Asin => a0.asin(),
                BuiltinFn::Acos => a0.acos(),
                BuiltinFn::Atan => a0.atan(),
                BuiltinFn::Sinh => a0.sinh(),
                BuiltinFn::Cosh => a0.cosh(),
                BuiltinFn::Tanh => a0.tanh(),
                BuiltinFn::Exp => a0.exp(),
                BuiltinFn::Ln => a0.ln(),
                BuiltinFn::Log10 => a0.log10(),
                BuiltinFn::LogBase if args.len() == 2 => {
                    let a1 = eval_rec(arena, args[1], env, d)?;
                    a1.ln() / a0.ln()
                }
                _ => return None,
            }
        }
    };
    val.is_finite().then_some(val)
}
