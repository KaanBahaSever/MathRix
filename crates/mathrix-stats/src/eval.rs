//! CoreIR evaluator integration for all 27 `mathrix-stats` built-in functions.

use mathrix_eval_vm::Program;
use mathrix_ir::{Arena, BuiltinFn, Constant, ExprId, Func, Node, SymbolId};
use mathrix_linalg::Matrix;
use mathrix_num::Rational;
use mathrix_rules::RewriteCtx;

use crate::{
    StatsError, binom_cdf, binom_pmf, chi2_cdf, chi2_test, corr, cov, exp_cdf, exp_pdf, is_convex,
    linreg, markov_absorbing, markov_stationary, mean, median, normal_cdf, normal_inv, normal_pdf,
    pde_heat_1d, pde_laplace_2d, pde_wave_1d, poisson_cdf, poisson_pmf, quantile, queue_mm1,
    queue_mmc, stddev, student_t_cdf, t_test, variance, z_test,
};

/// Evaluates all embedded `mathrix-stats` calls inside `expr`.
pub fn eval_stats_calls(rcx: &mut RewriteCtx<'_>, expr: ExprId) -> Result<ExprId, StatsError> {
    rcx.tick()?;
    match rcx.arena.get(expr).clone() {
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Str(_) => Ok(expr),
        Node::Add(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for &x in &xs {
                out.push(eval_stats_calls(rcx, x)?);
            }
            Ok(rcx.arena.add(out)?)
        }
        Node::Mul(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for &x in &xs {
                out.push(eval_stats_calls(rcx, x)?);
            }
            Ok(rcx.arena.mul(out)?)
        }
        Node::Pow(b, e) => {
            let nb = eval_stats_calls(rcx, b)?;
            let ne = eval_stats_calls(rcx, e)?;
            Ok(rcx.arena.pow(nb, ne)?)
        }
        Node::Rel(op, l, r) => {
            let nl = eval_stats_calls(rcx, l)?;
            let nr = eval_stats_calls(rcx, r)?;
            Ok(rcx.arena.rel(op, nl, nr)?)
        }
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut out = Vec::with_capacity(entries.len());
            for &x in &entries {
                out.push(eval_stats_calls(rcx, x)?);
            }
            Ok(rcx.arena.matrix(rows, cols, out)?)
        }
        Node::Apply(Func::Builtin(bf), args) => eval_stats_builtin(rcx, bf, &args),
        Node::Apply(f, args) => {
            let mut out = Vec::with_capacity(args.len());
            for &a in &args {
                out.push(eval_stats_calls(rcx, a)?);
            }
            Ok(rcx.arena.intern(Node::Apply(f, out.into_boxed_slice()))?)
        }
    }
}

fn eval_stats_builtin(
    rcx: &mut RewriteCtx<'_>,
    bf: BuiltinFn,
    args: &[ExprId],
) -> Result<ExprId, StatsError> {
    match bf {
        BuiltinFn::Mean if args.len() == 1 => {
            let data = extract_f64_vec(rcx.arena, args[0])?;
            f64_to_expr(rcx.arena, mean(&data)?)
        }
        BuiltinFn::Variance if args.len() == 1 => {
            let data = extract_f64_vec(rcx.arena, args[0])?;
            f64_to_expr(rcx.arena, variance(&data)?)
        }
        BuiltinFn::StdDev if args.len() == 1 => {
            let data = extract_f64_vec(rcx.arena, args[0])?;
            f64_to_expr(rcx.arena, stddev(&data)?)
        }
        BuiltinFn::Median if args.len() == 1 => {
            let data = extract_f64_vec(rcx.arena, args[0])?;
            f64_to_expr(rcx.arena, median(&data)?)
        }
        BuiltinFn::Quantile if args.len() == 2 => {
            let data = extract_f64_vec(rcx.arena, args[0])?;
            let q = extract_f64(rcx.arena, args[1])?;
            f64_to_expr(rcx.arena, quantile(&data, q)?)
        }
        BuiltinFn::Cov if args.len() == 2 => {
            let xs = extract_f64_vec(rcx.arena, args[0])?;
            let ys = extract_f64_vec(rcx.arena, args[1])?;
            f64_to_expr(rcx.arena, cov(&xs, &ys)?)
        }
        BuiltinFn::Corr if args.len() == 2 => {
            let xs = extract_f64_vec(rcx.arena, args[0])?;
            let ys = extract_f64_vec(rcx.arena, args[1])?;
            f64_to_expr(rcx.arena, corr(&xs, &ys)?)
        }
        BuiltinFn::LinReg if args.len() == 2 => {
            let xs = extract_f64_vec(rcx.arena, args[0])?;
            let ys = extract_f64_vec(rcx.arena, args[1])?;
            let res = linreg(&xs, &ys)?;
            let m = f64_to_expr(rcx.arena, res.slope)?;
            let b = f64_to_expr(rcx.arena, res.intercept)?;
            let r2 = f64_to_expr(rcx.arena, res.r_squared)?;
            Ok(rcx.arena.matrix(1, 3, vec![m, b, r2])?)
        }
        BuiltinFn::NormalPdf if (1..=3).contains(&args.len()) => {
            let x = extract_f64(rcx.arena, args[0])?;
            let mu = if args.len() >= 2 {
                extract_f64(rcx.arena, args[1])?
            } else {
                0.0
            };
            let sigma = if args.len() >= 3 {
                extract_f64(rcx.arena, args[2])?
            } else {
                1.0
            };
            f64_to_expr(rcx.arena, normal_pdf(x, mu, sigma)?)
        }
        BuiltinFn::NormalCdf if (1..=3).contains(&args.len()) => {
            let x = extract_f64(rcx.arena, args[0])?;
            let mu = if args.len() >= 2 {
                extract_f64(rcx.arena, args[1])?
            } else {
                0.0
            };
            let sigma = if args.len() >= 3 {
                extract_f64(rcx.arena, args[2])?
            } else {
                1.0
            };
            f64_to_expr(rcx.arena, normal_cdf(x, mu, sigma)?)
        }
        BuiltinFn::NormalInv if (1..=3).contains(&args.len()) => {
            let p = extract_f64(rcx.arena, args[0])?;
            let mu = if args.len() >= 2 {
                extract_f64(rcx.arena, args[1])?
            } else {
                0.0
            };
            let sigma = if args.len() >= 3 {
                extract_f64(rcx.arena, args[2])?
            } else {
                1.0
            };
            f64_to_expr(rcx.arena, normal_inv(p, mu, sigma)?)
        }
        BuiltinFn::BinomPmf if args.len() == 3 => {
            let k = extract_u64(rcx.arena, args[0])?;
            let n = extract_u64(rcx.arena, args[1])?;
            let p = extract_f64(rcx.arena, args[2])?;
            f64_to_expr(rcx.arena, binom_pmf(k, n, p)?)
        }
        BuiltinFn::BinomCdf if args.len() == 3 => {
            let k = extract_u64(rcx.arena, args[0])?;
            let n = extract_u64(rcx.arena, args[1])?;
            let p = extract_f64(rcx.arena, args[2])?;
            f64_to_expr(rcx.arena, binom_cdf(k, n, p)?)
        }
        BuiltinFn::PoissonPmf if args.len() == 2 => {
            let k = extract_u64(rcx.arena, args[0])?;
            let lam = extract_f64(rcx.arena, args[1])?;
            f64_to_expr(rcx.arena, poisson_pmf(k, lam)?)
        }
        BuiltinFn::PoissonCdf if args.len() == 2 => {
            let k = extract_u64(rcx.arena, args[0])?;
            let lam = extract_f64(rcx.arena, args[1])?;
            f64_to_expr(rcx.arena, poisson_cdf(k, lam)?)
        }
        BuiltinFn::ExpPdf if args.len() == 2 => {
            let x = extract_f64(rcx.arena, args[0])?;
            let lam = extract_f64(rcx.arena, args[1])?;
            f64_to_expr(rcx.arena, exp_pdf(x, lam)?)
        }
        BuiltinFn::ExpCdf if args.len() == 2 => {
            let x = extract_f64(rcx.arena, args[0])?;
            let lam = extract_f64(rcx.arena, args[1])?;
            f64_to_expr(rcx.arena, exp_cdf(x, lam)?)
        }
        BuiltinFn::Chi2Cdf if args.len() == 2 => {
            let x = extract_f64(rcx.arena, args[0])?;
            let df = extract_f64(rcx.arena, args[1])?;
            f64_to_expr(rcx.arena, chi2_cdf(x, df)?)
        }
        BuiltinFn::StudentTCdf if args.len() == 2 => {
            let t = extract_f64(rcx.arena, args[0])?;
            let df = extract_f64(rcx.arena, args[1])?;
            f64_to_expr(rcx.arena, student_t_cdf(t, df)?)
        }
        BuiltinFn::ZTest if args.len() == 4 => {
            let sm = extract_f64(rcx.arena, args[0])?;
            let mu0 = extract_f64(rcx.arena, args[1])?;
            let sig = extract_f64(rcx.arena, args[2])?;
            let n = extract_f64(rcx.arena, args[3])?;
            let (z, p) = z_test(sm, mu0, sig, n)?;
            let ze = f64_to_expr(rcx.arena, z)?;
            let pe = f64_to_expr(rcx.arena, p)?;
            Ok(rcx.arena.matrix(1, 2, vec![ze, pe])?)
        }
        BuiltinFn::TTest if args.len() == 2 => {
            let data = extract_f64_vec(rcx.arena, args[0])?;
            let mu0 = extract_f64(rcx.arena, args[1])?;
            let (t, df, p) = t_test(&data, mu0)?;
            let te = f64_to_expr(rcx.arena, t)?;
            let dfe = f64_to_expr(rcx.arena, df)?;
            let pe = f64_to_expr(rcx.arena, p)?;
            Ok(rcx.arena.matrix(1, 3, vec![te, dfe, pe])?)
        }
        BuiltinFn::Chi2Test if args.len() == 2 => {
            let obs = extract_f64_vec(rcx.arena, args[0])?;
            let exp = extract_f64_vec(rcx.arena, args[1])?;
            let (stat, df, p) = chi2_test(&obs, &exp)?;
            let se = f64_to_expr(rcx.arena, stat)?;
            let dfe = f64_to_expr(rcx.arena, df)?;
            let pe = f64_to_expr(rcx.arena, p)?;
            Ok(rcx.arena.matrix(1, 3, vec![se, dfe, pe])?)
        }
        BuiltinFn::MarkovStationary if args.len() == 1 => {
            let p = extract_exact_matrix(rcx.arena, args[0])?;
            let pi = markov_stationary(&p)?;
            let mut entries = Vec::with_capacity(pi.len());
            for q in pi {
                entries.push(rcx.arena.rat(q)?);
            }
            let c = u16::try_from(entries.len())
                .map_err(|_| StatsError::Domain("vector too large".to_owned()))?;
            Ok(rcx.arena.matrix(1, c, entries)?)
        }
        BuiltinFn::MarkovAbsorbing if args.len() == 1 => {
            let p = extract_exact_matrix(rcx.arena, args[0])?;
            let res = markov_absorbing(&p)?;
            let n_expr = exact_matrix_to_expr(rcx.arena, &res.fundamental_n)?;
            let b_expr = exact_matrix_to_expr(rcx.arena, &res.absorption_b)?;
            Ok(rcx
                .arena
                .apply_builtin(BuiltinFn::List, vec![n_expr, b_expr])?)
        }
        BuiltinFn::QueueMm1 if args.len() == 2 => {
            let lam = extract_rational(rcx.arena, args[0])?;
            let mu = extract_rational(rcx.arena, args[1])?;
            let q = queue_mm1(&lam, &mu)?;
            let entries = vec![
                rcx.arena.rat(q.rho)?,
                rcx.arena.rat(q.l)?,
                rcx.arena.rat(q.lq)?,
                rcx.arena.rat(q.w)?,
                rcx.arena.rat(q.wq)?,
            ];
            Ok(rcx.arena.matrix(1, 5, entries)?)
        }
        BuiltinFn::QueueMmc if args.len() == 3 => {
            let lam = extract_rational(rcx.arena, args[0])?;
            let mu = extract_rational(rcx.arena, args[1])?;
            let c = extract_u64(rcx.arena, args[2])? as usize;
            let q = queue_mmc(&lam, &mu, c)?;
            let entries = vec![
                rcx.arena.rat(q.rho)?,
                rcx.arena.rat(q.p0)?,
                rcx.arena.rat(q.p_wait)?,
                rcx.arena.rat(q.l)?,
                rcx.arena.rat(q.lq)?,
                rcx.arena.rat(q.w)?,
                rcx.arena.rat(q.wq)?,
            ];
            Ok(rcx.arena.matrix(1, 7, entries)?)
        }
        BuiltinFn::IsConvex if args.len() == 2 => {
            let vars = extract_vars(rcx.arena, args[1])?;
            let verdict = is_convex(rcx, args[0], &vars)?;
            Ok(rcx.arena.str_lit(verdict.summary())?)
        }
        BuiltinFn::PdeHeat1D if args.len() == 7 => {
            let alpha = extract_f64(rcx.arena, args[0])?;
            let length = extract_f64(rcx.arena, args[1])?;
            let nx = extract_u64(rcx.arena, args[2])? as usize;
            let dt = extract_f64(rcx.arena, args[3])?;
            let steps = extract_u64(rcx.arena, args[4])? as usize;
            let Node::Symbol(var_sym) = *rcx.arena.get(args[6]) else {
                return Err(StatsError::Domain(
                    "pde_heat_1d 7th argument must be a variable symbol".to_owned(),
                ));
            };
            let prog = Program::compile(rcx.arena, rcx.syms, args[5], &[var_sym])
                .map_err(|e| StatsError::Domain(format!("pde_heat_1d IC compile error: {e}")))?;
            let res = pde_heat_1d(alpha, length, nx, dt, steps, |x| {
                let mut out = [0.0_f64; 1];
                prog.eval_batch_1d(&[x], &mut out);
                out[0]
            })?;
            let mid = f64_to_expr(rcx.arena, res.midpoint_value)?;
            let max_v = f64_to_expr(rcx.arena, res.max_abs)?;
            let cfl = f64_to_expr(rcx.arena, res.cfl)?;
            Ok(rcx.arena.matrix(1, 3, vec![mid, max_v, cfl])?)
        }
        BuiltinFn::PdeWave1D if args.len() == 7 => {
            let c = extract_f64(rcx.arena, args[0])?;
            let length = extract_f64(rcx.arena, args[1])?;
            let nx = extract_u64(rcx.arena, args[2])? as usize;
            let dt = extract_f64(rcx.arena, args[3])?;
            let steps = extract_u64(rcx.arena, args[4])? as usize;
            let Node::Symbol(var_sym) = *rcx.arena.get(args[6]) else {
                return Err(StatsError::Domain(
                    "pde_wave_1d 7th argument must be a variable symbol".to_owned(),
                ));
            };
            let prog = Program::compile(rcx.arena, rcx.syms, args[5], &[var_sym])
                .map_err(|e| StatsError::Domain(format!("pde_wave_1d IC compile error: {e}")))?;
            let res = pde_wave_1d(c, length, nx, dt, steps, |x| {
                let mut out = [0.0_f64; 1];
                prog.eval_batch_1d(&[x], &mut out);
                out[0]
            })?;
            let mid = f64_to_expr(rcx.arena, res.midpoint_value)?;
            let max_v = f64_to_expr(rcx.arena, res.max_abs)?;
            let cfl = f64_to_expr(rcx.arena, res.cfl)?;
            Ok(rcx.arena.matrix(1, 3, vec![mid, max_v, cfl])?)
        }
        BuiltinFn::PdeLaplace2D if args.len() == 6 || args.len() == 7 => {
            let nx = extract_u64(rcx.arena, args[0])? as usize;
            let ny = extract_u64(rcx.arena, args[1])? as usize;
            let top = extract_f64(rcx.arena, args[2])?;
            let bottom = extract_f64(rcx.arena, args[3])?;
            let left = extract_f64(rcx.arena, args[4])?;
            let right = extract_f64(rcx.arena, args[5])?;
            let max_iter = if args.len() == 7 {
                extract_u64(rcx.arena, args[6])? as usize
            } else {
                5000
            };
            let res = pde_laplace_2d(nx, ny, top, bottom, left, right, max_iter)?;
            let center = f64_to_expr(rcx.arena, res.center_value)?;
            let iters = rcx.arena.int(res.iterations as i64)?;
            let resid = f64_to_expr(rcx.arena, res.max_residual)?;
            Ok(rcx.arena.matrix(1, 3, vec![center, iters, resid])?)
        }
        _ => {
            let mut out = Vec::with_capacity(args.len());
            for &a in args {
                out.push(eval_stats_calls(rcx, a)?);
            }
            Ok(rcx
                .arena
                .intern(Node::Apply(Func::Builtin(bf), out.into_boxed_slice()))?)
        }
    }
}

fn extract_vars(arena: &Arena, id: ExprId) -> Result<Vec<SymbolId>, StatsError> {
    match arena.get(id) {
        Node::Symbol(s) => Ok(vec![*s]),
        Node::Matrix {
            rows: 1, entries, ..
        } => {
            let mut out = Vec::with_capacity(entries.len());
            for &e in entries {
                if let Node::Symbol(s) = arena.get(e) {
                    out.push(*s);
                } else {
                    return Err(StatsError::Domain(
                        "is_convex variable list must contain only symbols".to_owned(),
                    ));
                }
            }
            Ok(out)
        }
        _ => Err(StatsError::Domain(
            "is_convex second argument must be a variable symbol or vector [x, y]".to_owned(),
        )),
    }
}

fn extract_f64(arena: &Arena, id: ExprId) -> Result<f64, StatsError> {
    match arena.get(id) {
        Node::Integer(i) => i
            .to_i64()
            .map(|v| v as f64)
            .or_else(|| i.to_string().parse::<f64>().ok())
            .ok_or_else(|| StatsError::Domain("integer out of f64 range".to_owned())),
        Node::Rational(r) => {
            let n: f64 = r
                .numer()
                .to_string()
                .parse()
                .map_err(|_| StatsError::Domain("rational out of f64 range".to_owned()))?;
            let d: f64 = r
                .denom()
                .to_string()
                .parse()
                .map_err(|_| StatsError::Domain("rational out of f64 range".to_owned()))?;
            Ok(n / d)
        }
        Node::Constant(Constant::Pi) => Ok(std::f64::consts::PI),
        Node::Constant(Constant::E) => Ok(std::f64::consts::E),
        Node::Add(xs) => {
            let mut s = 0.0;
            for &x in xs {
                s += extract_f64(arena, x)?;
            }
            Ok(s)
        }
        Node::Mul(xs) => {
            let mut p = 1.0;
            for &x in xs {
                p *= extract_f64(arena, x)?;
            }
            Ok(p)
        }
        Node::Pow(b, e) => Ok(extract_f64(arena, *b)?.powf(extract_f64(arena, *e)?)),
        _ => Err(StatsError::Domain(
            "expected numeric constant argument".to_owned(),
        )),
    }
}

fn extract_u64(arena: &Arena, id: ExprId) -> Result<u64, StatsError> {
    match arena.get(id) {
        Node::Integer(i) => i
            .to_i64()
            .and_then(|v| u64::try_from(v).ok())
            .ok_or_else(|| StatsError::Domain("expected non-negative integer".to_owned())),
        _ => Err(StatsError::Domain(
            "expected non-negative integer argument".to_owned(),
        )),
    }
}

fn extract_rational(arena: &Arena, id: ExprId) -> Result<Rational, StatsError> {
    match arena.get(id) {
        Node::Integer(i) => Ok(Rational::from_integer(i.clone())),
        Node::Rational(r) => Ok(r.clone()),
        Node::Add(xs) => {
            let mut s = Rational::zero();
            for &x in xs {
                s = s + extract_rational(arena, x)?;
            }
            Ok(s)
        }
        Node::Mul(xs) => {
            let mut p = Rational::one();
            for &x in xs {
                p = p * extract_rational(arena, x)?;
            }
            Ok(p)
        }
        _ => Err(StatsError::Domain(
            "expected exact rational argument".to_owned(),
        )),
    }
}

fn extract_f64_vec(arena: &Arena, id: ExprId) -> Result<Vec<f64>, StatsError> {
    match arena.get(id) {
        Node::Matrix {
            rows: 1, entries, ..
        } => {
            let mut out = Vec::with_capacity(entries.len());
            for &e in entries {
                out.push(extract_f64(arena, e)?);
            }
            Ok(out)
        }
        Node::Apply(Func::Builtin(BuiltinFn::List), args) => {
            let mut out = Vec::with_capacity(args.len());
            for &e in args {
                out.push(extract_f64(arena, e)?);
            }
            Ok(out)
        }
        _ => Err(StatsError::Domain(
            "expected numeric data vector `[x1, x2, ...]`".to_owned(),
        )),
    }
}

fn extract_exact_matrix(arena: &Arena, id: ExprId) -> Result<Matrix<Rational>, StatsError> {
    match arena.get(id) {
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut vals = Vec::with_capacity(entries.len());
            for &e in entries {
                vals.push(extract_rational(arena, e)?);
            }
            Matrix::from_vec(usize::from(*rows), usize::from(*cols), vals)
                .map_err(|e| StatsError::Domain(e.to_string()))
        }
        _ => Err(StatsError::Domain(
            "expected exact rational matrix `[[...], ...]`".to_owned(),
        )),
    }
}

fn exact_matrix_to_expr(arena: &mut Arena, mat: &Matrix<Rational>) -> Result<ExprId, StatsError> {
    let r =
        u16::try_from(mat.rows()).map_err(|_| StatsError::Domain("matrix too large".to_owned()))?;
    let c =
        u16::try_from(mat.cols()).map_err(|_| StatsError::Domain("matrix too large".to_owned()))?;
    let mut entries = Vec::with_capacity(mat.as_slice().len());
    for q in mat.as_slice() {
        entries.push(arena.rat(q.clone())?);
    }
    Ok(arena.matrix(r, c, entries)?)
}

fn f64_to_expr(arena: &mut Arena, v: f64) -> Result<ExprId, StatsError> {
    if !v.is_finite() {
        return Err(StatsError::Domain(
            "non-finite statistical result".to_owned(),
        ));
    }
    if v == 0.0 {
        return Ok(arena.int(0i64)?);
    }
    if v.abs() >= 1e-10 && (v - v.round()).abs() < 1e-10 && v.abs() < 1e15 {
        return Ok(arena.int(v.round() as i64)?);
    }
    // Preserve small non-zero probabilities (e.g. `normal_pdf(10, 0, 1) ≈ 7.69e-23`) cleanly
    // in exact scientific rational form without rounding them to 0!
    let s = if v.abs() < 1e-4 || v.abs() >= 1e12 {
        format!("{v:.10e}")
    } else {
        format!("{v:.10}")
    };
    let rat = Rational::from_decimal_str(&s)
        .map_err(|_| StatsError::Domain("failed encoding statistical value".to_owned()))?;
    Ok(arena.rat(rat)?)
}
