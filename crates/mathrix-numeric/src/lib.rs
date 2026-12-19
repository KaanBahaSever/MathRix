#![forbid(unsafe_code)]

//! Numerical analysis, exact rational `ℚ` Linear/Integer Programming, and financial mathematics
//! for MathRix (`GPL-3.0-or-later`).
//!
//! Supported families:
//! - **Root finding & fixed point:** [`root_bisect`], [`root_newton`], [`root_secant`],
//!   [`fixed_point`] (all returning full per-iteration convergence tables).
//! - **Interpolation & quadrature:** exact rational [`interp_lagrange`], [`quad_simpson`],
//!   [`quad_gauss`].
//! - **Exact `ℚ` LP & ILP:** 2-Phase Rational Simplex [`lp_solve`] with dual shadow prices +
//!   Branch-and-Bound [`ilp_solve`] + 2D polytope vertex extraction [`lp_polytope_2d`].
//! - **Financial math:** [`npv`], [`irr`], [`amortize`], [`black_scholes`] (with analytical
//!   `Δ, Γ, Θ, Vega, ρ`).

pub mod analysis;
pub mod finance;
pub mod lp;

pub use analysis::{
    IterRow, QuadResult, RootIterResult, fixed_point, interp_lagrange, quad_gauss, quad_simpson,
    root_bisect, root_newton, root_secant,
};
pub use finance::{
    AmortizationRow, AmortizationSchedule, BlackScholesResult, amortize, black_scholes, irr,
    norm_cdf, npv,
};
pub use lp::{
    ConstraintSense, LpSolution, LpStatus, ilp_solve, lp_polytope_2d, lp_solve, lp_solve_general,
};
use mathrix_calculus::diff;
use mathrix_eval_vm::Program;
use mathrix_ir::{Arena, BuiltinFn, ExprId, Func, Node, SymbolTable};
use mathrix_num::{Integer, Rational};
use mathrix_rules::RewriteCtx;
use mathrix_simplify::eval_ball;
use thiserror::Error;

/// Errors returned by `mathrix-numeric` solvers.
#[derive(Clone, Debug, PartialEq, Error)]
pub enum NumericError {
    /// Invalid mathematical domain, dimensions, or arguments.
    #[error("numeric domain error: {0}")]
    Domain(String),
    /// Bisection endpoints did not bracket a sign change.
    #[error("bisection bracket [{a}, {b}] has no sign change (f(a)={fa}, f(b)={fb})")]
    NoSignChange { a: f64, b: f64, fa: f64, fb: f64 },
    /// Iterative algorithm failed to converge or hit a zero derivative / pivot budget.
    #[error("numeric method did not converge: {0}")]
    Diverged(String),
    /// Cooperative cancellation requested.
    #[error("numeric computation cancelled")]
    Cancelled,
}

/// Evaluates all `mathrix-numeric` built-in function calls inside `expr`, rewriting them into
/// canonical `CoreIR` results (`Rational`, `List`, `Matrix`, or `Str`).
pub fn eval_numeric_calls(ctx: &mut RewriteCtx<'_>, expr: ExprId) -> Result<ExprId, NumericError> {
    if ctx.cancel.is_cancelled() {
        return Err(NumericError::Cancelled);
    }
    match ctx.arena.get(expr).clone() {
        Node::Add(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for x in xs.iter().copied() {
                out.push(eval_numeric_calls(ctx, x)?);
            }
            ctx.arena
                .add(out)
                .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))
        }
        Node::Mul(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for x in xs.iter().copied() {
                out.push(eval_numeric_calls(ctx, x)?);
            }
            ctx.arena
                .mul(out)
                .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))
        }
        Node::Pow(b, e) => {
            let b2 = eval_numeric_calls(ctx, b)?;
            let e2 = eval_numeric_calls(ctx, e)?;
            ctx.arena
                .pow(b2, e2)
                .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))
        }
        Node::Apply(Func::Builtin(bf), args) => {
            let mut eval_args = Vec::with_capacity(args.len());
            // Do not prematurely rewrite symbolic function argument 0 for root/quadrature calls.
            let keep_sym_first = matches!(
                bf,
                BuiltinFn::RootBisect
                    | BuiltinFn::RootNewton
                    | BuiltinFn::RootSecant
                    | BuiltinFn::FixedPoint
                    | BuiltinFn::QuadSimpson
                    | BuiltinFn::QuadGauss
            );
            for (idx, a) in args.iter().copied().enumerate() {
                if keep_sym_first && idx <= 1 {
                    eval_args.push(a);
                } else {
                    eval_args.push(eval_numeric_calls(ctx, a)?);
                }
            }
            match bf {
                BuiltinFn::RootBisect => eval_root_bisect(ctx, &eval_args),
                BuiltinFn::RootNewton => eval_root_newton(ctx, &eval_args),
                BuiltinFn::RootSecant => eval_root_secant(ctx, &eval_args),
                BuiltinFn::FixedPoint => eval_fixed_point(ctx, &eval_args),
                BuiltinFn::InterpLagrange => eval_interp_lagrange(ctx, &eval_args),
                BuiltinFn::QuadSimpson => eval_quad_simpson(ctx, &eval_args),
                BuiltinFn::QuadGauss => eval_quad_gauss(ctx, &eval_args),
                BuiltinFn::LpSolve => eval_lp(ctx, &eval_args, false),
                BuiltinFn::IlpSolve => eval_lp(ctx, &eval_args, true),
                BuiltinFn::Npv => eval_npv(ctx, &eval_args),
                BuiltinFn::Irr => eval_irr(ctx, &eval_args),
                BuiltinFn::Amortize => eval_amortize(ctx, &eval_args),
                BuiltinFn::BlackScholes => eval_black_scholes(ctx, &eval_args),
                _ => ctx
                    .arena
                    .apply_builtin(bf, eval_args)
                    .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned())),
            }
        }
        _ => Ok(expr),
    }
}

fn expr_to_f64(arena: &Arena, _syms: &SymbolTable, id: ExprId) -> Result<f64, NumericError> {
    match arena.get(id) {
        Node::Integer(i) => Ok(Rational::from_integer(i.clone()).to_f64_lossy()),
        Node::Rational(r) => Ok(r.to_f64_lossy()),
        _ => {
            let prec = mathrix_num::Precision::clamped(96);
            let env: std::collections::HashMap<mathrix_ir::SymbolId, mathrix_num::Ball> =
                std::collections::HashMap::new();
            let b = eval_ball(arena, id, &env, prec).ok_or_else(|| {
                NumericError::Domain("expected numeric constant argument".to_owned())
            })?;
            let dec = b
                .to_decimal(17)
                .ok_or_else(|| NumericError::Domain("cannot convert constant to f64".to_owned()))?;
            dec.to_canonical_string()
                .parse::<f64>()
                .map_err(|_| NumericError::Domain("non-numeric constant".to_owned()))
        }
    }
}

fn expr_to_rational(arena: &Arena, id: ExprId) -> Result<Rational, NumericError> {
    match arena.get(id) {
        Node::Integer(i) => Ok(Rational::from_integer(i.clone())),
        Node::Rational(r) => Ok(r.clone()),
        _ => Err(NumericError::Domain(
            "expected exact rational or integer entry".to_owned(),
        )),
    }
}

fn expr_to_f64_vec(
    arena: &Arena,
    syms: &SymbolTable,
    id: ExprId,
) -> Result<Vec<f64>, NumericError> {
    match arena.get(id) {
        Node::Matrix { entries, .. } => entries
            .iter()
            .map(|&e| expr_to_f64(arena, syms, e))
            .collect(),
        Node::Apply(Func::Builtin(BuiltinFn::List), args) => {
            args.iter().map(|&e| expr_to_f64(arena, syms, e)).collect()
        }
        _ => Err(NumericError::Domain(
            "expected vector `[...]` or `list(...)`".to_owned(),
        )),
    }
}

fn expr_to_rational_vec(arena: &Arena, id: ExprId) -> Result<Vec<Rational>, NumericError> {
    match arena.get(id) {
        Node::Matrix { entries, .. } => entries
            .iter()
            .map(|&e| expr_to_rational(arena, e))
            .collect(),
        Node::Apply(Func::Builtin(BuiltinFn::List), args) => {
            args.iter().map(|&e| expr_to_rational(arena, e)).collect()
        }
        _ => Err(NumericError::Domain(
            "expected rational vector `[...]`".to_owned(),
        )),
    }
}

fn expr_to_rational_mat(arena: &Arena, id: ExprId) -> Result<Vec<Vec<Rational>>, NumericError> {
    match arena.get(id) {
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let r = usize::from(*rows);
            let c = usize::from(*cols);
            let mut out = Vec::with_capacity(r);
            for i in 0..r {
                let mut row = Vec::with_capacity(c);
                for j in 0..c {
                    row.push(expr_to_rational(arena, entries[i * c + j])?);
                }
                out.push(row);
            }
            Ok(out)
        }
        _ => Err(NumericError::Domain(
            "expected matrix `[[...], [...]]`".to_owned(),
        )),
    }
}

fn f64_to_expr(arena: &mut Arena, val: f64) -> Result<ExprId, NumericError> {
    if !val.is_finite() {
        return Err(NumericError::Domain("non-finite numeric result".to_owned()));
    }
    let rounded = format!("{val:.10}");
    let r = Rational::from_decimal_str(&rounded)
        .map_err(|_| NumericError::Domain("failed encoding numeric value".to_owned()))?;
    arena
        .rat(r)
        .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))
}

fn compile_1d_expr(
    arena: &Arena,
    syms: &SymbolTable,
    expr: ExprId,
    var_expr: ExprId,
) -> Result<Program, NumericError> {
    let Node::Symbol(var_sym) = arena.get(var_expr) else {
        return Err(NumericError::Domain(
            "second argument must be a variable symbol (e.g. `x`)".to_owned(),
        ));
    };
    Program::compile(arena, syms, expr, &[*var_sym])
        .map_err(|e| NumericError::Domain(format!("cannot compile 1D function: {e}")))
}

fn eval_prog_1d(prog: &Program, x: f64) -> f64 {
    let mut out = [0.0_f64; 1];
    prog.eval_batch_1d(&[x], &mut out);
    out[0]
}

fn eval_root_bisect(ctx: &mut RewriteCtx<'_>, args: &[ExprId]) -> Result<ExprId, NumericError> {
    if args.len() < 4 || args.len() > 6 {
        return Err(NumericError::Domain(
            "root_bisect expects (expr, var, a, b[, tol[, max_iter]])".to_owned(),
        ));
    }
    let prog = compile_1d_expr(ctx.arena, ctx.syms, args[0], args[1])?;
    let a = expr_to_f64(ctx.arena, ctx.syms, args[2])?;
    let b = expr_to_f64(ctx.arena, ctx.syms, args[3])?;
    let tol = if args.len() >= 5 {
        expr_to_f64(ctx.arena, ctx.syms, args[4])?
    } else {
        1e-10
    };
    let max_iter = if args.len() >= 6 {
        expr_to_f64(ctx.arena, ctx.syms, args[5])?.max(1.0) as usize
    } else {
        100
    };
    let res = root_bisect(|x| eval_prog_1d(&prog, x), a, b, tol, max_iter)?;
    f64_to_expr(ctx.arena, res.root)
}

fn eval_root_newton(ctx: &mut RewriteCtx<'_>, args: &[ExprId]) -> Result<ExprId, NumericError> {
    if args.len() < 3 || args.len() > 5 {
        return Err(NumericError::Domain(
            "root_newton expects (expr, var, x0[, tol[, max_iter]])".to_owned(),
        ));
    }
    let Node::Symbol(var_sym) = *ctx.arena.get(args[1]) else {
        return Err(NumericError::Domain(
            "second argument must be a variable".to_owned(),
        ));
    };
    let deriv_expr = diff(ctx, args[0], var_sym)
        .map_err(|e| NumericError::Domain(format!("cannot differentiate for Newton: {e:?}")))?;
    let f_prog = Program::compile(ctx.arena, ctx.syms, args[0], &[var_sym])
        .map_err(|e| NumericError::Domain(format!("cannot compile f: {e}")))?;
    let df_prog = Program::compile(ctx.arena, ctx.syms, deriv_expr, &[var_sym])
        .map_err(|e| NumericError::Domain(format!("cannot compile f': {e}")))?;
    let x0 = expr_to_f64(ctx.arena, ctx.syms, args[2])?;
    let tol = if args.len() >= 4 {
        expr_to_f64(ctx.arena, ctx.syms, args[3])?
    } else {
        1e-12
    };
    let max_iter = if args.len() >= 5 {
        expr_to_f64(ctx.arena, ctx.syms, args[4])?.max(1.0) as usize
    } else {
        60
    };
    let res = root_newton(
        |x| eval_prog_1d(&f_prog, x),
        |x| eval_prog_1d(&df_prog, x),
        x0,
        tol,
        max_iter,
    )?;
    f64_to_expr(ctx.arena, res.root)
}

fn eval_root_secant(ctx: &mut RewriteCtx<'_>, args: &[ExprId]) -> Result<ExprId, NumericError> {
    if args.len() < 4 || args.len() > 6 {
        return Err(NumericError::Domain(
            "root_secant expects (expr, var, x0, x1[, tol[, max_iter]])".to_owned(),
        ));
    }
    let prog = compile_1d_expr(ctx.arena, ctx.syms, args[0], args[1])?;
    let x0 = expr_to_f64(ctx.arena, ctx.syms, args[2])?;
    let x1 = expr_to_f64(ctx.arena, ctx.syms, args[3])?;
    let tol = if args.len() >= 5 {
        expr_to_f64(ctx.arena, ctx.syms, args[4])?
    } else {
        1e-11
    };
    let max_iter = if args.len() >= 6 {
        expr_to_f64(ctx.arena, ctx.syms, args[5])?.max(1.0) as usize
    } else {
        80
    };
    let res = root_secant(|x| eval_prog_1d(&prog, x), x0, x1, tol, max_iter)?;
    f64_to_expr(ctx.arena, res.root)
}

fn eval_fixed_point(ctx: &mut RewriteCtx<'_>, args: &[ExprId]) -> Result<ExprId, NumericError> {
    if args.len() < 3 || args.len() > 5 {
        return Err(NumericError::Domain(
            "fixed_point expects (g_expr, var, x0[, tol[, max_iter]])".to_owned(),
        ));
    }
    let prog = compile_1d_expr(ctx.arena, ctx.syms, args[0], args[1])?;
    let x0 = expr_to_f64(ctx.arena, ctx.syms, args[2])?;
    let tol = if args.len() >= 4 {
        expr_to_f64(ctx.arena, ctx.syms, args[3])?
    } else {
        1e-10
    };
    let max_iter = if args.len() >= 5 {
        expr_to_f64(ctx.arena, ctx.syms, args[4])?.max(1.0) as usize
    } else {
        100
    };
    let res = fixed_point(|x| eval_prog_1d(&prog, x), x0, tol, max_iter)?;
    f64_to_expr(ctx.arena, res.root)
}

fn eval_interp_lagrange(ctx: &mut RewriteCtx<'_>, args: &[ExprId]) -> Result<ExprId, NumericError> {
    if args.len() < 2 || args.len() > 3 {
        return Err(NumericError::Domain(
            "interp_lagrange expects (xs, ys[, var])".to_owned(),
        ));
    }
    let xs = expr_to_rational_vec(ctx.arena, args[0])?;
    let ys = expr_to_rational_vec(ctx.arena, args[1])?;
    let coeffs = interp_lagrange(&xs, &ys)?;
    let var_sym = if args.len() == 3 {
        match *ctx.arena.get(args[2]) {
            Node::Symbol(s) => s,
            _ => {
                return Err(NumericError::Domain(
                    "third argument must be a variable".to_owned(),
                ));
            }
        }
    } else if let Some(x_sym) = ctx.syms.get("x") {
        x_sym
    } else {
        // Return ascending monomial coefficient vector when no `x` symbol is interned.
        let ids: Vec<ExprId> = coeffs
            .into_iter()
            .map(|c| {
                ctx.arena
                    .rat(c)
                    .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))
            })
            .collect::<Result<_, _>>()?;
        let cols = u16::try_from(ids.len()).unwrap_or(0);
        return ctx
            .arena
            .matrix(1, cols, ids)
            .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()));
    };
    let x_node = ctx
        .arena
        .sym(var_sym)
        .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))?;
    let mut terms = Vec::new();
    for (deg, c) in coeffs.into_iter().enumerate() {
        if c.is_zero() {
            continue;
        }
        let c_id = ctx
            .arena
            .rat(c)
            .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))?;
        let term = if deg == 0 {
            c_id
        } else if deg == 1 {
            ctx.arena
                .mul(vec![c_id, x_node])
                .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))?
        } else {
            let exp_id = ctx
                .arena
                .int(Integer::from(deg as u64))
                .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))?;
            let x_pow = ctx
                .arena
                .pow(x_node, exp_id)
                .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))?;
            ctx.arena
                .mul(vec![c_id, x_pow])
                .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))?
        };
        terms.push(term);
    }
    ctx.arena
        .add(terms)
        .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))
}

fn eval_quad_simpson(ctx: &mut RewriteCtx<'_>, args: &[ExprId]) -> Result<ExprId, NumericError> {
    if args.len() < 4 || args.len() > 5 {
        return Err(NumericError::Domain(
            "quad_simpson expects (expr, var, a, b[, n])".to_owned(),
        ));
    }
    let prog = compile_1d_expr(ctx.arena, ctx.syms, args[0], args[1])?;
    let a = expr_to_f64(ctx.arena, ctx.syms, args[2])?;
    let b = expr_to_f64(ctx.arena, ctx.syms, args[3])?;
    let n = if args.len() == 5 {
        expr_to_f64(ctx.arena, ctx.syms, args[4])?.max(2.0) as usize
    } else {
        100
    };
    let res = quad_simpson(|x| eval_prog_1d(&prog, x), a, b, n)?;
    f64_to_expr(ctx.arena, res.value)
}

fn eval_quad_gauss(ctx: &mut RewriteCtx<'_>, args: &[ExprId]) -> Result<ExprId, NumericError> {
    if args.len() < 4 || args.len() > 5 {
        return Err(NumericError::Domain(
            "quad_gauss expects (expr, var, a, b[, order])".to_owned(),
        ));
    }
    let prog = compile_1d_expr(ctx.arena, ctx.syms, args[0], args[1])?;
    let a = expr_to_f64(ctx.arena, ctx.syms, args[2])?;
    let b = expr_to_f64(ctx.arena, ctx.syms, args[3])?;
    let order = if args.len() == 5 {
        expr_to_f64(ctx.arena, ctx.syms, args[4])?.max(2.0) as usize
    } else {
        5
    };
    let res = quad_gauss(|x| eval_prog_1d(&prog, x), a, b, order)?;
    f64_to_expr(ctx.arena, res.value)
}

fn eval_lp(
    ctx: &mut RewriteCtx<'_>,
    args: &[ExprId],
    integer: bool,
) -> Result<ExprId, NumericError> {
    if args.len() != 3 {
        return Err(NumericError::Domain(
            "lp_solve / ilp_solve expects (c_vec, A_mat, b_vec) maximizing c^T x s.t. A x <= b, x >= 0"
                .to_owned(),
        ));
    }
    let c = expr_to_rational_vec(ctx.arena, args[0])?;
    let a = expr_to_rational_mat(ctx.arena, args[1])?;
    let b = expr_to_rational_vec(ctx.arena, args[2])?;
    let sol = if integer {
        ilp_solve(&c, &a, &b, ctx.cancel)?
    } else {
        lp_solve(&c, &a, &b)?
    };
    match sol.status {
        LpStatus::Optimal => {
            let mut out_items = Vec::new();
            let obj_id = ctx
                .arena
                .rat(sol.objective.unwrap_or_else(Rational::zero))
                .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))?;
            out_items.push(obj_id);
            let primal_ids: Vec<ExprId> = sol
                .primal
                .into_iter()
                .map(|v| {
                    ctx.arena
                        .rat(v)
                        .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))
                })
                .collect::<Result<_, _>>()?;
            let primal_cols = u16::try_from(primal_ids.len()).unwrap_or(0);
            let primal_vec = ctx
                .arena
                .matrix(1, primal_cols, primal_ids)
                .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))?;
            out_items.push(primal_vec);
            if !integer && !sol.dual.is_empty() {
                let dual_ids: Vec<ExprId> = sol
                    .dual
                    .into_iter()
                    .map(|v| {
                        ctx.arena
                            .rat(v)
                            .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))
                    })
                    .collect::<Result<_, _>>()?;
                let dual_cols = u16::try_from(dual_ids.len()).unwrap_or(0);
                let dual_vec = ctx
                    .arena
                    .matrix(1, dual_cols, dual_ids)
                    .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))?;
                out_items.push(dual_vec);
            }
            ctx.arena
                .apply_builtin(BuiltinFn::List, out_items)
                .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))
        }
        LpStatus::Unbounded => ctx
            .arena
            .str_lit("unbounded")
            .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned())),
        LpStatus::Infeasible => ctx
            .arena
            .str_lit("infeasible")
            .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned())),
    }
}

fn eval_npv(ctx: &mut RewriteCtx<'_>, args: &[ExprId]) -> Result<ExprId, NumericError> {
    if args.len() != 2 {
        return Err(NumericError::Domain(
            "npv expects (rate, [cf0, cf1, ...])".to_owned(),
        ));
    }
    let rate = expr_to_f64(ctx.arena, ctx.syms, args[0])?;
    let cfs = expr_to_f64_vec(ctx.arena, ctx.syms, args[1])?;
    let val = npv(rate, &cfs)?;
    f64_to_expr(ctx.arena, val)
}

fn eval_irr(ctx: &mut RewriteCtx<'_>, args: &[ExprId]) -> Result<ExprId, NumericError> {
    if args.len() != 1 {
        return Err(NumericError::Domain(
            "irr expects ([cf0, cf1, ...])".to_owned(),
        ));
    }
    let cfs = expr_to_f64_vec(ctx.arena, ctx.syms, args[0])?;
    let val = irr(&cfs)?;
    f64_to_expr(ctx.arena, val)
}

fn eval_amortize(ctx: &mut RewriteCtx<'_>, args: &[ExprId]) -> Result<ExprId, NumericError> {
    if args.len() != 3 {
        return Err(NumericError::Domain(
            "amortize expects (principal, periodic_rate, periods)".to_owned(),
        ));
    }
    let p = expr_to_f64(ctx.arena, ctx.syms, args[0])?;
    let r = expr_to_f64(ctx.arena, ctx.syms, args[1])?;
    let n = expr_to_f64(ctx.arena, ctx.syms, args[2])?.max(1.0) as usize;
    let sched = amortize(p, r, n)?;
    let pay = f64_to_expr(ctx.arena, sched.periodic_payment)?;
    let tot_int = f64_to_expr(ctx.arena, sched.total_interest)?;
    let tot_paid = f64_to_expr(ctx.arena, sched.total_paid)?;
    ctx.arena
        .apply_builtin(BuiltinFn::List, vec![pay, tot_int, tot_paid])
        .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))
}

fn eval_black_scholes(ctx: &mut RewriteCtx<'_>, args: &[ExprId]) -> Result<ExprId, NumericError> {
    if args.len() != 5 {
        return Err(NumericError::Domain(
            "black_scholes expects (S, K, r, sigma, T)".to_owned(),
        ));
    }
    let s = expr_to_f64(ctx.arena, ctx.syms, args[0])?;
    let k = expr_to_f64(ctx.arena, ctx.syms, args[1])?;
    let r = expr_to_f64(ctx.arena, ctx.syms, args[2])?;
    let sigma = expr_to_f64(ctx.arena, ctx.syms, args[3])?;
    let t = expr_to_f64(ctx.arena, ctx.syms, args[4])?;
    let bs = black_scholes(s, k, r, sigma, t)?;
    let items = vec![
        f64_to_expr(ctx.arena, bs.call)?,
        f64_to_expr(ctx.arena, bs.put)?,
        f64_to_expr(ctx.arena, bs.delta_call)?,
        f64_to_expr(ctx.arena, bs.gamma)?,
        f64_to_expr(ctx.arena, bs.theta_call)?,
        f64_to_expr(ctx.arena, bs.vega)?,
    ];
    ctx.arena
        .apply_builtin(BuiltinFn::List, items)
        .map_err(|_| NumericError::Domain("arena budget exceeded".to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_finders_and_fixed_point_converge_with_trace_tables() {
        let bis = root_bisect(|x| x * x - 2.0, 1.0, 2.0, 1e-10, 80).unwrap();
        assert!(bis.converged && (bis.root - 2.0_f64.sqrt()).abs() < 1e-9);
        assert!(bis.iterations.len() >= 25);

        let newt = root_newton(|x| x * x - 2.0, |x| 2.0 * x, 1.5, 1e-12, 30).unwrap();
        assert!(newt.converged && (newt.root - 2.0_f64.sqrt()).abs() < 1e-11);
        assert!(newt.iterations.len() <= 8);

        let sec = root_secant(|x| x * x - 2.0, 1.0, 2.0, 1e-11, 30).unwrap();
        assert!(sec.converged && (sec.root - 2.0_f64.sqrt()).abs() < 1e-10);

        let fp = fixed_point(f64::cos, 0.5, 1e-9, 100).unwrap();
        assert!(fp.converged && (fp.root - fp.root.cos()).abs() < 1e-8);
    }

    #[test]
    fn exact_lagrange_and_quadrature_match_analytic_values() {
        // Points on y = x^2 + 1: (0,1), (1,2), (2,5)
        let xs = [
            Rational::from_i64_pair(0, 1).unwrap(),
            Rational::from_i64_pair(1, 1).unwrap(),
            Rational::from_i64_pair(2, 1).unwrap(),
        ];
        let ys = [
            Rational::from_i64_pair(1, 1).unwrap(),
            Rational::from_i64_pair(2, 1).unwrap(),
            Rational::from_i64_pair(5, 1).unwrap(),
        ];
        let coeffs = interp_lagrange(&xs, &ys).unwrap();
        assert_eq!(coeffs.len(), 3);
        assert_eq!(coeffs[0], Rational::from_i64_pair(1, 1).unwrap());
        assert_eq!(coeffs[1], Rational::zero());
        assert_eq!(coeffs[2], Rational::from_i64_pair(1, 1).unwrap());

        let simp = quad_simpson(f64::sin, 0.0, std::f64::consts::PI, 40).unwrap();
        assert!((simp.value - 2.0).abs() < 1e-6);

        // 5-point Gauss-Legendre integrates degree-9 polynomials exactly!
        let gauss = quad_gauss(|x| x.powi(9), 0.0, 1.0, 5).unwrap();
        assert!((gauss.value - 0.1).abs() < 1e-13);
    }

    #[test]
    fn exact_rational_lp_dual_unbounded_infeasible_and_ilp_work() {
        use mathrix_ir::CancelToken;
        let r = |n: i64| Rational::from_i64_pair(n, 1).unwrap();
        // Maximize 3x + 5y s.t. x <= 4, 2y <= 12, 3x + 2y <= 18, x,y >= 0
        // Optimal: x=2, y=6, z=36, dual y = [0, 3/2, 1]
        let c = vec![r(3), r(5)];
        let a = vec![vec![r(1), r(0)], vec![r(0), r(2)], vec![r(3), r(2)]];
        let b = vec![r(4), r(12), r(18)];
        let sol = lp_solve(&c, &a, &b).unwrap();
        assert_eq!(sol.status, LpStatus::Optimal);
        assert_eq!(sol.objective, Some(r(36)));
        assert_eq!(sol.primal, vec![r(2), r(6)]);
        assert_eq!(
            sol.dual,
            vec![r(0), Rational::from_i64_pair(3, 2).unwrap(), r(1)]
        );

        // Unbounded: max x s.t. -x <= 0
        let unb = lp_solve(&[r(1)], &[vec![r(-1)]], &[r(0)]).unwrap();
        assert_eq!(unb.status, LpStatus::Unbounded);

        // Infeasible: x <= 1 and x >= 3 (-x <= -3)
        let inf = lp_solve(&[r(1)], &[vec![r(1)], vec![r(-1)]], &[r(1), r(-3)]).unwrap();
        assert_eq!(inf.status, LpStatus::Infeasible);

        // ILP: max x + y s.t. 2x + 2y <= 5 -> LP opt = 5/2, ILP opt = 2!
        let cancel = CancelToken::new();
        let ilp = ilp_solve(&[r(1), r(1)], &[vec![r(2), r(2)]], &[r(5)], &cancel).unwrap();
        assert_eq!(ilp.status, LpStatus::Optimal);
        assert_eq!(ilp.objective, Some(r(2)));
        assert!(ilp.primal.iter().all(|v| v.denom().is_one()));

        // 2D polytope vertices for x <= 4, 2y <= 12, 3x + 2y <= 18
        let poly = lp_polytope_2d(&[(1.0, 0.0, 4.0), (0.0, 2.0, 12.0), (3.0, 2.0, 18.0)]);
        assert_eq!(poly.len(), 5);
    }

    #[test]
    fn financial_npv_irr_amortize_and_black_scholes_verify_put_call_parity() {
        let v = npv(0.1, &[-100.0, 60.0, 60.0]).unwrap();
        assert!((v - 4.132_231_404_958_678).abs() < 1e-9);

        let r_irr = irr(&[-100.0, 60.0, 60.0]).unwrap();
        assert!(npv(r_irr, &[-100.0, 60.0, 60.0]).unwrap().abs() < 1e-9);

        let sched = amortize(10_000.0, 0.01, 12).unwrap();
        assert_eq!(sched.rows.len(), 12);
        assert!(sched.rows.last().unwrap().remaining_balance < 1e-6);

        let bs = black_scholes(100.0, 100.0, 0.05, 0.2, 1.0).unwrap();
        // Put-Call parity: C - P = S - K * exp(-rT)
        let parity = (bs.call - bs.put) - (100.0 - 100.0 * (-0.05_f64).exp());
        assert!(parity.abs() < 1e-8);
        assert!((bs.call - 10.450_583_572).abs() < 1e-4);
        assert!(bs.gamma > 0.0 && bs.vega > 0.0);
    }
}
