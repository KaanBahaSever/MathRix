//! Classical numerical analysis algorithms with full per-iteration trace tables
//! (`root_bisect`, `root_newton`, `root_secant`, `fixed_point`, `interp_lagrange`, `quad_simpson`,
//! `quad_gauss`).

use mathrix_num::{Integer, Rational};

use crate::NumericError;

/// Single iteration row recorded by root-finding and fixed-point solvers.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct IterRow {
    pub iter: usize,
    pub x: f64,
    pub fx: f64,
    pub delta: f64,
}

/// Complete output of a 1D iterative solver including convergence flag and trace table.
#[derive(Clone, Debug, PartialEq)]
pub struct RootIterResult {
    pub method: &'static str,
    pub root: f64,
    pub residual: f64,
    pub converged: bool,
    pub iterations: Vec<IterRow>,
}

/// Output of composite Simpson or Gauss–Legendre numerical quadrature.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct QuadResult {
    pub method: &'static str,
    pub value: f64,
    pub error_estimate: f64,
    pub evaluations: usize,
}

/// Bisection root-finder on `[a, b]` requiring `f(a) * f(b) <= 0`.
pub fn root_bisect<F>(
    mut f: F,
    mut a: f64,
    mut b: f64,
    tol: f64,
    max_iter: usize,
) -> Result<RootIterResult, NumericError>
where
    F: FnMut(f64) -> f64,
{
    if !a.is_finite() || !b.is_finite() || (a - b).abs() < f64::EPSILON {
        return Err(NumericError::Domain(
            "bisection requires distinct finite endpoints".to_owned(),
        ));
    }
    if a > b {
        std::mem::swap(&mut a, &mut b);
    }
    let mut fa = f(a);
    let fb = f(b);
    if !fa.is_finite() || !fb.is_finite() {
        return Err(NumericError::Domain(
            "function is non-finite at bracket endpoints".to_owned(),
        ));
    }
    if fa == 0.0 {
        return Ok(RootIterResult {
            method: "bisection",
            root: a,
            residual: 0.0,
            converged: true,
            iterations: vec![IterRow {
                iter: 0,
                x: a,
                fx: 0.0,
                delta: 0.0,
            }],
        });
    }
    if fb == 0.0 {
        return Ok(RootIterResult {
            method: "bisection",
            root: b,
            residual: 0.0,
            converged: true,
            iterations: vec![IterRow {
                iter: 0,
                x: b,
                fx: 0.0,
                delta: 0.0,
            }],
        });
    }
    if fa * fb > 0.0 {
        return Err(NumericError::NoSignChange { a, b, fa, fb });
    }

    let eff_tol = tol.clamp(1e-15, 1e-1);
    let limit = max_iter.clamp(1, 500);
    let mut rows = Vec::with_capacity(limit.min(64));
    let mut mid = f64::midpoint(a, b);
    let mut fm = f(mid);
    let mut converged = false;

    for iter in 1..=limit {
        mid = f64::midpoint(a, b);
        fm = f(mid);
        let half_w = 0.5 * (b - a);
        rows.push(IterRow {
            iter,
            x: mid,
            fx: fm,
            delta: half_w,
        });
        if !fm.is_finite() {
            return Err(NumericError::Diverged(
                "bisection hit non-finite evaluation".to_owned(),
            ));
        }
        if fm.abs() <= eff_tol || half_w <= eff_tol {
            converged = true;
            break;
        }
        if fa * fm < 0.0 {
            b = mid;
        } else {
            a = mid;
            fa = fm;
        }
    }

    Ok(RootIterResult {
        method: "bisection",
        root: mid,
        residual: fm.abs(),
        converged,
        iterations: rows,
    })
}

/// Newton–Raphson root-finder using analytical or supplied derivative `df`.
pub fn root_newton<F, DF>(
    mut f: F,
    mut df: DF,
    x0: f64,
    tol: f64,
    max_iter: usize,
) -> Result<RootIterResult, NumericError>
where
    F: FnMut(f64) -> f64,
    DF: FnMut(f64) -> f64,
{
    if !x0.is_finite() {
        return Err(NumericError::Domain(
            "initial guess x0 must be finite".to_owned(),
        ));
    }
    let eff_tol = tol.clamp(1e-15, 1e-1);
    let limit = max_iter.clamp(1, 500);
    let mut x = x0;
    let mut fx = f(x);
    let mut rows = Vec::with_capacity(limit.min(64));
    let mut converged = fx.is_finite() && fx.abs() <= eff_tol;
    if converged {
        rows.push(IterRow {
            iter: 0,
            x,
            fx,
            delta: 0.0,
        });
    }

    for iter in 1..=limit {
        if converged {
            break;
        }
        let dfx = df(x);
        if !fx.is_finite() || !dfx.is_finite() || dfx.abs() < 1e-15 {
            return Err(NumericError::Diverged(format!(
                "zero or non-finite derivative at iteration {iter} (x = {x})"
            )));
        }
        let step = fx / dfx;
        let next_x = x - step;
        if !next_x.is_finite() {
            return Err(NumericError::Diverged(
                "Newton step overflowed to non-finite".to_owned(),
            ));
        }
        let delta = step.abs();
        x = next_x;
        fx = f(x);
        rows.push(IterRow { iter, x, fx, delta });
        let resid_tol = eff_tol * (1.0 + dfx.abs()).max(1e3);
        if fx.is_finite() && (fx.abs() <= eff_tol || (delta <= eff_tol && fx.abs() <= resid_tol)) {
            converged = true;
            break;
        }
    }

    Ok(RootIterResult {
        method: "newton",
        root: x,
        residual: fx.abs(),
        converged,
        iterations: rows,
    })
}

/// Secant root-finder from two distinct initial guesses `(x0, x1)`.
pub fn root_secant<F>(
    mut f: F,
    mut x0: f64,
    mut x1: f64,
    tol: f64,
    max_iter: usize,
) -> Result<RootIterResult, NumericError>
where
    F: FnMut(f64) -> f64,
{
    if !x0.is_finite() || !x1.is_finite() || (x0 - x1).abs() < f64::EPSILON {
        return Err(NumericError::Domain(
            "secant method requires two distinct finite guesses".to_owned(),
        ));
    }
    let eff_tol = tol.clamp(1e-15, 1e-1);
    let limit = max_iter.clamp(1, 500);
    let mut f0 = f(x0);
    let mut f1 = f(x1);
    let mut rows = Vec::with_capacity(limit.min(64));
    if f0.is_finite() && f0.abs() <= eff_tol {
        return Ok(RootIterResult {
            method: "secant",
            root: x0,
            residual: f0.abs(),
            converged: true,
            iterations: vec![IterRow {
                iter: 0,
                x: x0,
                fx: f0,
                delta: 0.0,
            }],
        });
    }
    if f1.is_finite() && f1.abs() <= eff_tol {
        return Ok(RootIterResult {
            method: "secant",
            root: x1,
            residual: f1.abs(),
            converged: true,
            iterations: vec![IterRow {
                iter: 0,
                x: x1,
                fx: f1,
                delta: 0.0,
            }],
        });
    }
    let mut converged = false;

    for iter in 1..=limit {
        let denom = f1 - f0;
        if !f0.is_finite() || !f1.is_finite() || denom.abs() < 1e-15 {
            return Err(NumericError::Diverged(format!(
                "zero secant denominator at iteration {iter}"
            )));
        }
        let slope = (denom / (x1 - x0)).abs();
        let x2 = x1 - f1 * (x1 - x0) / denom;
        if !x2.is_finite() {
            return Err(NumericError::Diverged("secant iterate diverged".to_owned()));
        }
        let delta = (x2 - x1).abs();
        let f2 = f(x2);
        rows.push(IterRow {
            iter,
            x: x2,
            fx: f2,
            delta,
        });
        x0 = x1;
        f0 = f1;
        x1 = x2;
        f1 = f2;
        let resid_tol = eff_tol * (1.0 + slope).max(1e3);
        if f1.is_finite() && (f1.abs() <= eff_tol || (delta <= eff_tol && f1.abs() <= resid_tol)) {
            converged = true;
            break;
        }
    }

    Ok(RootIterResult {
        method: "secant",
        root: x1,
        residual: f1.abs(),
        converged,
        iterations: rows,
    })
}

/// Fixed-point iteration `x_{k+1} = g(x_k)` solving `x = g(x)`.
pub fn fixed_point<F>(
    mut g: F,
    x0: f64,
    tol: f64,
    max_iter: usize,
) -> Result<RootIterResult, NumericError>
where
    F: FnMut(f64) -> f64,
{
    if !x0.is_finite() {
        return Err(NumericError::Domain(
            "initial guess x0 must be finite".to_owned(),
        ));
    }
    let eff_tol = tol.clamp(1e-15, 1e-1);
    let limit = max_iter.clamp(1, 500);
    let mut x = x0;
    let mut rows = Vec::with_capacity(limit.min(64));
    let mut converged = false;

    for iter in 1..=limit {
        let gx = g(x);
        if !gx.is_finite() || gx.abs() > 1e100 {
            return Err(NumericError::Diverged(format!(
                "fixed-point iteration diverged at step {iter}"
            )));
        }
        let delta = (gx - x).abs();
        rows.push(IterRow {
            iter,
            x: gx,
            fx: gx - x,
            delta,
        });
        x = gx;
        if delta <= eff_tol {
            converged = true;
            break;
        }
    }

    let residual = rows.last().map_or(0.0, |r| r.delta);
    Ok(RootIterResult {
        method: "fixed_point",
        root: x,
        residual,
        converged,
        iterations: rows,
    })
}

/// Exact rational Lagrange interpolating polynomial through points `(xs[i], ys[i])`.
///
/// Returns exact ascending monomial coefficients `[c_0, c_1, ..., c_d]` such that
/// `P(x) = c_0 + c_1*x + ... + c_d*x^d` satisfies `P(xs[i]) = ys[i]` with zero rounding error.
pub fn interp_lagrange(xs: &[Rational], ys: &[Rational]) -> Result<Vec<Rational>, NumericError> {
    if xs.is_empty() || xs.len() != ys.len() {
        return Err(NumericError::Domain(
            "Lagrange interpolation requires matching non-empty x and y vectors".to_owned(),
        ));
    }
    if xs.len() > 32 {
        return Err(NumericError::Domain(
            "Lagrange interpolation supports at most 32 nodes".to_owned(),
        ));
    }
    let n = xs.len();
    for i in 0..n {
        for j in (i + 1)..n {
            if xs[i] == xs[j] {
                return Err(NumericError::Domain(
                    "Lagrange interpolation nodes x_i must be strictly distinct".to_owned(),
                ));
            }
        }
    }

    let mut coeffs = vec![Rational::zero(); n];
    for i in 0..n {
        let mut basis = vec![Rational::from_integer(Integer::from(1u32))];
        let mut denom = Rational::from_integer(Integer::from(1u32));
        for j in 0..n {
            if i == j {
                continue;
            }
            // Multiply basis polynomial by (x - xs[j])
            let mut next = vec![Rational::zero(); basis.len() + 1];
            for (deg, c) in basis.iter().enumerate() {
                next[deg + 1] = next[deg + 1].clone() + c.clone();
                next[deg] = next[deg].clone() - c.clone() * xs[j].clone();
            }
            basis = next;
            denom = denom * (xs[i].clone() - xs[j].clone());
        }
        let scale = ys[i].checked_div(&denom).map_err(|_| {
            NumericError::Domain("zero denominator in Lagrange interpolation".to_owned())
        })?;
        for (k, b_k) in basis.into_iter().enumerate() {
            coeffs[k] = coeffs[k].clone() + b_k * scale.clone();
        }
    }
    while coeffs.len() > 1 && coeffs.last().is_some_and(Rational::is_zero) {
        coeffs.pop();
    }
    Ok(coeffs)
}

/// Composite Simpson's 1/3 numerical quadrature on `[a, b]` with `n` subintervals (rounded up to
/// an even integer `>= 2`), plus Richardson error estimate `(S_n - S_{n/2}) / 15`.
pub fn quad_simpson<F>(mut f: F, a: f64, b: f64, n: usize) -> Result<QuadResult, NumericError>
where
    F: FnMut(f64) -> f64,
{
    if !a.is_finite() || !b.is_finite() {
        return Err(NumericError::Domain(
            "quadrature bounds must be finite".to_owned(),
        ));
    }
    let m = (n.max(2) + (n.max(2) % 2)).min(200_000);
    let s_fine = simpson_raw(&mut f, a, b, m)?;
    let err_est = if m >= 4 && (m / 2) % 2 == 0 {
        let s_coarse = simpson_raw(&mut f, a, b, m / 2)?;
        (s_fine - s_coarse).abs() / 15.0
    } else {
        0.0
    };
    Ok(QuadResult {
        method: "simpson",
        value: s_fine,
        error_estimate: err_est,
        evaluations: m + 1,
    })
}

fn simpson_raw<F: FnMut(f64) -> f64>(
    f: &mut F,
    a: f64,
    b: f64,
    m: usize,
) -> Result<f64, NumericError> {
    let h = (b - a) / (m as f64);
    let mut sum = f(a) + f(b);
    for i in 1..m {
        let x = a + (i as f64) * h;
        let fx = f(x);
        if !fx.is_finite() {
            return Err(NumericError::Domain(
                "non-finite integrand in Simpson rule".to_owned(),
            ));
        }
        sum += if i % 2 == 1 { 4.0 * fx } else { 2.0 * fx };
    }
    let val = sum * (h / 3.0);
    if !val.is_finite() {
        return Err(NumericError::Domain(
            "non-finite Simpson quadrature result".to_owned(),
        ));
    }
    Ok(val)
}

/// High-order Gauss–Legendre quadrature on `[a, b]` supporting exact orders `2, 3, 4, 5, 8`.
pub fn quad_gauss<F>(mut f: F, a: f64, b: f64, order: usize) -> Result<QuadResult, NumericError>
where
    F: FnMut(f64) -> f64,
{
    if !a.is_finite() || !b.is_finite() {
        return Err(NumericError::Domain(
            "quadrature bounds must be finite".to_owned(),
        ));
    }
    let (nodes, weights): (&[f64], &[f64]) = match order {
        2 => (
            &[-0.577_350_269_189_625_7, 0.577_350_269_189_625_7],
            &[1.0, 1.0],
        ),
        3 => (
            &[-0.774_596_669_241_483_4, 0.0, 0.774_596_669_241_483_4],
            &[
                0.555_555_555_555_555_6,
                0.888_888_888_888_888_8,
                0.555_555_555_555_555_6,
            ],
        ),
        4 => (
            &[
                -0.861_136_311_594_052_6,
                -0.339_981_043_584_856_3,
                0.339_981_043_584_856_3,
                0.861_136_311_594_052_6,
            ],
            &[
                0.347_854_845_137_453_85,
                0.652_145_154_862_546_1,
                0.652_145_154_862_546_1,
                0.347_854_845_137_453_85,
            ],
        ),
        5 => (
            &[
                -0.906_179_845_938_664,
                -0.538_469_310_105_683_1,
                0.0,
                0.538_469_310_105_683_1,
                0.906_179_845_938_664,
            ],
            &[
                0.236_926_885_056_189_08,
                0.478_628_670_499_366_47,
                0.568_888_888_888_888_9,
                0.478_628_670_499_366_47,
                0.236_926_885_056_189_08,
            ],
        ),
        8 => (
            &[
                -0.960_289_856_497_536_3,
                -0.796_666_477_413_626_7,
                -0.525_532_409_916_329,
                -0.183_434_642_495_649_8,
                0.183_434_642_495_649_8,
                0.525_532_409_916_329,
                0.796_666_477_413_626_7,
                0.960_289_856_497_536_3,
            ],
            &[
                0.101_228_536_290_376_26,
                0.222_381_034_453_374_47,
                0.313_706_645_877_887_3,
                0.362_683_783_378_362,
                0.362_683_783_378_362,
                0.313_706_645_877_887_3,
                0.222_381_034_453_374_47,
                0.101_228_536_290_376_26,
            ],
        ),
        _ => {
            return Err(NumericError::Domain(format!(
                "unsupported Gauss-Legendre order {order}; supported orders are 2, 3, 4, 5, 8"
            )));
        }
    };

    let mid = f64::midpoint(a, b);
    let half = 0.5 * (b - a);
    let mut sum = 0.0;
    for (&t, &w) in nodes.iter().zip(weights.iter()) {
        let fx = f(mid + half * t);
        if !fx.is_finite() {
            return Err(NumericError::Domain(
                "non-finite integrand in Gauss-Legendre rule".to_owned(),
            ));
        }
        sum += w * fx;
    }
    let val = half * sum;
    Ok(QuadResult {
        method: "gauss_legendre",
        value: val,
        error_estimate: 0.0,
        evaluations: nodes.len(),
    })
}
