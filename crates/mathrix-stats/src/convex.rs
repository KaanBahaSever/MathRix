//! Symbolic & numerical convexity analysis (`is_convex`):
//! - 1D: exact `f''(x) >= 0` analysis with concrete counterexample point when `f''(x_0) < 0`.
//! - N-D: exact symbolic Hessian `H_ij = ∂²f/(∂x_i ∂x_j)` + Sylvester / Cholesky / eigenvalue
//!   PSD verification with concrete counterexample point when non-convex.

use mathrix_calculus::{diff, diff_nth};
use mathrix_ir::{Arena, Constant, ExprId, Node, SymbolId};
use mathrix_linalg::{Matrix, eig_numeric};
use mathrix_num::{Ball, Precision, Rational};
use mathrix_rules::RewriteCtx;
use mathrix_simplify::{SimplifyGoal, eval_ball_in_domain, simplify};
use rustc_hash::FxHashMap;

use crate::StatsError;

/// Three-valued convexity verdict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConvexVerdict {
    Convex { certificate: String },
    NonConvex { counterexample: String },
    Unknown { reason: String },
}

impl ConvexVerdict {
    pub fn summary(&self) -> String {
        match self {
            Self::Convex { certificate } => format!("convex ({certificate})"),
            Self::NonConvex { counterexample } => {
                format!("non-convex: counterexample {counterexample}")
            }
            Self::Unknown { reason } => format!("unknown ({reason})"),
        }
    }
}

const SAMPLE_COORDS: &[f64] = &[0.0, -1.0, 1.0, -2.0, 2.0, 0.5, -0.5, 3.0, -3.0, 5.0, -5.0];

/// Checks convexity of `expr` with respect to `vars` (`1` variable or `n`-variable vector).
pub fn is_convex(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    vars: &[SymbolId],
) -> Result<ConvexVerdict, StatsError> {
    if vars.is_empty() {
        return Err(StatsError::Domain(
            "is_convex requires at least one variable".to_owned(),
        ));
    }
    if vars.len() == 1 {
        return check_convex_1d(rcx, expr, vars[0]);
    }
    check_convex_nd(rcx, expr, vars)
}

fn check_convex_1d(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
) -> Result<ConvexVerdict, StatsError> {
    let d2_raw = diff_nth(rcx, expr, var, 2)?;
    let d2 = simplify(rcx, d2_raw, SimplifyGoal::Expand)?;
    let var_name = rcx.syms.name(var).to_owned();

    // 1. Constant `f''(x)` (exact rational check first, then float constant).
    if let Some(c_rat) = extract_const_rational(rcx.arena, d2) {
        return if c_rat.is_negative() {
            Ok(ConvexVerdict::NonConvex {
                counterexample: format!("{var_name} = 0 (f''(0) = {c_rat} < 0)"),
            })
        } else {
            Ok(ConvexVerdict::Convex {
                certificate: format!("f''({var_name}) = {c_rat} >= 0 everywhere"),
            })
        };
    }
    if let Some(c) = extract_const_f64(rcx.arena, d2)
        && c.is_finite()
    {
        return if c >= 0.0 {
            Ok(ConvexVerdict::Convex {
                certificate: format!("f''({var_name}) = {c} >= 0 everywhere"),
            })
        } else {
            Ok(ConvexVerdict::NonConvex {
                counterexample: format!("{var_name} = 0 (f''(0) = {c} < 0)"),
            })
        };
    }

    // 2. Symbolic guaranteed non-negativity of `f''(x)`.
    if is_obviously_nonneg_1d(rcx.arena, d2) {
        return Ok(ConvexVerdict::Convex {
            certificate: format!("f''({var_name}) is a non-negative sum of convex/even/exp terms"),
        });
    }

    // 3. Exact univariate polynomial check for `f''(x)`.
    if let Some(poly) = extract_poly_1d(rcx.arena, d2, var) {
        if let Some(verdict) = check_poly_nonneg_1d(&var_name, &poly) {
            return Ok(verdict);
        }
    }

    // 4. Deterministic rational probe for negative curvature `f''(x_0) < 0`.
    let prec = Precision::clamped(128);
    for &x0 in SAMPLE_COORDS {
        let Ok(x_rat) = Rational::from_decimal_str(&format!("{x0:.6}")) else {
            continue;
        };
        let mut env = FxHashMap::default();
        env.insert(var, Ball::from_rational(&x_rat, prec));
        if let Some(b) = eval_ball_in_domain(rcx.arena, d2, &env, prec, rcx.ctx.domain)
            && b.is_strictly_negative()
        {
            let val_s = b
                .to_decimal(8)
                .map_or_else(|| "< 0".to_owned(), |d| d.to_canonical_string());
            return Ok(ConvexVerdict::NonConvex {
                counterexample: format!("{var_name} = {x0} (f''({x0}) ≈ {val_s} < 0)"),
            });
        }
    }

    Ok(ConvexVerdict::Unknown {
        reason:
            "could not prove global non-negativity of f''(x) or find a negative curvature point"
                .to_owned(),
    })
}

fn check_convex_nd(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    vars: &[SymbolId],
) -> Result<ConvexVerdict, StatsError> {
    let n = vars.len();
    let mut grad = Vec::with_capacity(n);
    for &v in vars {
        grad.push(diff(rcx, expr, v)?);
    }
    let mut hess = vec![vec![expr; n]; n];
    let mut all_const_rat = true;
    let mut all_const_f64 = true;
    let mut rat_h = vec![vec![Rational::zero(); n]; n];
    let mut const_h = vec![0.0_f64; n * n];
    for i in 0..n {
        for j in i..n {
            let hij_raw = diff(rcx, grad[i], vars[j])?;
            let hij = simplify(rcx, hij_raw, SimplifyGoal::Expand)?;
            hess[i][j] = hij;
            hess[j][i] = hij;
            if let Some(r) = extract_const_rational(rcx.arena, hij) {
                rat_h[i][j] = r.clone();
                rat_h[j][i] = r;
            } else {
                all_const_rat = false;
            }
            if let Some(v) = extract_const_f64(rcx.arena, hij)
                && v.is_finite()
            {
                const_h[i * n + j] = v;
                const_h[j * n + i] = v;
            } else {
                all_const_f64 = false;
            }
        }
    }

    // Case 1a: Exact rational constant symmetric Hessian (exact Sylvester/Schur congruence over ℚ —
    // ZERO floating-point tolerance, catches arbitrarily small negative eigenvalues like `-10^-12`!).
    if all_const_rat {
        return match exact_symmetric_psd(&rat_h) {
            Ok(()) => Ok(ConvexVerdict::Convex {
                certificate: "constant exact rational symmetric Hessian is PSD".to_owned(),
            }),
            Err(reason) => Ok(ConvexVerdict::NonConvex {
                counterexample: format!("Hessian is not PSD ({reason})"),
            }),
        };
    }

    // Case 1b: Non-rational constant symmetric Hessian (e.g. involving π or e): guard NaN strictly
    // and never use a negative tolerance to falsely certify convexity!
    if all_const_f64 {
        let h_mat =
            Matrix::from_vec(n, n, const_h).map_err(|e| StatsError::Domain(e.to_string()))?;
        let eigs = eig_numeric(&h_mat)
            .map_err(|e| StatsError::Domain(format!("Hessian eigenvalue failure: {e}")))?;
        if eigs
            .iter()
            .any(|&(re, im)| !re.is_finite() || !im.is_finite())
        {
            return Ok(ConvexVerdict::Unknown {
                reason: "constant Hessian produced non-finite eigenvalues".to_owned(),
            });
        }
        let min_eig = eigs.iter().map(|&(re, _)| re).fold(f64::INFINITY, f64::min);
        if min_eig > 1e-12 {
            return Ok(ConvexVerdict::Convex {
                certificate: format!(
                    "constant symmetric Hessian is strictly PD (min eigenvalue ≈ {min_eig:.6})"
                ),
            });
        }
        if min_eig < -1e-12 {
            return Ok(ConvexVerdict::NonConvex {
                counterexample: format!(
                    "Hessian has negative eigenvalue λ_min ≈ {min_eig:.6} < 0 at origin"
                ),
            });
        }
        return Ok(ConvexVerdict::Unknown {
            reason: format!(
                "non-rational constant Hessian eigenvalue λ_min ≈ {min_eig:.3e} is within numerical uncertainty of 0"
            ),
        });
    }

    // Case 2: Separable diagonal Hessian (`H_ij == 0` for `i != j`) with every diagonal `H_ii >= 0`.
    let is_diagonal = (0..n).all(|i| {
        (0..n)
            .all(|j| i == j || matches!(rcx.arena.get(hess[i][j]), Node::Integer(z) if z.is_zero()))
    });
    if is_diagonal {
        let mut all_proven = true;
        for (i, row) in hess.iter().enumerate() {
            if !is_obviously_nonneg_1d(rcx.arena, row[i]) {
                all_proven = false;
                break;
            }
        }
        if all_proven {
            return Ok(ConvexVerdict::Convex {
                certificate: "diagonal Hessian has non-negative entries everywhere".to_owned(),
            });
        }
    }

    // Case 3: Probe sample points in `ℝ^n` and test Hessian eigenvalues for `λ_min < 0`.
    let prec = Precision::clamped(128);
    let probe_pts: &[f64] = &[0.0, 1.0, -1.0, 2.0, -2.0, 0.5, -0.5];
    for (p_idx, &base_v) in probe_pts.iter().enumerate() {
        let mut env = FxHashMap::default();
        let mut coords = Vec::with_capacity(n);
        for (vi, &v) in vars.iter().enumerate() {
            let val = if p_idx == 0 {
                0.0
            } else {
                probe_pts[(p_idx + vi * 2) % probe_pts.len()] + (vi as f64) * 0.25 * base_v.signum()
            };
            let Ok(v_rat) = Rational::from_decimal_str(&format!("{val:.6}")) else {
                continue;
            };
            env.insert(v, Ball::from_rational(&v_rat, prec));
            coords.push(val);
        }
        let mut h_num = vec![0.0_f64; n * n];
        let mut valid = true;
        'outer: for i in 0..n {
            for j in i..n {
                if let Some(b) =
                    eval_ball_in_domain(rcx.arena, hess[i][j], &env, prec, rcx.ctx.domain)
                    && b.is_finite()
                    && let Some(v) = b
                        .to_decimal(14)
                        .and_then(|d| d.to_canonical_string().parse::<f64>().ok())
                {
                    h_num[i * n + j] = v;
                    h_num[j * n + i] = v;
                } else {
                    valid = false;
                    break 'outer;
                }
            }
        }
        if valid
            && let Ok(h_mat) = Matrix::from_vec(n, n, h_num)
            && let Ok(eigs) = eig_numeric(&h_mat)
        {
            let min_eig = eigs.iter().map(|&(re, _)| re).fold(f64::INFINITY, f64::min);
            if min_eig < -1e-7 {
                let pt_str = vars
                    .iter()
                    .zip(coords.iter())
                    .map(|(&s, &c)| format!("{} = {c:.3}", rcx.syms.name(s)))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Ok(ConvexVerdict::NonConvex {
                    counterexample: format!("({pt_str}) has Hessian λ_min ≈ {min_eig:.6} < 0"),
                });
            }
        }
    }

    Ok(ConvexVerdict::Unknown {
        reason: "could not symbolically prove global Hessian PSD or locate a non-convex point"
            .to_owned(),
    })
}

fn is_obviously_nonneg_1d(arena: &Arena, id: ExprId) -> bool {
    match arena.get(id) {
        Node::Integer(i) => !i.is_negative(),
        Node::Rational(r) => !r.is_negative(),
        Node::Constant(Constant::Pi | Constant::E | Constant::EulerGamma) => true,
        Node::Add(xs) | Node::Mul(xs) => xs.iter().all(|&x| is_obviously_nonneg_1d(arena, x)),
        Node::Pow(base, exp) => {
            if let Node::Integer(k) = arena.get(*exp)
                && let Some(kv) = k.to_i64()
                && kv % 2 == 0
                && kv >= 0
            {
                return true;
            }
            is_obviously_nonneg_1d(arena, *base)
        }
        Node::Apply(mathrix_ir::Func::Builtin(bf), _) => {
            matches!(
                bf,
                mathrix_ir::BuiltinFn::Exp
                    | mathrix_ir::BuiltinFn::Cosh
                    | mathrix_ir::BuiltinFn::Abs
            )
        }
        _ => false,
    }
}

fn extract_const_rational(arena: &Arena, id: ExprId) -> Option<Rational> {
    match arena.get(id) {
        Node::Integer(i) => Some(Rational::from_integer(i.clone())),
        Node::Rational(r) => Some(r.clone()),
        Node::Add(xs) => {
            let mut s = Rational::zero();
            for &x in xs {
                s = s + extract_const_rational(arena, x)?;
            }
            Some(s)
        }
        Node::Mul(xs) => {
            let mut p = Rational::one();
            for &x in xs {
                p = p * extract_const_rational(arena, x)?;
            }
            Some(p)
        }
        Node::Pow(b, e) => {
            let base = extract_const_rational(arena, *b)?;
            let Node::Integer(k) = arena.get(*e) else {
                return None;
            };
            let exp = i32::try_from(k.to_i64()?).ok()?;
            if exp.abs() > 64 {
                return None;
            }
            base.pow_i32(exp).ok()
        }
        _ => None,
    }
}

/// Exact rational symmetric PSD decision via pivoted Schur-complement congruence over `ℚ`.
///
/// Zero floating-point error: returns `Ok(())` iff `x^T H x >= 0` for ALL `x ∈ ℝ^n`.
fn exact_symmetric_psd(h: &[Vec<Rational>]) -> Result<(), String> {
    let n = h.len();
    let mut m: Vec<Vec<Rational>> = h.to_vec();
    for k in 0..n {
        for (i, row) in m.iter().enumerate().skip(k) {
            if row[i].is_negative() {
                return Err(format!("negative diagonal Schur pivot {}", row[i]));
            }
        }
        if let Some(p) = (k..n).find(|&i| m[i][i].is_positive()) {
            if p != k {
                m.swap(k, p);
                for row in &mut m {
                    row.swap(k, p);
                }
            }
            let piv = m[k][k].clone();
            for i in (k + 1)..n {
                let mik = m[i][k].clone();
                if mik.is_zero() {
                    continue;
                }
                let Ok(ratio) = mik.checked_div(&piv) else {
                    return Err("zero Schur pivot".to_owned());
                };
                for j in (k + 1)..n {
                    let delta = ratio.clone() * m[k][j].clone();
                    m[i][j] = m[i][j].clone() - delta;
                }
            }
        } else {
            // All remaining diagonal entries are 0; any nonzero off-diagonal makes H indefinite!
            for (i, row) in m.iter().enumerate().skip(k) {
                for (j, entry) in row.iter().enumerate().skip(i + 1) {
                    if !entry.is_zero() {
                        return Err(format!(
                            "indefinite zero-diagonal coupling H[{i},{j}] = {entry}"
                        ));
                    }
                }
            }
            break;
        }
    }
    Ok(())
}

fn extract_const_f64(arena: &Arena, id: ExprId) -> Option<f64> {
    match arena.get(id) {
        Node::Integer(i) => i.to_i64().map(|v| v as f64),
        Node::Rational(r) => {
            let n: f64 = r.numer().to_string().parse().ok()?;
            let d: f64 = r.denom().to_string().parse().ok()?;
            Some(n / d)
        }
        Node::Constant(Constant::Pi) => Some(std::f64::consts::PI),
        Node::Constant(Constant::E) => Some(std::f64::consts::E),
        Node::Add(xs) => {
            let mut s = 0.0;
            for &x in xs {
                s += extract_const_f64(arena, x)?;
            }
            Some(s)
        }
        Node::Mul(xs) => {
            let mut p = 1.0;
            for &x in xs {
                p *= extract_const_f64(arena, x)?;
            }
            Some(p)
        }
        Node::Pow(b, e) => Some(extract_const_f64(arena, *b)?.powf(extract_const_f64(arena, *e)?)),
        _ => None,
    }
}

fn extract_poly_1d(arena: &Arena, id: ExprId, var: SymbolId) -> Option<Vec<Rational>> {
    match arena.get(id) {
        Node::Integer(i) => Some(vec![Rational::from_integer(i.clone())]),
        Node::Rational(r) => Some(vec![r.clone()]),
        Node::Symbol(s) if *s == var => Some(vec![Rational::zero(), Rational::one()]),
        Node::Add(xs) => {
            let mut acc = vec![Rational::zero()];
            for &x in xs {
                let p = extract_poly_1d(arena, x, var)?;
                if p.len() > acc.len() {
                    acc.resize(p.len(), Rational::zero());
                }
                for (i, c) in p.into_iter().enumerate() {
                    acc[i] = acc[i].clone() + c;
                }
            }
            Some(acc)
        }
        Node::Mul(xs) => {
            let mut acc = vec![Rational::one()];
            for &x in xs {
                let p = extract_poly_1d(arena, x, var)?;
                let mut next = vec![Rational::zero(); acc.len() + p.len() - 1];
                for (i, a) in acc.iter().enumerate() {
                    for (j, b) in p.iter().enumerate() {
                        next[i + j] = next[i + j].clone() + a.clone() * b.clone();
                    }
                }
                acc = next;
            }
            Some(acc)
        }
        Node::Pow(b, e) => {
            let Node::Integer(k) = arena.get(*e) else {
                return None;
            };
            let exp = k.to_u32()?;
            if exp > 12 {
                return None;
            }
            let base = extract_poly_1d(arena, *b, var)?;
            let mut acc = vec![Rational::one()];
            for _ in 0..exp {
                let mut next = vec![Rational::zero(); acc.len() + base.len() - 1];
                for (i, a) in acc.iter().enumerate() {
                    for (j, bv) in base.iter().enumerate() {
                        next[i + j] = next[i + j].clone() + a.clone() * bv.clone();
                    }
                }
                acc = next;
            }
            Some(acc)
        }
        _ => None,
    }
}

fn check_poly_nonneg_1d(var_name: &str, coeffs: &[Rational]) -> Option<ConvexVerdict> {
    let mut deg = coeffs.len();
    while deg > 0 && coeffs[deg - 1].is_zero() {
        deg -= 1;
    }
    if deg == 0 {
        return Some(ConvexVerdict::Convex {
            certificate: "f''(x) = 0 (affine function)".to_owned(),
        });
    }
    let d = deg - 1;
    if d == 0 {
        return Some(if coeffs[0].is_negative() {
            ConvexVerdict::NonConvex {
                counterexample: format!("{var_name} = 0 (f''(0) = {} < 0)", coeffs[0]),
            }
        } else {
            ConvexVerdict::Convex {
                certificate: format!("f''({var_name}) = {} >= 0", coeffs[0]),
            }
        });
    }
    // Odd-degree polynomial `f''(x)` is unbounded below -> always NonConvex with concrete witness!
    if d % 2 == 1 {
        let dir = if coeffs[d].is_positive() { -1i64 } else { 1i64 };
        let mut mag = 1i64;
        for _ in 0..40 {
            let x = Rational::from(dir * mag);
            let val = eval_poly_rat(coeffs, &x);
            if val.is_negative() {
                return Some(ConvexVerdict::NonConvex {
                    counterexample: format!("{var_name} = {x} (f''({x}) = {val} < 0)"),
                });
            }
            mag = mag.saturating_mul(2);
        }
    }
    // Even-degree polynomial with negative leading coefficient -> always NonConvex!
    if d % 2 == 0 && coeffs[d].is_negative() {
        let mut mag = 0i64;
        for _ in 0..40 {
            for sign in [-1i64, 1i64] {
                let x = Rational::from(sign * mag);
                let val = eval_poly_rat(coeffs, &x);
                if val.is_negative() {
                    return Some(ConvexVerdict::NonConvex {
                        counterexample: format!("{var_name} = {x} (f''({x}) = {val} < 0)"),
                    });
                }
            }
            mag = if mag == 0 { 1 } else { mag.saturating_mul(2) };
        }
    }
    if d == 2 {
        let c = &coeffs[0];
        let b = &coeffs[1];
        let a = &coeffs[2];
        let disc = b.clone() * b.clone() - Rational::from(4i64) * a.clone() * c.clone();
        if a.is_positive() && !disc.is_positive() {
            return Some(ConvexVerdict::Convex {
                certificate: format!(
                    "quadratic f''({var_name}) has a = {a} > 0 and Δ = {disc} <= 0"
                ),
            });
        }
        if a.is_positive() {
            let xv = (-b.clone())
                .checked_div(&(Rational::from(2i64) * a.clone()))
                .unwrap_or_else(|_| Rational::zero());
            return Some(ConvexVerdict::NonConvex {
                counterexample: format!("{var_name} = {xv} (f''({xv}) < 0)"),
            });
        }
    }
    None
}

fn eval_poly_rat(coeffs: &[Rational], x: &Rational) -> Rational {
    let mut acc = Rational::zero();
    for c in coeffs.iter().rev() {
        acc = acc * x.clone() + c.clone();
    }
    acc
}
