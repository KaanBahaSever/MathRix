//! Deterministic symbolic limit solver (`limit(expr, var, point[, dir])`) with pedagogical
//! EN/TR step traces, Puiseux/Laurent series expansion, asymptotic dominance, exponential-log
//! rewriting, and budget-bounded L'Hôpital's rule.

use std::cmp::Ordering;

use mathrix_ir::{
    Arena, BuiltinFn, Constant, DomainMode, ExprId, Func, Interrupted, Node, SymbolId,
};
use mathrix_num::{Ball, Integer, Precision, Rational};
use mathrix_rules::RewriteCtx;
use mathrix_simplify::{SimplifyGoal, eval_ball_in_domain, simplify};
use mathrix_steps::{ExprPath, NoopSink, RuleId, Step, StepKind, StepLevel, Template};
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use crate::{depends_on, diff};

/// Canonical Sprint 6 symbolic limit `RuleId`s that must exist in `locales/{en,tr}.toml`.
pub const SPRINT6_LIMIT_RULE_IDS: &[RuleId] = &[
    RuleId("limit.direct"),
    RuleId("limit.one_sided_mismatch"),
    RuleId("limit.oscillatory"),
    RuleId("limit.dominant_term"),
    RuleId("limit.conjugate"),
    RuleId("limit.lhopital"),
    RuleId("limit.series"),
    RuleId("limit.exp_log_form"),
    RuleId("limit.product_to_quotient"),
    RuleId("limit.squeeze"),
];

/// Direction of approach for a symbolic limit.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum LimitDir {
    /// Two-sided limit `x → a` (must agree from both left and right).
    #[default]
    Both,
    /// Right-hand limit `x → a⁺`.
    Right,
    /// Left-hand limit `x → a⁻`.
    Left,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum LimitPoint {
    Finite(ExprId),
    PosInf,
    NegInf,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum CanonApproach {
    /// `var → 0⁺` (strictly positive infinitesimal).
    ZeroPlus,
    /// `var → +∞` (strictly positive diverging variable).
    PosInf,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum ExtVal {
    Finite(ExprId),
    PosInf,
    NegInf,
    Dne,
    Indeterminate,
}

const MAX_LHOPITAL_DEPTH: u32 = 8;
const MAX_RECURSION_DEPTH: u32 = 24;
const SERIES_ORDERS: [i64; 2] = [6, 12];

/// Computes the exact symbolic limit of `expr` as `var → point` from direction `dir`,
/// emitting pedagogical steps into `rcx.sink`.
///
/// Returns `Constant::Infinity`, `-inf`, a simplified exact `CoreIR` expression, or
/// `Constant::Undefined` when the limit does not exist (`DNE`).
pub fn limit(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    point: ExprId,
    dir: LimitDir,
) -> Result<ExprId, Interrupted> {
    rcx.tick()?;
    let pt_simplified = simplify(rcx, point, SimplifyGoal::Auto)?;
    let lp = classify_limit_point(rcx.arena, pt_simplified);

    // If `expr` does not depend on `var`, the limit is simply `expr` (after simplification).
    if !depends_on(rcx.arena, expr, var) {
        let out = simplify(rcx, expr, SimplifyGoal::Auto)?;
        record_limit_step(rcx, "limit.direct", StepLevel::Student, expr, out);
        return Ok(out);
    }

    let val = match lp {
        LimitPoint::PosInf => eval_canonical(rcx, expr, var, CanonApproach::PosInf, 0, 0)?,
        LimitPoint::NegInf => {
            let var_expr = rcx.arena.sym(var)?;
            let neg_var = rcx.arena.neg(var_expr)?;
            let flipped = subst_var(rcx.arena, expr, var, neg_var)?;
            eval_canonical(rcx, flipped, var, CanonApproach::PosInf, 0, 0)?
        }
        LimitPoint::Finite(a) => {
            if depends_on(rcx.arena, a, var) {
                return rcx.arena.constant(Constant::Undefined);
            }
            match dir {
                LimitDir::Right => eval_finite_one_sided(rcx, expr, var, a, true)?,
                LimitDir::Left => eval_finite_one_sided(rcx, expr, var, a, false)?,
                LimitDir::Both => eval_finite_two_sided(rcx, expr, var, a)?,
            }
        }
    };

    ext_to_expr(rcx, val)
}

/// Evaluates all [`BuiltinFn::Limit`] calls embedded inside `expr` (bottom-up).
///
/// Supports both `limit(expr, var, point)` and `limit(expr, var, point, dir)` where `dir`
/// may be `"+"`/`plus`/`right`/`1` or `"-"`/`minus`/`left`/`-1`.
pub fn eval_limit_calls(rcx: &mut RewriteCtx<'_>, expr: ExprId) -> Result<ExprId, Interrupted> {
    rcx.tick()?;
    match rcx.arena.get(expr).clone() {
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Str(_) => Ok(expr),
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut changed = false;
            let mut next = Vec::with_capacity(entries.len());
            for &e in &entries {
                let ne = eval_limit_calls(rcx, e)?;
                if ne != e {
                    changed = true;
                }
                next.push(ne);
            }
            if changed {
                rcx.arena.matrix(rows, cols, next)
            } else {
                Ok(expr)
            }
        }
        Node::Add(xs) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(xs.len());
            for &c in &xs {
                let nc = eval_limit_calls(rcx, c)?;
                if nc != c {
                    changed = true;
                }
                next.push(nc);
            }
            if changed {
                rcx.arena.add(next)
            } else {
                Ok(expr)
            }
        }
        Node::Mul(xs) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(xs.len());
            for &c in &xs {
                let nc = eval_limit_calls(rcx, c)?;
                if nc != c {
                    changed = true;
                }
                next.push(nc);
            }
            if changed {
                rcx.arena.mul(next)
            } else {
                Ok(expr)
            }
        }
        Node::Pow(b, e) => {
            let nb = eval_limit_calls(rcx, b)?;
            let ne = eval_limit_calls(rcx, e)?;
            if nb != b || ne != e {
                rcx.arena.pow(nb, ne)
            } else {
                Ok(expr)
            }
        }
        Node::Rel(op, l, r) => {
            let nl = eval_limit_calls(rcx, l)?;
            let nr = eval_limit_calls(rcx, r)?;
            if nl != l || nr != r {
                rcx.arena.rel(op, nl, nr)
            } else {
                Ok(expr)
            }
        }
        Node::Apply(Func::Builtin(BuiltinFn::Limit), args)
            if args.len() == 3 || args.len() == 4 =>
        {
            let target = eval_limit_calls(rcx, args[0])?;
            let Node::Symbol(var_sym) = rcx.arena.get(args[1]).clone() else {
                return Ok(expr);
            };
            let pt = eval_limit_calls(rcx, args[2])?;
            let dir = if args.len() == 4 {
                let Some(d) = parse_limit_dir(rcx.arena, rcx.syms, args[3]) else {
                    return Ok(expr);
                };
                d
            } else {
                LimitDir::Both
            };
            limit(rcx, target, var_sym, pt, dir)
        }
        Node::Apply(f, args) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(args.len());
            for &a in &args {
                let na = eval_limit_calls(rcx, a)?;
                if na != a {
                    changed = true;
                }
                next.push(na);
            }
            if changed {
                rcx.arena.intern(Node::Apply(f, next.into_boxed_slice()))
            } else {
                Ok(expr)
            }
        }
    }
}

fn parse_limit_dir(arena: &Arena, syms: &mathrix_ir::SymbolTable, id: ExprId) -> Option<LimitDir> {
    match arena.get(id) {
        Node::Symbol(s) => match syms.name(*s).to_ascii_lowercase().as_str() {
            "plus" | "right" | "+" => Some(LimitDir::Right),
            "minus" | "left" | "-" => Some(LimitDir::Left),
            "both" => Some(LimitDir::Both),
            _ => None,
        },
        Node::Integer(k) => {
            if k.is_positive() {
                Some(LimitDir::Right)
            } else if k.is_negative() {
                Some(LimitDir::Left)
            } else {
                Some(LimitDir::Both)
            }
        }
        _ => None,
    }
}

fn classify_limit_point(arena: &Arena, id: ExprId) -> LimitPoint {
    match arena.get(id) {
        Node::Constant(Constant::Infinity) => LimitPoint::PosInf,
        Node::Mul(xs) if xs.len() == 2 => {
            let is_neg_one = matches!(arena.get(xs[0]), Node::Integer(i) if i.is_neg_one())
                || matches!(arena.get(xs[1]), Node::Integer(i) if i.is_neg_one());
            let has_inf = matches!(arena.get(xs[0]), Node::Constant(Constant::Infinity))
                || matches!(arena.get(xs[1]), Node::Constant(Constant::Infinity));
            if is_neg_one && has_inf {
                LimitPoint::NegInf
            } else {
                LimitPoint::Finite(id)
            }
        }
        _ => LimitPoint::Finite(id),
    }
}

fn eval_finite_one_sided(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    a: ExprId,
    from_right: bool,
) -> Result<ExtVal, Interrupted> {
    let var_expr = rcx.arena.sym(var)?;
    let shifted_var = if is_zero_node(rcx.arena, a) {
        if from_right {
            var_expr
        } else {
            rcx.arena.neg(var_expr)?
        }
    } else if from_right {
        rcx.arena.add(vec![a, var_expr])?
    } else {
        rcx.arena.sub(a, var_expr)?
    };
    let shifted = if shifted_var == var_expr {
        expr
    } else {
        subst_var(rcx.arena, expr, var, shifted_var)?
    };
    eval_canonical(rcx, shifted, var, CanonApproach::ZeroPlus, 0, 0)
}

fn eval_finite_two_sided(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    a: ExprId,
) -> Result<ExtVal, Interrupted> {
    // Fast path: if direct substitution is smooth (no poles, no abs/log/even-root boundary hits),
    // return directly with a single student-friendly step.
    if let Some(direct) = try_smooth_direct_subst(rcx, expr, var, a)? {
        record_limit_step(rcx, "limit.direct", StepLevel::Student, expr, direct);
        return Ok(ExtVal::Finite(direct));
    }

    // Evaluate right-hand limit with active StepSink, and left-hand limit silently to verify agreement.
    let right = eval_finite_one_sided(rcx, expr, var, a, true)?;
    let left = {
        let mut noop = NoopSink;
        let mut left_rcx = RewriteCtx::new(
            rcx.arena, rcx.syms, rcx.ctx, rcx.budget, rcx.cancel, &mut noop,
        );
        eval_finite_one_sided(&mut left_rcx, expr, var, a, false)?
    };

    if ext_eq(rcx, right, left)? {
        Ok(right)
    } else {
        let undef = rcx.arena.constant(Constant::Undefined)?;
        record_limit_step(
            rcx,
            "limit.one_sided_mismatch",
            StepLevel::Student,
            expr,
            undef,
        );
        Ok(ExtVal::Dne)
    }
}

fn ext_eq(rcx: &mut RewriteCtx<'_>, a: ExtVal, b: ExtVal) -> Result<bool, Interrupted> {
    match (a, b) {
        (ExtVal::PosInf, ExtVal::PosInf) | (ExtVal::NegInf, ExtVal::NegInf) => Ok(true),
        (ExtVal::Finite(x), ExtVal::Finite(y)) => {
            if x == y {
                return Ok(true);
            }
            let diff_xy = rcx.arena.sub(x, y)?;
            let mut noop = NoopSink;
            let mut tmp = RewriteCtx::new(
                rcx.arena, rcx.syms, rcx.ctx, rcx.budget, rcx.cancel, &mut noop,
            );
            let simp = simplify(&mut tmp, diff_xy, SimplifyGoal::Auto)?;
            Ok(is_zero_node(tmp.arena, simp))
        }
        _ => Ok(false),
    }
}

fn try_smooth_direct_subst(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    a: ExprId,
) -> Result<Option<ExprId>, Interrupted> {
    if !is_smooth_at_point(rcx, expr, var, a)? {
        return Ok(None);
    }
    let sub = subst_var(rcx.arena, expr, var, a)?;
    let mut noop = NoopSink;
    let mut tmp = RewriteCtx::new(
        rcx.arena, rcx.syms, rcx.ctx, rcx.budget, rcx.cancel, &mut noop,
    );
    let simp = simplify(&mut tmp, sub, SimplifyGoal::Auto)?;
    if contains_undef_or_inf(tmp.arena, simp) {
        return Ok(None);
    }
    Ok(Some(simp))
}

fn is_smooth_at_point(
    rcx: &mut RewriteCtx<'_>,
    id: ExprId,
    var: SymbolId,
    a: ExprId,
) -> Result<bool, Interrupted> {
    rcx.tick()?;
    if !depends_on(rcx.arena, id, var) {
        return Ok(!contains_undef_or_inf(rcx.arena, id));
    }
    match rcx.arena.get(id).clone() {
        Node::Integer(_) | Node::Rational(_) | Node::Symbol(_) | Node::Constant(_) => Ok(true),
        Node::Add(xs) | Node::Mul(xs) => {
            for &c in &xs {
                if !is_smooth_at_point(rcx, c, var, a)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        Node::Pow(base, exp) => {
            if !is_smooth_at_point(rcx, base, var, a)? || !is_smooth_at_point(rcx, exp, var, a)? {
                return Ok(false);
            }
            let base_val = eval_subst_silent(rcx, base, var, a)?;
            let exp_val = eval_subst_silent(rcx, exp, var, a)?;
            if contains_undef_or_inf(rcx.arena, base_val)
                || contains_undef_or_inf(rcx.arena, exp_val)
            {
                return Ok(false);
            }
            // Non-negative integer exponents are entire everywhere.
            if let Node::Integer(k) = rcx.arena.get(exp)
                && !k.is_negative()
            {
                if k.is_zero() {
                    return Ok(!is_zero_node(rcx.arena, base_val));
                }
                return Ok(true);
            }
            // Negative integer exponent requires non-zero base.
            if let Node::Integer(k) = rcx.arena.get(exp)
                && k.is_negative()
            {
                return Ok(const_sign(rcx.arena, base_val).is_some_and(|s| s != 0));
            }
            // Fractional or variable exponent: require strictly positive base at `a`.
            Ok(const_sign(rcx.arena, base_val) == Some(1))
        }
        Node::Apply(Func::Builtin(bf), args) => {
            for &arg in &args {
                if !is_smooth_at_point(rcx, arg, var, a)? {
                    return Ok(false);
                }
            }
            match bf {
                BuiltinFn::Sin | BuiltinFn::Cos | BuiltinFn::Exp => Ok(true),
                BuiltinFn::Abs => {
                    let arg_val = eval_subst_silent(rcx, args[0], var, a)?;
                    Ok(const_sign(rcx.arena, arg_val).is_some_and(|s| s != 0))
                }
                BuiltinFn::Ln | BuiltinFn::Log10 => {
                    let arg_val = eval_subst_silent(rcx, args[0], var, a)?;
                    Ok(const_sign(rcx.arena, arg_val) == Some(1))
                }
                BuiltinFn::LogBase if args.len() == 2 => {
                    let b_val = eval_subst_silent(rcx, args[0], var, a)?;
                    let x_val = eval_subst_silent(rcx, args[1], var, a)?;
                    Ok(const_sign(rcx.arena, b_val) == Some(1)
                        && const_sign(rcx.arena, x_val) == Some(1))
                }
                BuiltinFn::Tan => {
                    let arg_val = eval_subst_silent(rcx, args[0], var, a)?;
                    let cos_a = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![arg_val])?;
                    let cos_simp = simplify_silent(rcx, cos_a)?;
                    Ok(const_sign(rcx.arena, cos_simp).is_some_and(|s| s != 0))
                }
                _ => Ok(false),
            }
        }
        Node::Apply(Func::User(_), _) | Node::Rel(_, _, _) | Node::Matrix { .. } | Node::Str(_) => {
            Ok(false)
        }
    }
}

fn eval_canonical(
    rcx: &mut RewriteCtx<'_>,
    raw_expr: ExprId,
    var: SymbolId,
    approach: CanonApproach,
    rec_depth: u32,
    lhop_depth: u32,
) -> Result<ExtVal, Interrupted> {
    rcx.tick()?;
    if rec_depth >= MAX_RECURSION_DEPTH {
        return Ok(ExtVal::Indeterminate);
    }

    // Simplify algebraically first (cancels common factors like `x/x`, combines like terms).
    let expr = simplify_silent(rcx, raw_expr)?;
    if !depends_on(rcx.arena, expr, var) {
        if contains_undefined(rcx.arena, expr) {
            return Ok(ExtVal::Dne);
        }
        return Ok(match classify_limit_point(rcx.arena, expr) {
            LimitPoint::PosInf => ExtVal::PosInf,
            LimitPoint::NegInf => ExtVal::NegInf,
            LimitPoint::Finite(e) => ExtVal::Finite(e),
        });
    }

    // 1. Try direct structural limit composition (handles fast non-indeterminate limits,
    //    oscillatory `sin(1/x)`, domain errors like `ln(-x)`, `sqrt(-x)`, and squeeze theorem).
    let structural = eval_structural(rcx, expr, var, approach, rec_depth + 1, lhop_depth)?;
    if !matches!(structural, ExtVal::Indeterminate) {
        return Ok(structural);
    }

    // 2. Try Puiseux/Laurent series expansion around `0⁺` (and via `var = 1/var` for `+∞`!).
    //    This resolves 0/0, ∞/∞, ∞−∞, radicals `(sqrt(x+1)-1)/x`, `sqrt(x^2+x)-x`,
    //    trigonometric cancellations `(tan(x)-sin(x))/x^3`, `(1-cos(x))/x^2`,
    //    and parametric forms `(1 + a/x)^x` cleanly without L'Hôpital blowup.
    let series_expr = match approach {
        CanonApproach::ZeroPlus => expr,
        CanonApproach::PosInf => {
            let var_expr = rcx.arena.sym(var)?;
            let neg_one = rcx.arena.int(-1i64)?;
            let inv_var = rcx.arena.pow(var_expr, neg_one)?;
            subst_var(rcx.arena, expr, var, inv_var)?
        }
    };
    if let Some(series_val) = try_series_limit(rcx, series_expr, var)? {
        if !matches!(series_val, ExtVal::Indeterminate) {
            let after_preview = ext_to_expr_silent(rcx, series_val)?;
            let rule = match series_val {
                ExtVal::Dne => "limit.oscillatory",
                _ => "limit.series",
            };
            record_limit_step(rcx, rule, StepLevel::Standard, expr, after_preview);
            return Ok(series_val);
        }
    }

    // 3. Asymptotic growth dominance for `var → +∞` and `var → 0⁺`
    //    (e.g. `exp(x)/x^10 → +∞`, `ln(x)/x → 0`, `x * ln(x) → 0`).
    if let Some(dom_val) = try_asymptotic_dominance(rcx, expr, var, approach)? {
        let after_preview = ext_to_expr_silent(rcx, dom_val)?;
        record_limit_step(
            rcx,
            "limit.dominant_term",
            StepLevel::Standard,
            expr,
            after_preview,
        );
        return Ok(dom_val);
    }

    // 4. Radical conjugate rationalization for `∞ - ∞` or `0/0` involving `sqrt(A) - B`.
    if let Some(rationalized) = try_conjugate_rationalize(rcx, expr, var)? {
        record_limit_step(
            rcx,
            "limit.conjugate",
            StepLevel::Standard,
            expr,
            rationalized,
        );
        let res = eval_canonical(rcx, rationalized, var, approach, rec_depth + 1, lhop_depth)?;
        if !matches!(res, ExtVal::Indeterminate) {
            return Ok(res);
        }
    }

    // 5. Algebraic combination of `∞ - ∞` (common denominator for sum of fractions).
    if let Some(combined) = try_combine_fractions(rcx, expr, var)? {
        let res = eval_canonical(rcx, combined, var, approach, rec_depth + 1, lhop_depth)?;
        if !matches!(res, ExtVal::Indeterminate) {
            return Ok(res);
        }
    }

    // 6. Product `0 · ∞` → quotient `f / (1/g)` (keeping `ln` in numerator!), then L'Hôpital.
    if let Some((num, den)) = try_split_product_to_quotient(rcx, expr, var, approach, rec_depth)? {
        let quot = rcx.arena.div(num, den)?;
        record_limit_step(
            rcx,
            "limit.product_to_quotient",
            StepLevel::Standard,
            expr,
            quot,
        );
        let res = eval_lhopital_quotient(rcx, num, den, var, approach, rec_depth + 1, lhop_depth)?;
        if !matches!(res, ExtVal::Indeterminate) {
            return Ok(res);
        }
    }

    // 7. Quotient `0/0` or `∞/∞` → budget-bounded L'Hôpital's rule.
    if let Some((num, den)) = split_quotient(rcx.arena, expr)? {
        let res = eval_lhopital_quotient(rcx, num, den, var, approach, rec_depth + 1, lhop_depth)?;
        if !matches!(res, ExtVal::Indeterminate) {
            return Ok(res);
        }
    }

    Ok(ExtVal::Indeterminate)
}

fn eval_structural(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    approach: CanonApproach,
    rec_depth: u32,
    lhop_depth: u32,
) -> Result<ExtVal, Interrupted> {
    rcx.tick()?;
    if rec_depth >= MAX_RECURSION_DEPTH {
        return Ok(ExtVal::Indeterminate);
    }

    match rcx.arena.get(expr).clone() {
        Node::Integer(_) | Node::Rational(_) | Node::Constant(_) => {
            if contains_undefined(rcx.arena, expr) {
                Ok(ExtVal::Dne)
            } else {
                Ok(match classify_limit_point(rcx.arena, expr) {
                    LimitPoint::PosInf => ExtVal::PosInf,
                    LimitPoint::NegInf => ExtVal::NegInf,
                    LimitPoint::Finite(e) => ExtVal::Finite(e),
                })
            }
        }
        Node::Symbol(s) => {
            if s == var {
                match approach {
                    CanonApproach::ZeroPlus => Ok(ExtVal::Finite(rcx.arena.int(0i64)?)),
                    CanonApproach::PosInf => Ok(ExtVal::PosInf),
                }
            } else {
                Ok(ExtVal::Finite(expr))
            }
        }
        Node::Add(terms) => {
            let mut fin_terms = Vec::new();
            let mut pos_inf = false;
            let mut neg_inf = false;
            for &t in &terms {
                let v = eval_canonical(rcx, t, var, approach, rec_depth + 1, lhop_depth)?;
                match v {
                    ExtVal::Finite(e) => fin_terms.push(e),
                    ExtVal::PosInf => pos_inf = true,
                    ExtVal::NegInf => neg_inf = true,
                    ExtVal::Dne => return Ok(ExtVal::Dne),
                    ExtVal::Indeterminate => return Ok(ExtVal::Indeterminate),
                }
            }
            match (pos_inf, neg_inf) {
                (true, true) => Ok(ExtVal::Indeterminate),
                (true, false) => Ok(ExtVal::PosInf),
                (false, true) => Ok(ExtVal::NegInf),
                (false, false) => {
                    let sum = if fin_terms.is_empty() {
                        rcx.arena.int(0i64)?
                    } else if fin_terms.len() == 1 {
                        fin_terms[0]
                    } else {
                        rcx.arena.add(fin_terms)?
                    };
                    Ok(ExtVal::Finite(simplify_silent(rcx, sum)?))
                }
            }
        }
        Node::Mul(factors) => {
            let mut fin_factors = Vec::new();
            let mut has_zero = false;
            let mut inf_sign: Option<i8> = None; // Some(+1) or Some(-1)
            let mut has_osc_bounded = false;

            for &f in &factors {
                let v = eval_canonical(rcx, f, var, approach, rec_depth + 1, lhop_depth)?;
                match v {
                    ExtVal::Finite(e) => {
                        if is_zero_node(rcx.arena, e) {
                            has_zero = true;
                        } else {
                            fin_factors.push(e);
                        }
                    }
                    ExtVal::PosInf => {
                        inf_sign = Some(inf_sign.unwrap_or(1));
                    }
                    ExtVal::NegInf => {
                        inf_sign = Some(-inf_sign.unwrap_or(1));
                    }
                    ExtVal::Dne => {
                        if is_bounded_trig_expr(rcx.arena, f) {
                            has_osc_bounded = true;
                        } else {
                            return Ok(ExtVal::Dne);
                        }
                    }
                    ExtVal::Indeterminate => return Ok(ExtVal::Indeterminate),
                }
            }

            if has_osc_bounded {
                // Squeeze Theorem: `0 * bounded = 0`!
                if has_zero && inf_sign.is_none() {
                    let zero = rcx.arena.int(0i64)?;
                    record_limit_step(rcx, "limit.squeeze", StepLevel::Standard, expr, zero);
                    return Ok(ExtVal::Finite(zero));
                }
                return Ok(ExtVal::Dne);
            }

            if has_zero && inf_sign.is_some() {
                return Ok(ExtVal::Indeterminate);
            }
            if has_zero {
                return Ok(ExtVal::Finite(rcx.arena.int(0i64)?));
            }
            if let Some(mut sgn) = inf_sign {
                for &fe in &fin_factors {
                    let Some(fs) = const_sign(rcx.arena, fe) else {
                        return Ok(ExtVal::Indeterminate);
                    };
                    if fs == 0 {
                        return Ok(ExtVal::Indeterminate);
                    }
                    sgn *= fs;
                }
                return Ok(if sgn > 0 {
                    ExtVal::PosInf
                } else {
                    ExtVal::NegInf
                });
            }

            let prod = if fin_factors.is_empty() {
                rcx.arena.int(1i64)?
            } else if fin_factors.len() == 1 {
                fin_factors[0]
            } else {
                rcx.arena.mul(fin_factors)?
            };
            Ok(ExtVal::Finite(simplify_silent(rcx, prod)?))
        }
        Node::Pow(base, exp) => eval_pow_limit(
            rcx,
            expr,
            base,
            exp,
            var,
            approach,
            rec_depth + 1,
            lhop_depth,
        ),
        Node::Apply(Func::Builtin(bf), args) => eval_builtin_limit(
            rcx,
            expr,
            bf,
            &args,
            var,
            approach,
            rec_depth + 1,
            lhop_depth,
        ),
        Node::Apply(Func::User(_), _) | Node::Rel(_, _, _) | Node::Matrix { .. } | Node::Str(_) => {
            Ok(ExtVal::Indeterminate)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_pow_limit(
    rcx: &mut RewriteCtx<'_>,
    full_expr: ExprId,
    base: ExprId,
    exp: ExprId,
    var: SymbolId,
    approach: CanonApproach,
    rec_depth: u32,
    lhop_depth: u32,
) -> Result<ExtVal, Interrupted> {
    let b_val = eval_canonical(rcx, base, var, approach, rec_depth + 1, lhop_depth)?;
    let e_val = eval_canonical(rcx, exp, var, approach, rec_depth + 1, lhop_depth)?;

    if matches!(b_val, ExtVal::Dne) || matches!(e_val, ExtVal::Dne) {
        return Ok(ExtVal::Dne);
    }
    if matches!(b_val, ExtVal::Indeterminate) || matches!(e_val, ExtVal::Indeterminate) {
        return Ok(ExtVal::Indeterminate);
    }

    match (b_val, e_val) {
        // Exponential indeterminate forms: `1^(±∞)`, `0^0`, `(±∞)^0`.
        (ExtVal::Finite(b), ExtVal::PosInf | ExtVal::NegInf) if is_one_node(rcx.arena, b) => {
            eval_exp_log_power(
                rcx,
                full_expr,
                base,
                exp,
                var,
                approach,
                rec_depth + 1,
                lhop_depth,
            )
        }
        (ExtVal::Finite(b), ExtVal::Finite(e))
            if is_zero_node(rcx.arena, b) && is_zero_node(rcx.arena, e) =>
        {
            eval_exp_log_power(
                rcx,
                full_expr,
                base,
                exp,
                var,
                approach,
                rec_depth + 1,
                lhop_depth,
            )
        }
        (ExtVal::PosInf, ExtVal::Finite(e)) if is_zero_node(rcx.arena, e) => eval_exp_log_power(
            rcx,
            full_expr,
            base,
            exp,
            var,
            approach,
            rec_depth + 1,
            lhop_depth,
        ),
        // `0^(negative)` → signed `±∞` (or `Dne` for even root of negative).
        (ExtVal::Finite(b), ExtVal::Finite(e)) if is_zero_node(rcx.arena, b) => {
            let Some(es) = const_sign(rcx.arena, e) else {
                return Ok(ExtVal::Indeterminate);
            };
            if es > 0 {
                // `0^(positive)`: check Real domain if base approaches 0 from negative side!
                if rcx.ctx.domain == DomainMode::Real && !is_integer_or_odd_rational(rcx.arena, e) {
                    if let Some(-1) = sign_near_canonical(rcx, base, var, approach)? {
                        return Ok(ExtVal::Dne);
                    }
                }
                return Ok(ExtVal::Finite(rcx.arena.int(0i64)?));
            }
            // `es < 0`: pole `1 / base^|e|`.
            let Some(bs) = sign_near_canonical(rcx, base, var, approach)? else {
                return Ok(ExtVal::Indeterminate);
            };
            if bs == 0 {
                return Ok(ExtVal::Dne);
            }
            if bs > 0 {
                return Ok(ExtVal::PosInf);
            }
            // `bs < 0`: parity of integer/rational exponent decides sign.
            match negative_base_power_sign(rcx.arena, e, rcx.ctx.domain) {
                Some(1) => Ok(ExtVal::PosInf),
                Some(-1) => Ok(ExtVal::NegInf),
                None => Ok(ExtVal::Dne),
                _ => Ok(ExtVal::Indeterminate),
            }
        }
        (ExtVal::Finite(b), ExtVal::Finite(e)) => {
            if rcx.ctx.domain == DomainMode::Real
                && const_sign(rcx.arena, b) == Some(-1)
                && !is_integer_or_odd_rational(rcx.arena, e)
            {
                return Ok(ExtVal::Dne);
            }
            let p = rcx.arena.pow(b, e)?;
            let simp = simplify_silent(rcx, p)?;
            if contains_undefined(rcx.arena, simp) {
                Ok(ExtVal::Dne)
            } else {
                Ok(ExtVal::Finite(simp))
            }
        }
        // `b^(±∞)` with finite `b != 1`.
        (ExtVal::Finite(b), ExtVal::PosInf) => {
            if is_zero_node(rcx.arena, b) {
                if rcx.ctx.domain == DomainMode::Real
                    && sign_near_canonical(rcx, base, var, approach)? == Some(-1)
                {
                    return Ok(ExtVal::Dne);
                }
                return Ok(ExtVal::Finite(rcx.arena.int(0i64)?));
            }
            match compare_const_to_one(rcx.arena, b) {
                Some(Ordering::Greater) => Ok(ExtVal::PosInf),
                Some(Ordering::Less) => {
                    if const_sign(rcx.arena, b) == Some(1) {
                        Ok(ExtVal::Finite(rcx.arena.int(0i64)?))
                    } else {
                        Ok(ExtVal::Dne)
                    }
                }
                _ => Ok(ExtVal::Indeterminate),
            }
        }
        (ExtVal::Finite(b), ExtVal::NegInf) => {
            if is_zero_node(rcx.arena, b) {
                return match sign_near_canonical(rcx, base, var, approach)? {
                    Some(1) => Ok(ExtVal::PosInf),
                    _ => Ok(ExtVal::Dne),
                };
            }
            match compare_const_to_one(rcx.arena, b) {
                Some(Ordering::Greater) => Ok(ExtVal::Finite(rcx.arena.int(0i64)?)),
                Some(Ordering::Less) => {
                    if const_sign(rcx.arena, b) == Some(1) {
                        Ok(ExtVal::PosInf)
                    } else {
                        Ok(ExtVal::Dne)
                    }
                }
                _ => Ok(ExtVal::Indeterminate),
            }
        }
        (ExtVal::PosInf, ExtVal::Finite(e)) => match const_sign(rcx.arena, e) {
            Some(1) => Ok(ExtVal::PosInf),
            Some(-1) => Ok(ExtVal::Finite(rcx.arena.int(0i64)?)),
            _ => Ok(ExtVal::Indeterminate),
        },
        (ExtVal::NegInf, ExtVal::Finite(e)) => {
            let Some(es) = const_sign(rcx.arena, e) else {
                return Ok(ExtVal::Indeterminate);
            };
            if es < 0 {
                if !is_integer_or_odd_rational(rcx.arena, e) && rcx.ctx.domain == DomainMode::Real {
                    return Ok(ExtVal::Dne);
                }
                return Ok(ExtVal::Finite(rcx.arena.int(0i64)?));
            }
            if es == 0 {
                return Ok(ExtVal::Dne);
            }
            match negative_base_power_sign(rcx.arena, e, rcx.ctx.domain) {
                Some(1) => Ok(ExtVal::PosInf),
                Some(-1) => Ok(ExtVal::NegInf),
                None => Ok(ExtVal::Dne),
                _ => Ok(ExtVal::Indeterminate),
            }
        }
        (ExtVal::PosInf, ExtVal::PosInf) => Ok(ExtVal::PosInf),
        (ExtVal::PosInf, ExtVal::NegInf) => Ok(ExtVal::Finite(rcx.arena.int(0i64)?)),
        (ExtVal::NegInf, ExtVal::PosInf | ExtVal::NegInf) => Ok(ExtVal::Dne),
        _ => Ok(ExtVal::Indeterminate),
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_exp_log_power(
    rcx: &mut RewriteCtx<'_>,
    full_expr: ExprId,
    base: ExprId,
    exp: ExprId,
    var: SymbolId,
    approach: CanonApproach,
    rec_depth: u32,
    lhop_depth: u32,
) -> Result<ExtVal, Interrupted> {
    if rcx.ctx.domain == DomainMode::Real
        && sign_near_canonical(rcx, base, var, approach)? == Some(-1)
    {
        return Ok(ExtVal::Dne);
    }
    let ln_b = rcx.arena.apply_builtin(BuiltinFn::Ln, vec![base])?;
    let exponent_expr = rcx.arena.mul(vec![exp, ln_b])?;
    let rewritten = rcx
        .arena
        .apply_builtin(BuiltinFn::Exp, vec![exponent_expr])?;
    record_limit_step(
        rcx,
        "limit.exp_log_form",
        StepLevel::Standard,
        full_expr,
        rewritten,
    );

    let l_val = eval_canonical(rcx, exponent_expr, var, approach, rec_depth + 1, lhop_depth)?;
    match l_val {
        ExtVal::Finite(l) => Ok(ExtVal::Finite(eval_exp_exact(rcx, l)?)),
        ExtVal::PosInf => Ok(ExtVal::PosInf),
        ExtVal::NegInf => Ok(ExtVal::Finite(rcx.arena.int(0i64)?)),
        ExtVal::Dne => Ok(ExtVal::Dne),
        ExtVal::Indeterminate => Ok(ExtVal::Indeterminate),
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_builtin_limit(
    rcx: &mut RewriteCtx<'_>,
    full_expr: ExprId,
    bf: BuiltinFn,
    args: &[ExprId],
    var: SymbolId,
    approach: CanonApproach,
    rec_depth: u32,
    lhop_depth: u32,
) -> Result<ExtVal, Interrupted> {
    match (bf, args) {
        (BuiltinFn::Exp, [u]) => {
            match eval_canonical(rcx, *u, var, approach, rec_depth + 1, lhop_depth)? {
                ExtVal::Finite(v) => Ok(ExtVal::Finite(eval_exp_exact(rcx, v)?)),
                ExtVal::PosInf => Ok(ExtVal::PosInf),
                ExtVal::NegInf => Ok(ExtVal::Finite(rcx.arena.int(0i64)?)),
                ExtVal::Dne => Ok(ExtVal::Dne),
                ExtVal::Indeterminate => Ok(ExtVal::Indeterminate),
            }
        }
        (BuiltinFn::Ln, [u]) => {
            match eval_canonical(rcx, *u, var, approach, rec_depth + 1, lhop_depth)? {
                ExtVal::PosInf => Ok(ExtVal::PosInf),
                ExtVal::NegInf | ExtVal::Dne => Ok(ExtVal::Dne),
                ExtVal::Indeterminate => Ok(ExtVal::Indeterminate),
                ExtVal::Finite(v) => {
                    if is_zero_node(rcx.arena, v) {
                        match sign_near_canonical(rcx, *u, var, approach)? {
                            Some(1) => Ok(ExtVal::NegInf),
                            _ => Ok(ExtVal::Dne),
                        }
                    } else if const_sign(rcx.arena, v) == Some(-1)
                        && rcx.ctx.domain == DomainMode::Real
                    {
                        Ok(ExtVal::Dne)
                    } else {
                        let ln_v = rcx.arena.apply_builtin(BuiltinFn::Ln, vec![v])?;
                        Ok(ExtVal::Finite(simplify_silent(rcx, ln_v)?))
                    }
                }
            }
        }
        (BuiltinFn::Log10, [u]) => {
            let ln_u = rcx.arena.apply_builtin(BuiltinFn::Ln, vec![*u])?;
            let ten = rcx.arena.int(10i64)?;
            let ln_10 = rcx.arena.apply_builtin(BuiltinFn::Ln, vec![ten])?;
            let ratio = rcx.arena.div(ln_u, ln_10)?;
            eval_canonical(rcx, ratio, var, approach, rec_depth + 1, lhop_depth)
        }
        (BuiltinFn::LogBase, [b, u]) => {
            let ln_u = rcx.arena.apply_builtin(BuiltinFn::Ln, vec![*u])?;
            let ln_b = rcx.arena.apply_builtin(BuiltinFn::Ln, vec![*b])?;
            let ratio = rcx.arena.div(ln_u, ln_b)?;
            eval_canonical(rcx, ratio, var, approach, rec_depth + 1, lhop_depth)
        }
        (BuiltinFn::Abs, [u]) => {
            match eval_canonical(rcx, *u, var, approach, rec_depth + 1, lhop_depth)? {
                ExtVal::PosInf | ExtVal::NegInf => Ok(ExtVal::PosInf),
                ExtVal::Finite(v) => {
                    let abs_v = rcx.arena.apply_builtin(BuiltinFn::Abs, vec![v])?;
                    Ok(ExtVal::Finite(simplify_silent(rcx, abs_v)?))
                }
                ExtVal::Dne => Ok(ExtVal::Dne),
                ExtVal::Indeterminate => Ok(ExtVal::Indeterminate),
            }
        }
        (BuiltinFn::Sin | BuiltinFn::Cos, [u]) => {
            match eval_canonical(rcx, *u, var, approach, rec_depth + 1, lhop_depth)? {
                ExtVal::PosInf | ExtVal::NegInf => {
                    let undef = rcx.arena.constant(Constant::Undefined)?;
                    record_limit_step(
                        rcx,
                        "limit.oscillatory",
                        StepLevel::Student,
                        full_expr,
                        undef,
                    );
                    Ok(ExtVal::Dne)
                }
                ExtVal::Finite(v) => {
                    let applied = rcx.arena.apply_builtin(bf, vec![v])?;
                    Ok(ExtVal::Finite(simplify_silent(rcx, applied)?))
                }
                ExtVal::Dne => Ok(ExtVal::Dne),
                ExtVal::Indeterminate => Ok(ExtVal::Indeterminate),
            }
        }
        (BuiltinFn::Tan, [u]) => {
            match eval_canonical(rcx, *u, var, approach, rec_depth + 1, lhop_depth)? {
                ExtVal::PosInf | ExtVal::NegInf => {
                    let undef = rcx.arena.constant(Constant::Undefined)?;
                    record_limit_step(
                        rcx,
                        "limit.oscillatory",
                        StepLevel::Student,
                        full_expr,
                        undef,
                    );
                    Ok(ExtVal::Dne)
                }
                ExtVal::Finite(v) => {
                    let applied = rcx.arena.apply_builtin(BuiltinFn::Tan, vec![v])?;
                    let simp = simplify_silent(rcx, applied)?;
                    if contains_undefined(rcx.arena, simp) {
                        // Pole of `tan(u)` (e.g. `u → π/2`): rewrite as `sin(u)/cos(u)` for exact sign!
                        let s = rcx.arena.apply_builtin(BuiltinFn::Sin, vec![*u])?;
                        let c = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![*u])?;
                        let ratio = rcx.arena.div(s, c)?;
                        eval_canonical(rcx, ratio, var, approach, rec_depth + 1, lhop_depth)
                    } else {
                        Ok(ExtVal::Finite(simp))
                    }
                }
                ExtVal::Dne => Ok(ExtVal::Dne),
                ExtVal::Indeterminate => Ok(ExtVal::Indeterminate),
            }
        }
        (BuiltinFn::Cot, [u]) => {
            let c = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![*u])?;
            let s = rcx.arena.apply_builtin(BuiltinFn::Sin, vec![*u])?;
            let ratio = rcx.arena.div(c, s)?;
            eval_canonical(rcx, ratio, var, approach, rec_depth + 1, lhop_depth)
        }
        (BuiltinFn::Atan, [u]) => {
            match eval_canonical(rcx, *u, var, approach, rec_depth + 1, lhop_depth)? {
                ExtVal::PosInf => {
                    let half = rcx.arena.rat(Rational::from_i64_pair(1, 2).expect("1/2"))?;
                    let pi = rcx.arena.constant(Constant::Pi)?;
                    Ok(ExtVal::Finite(rcx.arena.mul(vec![half, pi])?))
                }
                ExtVal::NegInf => {
                    let neg_half = rcx
                        .arena
                        .rat(Rational::from_i64_pair(-1, 2).expect("-1/2"))?;
                    let pi = rcx.arena.constant(Constant::Pi)?;
                    Ok(ExtVal::Finite(rcx.arena.mul(vec![neg_half, pi])?))
                }
                ExtVal::Finite(v) => {
                    let applied = rcx.arena.apply_builtin(BuiltinFn::Atan, vec![v])?;
                    Ok(ExtVal::Finite(simplify_silent(rcx, applied)?))
                }
                ExtVal::Dne => Ok(ExtVal::Dne),
                ExtVal::Indeterminate => Ok(ExtVal::Indeterminate),
            }
        }
        (BuiltinFn::Asin | BuiltinFn::Acos, [u]) => {
            match eval_canonical(rcx, *u, var, approach, rec_depth + 1, lhop_depth)? {
                ExtVal::Finite(v) => {
                    let applied = rcx.arena.apply_builtin(bf, vec![v])?;
                    Ok(ExtVal::Finite(simplify_silent(rcx, applied)?))
                }
                _ => Ok(ExtVal::Dne),
            }
        }
        (BuiltinFn::Sinh, [u]) => {
            match eval_canonical(rcx, *u, var, approach, rec_depth + 1, lhop_depth)? {
                ExtVal::PosInf => Ok(ExtVal::PosInf),
                ExtVal::NegInf => Ok(ExtVal::NegInf),
                ExtVal::Finite(v) => {
                    let applied = rcx.arena.apply_builtin(BuiltinFn::Sinh, vec![v])?;
                    Ok(ExtVal::Finite(simplify_silent(rcx, applied)?))
                }
                ExtVal::Dne => Ok(ExtVal::Dne),
                ExtVal::Indeterminate => Ok(ExtVal::Indeterminate),
            }
        }
        (BuiltinFn::Cosh, [u]) => {
            match eval_canonical(rcx, *u, var, approach, rec_depth + 1, lhop_depth)? {
                ExtVal::PosInf | ExtVal::NegInf => Ok(ExtVal::PosInf),
                ExtVal::Finite(v) => {
                    let applied = rcx.arena.apply_builtin(BuiltinFn::Cosh, vec![v])?;
                    Ok(ExtVal::Finite(simplify_silent(rcx, applied)?))
                }
                ExtVal::Dne => Ok(ExtVal::Dne),
                ExtVal::Indeterminate => Ok(ExtVal::Indeterminate),
            }
        }
        (BuiltinFn::Tanh, [u]) => {
            match eval_canonical(rcx, *u, var, approach, rec_depth + 1, lhop_depth)? {
                ExtVal::PosInf => Ok(ExtVal::Finite(rcx.arena.int(1i64)?)),
                ExtVal::NegInf => Ok(ExtVal::Finite(rcx.arena.int(-1i64)?)),
                ExtVal::Finite(v) => {
                    let applied = rcx.arena.apply_builtin(BuiltinFn::Tanh, vec![v])?;
                    Ok(ExtVal::Finite(simplify_silent(rcx, applied)?))
                }
                ExtVal::Dne => Ok(ExtVal::Dne),
                ExtVal::Indeterminate => Ok(ExtVal::Indeterminate),
            }
        }
        _ => Ok(ExtVal::Indeterminate),
    }
}

// ============================================================================
// Engine 1: Truncated Symbolic Puiseux / Laurent Series Around `x → 0⁺`
// ============================================================================

#[derive(Clone, Debug)]
struct Series {
    /// Strictly ascending `(rational_exponent, nonzero_coeff_expr)` terms.
    terms: Vec<(Rational, ExprId)>,
    /// Truncation big-O order (strictly greater than all stored term exponents).
    order: Rational,
}

#[derive(Copy, Clone, Debug)]
enum SeriesErr {
    Unsupported,
    DomainDne,
    Oscillatory,
}

fn try_series_limit(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
) -> Result<Option<ExtVal>, Interrupted> {
    for &ord in &SERIES_ORDERS {
        let target_ord = Rational::from(ord);
        match expand_series(rcx, expr, var, target_ord) {
            Ok(Ok(s)) => {
                if let Some((e0, c0)) = s.terms.first() {
                    if e0.is_positive() {
                        return Ok(Some(ExtVal::Finite(rcx.arena.int(0i64)?)));
                    }
                    if e0.is_zero() {
                        return Ok(Some(ExtVal::Finite(simplify_silent(rcx, *c0)?)));
                    }
                    // Leading exponent `e0 < 0`: sign of leading coefficient determines `±∞`.
                    return match const_sign(rcx.arena, *c0) {
                        Some(1) => Ok(Some(ExtVal::PosInf)),
                        Some(-1) => Ok(Some(ExtVal::NegInf)),
                        _ => Ok(None),
                    };
                }
                if s.order.is_positive() {
                    return Ok(Some(ExtVal::Finite(rcx.arena.int(0i64)?)));
                }
                // All terms cancelled below `order <= 0`; loop to retry with higher truncation order.
            }
            Ok(Err(SeriesErr::DomainDne | SeriesErr::Oscillatory)) => {
                return Ok(Some(ExtVal::Dne));
            }
            Ok(Err(SeriesErr::Unsupported)) => return Ok(None),
            Err(interrupted) => return Err(interrupted),
        }
    }
    Ok(None)
}

fn expand_series(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    order: Rational,
) -> Result<Result<Series, SeriesErr>, Interrupted> {
    rcx.tick()?;
    if !depends_on(rcx.arena, expr, var) {
        if contains_undef_or_inf(rcx.arena, expr) {
            return Ok(Err(SeriesErr::Unsupported));
        }
        let c = simplify_silent(rcx, expr)?;
        let terms = if is_zero_node(rcx.arena, c) {
            Vec::new()
        } else {
            vec![(Rational::zero(), c)]
        };
        return Ok(Ok(Series { terms, order }));
    }

    match rcx.arena.get(expr).clone() {
        Node::Symbol(s) if s == var => {
            let one = rcx.arena.int(1i64)?;
            let terms = if order > Rational::one() {
                vec![(Rational::one(), one)]
            } else {
                Vec::new()
            };
            Ok(Ok(Series { terms, order }))
        }
        Node::Add(xs) => {
            let mut acc = Series {
                terms: Vec::new(),
                order: order.clone(),
            };
            for &child in &xs {
                let s = match expand_series(rcx, child, var, order.clone())? {
                    Ok(s) => s,
                    Err(e) => return Ok(Err(e)),
                };
                acc = series_add(rcx, &acc, &s)?;
            }
            Ok(Ok(acc))
        }
        Node::Mul(xs) => {
            // Over-expanding by +4 orders handles negative poles like `(1/x^2) * (1 - cos(x))`
            // and `(tan(x) - sin(x)) / x^3` cleanly.
            let boost = order + Rational::from(4);
            let one_id = rcx.arena.int(1i64)?;
            let mut acc = series_const(rcx, one_id, boost.clone())?;
            for &child in &xs {
                let s = match expand_series(rcx, child, var, boost.clone())? {
                    Ok(s) => s,
                    Err(e) => return Ok(Err(e)),
                };
                acc = series_mul(rcx, &acc, &s)?;
            }
            Ok(Ok(acc))
        }
        Node::Pow(base, exp) => {
            // Fast exact rational exponent `base^(p/q)` (covers `1/x`, `sqrt(...)`, `x^(1/3)`, etc.).
            if let Some(r) = as_exact_rational(rcx.arena, exp) {
                let boost = order + Rational::from(4);
                let bs = match expand_series(rcx, base, var, boost)? {
                    Ok(s) => s,
                    Err(e) => return Ok(Err(e)),
                };
                return series_pow_rat(rcx, &bs, &r);
            }
            // General exponent `base^exp` -> `exp(exp * ln(base))`!
            let boost = order + Rational::from(4);
            let bs = match expand_series(rcx, base, var, boost.clone())? {
                Ok(s) => s,
                Err(e) => return Ok(Err(e)),
            };
            let es = match expand_series(rcx, exp, var, boost)? {
                Ok(s) => s,
                Err(e) => return Ok(Err(e)),
            };
            let ln_bs = match series_ln(rcx, &bs)? {
                Ok(s) => s,
                Err(e) => return Ok(Err(e)),
            };
            let prod = series_mul(rcx, &es, &ln_bs)?;
            series_exp(rcx, &prod)
        }
        Node::Apply(Func::Builtin(bf), args) => match (bf, args.as_ref()) {
            (BuiltinFn::Sin, [u]) => {
                let s = match expand_series(rcx, *u, var, order)? {
                    Ok(s) => s,
                    Err(e) => return Ok(Err(e)),
                };
                series_sin(rcx, &s)
            }
            (BuiltinFn::Cos, [u]) => {
                let s = match expand_series(rcx, *u, var, order)? {
                    Ok(s) => s,
                    Err(e) => return Ok(Err(e)),
                };
                series_cos(rcx, &s)
            }
            (BuiltinFn::Tan, [u]) => {
                let boost = order + Rational::from(2);
                let s = match expand_series(rcx, *u, var, boost)? {
                    Ok(s) => s,
                    Err(e) => return Ok(Err(e)),
                };
                let sin_s = match series_sin(rcx, &s)? {
                    Ok(v) => v,
                    Err(e) => return Ok(Err(e)),
                };
                let cos_s = match series_cos(rcx, &s)? {
                    Ok(v) => v,
                    Err(e) => return Ok(Err(e)),
                };
                let inv_cos = match series_pow_rat(rcx, &cos_s, &Rational::from(-1))? {
                    Ok(v) => v,
                    Err(e) => return Ok(Err(e)),
                };
                Ok(Ok(series_mul(rcx, &sin_s, &inv_cos)?))
            }
            (BuiltinFn::Exp, [u]) => {
                let s = match expand_series(rcx, *u, var, order)? {
                    Ok(s) => s,
                    Err(e) => return Ok(Err(e)),
                };
                series_exp(rcx, &s)
            }
            (BuiltinFn::Ln, [u]) => {
                let s = match expand_series(rcx, *u, var, order)? {
                    Ok(s) => s,
                    Err(e) => return Ok(Err(e)),
                };
                series_ln(rcx, &s)
            }
            (BuiltinFn::Abs, [u]) => {
                let s = match expand_series(rcx, *u, var, order)? {
                    Ok(s) => s,
                    Err(e) => return Ok(Err(e)),
                };
                let Some((_, c0)) = s.terms.first() else {
                    return Ok(Ok(s));
                };
                match const_sign(rcx.arena, *c0) {
                    Some(1) => Ok(Ok(s)),
                    Some(-1) => Ok(Ok(series_neg(rcx, &s)?)),
                    _ => Ok(Err(SeriesErr::Unsupported)),
                }
            }
            _ => Ok(Err(SeriesErr::Unsupported)),
        },
        _ => Ok(Err(SeriesErr::Unsupported)),
    }
}

fn series_const(
    rcx: &mut RewriteCtx<'_>,
    c: ExprId,
    order: Rational,
) -> Result<Series, Interrupted> {
    let cs = simplify_silent(rcx, c)?;
    let terms = if is_zero_node(rcx.arena, cs) || order <= Rational::zero() {
        Vec::new()
    } else {
        vec![(Rational::zero(), cs)]
    };
    Ok(Series { terms, order })
}

fn series_neg(rcx: &mut RewriteCtx<'_>, s: &Series) -> Result<Series, Interrupted> {
    let mut terms = Vec::with_capacity(s.terms.len());
    for (e, c) in &s.terms {
        let neg_c = rcx.arena.neg(*c)?;
        terms.push((e.clone(), simplify_silent(rcx, neg_c)?));
    }
    Ok(Series {
        terms,
        order: s.order.clone(),
    })
}

fn series_scale(
    rcx: &mut RewriteCtx<'_>,
    s: &Series,
    factor: ExprId,
) -> Result<Series, Interrupted> {
    if is_zero_node(rcx.arena, factor) {
        return Ok(Series {
            terms: Vec::new(),
            order: s.order.clone(),
        });
    }
    let mut terms = Vec::with_capacity(s.terms.len());
    for (e, c) in &s.terms {
        let prod = rcx.arena.mul(vec![*c, factor])?;
        let simp = simplify_silent(rcx, prod)?;
        if !is_zero_node(rcx.arena, simp) {
            terms.push((e.clone(), simp));
        }
    }
    Ok(Series {
        terms,
        order: s.order.clone(),
    })
}

fn series_add(rcx: &mut RewriteCtx<'_>, a: &Series, b: &Series) -> Result<Series, Interrupted> {
    let order = if a.order <= b.order {
        a.order.clone()
    } else {
        b.order.clone()
    };
    let mut terms = Vec::with_capacity(a.terms.len() + b.terms.len());
    let (mut i, mut j) = (0usize, 0usize);
    while i < a.terms.len() || j < b.terms.len() {
        rcx.tick()?;
        let next = match (a.terms.get(i), b.terms.get(j)) {
            (Some((ea, ca)), Some((eb, cb))) => match ea.cmp(eb) {
                Ordering::Less => {
                    i += 1;
                    (ea.clone(), *ca)
                }
                Ordering::Greater => {
                    j += 1;
                    (eb.clone(), *cb)
                }
                Ordering::Equal => {
                    i += 1;
                    j += 1;
                    let sum = rcx.arena.add(vec![*ca, *cb])?;
                    (ea.clone(), simplify_silent(rcx, sum)?)
                }
            },
            (Some((ea, ca)), None) => {
                i += 1;
                (ea.clone(), *ca)
            }
            (None, Some((eb, cb))) => {
                j += 1;
                (eb.clone(), *cb)
            }
            (None, None) => break,
        };
        if next.0 < order && !is_zero_node(rcx.arena, next.1) {
            terms.push(next);
        }
    }
    Ok(Series { terms, order })
}

fn series_mul(rcx: &mut RewriteCtx<'_>, a: &Series, b: &Series) -> Result<Series, Interrupted> {
    let ea = a.terms.first().map_or(&a.order, |(e, _)| e);
    let eb = b.terms.first().map_or(&b.order, |(e, _)| e);
    let ord1 = ea.clone() + b.order.clone();
    let ord2 = eb.clone() + a.order.clone();
    let order = if ord1 <= ord2 { ord1 } else { ord2 };

    if a.terms.is_empty() || b.terms.is_empty() {
        return Ok(Series {
            terms: Vec::new(),
            order,
        });
    }

    let mut acc: Vec<(Rational, Vec<ExprId>)> = Vec::new();
    for (e1, c1) in &a.terms {
        for (e2, c2) in &b.terms {
            rcx.tick()?;
            let e = e1.clone() + e2.clone();
            if e >= order {
                break;
            }
            let prod = rcx.arena.mul(vec![*c1, *c2])?;
            if let Some((_, bucket)) = acc.iter_mut().find(|(ex, _)| *ex == e) {
                bucket.push(prod);
            } else {
                acc.push((e, vec![prod]));
            }
        }
    }
    acc.sort_by(|(e1, _), (e2, _)| e1.cmp(e2));

    let mut terms = Vec::with_capacity(acc.len());
    for (e, bucket) in acc {
        let sum = if bucket.len() == 1 {
            bucket[0]
        } else {
            rcx.arena.add(bucket)?
        };
        let simp = simplify_silent(rcx, sum)?;
        if !is_zero_node(rcx.arena, simp) {
            terms.push((e, simp));
        }
    }
    Ok(Series { terms, order })
}

fn series_pow_rat(
    rcx: &mut RewriteCtx<'_>,
    s: &Series,
    r: &Rational,
) -> Result<Result<Series, SeriesErr>, Interrupted> {
    if r.is_zero() {
        let one = rcx.arena.int(1i64)?;
        return Ok(Ok(series_const(rcx, one, s.order.clone())?));
    }
    if r.is_one() {
        return Ok(Ok(s.clone()));
    }
    let Some((e0, c0)) = s.terms.first().cloned() else {
        return if r.is_positive() {
            Ok(Ok(Series {
                terms: Vec::new(),
                order: s.order.clone() * r.clone(),
            }))
        } else {
            Ok(Err(SeriesErr::Unsupported))
        };
    };

    // Real-domain check for even-denominator rational exponent on a negative leading term.
    let even_denom = (&r.denom() % &Integer::from(2i64)).is_zero();
    if even_denom && rcx.ctx.domain == DomainMode::Real && const_sign(rcx.arena, c0) == Some(-1) {
        return Ok(Err(SeriesErr::DomainDne));
    }

    // Factor out `c0 * x^e0`: `s = c0 * x^e0 * (1 + u)` where `u` has strictly positive exponents.
    let rel_ord = s.order.clone() - e0.clone();
    let neg_one_id = rcx.arena.int(-1i64)?;
    let inv_c0 = rcx.arena.pow(c0, neg_one_id)?;
    let mut u_terms = Vec::with_capacity(s.terms.len().saturating_sub(1));
    for (e, c) in &s.terms[1..] {
        let shifted_e = e.clone() - e0.clone();
        let ratio = rcx.arena.mul(vec![*c, inv_c0])?;
        let simp = simplify_silent(rcx, ratio)?;
        if !is_zero_node(rcx.arena, simp) {
            u_terms.push((shifted_e, simp));
        }
    }
    let u = Series {
        terms: u_terms,
        order: rel_ord.clone(),
    };

    // Compute `(1 + u)^r = sum_{k=0..} C(r, k) * u^k` until leading exponent of `u^k >= rel_ord`.
    let one = rcx.arena.int(1i64)?;
    let mut res = series_const(rcx, one, rel_ord.clone())?;
    if let Some((u_lead, _)) = u.terms.first().cloned() {
        let mut u_pow = series_const(rcx, one, rel_ord.clone())?;
        let mut binom = Rational::one();
        let mut k = 1i64;
        while Rational::from(k) * u_lead.clone() < rel_ord && k <= 24 {
            rcx.tick()?;
            let inv_k = Rational::from_i64_pair(1, k).expect("k >= 1");
            let factor = (r.clone() - Rational::from(k - 1)) * inv_k;
            binom = binom * factor;
            if binom.is_zero() {
                break;
            }
            u_pow = series_mul(rcx, &u_pow, &u)?;
            let b_expr = rcx.arena.rat(binom.clone())?;
            let term = series_scale(rcx, &u_pow, b_expr)?;
            res = series_add(rcx, &res, &term)?;
            k += 1;
        }
    }

    // Multiply back by `c0^r * x^(r * e0)`.
    let r_expr = rcx.arena.rat(r.clone())?;
    let c0_pow = rcx.arena.pow(c0, r_expr)?;
    let c0_pow_simp = simplify_silent(rcx, c0_pow)?;
    if contains_undefined(rcx.arena, c0_pow_simp) {
        return Ok(Err(SeriesErr::DomainDne));
    }
    let shift = e0 * r.clone();
    let scaled = series_scale(rcx, &res, c0_pow_simp)?;
    let shifted_terms = scaled
        .terms
        .into_iter()
        .map(|(e, c)| (e + shift.clone(), c))
        .collect();
    Ok(Ok(Series {
        terms: shifted_terms,
        order: scaled.order + shift,
    }))
}

fn split_const_and_tail(
    rcx: &mut RewriteCtx<'_>,
    s: &Series,
) -> Result<Result<(ExprId, Series), SeriesErr>, Interrupted> {
    if let Some((e0, _)) = s.terms.first()
        && e0.is_negative()
    {
        return Ok(Err(SeriesErr::Unsupported));
    }
    let (c0, start_idx) = match s.terms.first() {
        Some((e, c)) if e.is_zero() => (*c, 1usize),
        _ => (rcx.arena.int(0i64)?, 0usize),
    };
    let tail = Series {
        terms: s.terms[start_idx..].to_vec(),
        order: s.order.clone(),
    };
    Ok(Ok((c0, tail)))
}

fn series_exp(
    rcx: &mut RewriteCtx<'_>,
    s: &Series,
) -> Result<Result<Series, SeriesErr>, Interrupted> {
    let (c0, u) = match split_const_and_tail(rcx, s)? {
        Ok(pair) => pair,
        Err(e) => return Ok(Err(e)),
    };
    let one = rcx.arena.int(1i64)?;
    let mut res = series_const(rcx, one, u.order.clone())?;
    if let Some((u_lead, _)) = u.terms.first().cloned() {
        let mut u_pow = series_const(rcx, one, u.order.clone())?;
        let mut inv_fact = Rational::one();
        let mut k = 1i64;
        while Rational::from(k) * u_lead.clone() < u.order && k <= 20 {
            rcx.tick()?;
            inv_fact = inv_fact * Rational::from_i64_pair(1, k).expect("k >= 1");
            u_pow = series_mul(rcx, &u_pow, &u)?;
            let coeff = rcx.arena.rat(inv_fact.clone())?;
            let term = series_scale(rcx, &u_pow, coeff)?;
            res = series_add(rcx, &res, &term)?;
            k += 1;
        }
    }
    let exp_c0 = eval_exp_exact(rcx, c0)?;
    Ok(Ok(series_scale(rcx, &res, exp_c0)?))
}

fn series_ln(
    rcx: &mut RewriteCtx<'_>,
    s: &Series,
) -> Result<Result<Series, SeriesErr>, Interrupted> {
    let Some((e0, c0)) = s.terms.first().cloned() else {
        return Ok(Err(SeriesErr::Unsupported));
    };
    if !e0.is_zero() {
        // Logarithmic singularity `e0 * ln(x)` — handled by Engine 2!
        return Ok(Err(SeriesErr::Unsupported));
    }
    if rcx.ctx.domain == DomainMode::Real && const_sign(rcx.arena, c0) == Some(-1) {
        return Ok(Err(SeriesErr::DomainDne));
    }
    // `ln(c0 * (1 + u)) = ln(c0) + sum_{k>=1} (-1)^(k-1) * u^k / k`.
    let neg_one_id = rcx.arena.int(-1i64)?;
    let inv_c0 = rcx.arena.pow(c0, neg_one_id)?;
    let mut u_terms = Vec::with_capacity(s.terms.len().saturating_sub(1));
    for (e, c) in &s.terms[1..] {
        let ratio = rcx.arena.mul(vec![*c, inv_c0])?;
        let simp = simplify_silent(rcx, ratio)?;
        if !is_zero_node(rcx.arena, simp) {
            u_terms.push((e.clone(), simp));
        }
    }
    let u = Series {
        terms: u_terms,
        order: s.order.clone(),
    };
    let ln_c0 = if is_one_node(rcx.arena, c0) {
        rcx.arena.int(0i64)?
    } else {
        let raw = rcx.arena.apply_builtin(BuiltinFn::Ln, vec![c0])?;
        simplify_silent(rcx, raw)?
    };
    let mut res = series_const(rcx, ln_c0, s.order.clone())?;
    if let Some((u_lead, _)) = u.terms.first().cloned() {
        let one = rcx.arena.int(1i64)?;
        let mut u_pow = series_const(rcx, one, s.order.clone())?;
        let mut k = 1i64;
        while Rational::from(k) * u_lead.clone() < s.order && k <= 20 {
            rcx.tick()?;
            u_pow = series_mul(rcx, &u_pow, &u)?;
            let signed_inv_k = if k % 2 == 1 {
                Rational::from_i64_pair(1, k).expect("k >= 1")
            } else {
                Rational::from_i64_pair(-1, k).expect("k >= 1")
            };
            let coeff = rcx.arena.rat(signed_inv_k)?;
            let term = series_scale(rcx, &u_pow, coeff)?;
            res = series_add(rcx, &res, &term)?;
            k += 1;
        }
    }
    Ok(Ok(res))
}

fn series_sin_zero(rcx: &mut RewriteCtx<'_>, u: &Series) -> Result<Series, Interrupted> {
    let mut res = Series {
        terms: Vec::new(),
        order: u.order.clone(),
    };
    let Some((u_lead, _)) = u.terms.first().cloned() else {
        return Ok(res);
    };
    let u2 = series_mul(rcx, u, u)?;
    let mut u_pow = u.clone();
    let mut denom = Integer::one();
    let mut sign = 1i64;
    let mut k = 1i64;
    while Rational::from(k) * u_lead.clone() < u.order && k <= 19 {
        rcx.tick()?;
        let r = Rational::new(Integer::from(sign), denom.clone()).expect("denom > 0");
        let coeff = rcx.arena.rat(r)?;
        let term = series_scale(rcx, &u_pow, coeff)?;
        res = series_add(rcx, &res, &term)?;
        k += 2;
        denom = denom * Integer::from(k - 1) * Integer::from(k);
        sign = -sign;
        u_pow = series_mul(rcx, &u_pow, &u2)?;
    }
    Ok(res)
}

fn series_cos_zero(rcx: &mut RewriteCtx<'_>, u: &Series) -> Result<Series, Interrupted> {
    let one = rcx.arena.int(1i64)?;
    let mut res = series_const(rcx, one, u.order.clone())?;
    let Some((u_lead, _)) = u.terms.first().cloned() else {
        return Ok(res);
    };
    let u2 = series_mul(rcx, u, u)?;
    let mut u_pow = u2.clone();
    let mut denom = Integer::from(2i64);
    let mut sign = -1i64;
    let mut k = 2i64;
    while Rational::from(k) * u_lead.clone() < u.order && k <= 20 {
        rcx.tick()?;
        let r = Rational::new(Integer::from(sign), denom.clone()).expect("denom > 0");
        let coeff = rcx.arena.rat(r)?;
        let term = series_scale(rcx, &u_pow, coeff)?;
        res = series_add(rcx, &res, &term)?;
        k += 2;
        denom = denom * Integer::from(k - 1) * Integer::from(k);
        sign = -sign;
        u_pow = series_mul(rcx, &u_pow, &u2)?;
    }
    Ok(res)
}

fn series_sin(
    rcx: &mut RewriteCtx<'_>,
    s: &Series,
) -> Result<Result<Series, SeriesErr>, Interrupted> {
    if let Some((e0, c0)) = s.terms.first()
        && e0.is_negative()
    {
        if const_sign(rcx.arena, *c0).is_some_and(|sg| sg != 0) {
            return Ok(Err(SeriesErr::Oscillatory));
        }
        return Ok(Err(SeriesErr::Unsupported));
    }
    let (c0, u) = match split_const_and_tail(rcx, s)? {
        Ok(pair) => pair,
        Err(e) => return Ok(Err(e)),
    };
    if is_zero_node(rcx.arena, c0) {
        return Ok(Ok(series_sin_zero(rcx, &u)?));
    }
    let sin_raw = rcx.arena.apply_builtin(BuiltinFn::Sin, vec![c0])?;
    let sin_c0 = simplify_silent(rcx, sin_raw)?;
    let cos_raw = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![c0])?;
    let cos_c0 = simplify_silent(rcx, cos_raw)?;
    let cos_u = series_cos_zero(rcx, &u)?;
    let sin_u = series_sin_zero(rcx, &u)?;
    let p1 = series_scale(rcx, &cos_u, sin_c0)?;
    let p2 = series_scale(rcx, &sin_u, cos_c0)?;
    Ok(Ok(series_add(rcx, &p1, &p2)?))
}

fn series_cos(
    rcx: &mut RewriteCtx<'_>,
    s: &Series,
) -> Result<Result<Series, SeriesErr>, Interrupted> {
    if let Some((e0, c0)) = s.terms.first()
        && e0.is_negative()
    {
        if const_sign(rcx.arena, *c0).is_some_and(|sg| sg != 0) {
            return Ok(Err(SeriesErr::Oscillatory));
        }
        return Ok(Err(SeriesErr::Unsupported));
    }
    let (c0, u) = match split_const_and_tail(rcx, s)? {
        Ok(pair) => pair,
        Err(e) => return Ok(Err(e)),
    };
    if is_zero_node(rcx.arena, c0) {
        return Ok(Ok(series_cos_zero(rcx, &u)?));
    }
    let cos_raw = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![c0])?;
    let cos_c0 = simplify_silent(rcx, cos_raw)?;
    let sin_raw = rcx.arena.apply_builtin(BuiltinFn::Sin, vec![c0])?;
    let sin_c0 = simplify_silent(rcx, sin_raw)?;
    let neg_sin_raw = rcx.arena.neg(sin_c0)?;
    let neg_sin_c0 = simplify_silent(rcx, neg_sin_raw)?;
    let cos_u = series_cos_zero(rcx, &u)?;
    let sin_u = series_sin_zero(rcx, &u)?;
    let p1 = series_scale(rcx, &cos_u, cos_c0)?;
    let p2 = series_scale(rcx, &sin_u, neg_sin_c0)?;
    Ok(Ok(series_add(rcx, &p1, &p2)?))
}

// ============================================================================
// Engine 2: Asymptotic Growth Dominance, Conjugate Rationalization & L'Hôpital
// ============================================================================

/// Growth rank of a factor as `x → +∞`: `exp(c*x^p)` >> `x^k` >> `ln(x)^m`.
#[derive(Clone, Debug)]
struct GrowthClass {
    /// Exponential rate: `exp(exp_coeff * x^exp_deg)` (`exp_coeff > 0, exp_deg > 0`).
    exp_rate: Option<(Rational, Rational)>,
    /// Polynomial / power degree `k` in `x^k`.
    poly_deg: Rational,
    /// Logarithmic power `m` in `ln(x)^m`.
    log_deg: Rational,
    /// Leading constant sign (`+1` or `-1`).
    sign: i8,
}

fn try_asymptotic_dominance(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    approach: CanonApproach,
) -> Result<Option<ExtVal>, Interrupted> {
    // Convert `x → 0⁺` into `t = 1/x → +∞` so `x^k * ln(x)^m` becomes `t^(-k) * (-ln(t))^m`!
    let target = match approach {
        CanonApproach::PosInf => expr,
        CanonApproach::ZeroPlus => {
            let var_expr = rcx.arena.sym(var)?;
            let neg_one = rcx.arena.int(-1i64)?;
            let inv_var = rcx.arena.pow(var_expr, neg_one)?;
            let subbed = subst_var(rcx.arena, expr, var, inv_var)?;
            simplify_silent(rcx, subbed)?
        }
    };

    let Some(gc) = classify_growth_pos_inf(rcx, target, var)? else {
        return Ok(None);
    };

    // Check dominant growth tier: exponential -> polynomial -> logarithmic.
    if let Some((rate, _deg)) = gc.exp_rate {
        if rate.is_positive() {
            return Ok(Some(if gc.sign >= 0 {
                ExtVal::PosInf
            } else {
                ExtVal::NegInf
            }));
        }
        if rate.is_negative() {
            return Ok(Some(ExtVal::Finite(rcx.arena.int(0i64)?)));
        }
    }
    if gc.poly_deg.is_positive() {
        return Ok(Some(if gc.sign >= 0 {
            ExtVal::PosInf
        } else {
            ExtVal::NegInf
        }));
    }
    if gc.poly_deg.is_negative() {
        return Ok(Some(ExtVal::Finite(rcx.arena.int(0i64)?)));
    }
    if gc.log_deg.is_positive() {
        return Ok(Some(if gc.sign >= 0 {
            ExtVal::PosInf
        } else {
            ExtVal::NegInf
        }));
    }
    if gc.log_deg.is_negative() {
        return Ok(Some(ExtVal::Finite(rcx.arena.int(0i64)?)));
    }
    Ok(None)
}

fn classify_growth_pos_inf(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
) -> Result<Option<GrowthClass>, Interrupted> {
    rcx.tick()?;
    if !depends_on(rcx.arena, expr, var) {
        let Some(s) = const_sign(rcx.arena, expr) else {
            return Ok(None);
        };
        if s == 0 {
            return Ok(None);
        }
        return Ok(Some(GrowthClass {
            exp_rate: None,
            poly_deg: Rational::zero(),
            log_deg: Rational::zero(),
            sign: s,
        }));
    }
    match rcx.arena.get(expr).clone() {
        Node::Symbol(s) if s == var => Ok(Some(GrowthClass {
            exp_rate: None,
            poly_deg: Rational::one(),
            log_deg: Rational::zero(),
            sign: 1,
        })),
        Node::Apply(Func::Builtin(BuiltinFn::Exp), args) if args.len() == 1 => {
            let (coeff, deg) = extract_monomial_in_var(rcx.arena, args[0], var)?;
            if deg.is_positive() && !coeff.is_zero() {
                Ok(Some(GrowthClass {
                    exp_rate: Some((coeff, deg)),
                    poly_deg: Rational::zero(),
                    log_deg: Rational::zero(),
                    sign: 1,
                }))
            } else {
                Ok(None)
            }
        }
        Node::Apply(Func::Builtin(BuiltinFn::Ln), args) if args.len() == 1 => {
            // `ln(c * x^p)` behaves as `p * ln(x)` for `p != 0, c > 0` as `x → +∞`!
            let (coeff, deg) = extract_monomial_in_var(rcx.arena, args[0], var)?;
            if !deg.is_zero() && coeff.is_positive() {
                Ok(Some(GrowthClass {
                    exp_rate: None,
                    poly_deg: Rational::zero(),
                    log_deg: Rational::one(),
                    sign: if deg.is_positive() { 1 } else { -1 },
                }))
            } else {
                Ok(None)
            }
        }
        Node::Pow(base, exp) => {
            // Constant base > 1 raised to monomial `b^(c * x^p)` (e.g. `2^x / x^10` or `e^x / x^10`).
            if !depends_on(rcx.arena, base, var)
                && compare_const_to_one(rcx.arena, base) == Some(Ordering::Greater)
            {
                let (coeff, deg) = extract_monomial_in_var(rcx.arena, exp, var)?;
                if deg.is_positive() && !coeff.is_zero() {
                    return Ok(Some(GrowthClass {
                        exp_rate: Some((coeff, deg)),
                        poly_deg: Rational::zero(),
                        log_deg: Rational::zero(),
                        sign: 1,
                    }));
                }
            }
            let Some(r) = as_exact_rational(rcx.arena, exp) else {
                return Ok(None);
            };
            let Some(bg) = classify_growth_pos_inf(rcx, base, var)? else {
                return Ok(None);
            };
            let new_sign = if bg.sign > 0 {
                1
            } else if let Some(s) = negative_base_power_sign(rcx.arena, exp, rcx.ctx.domain) {
                s
            } else {
                return Ok(None);
            };
            let new_exp = bg.exp_rate.map(|(c, d)| (c * r.clone(), d));
            Ok(Some(GrowthClass {
                exp_rate: new_exp,
                poly_deg: bg.poly_deg * r.clone(),
                log_deg: bg.log_deg * r,
                sign: new_sign,
            }))
        }
        Node::Mul(xs) => {
            let mut combined = GrowthClass {
                exp_rate: None,
                poly_deg: Rational::zero(),
                log_deg: Rational::zero(),
                sign: 1,
            };
            for &f in &xs {
                let Some(fg) = classify_growth_pos_inf(rcx, f, var)? else {
                    return Ok(None);
                };
                combined.sign *= fg.sign;
                combined.poly_deg = combined.poly_deg + fg.poly_deg;
                combined.log_deg = combined.log_deg + fg.log_deg;
                combined.exp_rate = match (combined.exp_rate, fg.exp_rate) {
                    (None, other) | (other, None) => other,
                    (Some((c1, d1)), Some((c2, d2))) => match d1.cmp(&d2) {
                        Ordering::Greater => Some((c1, d1)),
                        Ordering::Less => Some((c2, d2)),
                        Ordering::Equal => {
                            let s = c1 + c2;
                            if s.is_zero() { None } else { Some((s, d1)) }
                        }
                    },
                };
            }
            Ok(Some(combined))
        }
        Node::Add(xs) => {
            // Pick strictly dominant term among additive terms (e.g. `x^10 + 3*x^2 + 1`).
            let mut best: Option<GrowthClass> = None;
            let mut tied = false;
            for &t in &xs {
                let Some(tg) = classify_growth_pos_inf(rcx, t, var)? else {
                    return Ok(None);
                };
                match &best {
                    None => best = Some(tg),
                    Some(cur) => match cmp_growth(cur, &tg) {
                        Ordering::Less => {
                            best = Some(tg);
                            tied = false;
                        }
                        Ordering::Equal => {
                            if cur.sign != tg.sign {
                                tied = true;
                            }
                        }
                        Ordering::Greater => {}
                    },
                }
            }
            if tied { Ok(None) } else { Ok(best) }
        }
        _ => Ok(None),
    }
}

fn cmp_growth(a: &GrowthClass, b: &GrowthClass) -> Ordering {
    let rank_exp = |er: &Option<(Rational, Rational)>| match er {
        Some((c, d)) if c.is_positive() => (2i8, d.clone(), c.clone()),
        None => (1i8, Rational::zero(), Rational::zero()),
        Some((c, d)) => (0i8, -d.clone(), c.clone()),
    };
    rank_exp(&a.exp_rate)
        .cmp(&rank_exp(&b.exp_rate))
        .then_with(|| a.poly_deg.cmp(&b.poly_deg))
        .then_with(|| a.log_deg.cmp(&b.log_deg))
}

fn extract_monomial_in_var(
    arena: &Arena,
    id: ExprId,
    var: SymbolId,
) -> Result<(Rational, Rational), Interrupted> {
    match arena.get(id) {
        Node::Symbol(s) if *s == var => Ok((Rational::one(), Rational::one())),
        Node::Integer(i) => Ok((Rational::from_integer(i.clone()), Rational::zero())),
        Node::Rational(r) => Ok((r.clone(), Rational::zero())),
        Node::Pow(base, exp) => {
            if matches!(arena.get(*base), Node::Symbol(s) if *s == var)
                && let Some(r) = as_exact_rational(arena, *exp)
            {
                return Ok((Rational::one(), r));
            }
            Ok((Rational::zero(), Rational::zero()))
        }
        Node::Mul(xs) => {
            let mut coeff = Rational::one();
            let mut deg = Rational::zero();
            for &f in xs {
                let (fc, fd) = extract_monomial_in_var(arena, f, var)?;
                if fc.is_zero() {
                    return Ok((Rational::zero(), Rational::zero()));
                }
                coeff = coeff * fc;
                deg = deg + fd;
            }
            Ok((coeff, deg))
        }
        _ => Ok((Rational::zero(), Rational::zero())),
    }
}

/// Rationalizes differences containing square roots (`sqrt(A) - B` or `sqrt(A) - sqrt(B)`).
fn try_conjugate_rationalize(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
) -> Result<Option<ExprId>, Interrupted> {
    let Node::Add(terms) = rcx.arena.get(expr).clone() else {
        return Ok(None);
    };
    if terms.len() != 2 {
        return Ok(None);
    }
    let has_sqrt = |id: ExprId| contains_sqrt_of_var(rcx.arena, id, var);
    if !has_sqrt(terms[0]) && !has_sqrt(terms[1]) {
        return Ok(None);
    }
    let a = terms[0];
    let b = terms[1];
    // `(a + b) * (a - b) / (a - b) = (a^2 - b^2) / (a - b)`.
    let two = rcx.arena.int(2i64)?;
    let a2 = rcx.arena.pow(a, two)?;
    let b2 = rcx.arena.pow(b, two)?;
    let num = rcx.arena.sub(a2, b2)?;
    let den = rcx.arena.sub(a, b)?;
    let num_s = simplify_silent(rcx, num)?;
    let ratio = rcx.arena.div(num_s, den)?;
    Ok(Some(ratio))
}

fn contains_sqrt_of_var(arena: &Arena, id: ExprId, var: SymbolId) -> bool {
    match arena.get(id) {
        Node::Pow(b, e) => {
            as_exact_rational(arena, *e).is_some_and(|r| r.denom() == 2i64)
                && depends_on(arena, *b, var)
        }
        Node::Mul(xs) | Node::Add(xs) => xs.iter().any(|&c| contains_sqrt_of_var(arena, c, var)),
        _ => false,
    }
}

/// Combines additive terms with denominators (e.g. `1/x - 1/sin(x)`) into a single fraction.
fn try_combine_fractions(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
) -> Result<Option<ExprId>, Interrupted> {
    let Node::Add(terms) = rcx.arena.get(expr).clone() else {
        return Ok(None);
    };
    let mut parts: Vec<(ExprId, ExprId)> = Vec::with_capacity(terms.len());
    let mut any_den = false;
    let one = rcx.arena.int(1i64)?;
    for &t in &terms {
        if let Some((n, d)) = split_quotient(rcx.arena, t)? {
            if depends_on(rcx.arena, d, var) {
                any_den = true;
            }
            parts.push((n, d));
        } else {
            parts.push((t, one));
        }
    }
    if !any_den || parts.len() < 2 {
        return Ok(None);
    }
    let mut common_den = parts[0].1;
    for &(_, d) in &parts[1..] {
        if d != one {
            common_den = rcx.arena.mul(vec![common_den, d])?;
        }
    }
    let mut num_terms = Vec::with_capacity(parts.len());
    for (i, &(n, _)) in parts.iter().enumerate() {
        let mut factors = vec![n];
        for (j, &(_, d)) in parts.iter().enumerate() {
            if i != j && d != one {
                factors.push(d);
            }
        }
        let term = if factors.len() == 1 {
            factors[0]
        } else {
            rcx.arena.mul(factors)?
        };
        num_terms.push(term);
    }
    let num = rcx.arena.add(num_terms)?;
    Ok(Some(rcx.arena.div(num, common_den)?))
}

fn try_split_product_to_quotient(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    approach: CanonApproach,
    rec_depth: u32,
) -> Result<Option<(ExprId, ExprId)>, Interrupted> {
    let Node::Mul(factors) = rcx.arena.get(expr).clone() else {
        return Ok(None);
    };
    let mut zero_fs = Vec::new();
    let mut inf_fs = Vec::new();
    let mut other_fs = Vec::new();
    for &f in &factors {
        let mut noop = NoopSink;
        let mut tmp = RewriteCtx::new(
            rcx.arena, rcx.syms, rcx.ctx, rcx.budget, rcx.cancel, &mut noop,
        );
        match eval_canonical(
            &mut tmp,
            f,
            var,
            approach,
            rec_depth + 1,
            MAX_LHOPITAL_DEPTH,
        )? {
            ExtVal::Finite(v) if is_zero_node(tmp.arena, v) => zero_fs.push(f),
            ExtVal::PosInf | ExtVal::NegInf => inf_fs.push(f),
            _ => other_fs.push(f),
        }
    }
    if zero_fs.is_empty() || inf_fs.is_empty() {
        return Ok(None);
    }

    let prod_zero = mul_list(rcx.arena, &zero_fs)?;
    let prod_inf = mul_list(rcx.arena, &inf_fs)?;
    let prod_other = mul_list(rcx.arena, &other_fs)?;
    let neg_one = rcx.arena.int(-1i64)?;

    // Crucial heuristic: keep `ln(...)` in the NUMERATOR so L'Hôpital produces rational `1/x`!
    if contains_log(rcx.arena, prod_inf) {
        let num = rcx.arena.mul(vec![prod_other, prod_inf])?;
        let den = rcx.arena.pow(prod_zero, neg_one)?;
        Ok(Some((
            simplify_silent(rcx, num)?,
            simplify_silent(rcx, den)?,
        )))
    } else {
        let num = rcx.arena.mul(vec![prod_other, prod_zero])?;
        let den = rcx.arena.pow(prod_inf, neg_one)?;
        Ok(Some((
            simplify_silent(rcx, num)?,
            simplify_silent(rcx, den)?,
        )))
    }
}

fn contains_log(arena: &Arena, id: ExprId) -> bool {
    match arena.get(id) {
        Node::Apply(Func::Builtin(BuiltinFn::Ln | BuiltinFn::Log10 | BuiltinFn::LogBase), _) => {
            true
        }
        Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => {
            xs.iter().any(|&c| contains_log(arena, c))
        }
        Node::Pow(a, b) | Node::Rel(_, a, b) => contains_log(arena, *a) || contains_log(arena, *b),
        _ => false,
    }
}

fn split_quotient(
    arena: &mut Arena,
    expr: ExprId,
) -> Result<Option<(ExprId, ExprId)>, Interrupted> {
    match arena.get(expr).clone() {
        Node::Pow(base, exp) => {
            if let Some(pos_exp) = negate_if_negative_const(arena, exp)? {
                let one = arena.int(1i64)?;
                let den = if is_one_node(arena, pos_exp) {
                    base
                } else {
                    arena.pow(base, pos_exp)?
                };
                return Ok(Some((one, den)));
            }
            Ok(None)
        }
        Node::Mul(factors) => {
            let mut num = Vec::new();
            let mut den = Vec::new();
            for &f in &factors {
                if let Node::Pow(b, e) = arena.get(f).clone()
                    && let Some(pos_e) = negate_if_negative_const(arena, e)?
                {
                    let d = if is_one_node(arena, pos_e) {
                        b
                    } else {
                        arena.pow(b, pos_e)?
                    };
                    den.push(d);
                    continue;
                }
                num.push(f);
            }
            if den.is_empty() {
                return Ok(None);
            }
            Ok(Some((mul_list(arena, &num)?, mul_list(arena, &den)?)))
        }
        _ => Ok(None),
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_lhopital_quotient(
    rcx: &mut RewriteCtx<'_>,
    num: ExprId,
    den: ExprId,
    var: SymbolId,
    approach: CanonApproach,
    rec_depth: u32,
    lhop_depth: u32,
) -> Result<ExtVal, Interrupted> {
    if lhop_depth >= MAX_LHOPITAL_DEPTH {
        return Ok(ExtVal::Indeterminate);
    }
    rcx.tick()?;

    // Verify `(num, den)` is genuinely `0/0` or `∞/∞`.
    let (nl, dl) = {
        let mut noop = NoopSink;
        let mut tmp = RewriteCtx::new(
            rcx.arena, rcx.syms, rcx.ctx, rcx.budget, rcx.cancel, &mut noop,
        );
        let n = eval_canonical(&mut tmp, num, var, approach, rec_depth + 1, lhop_depth + 1)?;
        let d = eval_canonical(&mut tmp, den, var, approach, rec_depth + 1, lhop_depth + 1)?;
        (n, d)
    };
    let is_zero_zero = matches!((&nl, &dl), (ExtVal::Finite(a), ExtVal::Finite(b))
        if is_zero_node(rcx.arena, *a) && is_zero_node(rcx.arena, *b));
    let is_inf_inf = matches!(
        (&nl, &dl),
        (
            ExtVal::PosInf | ExtVal::NegInf,
            ExtVal::PosInf | ExtVal::NegInf
        )
    );
    if !is_zero_zero && !is_inf_inf {
        return Ok(ExtVal::Indeterminate);
    }

    let orig_size = subtree_size(rcx.arena, num) + subtree_size(rcx.arena, den);
    let (dnum, dden) = {
        let mut noop = NoopSink;
        let mut tmp = RewriteCtx::new(
            rcx.arena, rcx.syms, rcx.ctx, rcx.budget, rcx.cancel, &mut noop,
        );
        let dn = diff(&mut tmp, num, var)?;
        let dd = diff(&mut tmp, den, var)?;
        (dn, dd)
    };
    if is_zero_node(rcx.arena, dden) {
        return Ok(ExtVal::Indeterminate);
    }
    let next_ratio_raw = rcx.arena.div(dnum, dden)?;
    let next_ratio = simplify_silent(rcx, next_ratio_raw)?;
    let before = rcx.arena.div(num, den)?;

    // Loop & explosion guard: abort if ratio didn't change or blew up > 8x.
    if next_ratio == before || subtree_size(rcx.arena, next_ratio) > (orig_size * 8).max(96) {
        return Ok(ExtVal::Indeterminate);
    }

    record_limit_step(
        rcx,
        "limit.lhopital",
        StepLevel::Standard,
        before,
        next_ratio,
    );
    eval_canonical(
        rcx,
        next_ratio,
        var,
        approach,
        rec_depth + 1,
        lhop_depth + 1,
    )
}

// ============================================================================
// Sign Analysis & CoreIR Helpers
// ============================================================================

/// Determines the strict sign (`+1`, `-1`, or `0`) of `expr` for `var` sufficiently close to
/// `0⁺` or `+∞`.
fn sign_near_canonical(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    approach: CanonApproach,
) -> Result<Option<i8>, Interrupted> {
    rcx.tick()?;
    let simp = simplify_silent(rcx, expr)?;
    if !depends_on(rcx.arena, simp, var) {
        return Ok(const_sign(rcx.arena, simp));
    }
    // Use Puiseux series around `0⁺` (with `var = 1/var` for `+∞`): leading coeff gives exact sign!
    let target = match approach {
        CanonApproach::ZeroPlus => simp,
        CanonApproach::PosInf => {
            let v = rcx.arena.sym(var)?;
            let neg_one = rcx.arena.int(-1i64)?;
            let inv = rcx.arena.pow(v, neg_one)?;
            subst_var(rcx.arena, simp, var, inv)?
        }
    };
    if let Ok(Ok(s)) = expand_series(rcx, target, var, Rational::from(6))
        && let Some((_, c0)) = s.terms.first()
    {
        return Ok(const_sign(rcx.arena, *c0));
    }
    // Structural fallback for non-series expressions (e.g. `ln(x)`, `exp(x)`, `x^2`).
    match rcx.arena.get(simp).clone() {
        Node::Symbol(s) if s == var => Ok(Some(1)),
        Node::Apply(Func::Builtin(BuiltinFn::Exp | BuiltinFn::Abs), _) => Ok(Some(1)),
        Node::Apply(Func::Builtin(BuiltinFn::Ln), args) if args.len() == 1 => {
            if matches!(rcx.arena.get(args[0]), Node::Symbol(s) if *s == var) {
                Ok(Some(match approach {
                    CanonApproach::ZeroPlus => -1,
                    CanonApproach::PosInf => 1,
                }))
            } else {
                Ok(None)
            }
        }
        Node::Mul(xs) => {
            let mut sgn = 1i8;
            for &f in &xs {
                let Some(fs) = sign_near_canonical(rcx, f, var, approach)? else {
                    return Ok(None);
                };
                if fs == 0 {
                    return Ok(Some(0));
                }
                sgn *= fs;
            }
            Ok(Some(sgn))
        }
        Node::Pow(base, exp) => {
            let Some(bs) = sign_near_canonical(rcx, base, var, approach)? else {
                return Ok(None);
            };
            match bs.cmp(&0) {
                Ordering::Greater => Ok(Some(1)),
                Ordering::Equal => Ok(Some(0)),
                Ordering::Less => Ok(negative_base_power_sign(rcx.arena, exp, rcx.ctx.domain)),
            }
        }
        _ => Ok(None),
    }
}

fn const_sign(arena: &Arena, id: ExprId) -> Option<i8> {
    match arena.get(id) {
        Node::Integer(i) => Some(if i.is_zero() {
            0
        } else if i.is_positive() {
            1
        } else {
            -1
        }),
        Node::Rational(r) => Some(if r.is_zero() {
            0
        } else if r.is_positive() {
            1
        } else {
            -1
        }),
        Node::Constant(Constant::Pi | Constant::E | Constant::EulerGamma | Constant::Infinity) => {
            Some(1)
        }
        Node::Constant(Constant::Undefined | Constant::I | Constant::True | Constant::False) => {
            None
        }
        _ => {
            let empty: FxHashMap<SymbolId, Ball> = FxHashMap::default();
            let ball =
                eval_ball_in_domain(arena, id, &empty, Precision::clamped(128), DomainMode::Real)?;
            if ball.is_strictly_positive() {
                Some(1)
            } else if ball.is_strictly_negative() {
                Some(-1)
            } else if ball.is_exact_zero() {
                Some(0)
            } else {
                None
            }
        }
    }
}

fn compare_const_to_one(arena: &Arena, id: ExprId) -> Option<Ordering> {
    match arena.get(id) {
        Node::Integer(i) => Some(i.cmp(&Integer::one())),
        Node::Rational(r) => Some(r.cmp(&Rational::one())),
        Node::Constant(Constant::Pi | Constant::E) => Some(Ordering::Greater),
        Node::Constant(Constant::EulerGamma) => Some(Ordering::Less),
        _ => {
            let empty: FxHashMap<SymbolId, Ball> = FxHashMap::default();
            let prec = Precision::clamped(128);
            let ball = eval_ball_in_domain(arena, id, &empty, prec, DomainMode::Real)?;
            let diff_one = ball.sub(&Ball::one(), prec);
            if diff_one.is_strictly_positive() {
                Some(Ordering::Greater)
            } else if diff_one.is_strictly_negative() {
                Some(Ordering::Less)
            } else if diff_one.is_exact_zero() {
                Some(Ordering::Equal)
            } else {
                None
            }
        }
    }
}

fn is_integer_or_odd_rational(arena: &Arena, exp: ExprId) -> bool {
    match arena.get(exp) {
        Node::Integer(_) => true,
        Node::Rational(r) => !(&r.denom() % &Integer::from(2i64)).is_zero(),
        _ => false,
    }
}

fn negative_base_power_sign(arena: &Arena, exp: ExprId, domain: DomainMode) -> Option<i8> {
    match arena.get(exp) {
        Node::Integer(k) => {
            if (&k.abs() % &Integer::from(2i64)).is_zero() {
                Some(1)
            } else {
                Some(-1)
            }
        }
        Node::Rational(r) => {
            if domain == DomainMode::Complex {
                return None;
            }
            if (&r.denom() % &Integer::from(2i64)).is_zero() {
                None
            } else if (&r.numer().abs() % &Integer::from(2i64)).is_zero() {
                Some(1)
            } else {
                Some(-1)
            }
        }
        _ => None,
    }
}

fn is_bounded_trig_expr(arena: &Arena, id: ExprId) -> bool {
    match arena.get(id) {
        Node::Apply(Func::Builtin(BuiltinFn::Sin | BuiltinFn::Cos), _) => true,
        Node::Pow(base, exp) => {
            is_bounded_trig_expr(arena, *base)
                && matches!(arena.get(*exp), Node::Integer(k) if !k.is_negative())
        }
        Node::Apply(Func::Builtin(BuiltinFn::Abs), args) if args.len() == 1 => {
            is_bounded_trig_expr(arena, args[0])
        }
        _ => false,
    }
}

fn eval_exp_exact(rcx: &mut RewriteCtx<'_>, val: ExprId) -> Result<ExprId, Interrupted> {
    let simp = simplify_silent(rcx, val)?;
    if is_zero_node(rcx.arena, simp) {
        return rcx.arena.int(1i64);
    }
    if is_one_node(rcx.arena, simp) {
        return rcx.arena.constant(Constant::E);
    }
    if let Node::Apply(Func::Builtin(BuiltinFn::Ln), args) = rcx.arena.get(simp).clone()
        && args.len() == 1
    {
        return Ok(args[0]);
    }
    let e_node = rcx.arena.apply_builtin(BuiltinFn::Exp, vec![simp])?;
    simplify_silent(rcx, e_node)
}

fn ext_to_expr(rcx: &mut RewriteCtx<'_>, val: ExtVal) -> Result<ExprId, Interrupted> {
    match val {
        ExtVal::Finite(e) => simplify(rcx, e, SimplifyGoal::Auto),
        ExtVal::PosInf => rcx.arena.constant(Constant::Infinity),
        ExtVal::NegInf => {
            let inf = rcx.arena.constant(Constant::Infinity)?;
            rcx.arena.neg(inf)
        }
        ExtVal::Dne | ExtVal::Indeterminate => rcx.arena.constant(Constant::Undefined),
    }
}

fn ext_to_expr_silent(rcx: &mut RewriteCtx<'_>, val: ExtVal) -> Result<ExprId, Interrupted> {
    match val {
        ExtVal::Finite(e) => simplify_silent(rcx, e),
        ExtVal::PosInf => rcx.arena.constant(Constant::Infinity),
        ExtVal::NegInf => {
            let inf = rcx.arena.constant(Constant::Infinity)?;
            rcx.arena.neg(inf)
        }
        ExtVal::Dne | ExtVal::Indeterminate => rcx.arena.constant(Constant::Undefined),
    }
}

fn simplify_silent(rcx: &mut RewriteCtx<'_>, id: ExprId) -> Result<ExprId, Interrupted> {
    let mut noop = NoopSink;
    let mut tmp = RewriteCtx::new(
        rcx.arena, rcx.syms, rcx.ctx, rcx.budget, rcx.cancel, &mut noop,
    );
    simplify(&mut tmp, id, SimplifyGoal::Auto)
}

fn eval_subst_silent(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    val: ExprId,
) -> Result<ExprId, Interrupted> {
    let sub = subst_var(rcx.arena, expr, var, val)?;
    simplify_silent(rcx, sub)
}

fn subst_var(
    arena: &mut Arena,
    expr: ExprId,
    var: SymbolId,
    replacement: ExprId,
) -> Result<ExprId, Interrupted> {
    let mut memo = FxHashMap::default();
    subst_var_rec(arena, expr, var, replacement, &mut memo)
}

fn subst_var_rec(
    arena: &mut Arena,
    id: ExprId,
    var: SymbolId,
    replacement: ExprId,
    memo: &mut FxHashMap<ExprId, ExprId>,
) -> Result<ExprId, Interrupted> {
    if let Some(&cached) = memo.get(&id) {
        return Ok(cached);
    }
    let out = match arena.get(id).clone() {
        Node::Symbol(s) if s == var => replacement,
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Str(_) => id,
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut changed = false;
            let mut next = Vec::with_capacity(entries.len());
            for &e in &entries {
                let ne = subst_var_rec(arena, e, var, replacement, memo)?;
                if ne != e {
                    changed = true;
                }
                next.push(ne);
            }
            if changed {
                arena.matrix(rows, cols, next)?
            } else {
                id
            }
        }
        Node::Add(xs) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(xs.len());
            for &c in &xs {
                let nc = subst_var_rec(arena, c, var, replacement, memo)?;
                if nc != c {
                    changed = true;
                }
                next.push(nc);
            }
            if changed { arena.add(next)? } else { id }
        }
        Node::Mul(xs) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(xs.len());
            for &c in &xs {
                let nc = subst_var_rec(arena, c, var, replacement, memo)?;
                if nc != c {
                    changed = true;
                }
                next.push(nc);
            }
            if changed { arena.mul(next)? } else { id }
        }
        Node::Pow(b, e) => {
            let nb = subst_var_rec(arena, b, var, replacement, memo)?;
            let ne = subst_var_rec(arena, e, var, replacement, memo)?;
            if nb != b || ne != e {
                arena.pow(nb, ne)?
            } else {
                id
            }
        }
        Node::Apply(f, args) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(args.len());
            for &a in &args {
                let na = subst_var_rec(arena, a, var, replacement, memo)?;
                if na != a {
                    changed = true;
                }
                next.push(na);
            }
            if changed {
                arena.intern(Node::Apply(f, next.into_boxed_slice()))?
            } else {
                id
            }
        }
        Node::Rel(op, l, r) => {
            let nl = subst_var_rec(arena, l, var, replacement, memo)?;
            let nr = subst_var_rec(arena, r, var, replacement, memo)?;
            if nl != l || nr != r {
                arena.rel(op, nl, nr)?
            } else {
                id
            }
        }
    };
    memo.insert(id, out);
    Ok(out)
}

fn is_zero_node(arena: &Arena, id: ExprId) -> bool {
    matches!(arena.get(id), Node::Integer(i) if i.is_zero())
}

fn is_one_node(arena: &Arena, id: ExprId) -> bool {
    matches!(arena.get(id), Node::Integer(i) if i.is_one())
}

fn as_exact_rational(arena: &Arena, id: ExprId) -> Option<Rational> {
    match arena.get(id) {
        Node::Integer(i) => Some(Rational::from_integer(i.clone())),
        Node::Rational(r) => Some(r.clone()),
        _ => None,
    }
}

fn negate_if_negative_const(arena: &mut Arena, id: ExprId) -> Result<Option<ExprId>, Interrupted> {
    match arena.get(id).clone() {
        Node::Integer(i) if i.is_negative() => Ok(Some(arena.int(i.abs())?)),
        Node::Rational(r) if r.is_negative() => Ok(Some(arena.rat(r.abs())?)),
        _ => Ok(None),
    }
}

fn mul_list(arena: &mut Arena, items: &[ExprId]) -> Result<ExprId, Interrupted> {
    if items.is_empty() {
        arena.int(1i64)
    } else if items.len() == 1 {
        Ok(items[0])
    } else {
        arena.mul(items.to_vec())
    }
}

fn contains_undefined(arena: &Arena, root: ExprId) -> bool {
    let mut visited = FxHashSet::default();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match arena.get(id) {
            Node::Constant(Constant::Undefined) => return true,
            Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => stack.extend_from_slice(xs),
            Node::Pow(a, b) | Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
            _ => {}
        }
    }
    false
}

fn contains_undef_or_inf(arena: &Arena, root: ExprId) -> bool {
    let mut visited = FxHashSet::default();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match arena.get(id) {
            Node::Constant(Constant::Undefined | Constant::Infinity) => return true,
            Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => stack.extend_from_slice(xs),
            Node::Pow(a, b) | Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
            _ => {}
        }
    }
    false
}

fn subtree_size(arena: &Arena, root: ExprId) -> usize {
    let mut visited = FxHashSet::default();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match arena.get(id) {
            Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => stack.extend_from_slice(xs),
            Node::Pow(a, b) | Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
            _ => {}
        }
    }
    visited.len()
}

fn record_limit_step(
    rcx: &mut RewriteCtx<'_>,
    rule: &'static str,
    level: StepLevel,
    before: ExprId,
    after: ExprId,
) {
    if !rcx.sink.enabled() {
        return;
    }
    rcx.sink.record(Step {
        rule: RuleId(rule),
        kind: StepKind::Rewrite,
        path: ExprPath::root(),
        before,
        after,
        why: Template::simple(rule),
        level,
        assumptions: SmallVec::new(),
        children: Vec::new(),
    });
}
