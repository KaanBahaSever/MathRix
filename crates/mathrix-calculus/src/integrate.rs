//! Deterministic Rubi Phase 1 symbolic & definite integration engine
//! (`integrate(expr, var)` and `integrate(expr, var, a, b)`) with EN/TR pedagogical step traces,
//! smart `u`-substitution, LIATE & cyclic integration by parts, partial fractions, and mandatory
//! interior pole/singularity + improper-limit handling for definite integrals.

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

use crate::{LimitDir, depends_on, diff, limit};

/// Canonical Sprint 7 symbolic integration `RuleId`s that must exist in `locales/{en,tr}.toml`.
pub const SPRINT7_INTEGRATE_RULE_IDS: &[RuleId] = &[
    RuleId("int.const"),
    RuleId("int.sum"),
    RuleId("int.const_mul"),
    RuleId("int.power"),
    RuleId("int.reciprocal"),
    RuleId("int.elementary"),
    RuleId("int.u_sub"),
    RuleId("int.by_parts"),
    RuleId("int.cyclic_parts"),
    RuleId("int.partial_fractions"),
    RuleId("int.definite_ftc"),
    RuleId("int.improper_limit"),
    RuleId("int.pole_divergent"),
];

const MAX_INT_DEPTH: u32 = 10;
const MAX_IBP_DEPTH: u32 = 4;

/// Computes an indefinite antiderivative `F(var)` of `expr` with respect to `var` (without `+ C`),
/// returning `Ok(None)` when outside the current Rubi Phase 1 rule set.
pub fn integrate(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
) -> Result<Option<ExprId>, Interrupted> {
    rcx.tick()?;
    let pre = simplify_silent(rcx, expr)?;
    let Some(raw) = integrate_rec(rcx, pre, var, 0, 0)? else {
        return Ok(None);
    };
    let simplified = simplify(rcx, raw, SimplifyGoal::Auto)?;
    Ok(Some(simplified))
}

/// Computes the definite integral `∫_a^b expr d(var)` using the Fundamental Theorem of Calculus
/// (`F(b) − F(a)`), with **mandatory** interior pole/singularity detection and Sprint 6 `limit`
/// evaluation at `±∞` and singular boundaries.
///
/// Never fabricates a finite answer across an interior pole (e.g. `integrate(1/x^2, x, -1, 1)`
/// yields `inf`, and `integrate(1/x, x, -1, 1)` yields `undefined`).
pub fn integrate_definite(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    lower: ExprId,
    upper: ExprId,
) -> Result<ExprId, Interrupted> {
    rcx.tick()?;
    let a = simplify_silent(rcx, lower)?;
    let b = simplify_silent(rcx, upper)?;
    let integrand = simplify_silent(rcx, expr)?;

    if a == b && !is_inf_endpoint(rcx.arena, a) && !contains_undefined(rcx.arena, a) {
        // Equal endpoints: `∫_a^a f(x) dx = 0` provided `a` is finite and not undefined.
        let zero = rcx.arena.int(0i64)?;
        record_int_step(rcx, "int.definite_ftc", StepLevel::Student, integrand, zero);
        return Ok(zero);
    }

    // Check if integrand is identically zero on finite interval.
    if is_zero_node(rcx.arena, integrand)
        && !is_inf_endpoint(rcx.arena, a)
        && !is_inf_endpoint(rcx.arena, b)
    {
        return rcx.arena.int(0i64);
    }

    // Compute antiderivative `F(x)`.
    let Some(anti) = integrate(rcx, integrand, var)? else {
        let var_e = rcx.arena.sym(var)?;
        return rcx
            .arena
            .apply_builtin(BuiltinFn::Integrate, vec![integrand, var_e, a, b]);
    };

    // Determine numeric order of endpoints if both are concrete real constants or ±∞.
    let (lo, hi, negated) = order_endpoints(rcx.arena, a, b);

    // Mandatory interior singularity / pole check on `(lo, hi)`.
    let poles = find_interior_singularities(rcx, integrand, var, lo, hi)?;
    if !poles.is_empty() {
        return eval_definite_with_poles(rcx, integrand, anti, var, lo, hi, &poles, negated);
    }

    // Real-domain check for out-of-domain intervals (e.g. `ln(x)` on `[-2, -1]` or `sqrt(x)` on `[-1, 0]`).
    if rcx.ctx.domain == DomainMode::Real
        && has_real_domain_violation(rcx.arena, integrand, var, lo, hi)
    {
        let undef = rcx.arena.constant(Constant::Undefined)?;
        record_int_step(
            rcx,
            "int.pole_divergent",
            StepLevel::Student,
            integrand,
            undef,
        );
        return Ok(undef);
    }

    // Evaluate boundary values `F(lo+)` and `F(hi-)` using exact substitution or `limit` for ±∞ / singularities.
    let f_lo = eval_boundary(rcx, anti, var, lo, LimitDir::Right)?;
    let f_hi = eval_boundary(rcx, anti, var, hi, LimitDir::Left)?;
    let diff_val = sub_bound_vals(rcx, f_hi, f_lo)?;
    let final_val = if negated {
        neg_bound_val(rcx, diff_val)?
    } else {
        diff_val
    };

    let out = bound_to_expr(rcx, final_val)?;
    let rule = if is_inf_endpoint(rcx.arena, lo) || is_inf_endpoint(rcx.arena, hi) {
        "int.improper_limit"
    } else {
        "int.definite_ftc"
    };
    record_int_step(rcx, rule, StepLevel::Standard, integrand, out);
    Ok(out)
}

/// Evaluates all [`BuiltinFn::Integrate`] calls embedded inside `expr` (bottom-up).
///
/// Supports both indefinite `integrate(expr, var)` and definite `integrate(expr, var, a, b)`.
pub fn eval_integrate_calls(rcx: &mut RewriteCtx<'_>, expr: ExprId) -> Result<ExprId, Interrupted> {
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
                let ne = eval_integrate_calls(rcx, e)?;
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
                let nc = eval_integrate_calls(rcx, c)?;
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
                let nc = eval_integrate_calls(rcx, c)?;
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
            let nb = eval_integrate_calls(rcx, b)?;
            let ne = eval_integrate_calls(rcx, e)?;
            if nb != b || ne != e {
                rcx.arena.pow(nb, ne)
            } else {
                Ok(expr)
            }
        }
        Node::Rel(op, l, r) => {
            let nl = eval_integrate_calls(rcx, l)?;
            let nr = eval_integrate_calls(rcx, r)?;
            if nl != l || nr != r {
                rcx.arena.rel(op, nl, nr)
            } else {
                Ok(expr)
            }
        }
        Node::Apply(Func::Builtin(BuiltinFn::Integrate), args)
            if args.len() == 2 || args.len() == 4 =>
        {
            let target = eval_integrate_calls(rcx, args[0])?;
            let Node::Symbol(var_sym) = rcx.arena.get(args[1]).clone() else {
                return Ok(expr);
            };
            if args.len() == 2 {
                match integrate(rcx, target, var_sym)? {
                    Some(res) => Ok(res),
                    None => Ok(rcx
                        .arena
                        .apply_builtin(BuiltinFn::Integrate, vec![target, args[1]])?),
                }
            } else {
                let a = eval_integrate_calls(rcx, args[2])?;
                let b = eval_integrate_calls(rcx, args[3])?;
                integrate_definite(rcx, target, var_sym, a, b)
            }
        }
        Node::Apply(f, args) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(args.len());
            for &a in &args {
                let na = eval_integrate_calls(rcx, a)?;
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

// ============================================================================
// Core Indefinite Integration Engine (Rubi Phase 1)
// ============================================================================

fn integrate_rec(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    depth: u32,
    ibp_depth: u32,
) -> Result<Option<ExprId>, Interrupted> {
    rcx.tick()?;
    if depth >= MAX_INT_DEPTH {
        return Ok(None);
    }

    let var_expr = rcx.arena.sym(var)?;

    // 1. Constant rule: `∫ c dx = c * x`.
    if !depends_on(rcx.arena, expr, var) {
        let out = if is_zero_node(rcx.arena, expr) {
            rcx.arena.int(0i64)?
        } else {
            let prod = rcx.arena.mul(vec![expr, var_expr])?;
            simplify_silent(rcx, prod)?
        };
        record_int_step(rcx, "int.const", StepLevel::Student, expr, out);
        return Ok(Some(out));
    }

    // 2. Linearity — Sum: `∫ (f + g) dx = ∫ f dx + ∫ g dx`.
    if let Node::Add(terms) = rcx.arena.get(expr).clone() {
        let mut integrated = Vec::with_capacity(terms.len());
        let mut all_ok = true;
        for &t in &terms {
            if let Some(it) = integrate_rec(rcx, t, var, depth + 1, ibp_depth)? {
                integrated.push(it);
            } else {
                all_ok = false;
                break;
            }
        }
        if all_ok {
            let sum = rcx.arena.add(integrated)?;
            let out = simplify_silent(rcx, sum)?;
            record_int_step(rcx, "int.sum", StepLevel::Student, expr, out);
            return Ok(Some(out));
        }
    }

    // 3. Linearity — Constant factor extraction: `∫ c * f(x) dx = c * ∫ f(x) dx`.
    if let Node::Mul(factors) = rcx.arena.get(expr).clone() {
        let mut consts = Vec::new();
        let mut vars = Vec::new();
        for &f in &factors {
            if depends_on(rcx.arena, f, var) {
                vars.push(f);
            } else {
                consts.push(f);
            }
        }
        if !consts.is_empty() && !vars.is_empty() {
            let c_expr = mul_list(rcx.arena, &consts)?;
            let v_expr = mul_list(rcx.arena, &vars)?;
            if let Some(iv) = integrate_rec(rcx, v_expr, var, depth + 1, ibp_depth)? {
                let prod = rcx.arena.mul(vec![c_expr, iv])?;
                let out = simplify_silent(rcx, prod)?;
                record_int_step(rcx, "int.const_mul", StepLevel::Student, expr, out);
                return Ok(Some(out));
            }
        }
    }

    // 4. Direct power, exponential, elementary & affine rules.
    if let Some(res) = try_direct_elementary(rcx, expr, var)? {
        return Ok(Some(res));
    }

    // 5. Quadratic inverse-trig templates: `1/(a^2 + x^2)`, `1/sqrt(a^2 - x^2)`, `1/(c + d*x^2)`.
    if let Some(res) = try_quadratic_inverse_trig(rcx, expr, var)? {
        return Ok(Some(res));
    }

    // 6. Rational function polynomial long division + partial fractions.
    if let Some(res) = try_rational_partial_fractions(rcx, expr, var)? {
        return Ok(Some(res));
    }

    // 6b. Compile-time Rubi Phase 2 rule table (`sin^n`, `cos^n`, `tan^n`, `sin^m*cos^n`,
    //     product-to-sum, `x*atan/asin/acos`, hyperbolic squares/products, quadratic radicals).
    if let Some(res) = crate::rubi_table::apply_rubi_phase2(rcx, expr, var)? {
        return Ok(Some(res));
    }

    // 7. Trigonometric power identities (`sin(u)^2`, `cos(u)^2`, `sin(u)/cos(u)`, `cos(u)/sin(u)`).
    if let Some(res) = try_trig_rewrites(rcx, expr, var, depth, ibp_depth)? {
        return Ok(Some(res));
    }

    // 8. Smart `u`-substitution: `f(g(x)) * g'(x)`.
    if let Some(res) = try_u_substitution(rcx, expr, var, depth, ibp_depth)? {
        return Ok(Some(res));
    }

    // 9. Cyclic integration by parts (`exp(a*x+c) * sin(b*x+d)` / `exp(a*x+c) * cos(b*x+d)`).
    if let Some(res) = try_cyclic_exp_trig(rcx, expr, var)? {
        return Ok(Some(res));
    }

    // 10. Expand polynomial products/powers and integrate term-by-term (e.g. `(x + 1)^3`, `x*(x^2 - 1)`).
    if matches!(rcx.arena.get(expr), Node::Mul(_) | Node::Pow(_, _)) {
        let expanded = expand_silent(rcx, expr)?;
        if expanded != expr
            && matches!(rcx.arena.get(expanded), Node::Add(_))
            && let Some(res) = integrate_rec(rcx, expanded, var, depth + 1, ibp_depth)?
        {
            return Ok(Some(res));
        }
    }

    // 11. General LIATE integration by parts (`∫ u dv = u*v - ∫ v du`).
    if ibp_depth < MAX_IBP_DEPTH
        && let Some(res) = try_integration_by_parts(rcx, expr, var, depth, ibp_depth)?
    {
        return Ok(Some(res));
    }

    Ok(None)
}

/// Direct elementary & affine-composition rules (`f(a*x + b)`).
fn try_direct_elementary(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
) -> Result<Option<ExprId>, Interrupted> {
    let var_expr = rcx.arena.sym(var)?;

    // `∫ x dx = x^2 / 2`
    if expr == var_expr {
        let two = rcx.arena.int(2i64)?;
        let x2 = rcx.arena.pow(var_expr, two)?;
        let half = rcx.arena.rat(Rational::from_i64_pair(1, 2).expect("1/2"))?;
        let out = rcx.arena.mul(vec![half, x2])?;
        record_int_step(rcx, "int.power", StepLevel::Student, expr, out);
        return Ok(Some(out));
    }

    match rcx.arena.get(expr).clone() {
        Node::Pow(base, exp) => {
            // Case A: `(a*x + b)^n` where `n` is free of `var`.
            if !depends_on(rcx.arena, exp, var)
                && let Some((a, _b)) = extract_affine(rcx, base, var)?
            {
                let res = if is_neg_one_node(rcx.arena, exp) {
                    let ln_b = make_log_abs(rcx.arena, base, rcx.ctx.domain)?;
                    let divided = rcx.arena.div(ln_b, a)?;
                    let out = simplify_silent(rcx, divided)?;
                    record_int_step(rcx, "int.reciprocal", StepLevel::Student, expr, out);
                    out
                } else {
                    let one = rcx.arena.int(1i64)?;
                    let n1_raw = rcx.arena.add(vec![exp, one])?;
                    let n1 = simplify_silent(rcx, n1_raw)?;
                    let num = rcx.arena.pow(base, n1)?;
                    let den = rcx.arena.mul(vec![a, n1])?;
                    let divided = rcx.arena.div(num, den)?;
                    let out = simplify_silent(rcx, divided)?;
                    record_int_step(rcx, "int.power", StepLevel::Student, expr, out);
                    out
                };
                return Ok(Some(res));
            }

            // Case B: `c^(a*x + b)` where `c` is free of `var` (`∫ c^(a*x+b) dx = c^(a*x+b) / (a * ln(c))`).
            if !depends_on(rcx.arena, base, var)
                && let Some((a, _b)) = extract_affine(rcx, exp, var)?
            {
                let ln_c = if matches!(rcx.arena.get(base), Node::Constant(Constant::E)) {
                    rcx.arena.int(1i64)?
                } else {
                    rcx.arena.apply_builtin(BuiltinFn::Ln, vec![base])?
                };
                let den = rcx.arena.mul(vec![a, ln_c])?;
                let divided = rcx.arena.div(expr, den)?;
                let out = simplify_silent(rcx, divided)?;
                record_int_step(rcx, "int.elementary", StepLevel::Student, expr, out);
                return Ok(Some(out));
            }

            // Case C: `1/cos(u)^2 = sec^2(u) -> tan(u)/a`, `1/sin(u)^2 = csc^2(u) -> -cot(u)/a`, `1/cosh(u)^2 -> tanh(u)/a`.
            if is_neg_two_node(rcx.arena, exp)
                && let Node::Apply(Func::Builtin(bf), args) = rcx.arena.get(base).clone()
                && args.len() == 1
                && let Some((a, _)) = extract_affine(rcx, args[0], var)?
            {
                let u = args[0];
                let raw_anti = match bf {
                    BuiltinFn::Cos => Some(rcx.arena.apply_builtin(BuiltinFn::Tan, vec![u])?),
                    BuiltinFn::Sin => {
                        let cot_u = rcx.arena.apply_builtin(BuiltinFn::Cot, vec![u])?;
                        Some(rcx.arena.neg(cot_u)?)
                    }
                    BuiltinFn::Cosh => Some(rcx.arena.apply_builtin(BuiltinFn::Tanh, vec![u])?),
                    _ => None,
                };
                if let Some(anti) = raw_anti {
                    let divided = rcx.arena.div(anti, a)?;
                    let out = simplify_silent(rcx, divided)?;
                    record_int_step(rcx, "int.elementary", StepLevel::Student, expr, out);
                    return Ok(Some(out));
                }
            }
            Ok(None)
        }
        Node::Apply(Func::Builtin(bf), args) if args.len() == 1 => {
            let u = args[0];
            let Some((a, _b)) = extract_affine(rcx, u, var)? else {
                return Ok(None);
            };
            let raw_anti = match bf {
                BuiltinFn::Exp => Some(expr),
                BuiltinFn::Sin => {
                    let c = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![u])?;
                    Some(rcx.arena.neg(c)?)
                }
                BuiltinFn::Cos => Some(rcx.arena.apply_builtin(BuiltinFn::Sin, vec![u])?),
                BuiltinFn::Tan => {
                    let cos_u = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![u])?;
                    let ln_c = make_log_abs(rcx.arena, cos_u, rcx.ctx.domain)?;
                    Some(rcx.arena.neg(ln_c)?)
                }
                BuiltinFn::Cot => {
                    let sin_u = rcx.arena.apply_builtin(BuiltinFn::Sin, vec![u])?;
                    Some(make_log_abs(rcx.arena, sin_u, rcx.ctx.domain)?)
                }
                BuiltinFn::Sinh => Some(rcx.arena.apply_builtin(BuiltinFn::Cosh, vec![u])?),
                BuiltinFn::Cosh => Some(rcx.arena.apply_builtin(BuiltinFn::Sinh, vec![u])?),
                BuiltinFn::Tanh => {
                    let ch = rcx.arena.apply_builtin(BuiltinFn::Cosh, vec![u])?;
                    Some(rcx.arena.apply_builtin(BuiltinFn::Ln, vec![ch])?)
                }
                BuiltinFn::Ln => {
                    // `∫ ln(u) du = u * ln(u) - u`
                    let u_ln = rcx.arena.mul(vec![u, expr])?;
                    Some(rcx.arena.sub(u_ln, u)?)
                }
                BuiltinFn::Atan => {
                    // `∫ atan(u) du = u * atan(u) - (1/2) * ln(1 + u^2)`
                    let u_atan = rcx.arena.mul(vec![u, expr])?;
                    let one = rcx.arena.int(1i64)?;
                    let two = rcx.arena.int(2i64)?;
                    let u2 = rcx.arena.pow(u, two)?;
                    let sum = rcx.arena.add(vec![one, u2])?;
                    let ln_s = rcx.arena.apply_builtin(BuiltinFn::Ln, vec![sum])?;
                    let half = rcx.arena.rat(Rational::from_i64_pair(1, 2).expect("1/2"))?;
                    let term2 = rcx.arena.mul(vec![half, ln_s])?;
                    Some(rcx.arena.sub(u_atan, term2)?)
                }
                BuiltinFn::Asin => {
                    // `∫ asin(u) du = u * asin(u) + sqrt(1 - u^2)`
                    let u_asin = rcx.arena.mul(vec![u, expr])?;
                    let one = rcx.arena.int(1i64)?;
                    let two = rcx.arena.int(2i64)?;
                    let u2 = rcx.arena.pow(u, two)?;
                    let rad = rcx.arena.sub(one, u2)?;
                    let root = rcx.arena.sqrt(rad)?;
                    Some(rcx.arena.add(vec![u_asin, root])?)
                }
                BuiltinFn::Acos => {
                    // `∫ acos(u) du = u * acos(u) - sqrt(1 - u^2)`
                    let u_acos = rcx.arena.mul(vec![u, expr])?;
                    let one = rcx.arena.int(1i64)?;
                    let two = rcx.arena.int(2i64)?;
                    let u2 = rcx.arena.pow(u, two)?;
                    let rad = rcx.arena.sub(one, u2)?;
                    let root = rcx.arena.sqrt(rad)?;
                    Some(rcx.arena.sub(u_acos, root)?)
                }
                _ => None,
            };
            if let Some(anti) = raw_anti {
                let divided = rcx.arena.div(anti, a)?;
                let out = simplify_silent(rcx, divided)?;
                let rule = if matches!(
                    bf,
                    BuiltinFn::Ln | BuiltinFn::Atan | BuiltinFn::Asin | BuiltinFn::Acos
                ) {
                    "int.by_parts"
                } else {
                    "int.elementary"
                };
                record_int_step(rcx, rule, StepLevel::Student, expr, out);
                return Ok(Some(out));
            }
            Ok(None)
        }
        _ => Ok(None),
    }
}

/// Handles `1 / (c + d*x^2) -> atan(...)` and `1 / sqrt(c - d*x^2) -> asin(...)` (including symbolic `a^2`).
fn try_quadratic_inverse_trig(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
) -> Result<Option<ExprId>, Interrupted> {
    let Node::Pow(base, exp) = rcx.arena.get(expr).clone() else {
        return Ok(None);
    };
    let var_expr = rcx.arena.sym(var)?;

    // `1 / (c + d * x^2)` (where `b == 0` and `c, d` same sign or symbolic squares).
    if is_neg_one_node(rcx.arena, exp)
        && let Some(poly) = to_poly(rcx, base, var)?
        && poly.len() == 3
        && is_zero_node(rcx.arena, poly[1])
    {
        let c = poly[0];
        let d = poly[2];
        // Both positive OR both symbolic squares (`a^2 + x^2`).
        let c_root = symbolic_pos_sqrt(rcx, c)?;
        let d_root = symbolic_pos_sqrt(rcx, d)?;
        if let (Some(sr_c), Some(sr_d)) = (c_root, d_root) {
            let ratio_arg = rcx.arena.mul(vec![var_expr, sr_d])?;
            let arg = rcx.arena.div(ratio_arg, sr_c)?;
            let arg_s = simplify_silent(rcx, arg)?;
            let atan_e = rcx.arena.apply_builtin(BuiltinFn::Atan, vec![arg_s])?;
            let denom = rcx.arena.mul(vec![sr_c, sr_d])?;
            let divided = rcx.arena.div(atan_e, denom)?;
            let out = simplify_silent(rcx, divided)?;
            record_int_step(rcx, "int.elementary", StepLevel::Standard, expr, out);
            return Ok(Some(out));
        }
    }

    // `1 / sqrt(c - d * x^2)` (`Pow(c - d*x^2, -1/2)`) -> `asin(x * sqrt(d) / sqrt(c)) / sqrt(d)`.
    if is_neg_half_node(rcx.arena, exp)
        && let Some(poly) = to_poly(rcx, base, var)?
        && poly.len() == 3
        && is_zero_node(rcx.arena, poly[1])
    {
        let c = poly[0];
        let neg_d = rcx.arena.neg(poly[2])?;
        let d = simplify_silent(rcx, neg_d)?;
        let c_root = symbolic_pos_sqrt(rcx, c)?;
        let d_root = symbolic_pos_sqrt(rcx, d)?;
        if let (Some(sr_c), Some(sr_d)) = (c_root, d_root) {
            let num_arg = rcx.arena.mul(vec![var_expr, sr_d])?;
            let arg = rcx.arena.div(num_arg, sr_c)?;
            let arg_s = simplify_silent(rcx, arg)?;
            let asin_e = rcx.arena.apply_builtin(BuiltinFn::Asin, vec![arg_s])?;
            let divided = rcx.arena.div(asin_e, sr_d)?;
            let out = simplify_silent(rcx, divided)?;
            record_int_step(rcx, "int.elementary", StepLevel::Standard, expr, out);
            return Ok(Some(out));
        }
    }

    Ok(None)
}

/// Rational functions `P(x) / Q(x)` via polynomial long division + partial fraction decomposition.
fn try_rational_partial_fractions(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
) -> Result<Option<ExprId>, Interrupted> {
    let Some((num_e, den_e)) = split_quotient(rcx.arena, expr)? else {
        return Ok(None);
    };
    if !depends_on(rcx.arena, den_e, var) {
        return Ok(None);
    }
    let Some(p_poly) = to_poly(rcx, num_e, var)? else {
        return Ok(None);
    };
    let Some(q_poly) = to_poly(rcx, den_e, var)? else {
        return Ok(None);
    };
    let q_deg = poly_deg(&q_poly);
    if q_deg == 0 {
        return Ok(None);
    }

    // Polynomial long division if `deg(P) >= deg(Q)`: `P = S * Q + R`.
    let (quot_poly, rem_poly) = poly_divrem(rcx, &p_poly, &q_poly)?;
    let mut parts = Vec::new();
    if !quot_poly.is_empty() {
        let q_expr = poly_to_expr(rcx, &quot_poly, var)?;
        if let Some(iq) = integrate_rec(rcx, q_expr, var, 1, 0)? {
            parts.push(iq);
        } else {
            return Ok(None);
        }
    }

    if rem_poly.is_empty() {
        let out = sum_list(rcx.arena, &parts)?;
        return Ok(Some(simplify_silent(rcx, out)?));
    }

    // Now integrate strictly proper rational `R(x) / Q(x)` (`deg(R) < deg(Q)`).
    let var_expr = rcx.arena.sym(var)?;
    let proper_anti = match q_deg {
        1 => {
            // `r0 / (q0 + q1 * x) -> (r0 / q1) * ln(|q0 + q1 * x|)`
            let r0 = rem_poly[0];
            let q1 = q_poly[1];
            let coeff = rcx.arena.div(r0, q1)?;
            let ln_q = make_log_abs(rcx.arena, den_e, rcx.ctx.domain)?;
            let prod = rcx.arena.mul(vec![coeff, ln_q])?;
            Some(simplify_silent(rcx, prod)?)
        }
        2 => integrate_proper_quadratic_rational(rcx, &rem_poly, &q_poly, var_expr)?,
        _ => None,
    };

    let Some(pa) = proper_anti else {
        return Ok(None);
    };
    parts.push(pa);
    let combined = sum_list(rcx.arena, &parts)?;
    let out = simplify_silent(rcx, combined)?;
    record_int_step(rcx, "int.partial_fractions", StepLevel::Standard, expr, out);
    Ok(Some(out))
}

/// Integrates `(p*x + q) / (a*x^2 + b*x + c)` for all 3 discriminant regimes (`Δ > 0`, `Δ == 0`, `Δ < 0`).
fn integrate_proper_quadratic_rational(
    rcx: &mut RewriteCtx<'_>,
    rem: &[ExprId],
    q: &[ExprId],
    var_expr: ExprId,
) -> Result<Option<ExprId>, Interrupted> {
    let zero = rcx.arena.int(0i64)?;
    let q0 = rem.first().copied().unwrap_or(zero);
    let p1 = rem.get(1).copied().unwrap_or(zero);
    let c = q[0];
    let b = q[1];
    let a = q[2];

    let two = rcx.arena.int(2i64)?;
    let four = rcx.arena.int(4i64)?;
    let b2 = rcx.arena.pow(b, two)?;
    let four_ac = rcx.arena.mul(vec![four, a, c])?;
    let disc_raw = rcx.arena.sub(b2, four_ac)?;
    let disc = simplify_silent(rcx, disc_raw)?;

    let Some(disc_sgn) = const_sign(rcx.arena, disc) else {
        return Ok(None);
    };

    let two_a_raw = rcx.arena.mul(vec![two, a])?;
    let two_a = simplify_silent(rcx, two_a_raw)?;

    if disc_sgn == 0 {
        // Repeated root `r = -b / (2a)`: `Q(x) = a * (x - r)^2`.
        let neg_b = rcx.arena.neg(b)?;
        let r_raw = rcx.arena.div(neg_b, two_a)?;
        let r = simplify_silent(rcx, r_raw)?;
        let x_minus_r_raw = rcx.arena.sub(var_expr, r)?;
        let x_minus_r = simplify_silent(rcx, x_minus_r_raw)?;
        let p_over_a_raw = rcx.arena.div(p1, a)?;
        let p_over_a = simplify_silent(rcx, p_over_a_raw)?;
        let ln_term = if is_zero_node(rcx.arena, p_over_a) {
            zero
        } else {
            let l = make_log_abs(rcx.arena, x_minus_r, rcx.ctx.domain)?;
            rcx.arena.mul(vec![p_over_a, l])?
        };
        let pr = rcx.arena.mul(vec![p1, r])?;
        let rem_const_raw = rcx.arena.add(vec![pr, q0])?;
        let rem_const = simplify_silent(rcx, rem_const_raw)?;
        let den_lin = rcx.arena.mul(vec![a, x_minus_r])?;
        let neg_rem = rcx.arena.neg(rem_const)?;
        let rat_term = rcx.arena.div(neg_rem, den_lin)?;
        let sum = rcx.arena.add(vec![ln_term, rat_term])?;
        return Ok(Some(simplify_silent(rcx, sum)?));
    }

    if disc_sgn > 0 {
        // Distinct real roots `r1 = (-b + sqrt(Δ)) / (2a)`, `r2 = (-b - sqrt(Δ)) / (2a)`:
        // Partial fractions `A / (x - r1) + B / (x - r2)`.
        let sqrt_d_raw = rcx.arena.sqrt(disc)?;
        let sqrt_d = simplify_silent(rcx, sqrt_d_raw)?;
        let neg_b = rcx.arena.neg(b)?;
        let num1 = rcx.arena.add(vec![neg_b, sqrt_d])?;
        let num2 = rcx.arena.sub(neg_b, sqrt_d)?;
        let r1_raw = rcx.arena.div(num1, two_a)?;
        let r1 = simplify_silent(rcx, r1_raw)?;
        let r2_raw = rcx.arena.div(num2, two_a)?;
        let r2 = simplify_silent(rcx, r2_raw)?;
        let diff_r_raw = rcx.arena.sub(r1, r2)?;
        let diff_r = simplify_silent(rcx, diff_r_raw)?;
        let a_diff_raw = rcx.arena.mul(vec![a, diff_r])?;
        let a_diff = simplify_silent(rcx, a_diff_raw)?;

        // `R(r1) = p1 * r1 + q0`, `R(r2) = p1 * r2 + q0`.
        let p1_r1 = rcx.arena.mul(vec![p1, r1])?;
        let rr1_raw = rcx.arena.add(vec![p1_r1, q0])?;
        let rr1 = simplify_silent(rcx, rr1_raw)?;
        let p1_r2 = rcx.arena.mul(vec![p1, r2])?;
        let rr2_raw = rcx.arena.add(vec![p1_r2, q0])?;
        let rr2 = simplify_silent(rcx, rr2_raw)?;
        let coeff_a_raw = rcx.arena.div(rr1, a_diff)?;
        let coeff_a = simplify_silent(rcx, coeff_a_raw)?;
        let neg_a_diff = rcx.arena.neg(a_diff)?;
        let coeff_b_raw = rcx.arena.div(rr2, neg_a_diff)?;
        let coeff_b = simplify_silent(rcx, coeff_b_raw)?;

        let f1_raw = rcx.arena.sub(var_expr, r1)?;
        let f1 = simplify_silent(rcx, f1_raw)?;
        let f2_raw = rcx.arena.sub(var_expr, r2)?;
        let f2 = simplify_silent(rcx, f2_raw)?;
        let t1 = if is_zero_node(rcx.arena, coeff_a) {
            zero
        } else {
            let l1 = make_log_abs(rcx.arena, f1, rcx.ctx.domain)?;
            rcx.arena.mul(vec![coeff_a, l1])?
        };
        let t2 = if is_zero_node(rcx.arena, coeff_b) {
            zero
        } else {
            let l2 = make_log_abs(rcx.arena, f2, rcx.ctx.domain)?;
            rcx.arena.mul(vec![coeff_b, l2])?
        };
        let sum = rcx.arena.add(vec![t1, t2])?;
        return Ok(Some(simplify_silent(rcx, sum)?));
    }

    // `disc_sgn < 0`: irreducible quadratic `a*x^2 + b*x + c`.
    let neg_disc_raw = rcx.arena.neg(disc)?;
    let neg_disc = simplify_silent(rcx, neg_disc_raw)?;
    let sqrt_nd_raw = rcx.arena.sqrt(neg_disc)?;
    let sqrt_nd = simplify_silent(rcx, sqrt_nd_raw)?;

    // Build `Q(x)` expression for `ln(|Q(x)|)`.
    let x2 = rcx.arena.pow(var_expr, two)?;
    let ax2 = rcx.arena.mul(vec![a, x2])?;
    let bx = rcx.arena.mul(vec![b, var_expr])?;
    let q_expr_raw = rcx.arena.add(vec![ax2, bx, c])?;
    let q_expr = simplify_silent(rcx, q_expr_raw)?;

    // Derivative part: `(p1 / (2a)) * ln(|Q(x)|)`.
    let ln_part = if is_zero_node(rcx.arena, p1) {
        zero
    } else {
        let coeff_raw = rcx.arena.div(p1, two_a)?;
        let coeff = simplify_silent(rcx, coeff_raw)?;
        let ln_q = if const_sign(rcx.arena, a) == Some(1) {
            rcx.arena.apply_builtin(BuiltinFn::Ln, vec![q_expr])?
        } else {
            make_log_abs(rcx.arena, q_expr, rcx.ctx.domain)?
        };
        rcx.arena.mul(vec![coeff, ln_q])?
    };

    // Remaining constant numerator: `k = q0 - p1 * b / (2a)`.
    let pb = rcx.arena.mul(vec![p1, b])?;
    let pb_2a = rcx.arena.div(pb, two_a)?;
    let k_raw = rcx.arena.sub(q0, pb_2a)?;
    let k = simplify_silent(rcx, k_raw)?;

    // `∫ k / (a*x^2 + b*x + c) dx = (2*k / sqrt(-Δ)) * atan((2*a*x + b) / sqrt(-Δ))`.
    let atan_part = if is_zero_node(rcx.arena, k) {
        zero
    } else {
        let two_k = rcx.arena.mul(vec![two, k])?;
        let atan_coeff_raw = rcx.arena.div(two_k, sqrt_nd)?;
        let atan_coeff = simplify_silent(rcx, atan_coeff_raw)?;
        let two_ax = rcx.arena.mul(vec![two_a, var_expr])?;
        let inner_num = rcx.arena.add(vec![two_ax, b])?;
        let inner_raw = rcx.arena.div(inner_num, sqrt_nd)?;
        let inner = simplify_silent(rcx, inner_raw)?;
        let at = rcx.arena.apply_builtin(BuiltinFn::Atan, vec![inner])?;
        rcx.arena.mul(vec![atan_coeff, at])?
    };

    let sum = rcx.arena.add(vec![ln_part, atan_part])?;
    Ok(Some(simplify_silent(rcx, sum)?))
}

/// Half-angle power reductions for `sin(u)^2`, `cos(u)^2` and quotient `sin(u)/cos(u)`, `cos(u)/sin(u)`.
fn try_trig_rewrites(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    depth: u32,
    ibp_depth: u32,
) -> Result<Option<ExprId>, Interrupted> {
    if let Node::Pow(base, exp) = rcx.arena.get(expr).clone()
        && matches!(rcx.arena.get(exp), Node::Integer(k) if k.to_i64() == Some(2))
        && let Node::Apply(Func::Builtin(bf), args) = rcx.arena.get(base).clone()
        && args.len() == 1
        && extract_affine(rcx, args[0], var)?.is_some()
    {
        let u = args[0];
        let two = rcx.arena.int(2i64)?;
        let two_u = rcx.arena.mul(vec![two, u])?;
        let cos_2u = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![two_u])?;
        let one = rcx.arena.int(1i64)?;
        let half = rcx.arena.rat(Rational::from_i64_pair(1, 2).expect("1/2"))?;
        let rewritten = match bf {
            BuiltinFn::Sin => {
                let diff_e = rcx.arena.sub(one, cos_2u)?;
                Some(rcx.arena.mul(vec![half, diff_e])?)
            }
            BuiltinFn::Cos => {
                let sum_e = rcx.arena.add(vec![one, cos_2u])?;
                Some(rcx.arena.mul(vec![half, sum_e])?)
            }
            _ => None,
        };
        if let Some(rw) = rewritten {
            let simp = simplify_silent(rcx, rw)?;
            return integrate_rec(rcx, simp, var, depth + 1, ibp_depth);
        }
    }
    Ok(None)
}

/// Smart `u`-substitution matching `f(g(x)) * g'(x)` across subexpression candidates `g(x)`.
fn try_u_substitution(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    depth: u32,
    ibp_depth: u32,
) -> Result<Option<ExprId>, Interrupted> {
    if depth + 2 >= MAX_INT_DEPTH {
        return Ok(None);
    }
    let var_expr = rcx.arena.sym(var)?;
    let mut candidates = Vec::new();
    let mut seen = FxHashSet::default();
    collect_usub_candidates(rcx.arena, expr, var, var_expr, &mut seen, &mut candidates);

    for g in candidates {
        rcx.tick()?;
        // Skip trivial affine `a*x + b` candidates already tried by elementary rules unless needed.
        let dg = diff_silent(rcx, g, var)?;
        if is_zero_node(rcx.arena, dg) {
            continue;
        }
        let ratio_raw = rcx.arena.div(expr, dg)?;
        let ratio = simplify_silent(rcx, ratio_raw)?;

        // Check if `ratio` can be written purely in terms of `u = g(x)` (reusing `var_expr` as `u`).
        let Some(h_of_u) = express_in_u(rcx.arena, ratio, g, var, var_expr)? else {
            continue;
        };
        if h_of_u == expr {
            continue;
        }
        // Avoid infinite substitution loops when `h_of_u` isn't strictly simpler than `expr`.
        if subtree_size(rcx.arena, h_of_u) >= subtree_size(rcx.arena, expr) + 2 {
            continue;
        }

        let mut noop = NoopSink;
        let anti_u_opt = {
            let mut sub_rcx = RewriteCtx::new(
                rcx.arena, rcx.syms, rcx.ctx, rcx.budget, rcx.cancel, &mut noop,
            );
            integrate_rec(&mut sub_rcx, h_of_u, var, depth + 2, ibp_depth)?
        };
        if let Some(anti_u) = anti_u_opt {
            let subbed = subst_var(rcx.arena, anti_u, var, g)?;
            let out = simplify_silent(rcx, subbed)?;
            record_int_step(rcx, "int.u_sub", StepLevel::Standard, expr, out);
            return Ok(Some(out));
        }
    }
    Ok(None)
}

fn collect_usub_candidates(
    arena: &Arena,
    id: ExprId,
    var: SymbolId,
    var_expr: ExprId,
    seen: &mut FxHashSet<ExprId>,
    out: &mut Vec<ExprId>,
) {
    if !depends_on(arena, id, var) || !seen.insert(id) {
        return;
    }
    match arena.get(id) {
        Node::Pow(base, exp) => {
            if *base != var_expr && depends_on(arena, *base, var) {
                out.push(*base);
            }
            if *exp != var_expr && depends_on(arena, *exp, var) {
                out.push(*exp);
            }
            collect_usub_candidates(arena, *base, var, var_expr, seen, out);
            collect_usub_candidates(arena, *exp, var, var_expr, seen, out);
        }
        Node::Apply(Func::Builtin(_), args) => {
            if id != var_expr {
                out.push(id);
            }
            for &a in args {
                if a != var_expr && depends_on(arena, a, var) {
                    out.push(a);
                }
                collect_usub_candidates(arena, a, var, var_expr, seen, out);
            }
        }
        Node::Add(xs) | Node::Mul(xs) => {
            if id != var_expr && matches!(arena.get(id), Node::Add(_)) {
                out.push(id);
            }
            for &c in xs {
                collect_usub_candidates(arena, c, var, var_expr, seen, out);
            }
        }
        _ => {}
    }
}

/// Rewrites `node` by replacing every occurrence of `g` with `u_var`, failing (`Ok(None)`) if any
/// bare occurrence of `var` remains outside `g`.
fn express_in_u(
    arena: &mut Arena,
    node: ExprId,
    g: ExprId,
    var: SymbolId,
    u_var: ExprId,
) -> Result<Option<ExprId>, Interrupted> {
    if node == g {
        return Ok(Some(u_var));
    }
    if !depends_on(arena, node, var) {
        return Ok(Some(node));
    }
    match arena.get(node).clone() {
        Node::Symbol(s) if s == var => Ok(None),
        Node::Add(xs) => {
            let mut next = Vec::with_capacity(xs.len());
            for &c in &xs {
                let Some(nc) = express_in_u(arena, c, g, var, u_var)? else {
                    return Ok(None);
                };
                next.push(nc);
            }
            Ok(Some(arena.add(next)?))
        }
        Node::Mul(xs) => {
            let mut next = Vec::with_capacity(xs.len());
            for &c in &xs {
                let Some(nc) = express_in_u(arena, c, g, var, u_var)? else {
                    return Ok(None);
                };
                next.push(nc);
            }
            Ok(Some(arena.mul(next)?))
        }
        Node::Pow(b, e) => {
            let Some(nb) = express_in_u(arena, b, g, var, u_var)? else {
                return Ok(None);
            };
            let Some(ne) = express_in_u(arena, e, g, var, u_var)? else {
                return Ok(None);
            };
            Ok(Some(arena.pow(nb, ne)?))
        }
        Node::Apply(f, args) => {
            let mut next = Vec::with_capacity(args.len());
            for &a in &args {
                let Some(na) = express_in_u(arena, a, g, var, u_var)? else {
                    return Ok(None);
                };
                next.push(na);
            }
            Ok(Some(arena.intern(Node::Apply(f, next.into_boxed_slice()))?))
        }
        _ => Ok(None),
    }
}

/// Cyclic IBP exact closed form for `exp(a*x + c) * sin(b*x + d)` and `exp(a*x + c) * cos(b*x + d)`.
fn try_cyclic_exp_trig(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
) -> Result<Option<ExprId>, Interrupted> {
    let Node::Mul(factors) = rcx.arena.get(expr).clone() else {
        return Ok(None);
    };
    if factors.len() != 2 {
        return Ok(None);
    }
    let mut exp_part = None;
    let mut trig_part = None;
    for &f in &factors {
        match rcx.arena.get(f).clone() {
            Node::Apply(Func::Builtin(BuiltinFn::Exp), args) if args.len() == 1 => {
                if let Some((a, _)) = extract_affine(rcx, args[0], var)? {
                    exp_part = Some((f, a));
                }
            }
            Node::Apply(Func::Builtin(bf @ (BuiltinFn::Sin | BuiltinFn::Cos)), args)
                if args.len() == 1 =>
            {
                if let Some((b, _)) = extract_affine(rcx, args[0], var)? {
                    trig_part = Some((bf, args[0], b));
                }
            }
            _ => {}
        }
    }
    let (Some((exp_e, a)), Some((bf, trig_arg, b))) = (exp_part, trig_part) else {
        return Ok(None);
    };

    let two = rcx.arena.int(2i64)?;
    let a2 = rcx.arena.pow(a, two)?;
    let b2 = rcx.arena.pow(b, two)?;
    let denom = rcx.arena.add(vec![a2, b2])?;
    let sin_u = rcx.arena.apply_builtin(BuiltinFn::Sin, vec![trig_arg])?;
    let cos_u = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![trig_arg])?;

    let comb = match bf {
        // `e^(ax+c) * (a*sin(bx+d) - b*cos(bx+d)) / (a^2 + b^2)`
        BuiltinFn::Sin => {
            let t1 = rcx.arena.mul(vec![a, sin_u])?;
            let t2 = rcx.arena.mul(vec![b, cos_u])?;
            rcx.arena.sub(t1, t2)?
        }
        // `e^(ax+c) * (a*cos(bx+d) + b*sin(bx+d)) / (a^2 + b^2)`
        BuiltinFn::Cos => {
            let t1 = rcx.arena.mul(vec![a, cos_u])?;
            let t2 = rcx.arena.mul(vec![b, sin_u])?;
            rcx.arena.add(vec![t1, t2])?
        }
        _ => return Ok(None),
    };
    let num = rcx.arena.mul(vec![exp_e, comb])?;
    let raw = rcx.arena.div(num, denom)?;
    let out = simplify_silent(rcx, raw)?;
    record_int_step(rcx, "int.cyclic_parts", StepLevel::Standard, expr, out);
    Ok(Some(out))
}

/// LIATE integration by parts: `∫ u dv = u·v − ∫ v du`.
fn try_integration_by_parts(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    depth: u32,
    ibp_depth: u32,
) -> Result<Option<ExprId>, Interrupted> {
    let Node::Mul(factors) = rcx.arena.get(expr).clone() else {
        return Ok(None);
    };
    if factors.len() < 2 {
        return Ok(None);
    }

    // Pick the highest-LIATE-priority factor as `u` (Log > InverseTrig > Algebraic > Trig > Exp).
    let mut best_idx = None;
    let mut best_rank = 0u8;
    for (idx, &f) in factors.iter().enumerate() {
        let rank = liate_rank(rcx.arena, f, var);
        if rank > best_rank {
            best_rank = rank;
            best_idx = Some(idx);
        }
    }
    let Some(u_idx) = best_idx else {
        return Ok(None);
    };
    if best_rank < 3 {
        // Don't blindly run LIATE on pure trig*exp (handled by cyclic rule).
        return Ok(None);
    }

    let u = factors[u_idx];
    let dv_factors: Vec<ExprId> = factors
        .iter()
        .enumerate()
        .filter_map(|(i, &f)| if i == u_idx { None } else { Some(f) })
        .collect();
    let dv = mul_list(rcx.arena, &dv_factors)?;

    // Integrate `dv -> v` WITHOUT descending into further IBP so we don't oscillate.
    let v_opt = {
        let mut noop = NoopSink;
        let mut sub_rcx = RewriteCtx::new(
            rcx.arena, rcx.syms, rcx.ctx, rcx.budget, rcx.cancel, &mut noop,
        );
        integrate_rec(&mut sub_rcx, dv, var, depth + 1, MAX_IBP_DEPTH)?
    };
    let Some(v) = v_opt else {
        return Ok(None);
    };

    let du = diff_silent(rcx, u, var)?;
    let v_du_raw = rcx.arena.mul(vec![v, du])?;
    let v_du = simplify_silent(rcx, v_du_raw)?;
    if v_du == expr {
        return Ok(None);
    }

    let Some(int_v_du) = integrate_rec(rcx, v_du, var, depth + 1, ibp_depth + 1)? else {
        return Ok(None);
    };
    let uv = rcx.arena.mul(vec![u, v])?;
    let raw = rcx.arena.sub(uv, int_v_du)?;
    let out = simplify_silent(rcx, raw)?;
    record_int_step(rcx, "int.by_parts", StepLevel::Standard, expr, out);
    Ok(Some(out))
}

fn liate_rank(arena: &Arena, id: ExprId, var: SymbolId) -> u8 {
    if !depends_on(arena, id, var) {
        return 0;
    }
    match arena.get(id) {
        Node::Apply(Func::Builtin(BuiltinFn::Ln | BuiltinFn::Log10 | BuiltinFn::LogBase), _) => 5,
        Node::Apply(Func::Builtin(BuiltinFn::Atan | BuiltinFn::Asin | BuiltinFn::Acos), _) => 4,
        Node::Symbol(s) if *s == var => 3,
        Node::Pow(base, exp) => {
            if matches!(arena.get(*base), Node::Symbol(s) if *s == var)
                && matches!(arena.get(*exp), Node::Integer(k) if k.is_positive())
            {
                3
            } else if matches!(
                arena.get(*base),
                Node::Apply(Func::Builtin(BuiltinFn::Ln), _)
            ) && matches!(arena.get(*exp), Node::Integer(k) if k.is_positive())
            {
                5
            } else {
                0
            }
        }
        Node::Apply(
            Func::Builtin(BuiltinFn::Sin | BuiltinFn::Cos | BuiltinFn::Sinh | BuiltinFn::Cosh),
            _,
        ) => 2,
        Node::Apply(Func::Builtin(BuiltinFn::Exp), _) => 1,
        _ => 0,
    }
}

// ============================================================================
// Definite Integrals: Pole Detection, Boundary Limits & Extended Arithmetic
// ============================================================================

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum BoundVal {
    Finite(ExprId),
    PosInf,
    NegInf,
    Undefined,
}

fn is_inf_endpoint(arena: &Arena, id: ExprId) -> bool {
    matches!(arena.get(id), Node::Constant(Constant::Infinity))
        || matches!(arena.get(id), Node::Mul(xs) if xs.len() == 2
            && xs.iter().any(|&c| matches!(arena.get(c), Node::Constant(Constant::Infinity))))
}

fn eval_endpoint_ball(arena: &Arena, id: ExprId) -> Option<f64> {
    if matches!(arena.get(id), Node::Constant(Constant::Infinity)) {
        return Some(f64::INFINITY);
    }
    if let Node::Mul(xs) = arena.get(id)
        && xs.len() == 2
        && xs.iter().any(|&c| is_neg_one_node(arena, c))
        && xs
            .iter()
            .any(|&c| matches!(arena.get(c), Node::Constant(Constant::Infinity)))
    {
        return Some(f64::NEG_INFINITY);
    }
    let empty: FxHashMap<SymbolId, Ball> = FxHashMap::default();
    let ball = eval_ball_in_domain(arena, id, &empty, Precision::clamped(128), DomainMode::Real)?;
    ball.to_decimal(17)?
        .to_canonical_string()
        .parse::<f64>()
        .ok()
}

fn order_endpoints(arena: &Arena, a: ExprId, b: ExprId) -> (ExprId, ExprId, bool) {
    if let (Some(va), Some(vb)) = (eval_endpoint_ball(arena, a), eval_endpoint_ball(arena, b))
        && va > vb
    {
        return (b, a, true);
    }
    (a, b, false)
}

/// Finds singular points (poles of denominators, `tan`, `cot`, `ln`) strictly inside `(lo, hi)`.
fn find_interior_singularities(
    rcx: &mut RewriteCtx<'_>,
    integrand: ExprId,
    var: SymbolId,
    lo: ExprId,
    hi: ExprId,
) -> Result<Vec<(f64, ExprId)>, Interrupted> {
    let (Some(lo_f), Some(hi_f)) = (
        eval_endpoint_ball(rcx.arena, lo),
        eval_endpoint_ball(rcx.arena, hi),
    ) else {
        return Ok(Vec::new());
    };
    let mut raw_poles: Vec<ExprId> = Vec::new();
    collect_candidate_poles(rcx, integrand, var, lo_f, hi_f, &mut raw_poles)?;

    let mut inside: Vec<(f64, ExprId)> = Vec::new();
    for p in raw_poles {
        if let Some(pf) = eval_endpoint_ball(rcx.arena, p)
            && pf.is_finite()
            && pf > lo_f + 1e-12
            && pf < hi_f - 1e-12
            && !inside.iter().any(|(prev, _)| (*prev - pf).abs() < 1e-9)
        {
            inside.push((pf, p));
        }
    }
    inside.sort_by(|(a, _), (b, _)| a.total_cmp(b));
    Ok(inside)
}

fn collect_candidate_poles(
    rcx: &mut RewriteCtx<'_>,
    id: ExprId,
    var: SymbolId,
    lo_f: f64,
    hi_f: f64,
    out: &mut Vec<ExprId>,
) -> Result<(), Interrupted> {
    rcx.tick()?;
    if !depends_on(rcx.arena, id, var) {
        return Ok(());
    }
    match rcx.arena.get(id).clone() {
        Node::Add(xs) | Node::Mul(xs) => {
            for &c in &xs {
                collect_candidate_poles(rcx, c, var, lo_f, hi_f, out)?;
            }
        }
        Node::Pow(base, exp) => {
            collect_candidate_poles(rcx, base, var, lo_f, hi_f, out)?;
            collect_candidate_poles(rcx, exp, var, lo_f, hi_f, out)?;
            // Negative exponent `base^exp` (e.g. `1/x`, `1/x^2`, `1/(x-1)`, `1/sqrt(1-x^2)`).
            if const_sign(rcx.arena, exp) == Some(-1) {
                collect_zeros_of_expr(rcx, base, var, lo_f, hi_f, out)?;
            }
        }
        Node::Apply(Func::Builtin(bf), args) => {
            for &a in &args {
                collect_candidate_poles(rcx, a, var, lo_f, hi_f, out)?;
            }
            match (bf, args.as_ref()) {
                // `tan(a*x + b)` has poles where `a*x + b = pi/2 + k*pi`.
                (BuiltinFn::Tan, [u]) => {
                    collect_trig_zeros(rcx, *u, var, lo_f, hi_f, true, out)?;
                }
                // `cot(a*x + b)` has poles where `a*x + b = k*pi`.
                (BuiltinFn::Cot, [u]) => {
                    collect_trig_zeros(rcx, *u, var, lo_f, hi_f, false, out)?;
                }
                // `ln(u)` has singularity where `u = 0`.
                (BuiltinFn::Ln | BuiltinFn::Log10, [u]) => {
                    collect_zeros_of_expr(rcx, *u, var, lo_f, hi_f, out)?;
                }
                _ => {}
            }
        }
        _ => {}
    }
    Ok(())
}

fn collect_zeros_of_expr(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    lo_f: f64,
    hi_f: f64,
    out: &mut Vec<ExprId>,
) -> Result<(), Interrupted> {
    if let Node::Apply(Func::Builtin(BuiltinFn::Sin), args) = rcx.arena.get(expr).clone()
        && args.len() == 1
    {
        return collect_trig_zeros(rcx, args[0], var, lo_f, hi_f, false, out);
    }
    if let Node::Apply(Func::Builtin(BuiltinFn::Cos), args) = rcx.arena.get(expr).clone()
        && args.len() == 1
    {
        return collect_trig_zeros(rcx, args[0], var, lo_f, hi_f, true, out);
    }
    if let Node::Mul(xs) = rcx.arena.get(expr).clone() {
        for &c in &xs {
            collect_zeros_of_expr(rcx, c, var, lo_f, hi_f, out)?;
        }
        return Ok(());
    }
    if let Node::Pow(b, e) = rcx.arena.get(expr).clone()
        && const_sign(rcx.arena, e) == Some(1)
    {
        return collect_zeros_of_expr(rcx, b, var, lo_f, hi_f, out);
    }
    if let Some(poly) = to_poly(rcx, expr, var)? {
        match poly_deg(&poly) {
            1 => {
                // `a*x + b = 0 => x = -b / a`
                let neg_b = rcx.arena.neg(poly[0])?;
                let root_raw = rcx.arena.div(neg_b, poly[1])?;
                let root = simplify_silent(rcx, root_raw)?;
                out.push(root);
            }
            2 => {
                let c = poly[0];
                let b = poly[1];
                let a = poly[2];
                let two = rcx.arena.int(2i64)?;
                let four = rcx.arena.int(4i64)?;
                let b2 = rcx.arena.pow(b, two)?;
                let fac = rcx.arena.mul(vec![four, a, c])?;
                let disc_raw = rcx.arena.sub(b2, fac)?;
                let disc = simplify_silent(rcx, disc_raw)?;
                let two_a_raw = rcx.arena.mul(vec![two, a])?;
                let two_a = simplify_silent(rcx, two_a_raw)?;
                match const_sign(rcx.arena, disc) {
                    Some(0) => {
                        let neg_b = rcx.arena.neg(b)?;
                        let root_raw = rcx.arena.div(neg_b, two_a)?;
                        out.push(simplify_silent(rcx, root_raw)?);
                    }
                    Some(1) => {
                        let sd_raw = rcx.arena.sqrt(disc)?;
                        let sd = simplify_silent(rcx, sd_raw)?;
                        let neg_b = rcx.arena.neg(b)?;
                        let num1 = rcx.arena.add(vec![neg_b, sd])?;
                        let r1_raw = rcx.arena.div(num1, two_a)?;
                        let r1 = simplify_silent(rcx, r1_raw)?;
                        let num2 = rcx.arena.sub(neg_b, sd)?;
                        let r2_raw = rcx.arena.div(num2, two_a)?;
                        let r2 = simplify_silent(rcx, r2_raw)?;
                        out.push(r1);
                        out.push(r2);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Finds zeros of `cos(u)` (`is_cos = true`, `u = pi/2 + k*pi`) or `sin(u)` (`u = k*pi`) inside `(lo_f, hi_f)`.
fn collect_trig_zeros(
    rcx: &mut RewriteCtx<'_>,
    u: ExprId,
    var: SymbolId,
    lo_f: f64,
    hi_f: f64,
    is_cos: bool,
    out: &mut Vec<ExprId>,
) -> Result<(), Interrupted> {
    let Some((a, b)) = extract_affine(rcx, u, var)? else {
        return Ok(());
    };
    let (Some(af), Some(bf)) = (
        eval_endpoint_ball(rcx.arena, a),
        eval_endpoint_ball(rcx.arena, b),
    ) else {
        return Ok(());
    };
    if !af.is_finite() || af.abs() < 1e-12 || !lo_f.is_finite() || !hi_f.is_finite() {
        return Ok(());
    }
    let u_lo = (af * lo_f + bf).min(af * hi_f + bf);
    let u_hi = (af * lo_f + bf).max(af * hi_f + bf);
    let offset = if is_cos {
        std::f64::consts::FRAC_PI_2
    } else {
        0.0
    };
    #[allow(clippy::cast_possible_truncation)]
    let k_min = ((u_lo - offset) / std::f64::consts::PI).floor() as i64;
    #[allow(clippy::cast_possible_truncation)]
    let k_max = ((u_hi - offset) / std::f64::consts::PI).ceil() as i64;
    if k_max - k_min > 32 {
        // Huge number of poles: just push the first interior pole to detect divergence immediately.
        let k = k_min + 1;
        out.push(make_trig_pole_point(rcx, a, b, k, is_cos)?);
        return Ok(());
    }
    for k in k_min..=k_max {
        out.push(make_trig_pole_point(rcx, a, b, k, is_cos)?);
    }
    Ok(())
}

fn make_trig_pole_point(
    rcx: &mut RewriteCtx<'_>,
    a: ExprId,
    b: ExprId,
    k: i64,
    is_cos: bool,
) -> Result<ExprId, Interrupted> {
    let pi = rcx.arena.constant(Constant::Pi)?;
    let target = if is_cos {
        let q = rcx
            .arena
            .rat(Rational::from_i64_pair(2 * k + 1, 2).expect("valid"))?;
        rcx.arena.mul(vec![q, pi])?
    } else {
        let ki = rcx.arena.int(k)?;
        rcx.arena.mul(vec![ki, pi])?
    };
    let num = rcx.arena.sub(target, b)?;
    let raw = rcx.arena.div(num, a)?;
    simplify_silent(rcx, raw)
}

fn has_real_domain_violation(
    arena: &Arena,
    integrand: ExprId,
    var: SymbolId,
    lo: ExprId,
    hi: ExprId,
) -> bool {
    let (Some(lo_f), Some(hi_f)) = (eval_endpoint_ball(arena, lo), eval_endpoint_ball(arena, hi))
    else {
        return false;
    };
    if !lo_f.is_finite() || !hi_f.is_finite() || lo_f >= hi_f {
        return false;
    }
    // Check midpoint of `(lo, hi)` using rigorous real Ball evaluation: if `ln`/`sqrt` fails on a
    // clean interior point, the real integral is undefined.
    let mid_f = f64::midpoint(lo_f, hi_f);
    #[allow(clippy::cast_possible_truncation)]
    let mid_num = (mid_f * 1_000_000.0).round() as i64;
    let mid_rat = Rational::from_i64_pair(mid_num, 1_000_000).expect("1_000_000 > 0");
    let mut env = FxHashMap::default();
    let prec = Precision::clamped(128);
    env.insert(var, Ball::from_rational(&mid_rat, prec));
    eval_ball_in_domain(arena, integrand, &env, prec, DomainMode::Real).is_none()
        && contains_domain_restricted_op(arena, integrand)
}

fn contains_domain_restricted_op(arena: &Arena, id: ExprId) -> bool {
    match arena.get(id) {
        Node::Apply(
            Func::Builtin(
                BuiltinFn::Ln
                | BuiltinFn::Log10
                | BuiltinFn::LogBase
                | BuiltinFn::Asin
                | BuiltinFn::Acos,
            ),
            _,
        ) => true,
        Node::Pow(_, exp) => {
            matches!(arena.get(*exp), Node::Rational(r) if (&r.denom() % &Integer::from(2i64)).is_zero())
        }
        Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => {
            xs.iter().any(|&c| contains_domain_restricted_op(arena, c))
        }
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_definite_with_poles(
    rcx: &mut RewriteCtx<'_>,
    integrand: ExprId,
    anti: ExprId,
    var: SymbolId,
    lo: ExprId,
    hi: ExprId,
    poles: &[(f64, ExprId)],
    negated: bool,
) -> Result<ExprId, Interrupted> {
    // Split `[lo, hi]` into `[lo, p_1⁻] + [p_1⁺, p_2⁻] + ... + [p_k⁺, hi]` and sum segments!
    let mut seg_bounds = Vec::with_capacity(poles.len() + 2);
    seg_bounds.push(lo);
    for &(_, p) in poles {
        seg_bounds.push(p);
    }
    seg_bounds.push(hi);

    let mut total = BoundVal::Finite(rcx.arena.int(0i64)?);
    for win in seg_bounds.windows(2) {
        let left_v = eval_boundary(rcx, anti, var, win[0], LimitDir::Right)?;
        let right_v = eval_boundary(rcx, anti, var, win[1], LimitDir::Left)?;
        let seg = sub_bound_vals(rcx, right_v, left_v)?;
        total = add_bound_vals(rcx, total, seg)?;
        if matches!(total, BoundVal::Undefined) {
            break;
        }
    }
    let final_val = if negated {
        neg_bound_val(rcx, total)?
    } else {
        total
    };
    let out = bound_to_expr(rcx, final_val)?;
    let rule = if matches!(final_val, BoundVal::Finite(_)) {
        "int.improper_limit"
    } else {
        "int.pole_divergent"
    };
    record_int_step(rcx, rule, StepLevel::Standard, integrand, out);
    Ok(out)
}

fn eval_boundary(
    rcx: &mut RewriteCtx<'_>,
    anti: ExprId,
    var: SymbolId,
    point: ExprId,
    dir: LimitDir,
) -> Result<BoundVal, Interrupted> {
    let lim_val = {
        let mut noop = NoopSink;
        let mut tmp = RewriteCtx::new(
            rcx.arena, rcx.syms, rcx.ctx, rcx.budget, rcx.cancel, &mut noop,
        );
        limit(&mut tmp, anti, var, point, dir)?
    };
    Ok(expr_to_bound_val(rcx.arena, lim_val))
}

fn expr_to_bound_val(arena: &Arena, id: ExprId) -> BoundVal {
    if contains_undefined(arena, id) {
        return BoundVal::Undefined;
    }
    if matches!(arena.get(id), Node::Constant(Constant::Infinity)) {
        return BoundVal::PosInf;
    }
    if let Node::Mul(xs) = arena.get(id)
        && xs.len() == 2
        && xs.iter().any(|&c| is_neg_one_node(arena, c))
        && xs
            .iter()
            .any(|&c| matches!(arena.get(c), Node::Constant(Constant::Infinity)))
    {
        return BoundVal::NegInf;
    }
    BoundVal::Finite(id)
}

fn add_bound_vals(
    rcx: &mut RewriteCtx<'_>,
    a: BoundVal,
    b: BoundVal,
) -> Result<BoundVal, Interrupted> {
    match (a, b) {
        (BoundVal::Finite(x), BoundVal::Finite(y)) => {
            let s = rcx.arena.add(vec![x, y])?;
            Ok(BoundVal::Finite(simplify_silent(rcx, s)?))
        }
        (BoundVal::PosInf, BoundVal::PosInf | BoundVal::Finite(_))
        | (BoundVal::Finite(_), BoundVal::PosInf) => Ok(BoundVal::PosInf),
        (BoundVal::NegInf, BoundVal::NegInf | BoundVal::Finite(_))
        | (BoundVal::Finite(_), BoundVal::NegInf) => Ok(BoundVal::NegInf),
        _ => Ok(BoundVal::Undefined),
    }
}

fn neg_bound_val(rcx: &mut RewriteCtx<'_>, v: BoundVal) -> Result<BoundVal, Interrupted> {
    match v {
        BoundVal::Finite(x) => {
            let nx = rcx.arena.neg(x)?;
            Ok(BoundVal::Finite(simplify_silent(rcx, nx)?))
        }
        BoundVal::PosInf => Ok(BoundVal::NegInf),
        BoundVal::NegInf => Ok(BoundVal::PosInf),
        BoundVal::Undefined => Ok(BoundVal::Undefined),
    }
}

fn sub_bound_vals(
    rcx: &mut RewriteCtx<'_>,
    a: BoundVal,
    b: BoundVal,
) -> Result<BoundVal, Interrupted> {
    let nb = neg_bound_val(rcx, b)?;
    add_bound_vals(rcx, a, nb)
}

fn bound_to_expr(rcx: &mut RewriteCtx<'_>, v: BoundVal) -> Result<ExprId, Interrupted> {
    match v {
        BoundVal::Finite(e) => simplify(rcx, e, SimplifyGoal::Auto),
        BoundVal::PosInf => rcx.arena.constant(Constant::Infinity),
        BoundVal::NegInf => {
            let inf = rcx.arena.constant(Constant::Infinity)?;
            rcx.arena.neg(inf)
        }
        BoundVal::Undefined => rcx.arena.constant(Constant::Undefined),
    }
}

// ============================================================================
// Polynomial, Affine & CoreIR Helpers
// ============================================================================

/// Extracts `(a, b)` such that `expr == a * var + b` with `a != 0` and both `a, b` free of `var`.
pub(crate) fn extract_affine(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
) -> Result<Option<(ExprId, ExprId)>, Interrupted> {
    let Some(poly) = to_poly(rcx, expr, var)? else {
        return Ok(None);
    };
    if poly_deg(&poly) != 1 {
        return Ok(None);
    }
    let b = poly[0];
    let a = poly[1];
    if is_zero_node(rcx.arena, a) {
        return Ok(None);
    }
    Ok(Some((a, b)))
}

/// Converts a univariate polynomial expression in `var` (degree `<= 16`) into ascending-degree
/// coefficient vector `[c0, c1, ..., cd]` (each coefficient free of `var`).
pub(crate) fn to_poly(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
) -> Result<Option<Vec<ExprId>>, Interrupted> {
    rcx.tick()?;
    if !depends_on(rcx.arena, expr, var) {
        return Ok(Some(if is_zero_node(rcx.arena, expr) {
            Vec::new()
        } else {
            vec![expr]
        }));
    }
    match rcx.arena.get(expr).clone() {
        Node::Symbol(s) if s == var => {
            let z = rcx.arena.int(0i64)?;
            let o = rcx.arena.int(1i64)?;
            Ok(Some(vec![z, o]))
        }
        Node::Add(xs) => {
            let mut acc: Vec<ExprId> = Vec::new();
            for &c in &xs {
                let Some(p) = to_poly(rcx, c, var)? else {
                    return Ok(None);
                };
                acc = poly_add(rcx, &acc, &p)?;
            }
            Ok(Some(acc))
        }
        Node::Mul(xs) => {
            let one = rcx.arena.int(1i64)?;
            let mut acc = vec![one];
            for &c in &xs {
                let Some(p) = to_poly(rcx, c, var)? else {
                    return Ok(None);
                };
                acc = poly_mul(rcx, &acc, &p)?;
                if acc.len() > 17 {
                    return Ok(None);
                }
            }
            Ok(Some(acc))
        }
        Node::Pow(base, exp) => {
            let Node::Integer(k) = rcx.arena.get(exp).clone() else {
                return Ok(None);
            };
            if k.is_negative() {
                return Ok(None);
            }
            let Some(ku) = k.to_u32() else {
                return Ok(None);
            };
            if ku > 16 {
                return Ok(None);
            }
            let Some(bp) = to_poly(rcx, base, var)? else {
                return Ok(None);
            };
            let one = rcx.arena.int(1i64)?;
            let mut acc = vec![one];
            for _ in 0..ku {
                acc = poly_mul(rcx, &acc, &bp)?;
                if acc.len() > 17 {
                    return Ok(None);
                }
            }
            Ok(Some(acc))
        }
        _ => Ok(None),
    }
}

fn poly_trim(arena: &Arena, v: &mut Vec<ExprId>) {
    while let Some(&last) = v.last() {
        if is_zero_node(arena, last) {
            v.pop();
        } else {
            break;
        }
    }
}

fn poly_deg(v: &[ExprId]) -> usize {
    v.len().saturating_sub(1)
}

fn poly_add(
    rcx: &mut RewriteCtx<'_>,
    a: &[ExprId],
    b: &[ExprId],
) -> Result<Vec<ExprId>, Interrupted> {
    let n = a.len().max(b.len());
    let z = rcx.arena.int(0i64)?;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let ca = a.get(i).copied().unwrap_or(z);
        let cb = b.get(i).copied().unwrap_or(z);
        let s = rcx.arena.add(vec![ca, cb])?;
        out.push(simplify_silent(rcx, s)?);
    }
    poly_trim(rcx.arena, &mut out);
    Ok(out)
}

fn poly_mul(
    rcx: &mut RewriteCtx<'_>,
    a: &[ExprId],
    b: &[ExprId],
) -> Result<Vec<ExprId>, Interrupted> {
    if a.is_empty() || b.is_empty() {
        return Ok(Vec::new());
    }
    let z = rcx.arena.int(0i64)?;
    let mut out = vec![z; a.len() + b.len() - 1];
    for (i, &ca) in a.iter().enumerate() {
        if is_zero_node(rcx.arena, ca) {
            continue;
        }
        for (j, &cb) in b.iter().enumerate() {
            if is_zero_node(rcx.arena, cb) {
                continue;
            }
            let prod = rcx.arena.mul(vec![ca, cb])?;
            let sum = rcx.arena.add(vec![out[i + j], prod])?;
            out[i + j] = simplify_silent(rcx, sum)?;
        }
    }
    poly_trim(rcx.arena, &mut out);
    Ok(out)
}

fn poly_divrem(
    rcx: &mut RewriteCtx<'_>,
    p: &[ExprId],
    q: &[ExprId],
) -> Result<(Vec<ExprId>, Vec<ExprId>), Interrupted> {
    let mut rem = p.to_vec();
    poly_trim(rcx.arena, &mut rem);
    let q_deg = poly_deg(q);
    let q_lead = *q.last().expect("non-empty divisor");
    if rem.len() <= q_deg {
        return Ok((Vec::new(), rem));
    }
    let z = rcx.arena.int(0i64)?;
    let mut quot = vec![z; rem.len() - q_deg];
    while rem.len() > q_deg {
        let shift = rem.len() - 1 - q_deg;
        let lead = *rem.last().expect("rem non-empty");
        let factor_raw = rcx.arena.div(lead, q_lead)?;
        let factor = simplify_silent(rcx, factor_raw)?;
        quot[shift] = factor;
        for (i, &qc) in q.iter().enumerate() {
            let sub_term = rcx.arena.mul(vec![factor, qc])?;
            let diff = rcx.arena.sub(rem[shift + i], sub_term)?;
            rem[shift + i] = simplify_silent(rcx, diff)?;
        }
        poly_trim(rcx.arena, &mut rem);
    }
    poly_trim(rcx.arena, &mut quot);
    Ok((quot, rem))
}

fn poly_to_expr(
    rcx: &mut RewriteCtx<'_>,
    poly: &[ExprId],
    var: SymbolId,
) -> Result<ExprId, Interrupted> {
    if poly.is_empty() {
        return rcx.arena.int(0i64);
    }
    let var_e = rcx.arena.sym(var)?;
    let mut terms = Vec::new();
    for (deg, &c) in poly.iter().enumerate() {
        if is_zero_node(rcx.arena, c) {
            continue;
        }
        let term = match deg {
            0 => c,
            1 => rcx.arena.mul(vec![c, var_e])?,
            d => {
                let di = rcx.arena.int(i64::try_from(d).unwrap_or(0))?;
                let xp = rcx.arena.pow(var_e, di)?;
                rcx.arena.mul(vec![c, xp])?
            }
        };
        terms.push(term);
    }
    let raw = sum_list(rcx.arena, &terms)?;
    simplify_silent(rcx, raw)
}

/// Returns a clean symbolic square root for positive constants OR symbolic squares
/// (`a^2 -> a` when `a` is known positive, otherwise `abs(a)` in Real domain).
pub(crate) fn symbolic_pos_sqrt(
    rcx: &mut RewriteCtx<'_>,
    id: ExprId,
) -> Result<Option<ExprId>, Interrupted> {
    if let Node::Pow(base, exp) = rcx.arena.get(id).clone()
        && matches!(rcx.arena.get(exp), Node::Integer(k) if k.to_i64() == Some(2))
    {
        let known_pos = const_sign(rcx.arena, base) == Some(1)
            || matches!(
                rcx.arena.get(base),
                Node::Symbol(s) if rcx.syms.assumptions(*s).is_positive()
            );
        if known_pos || rcx.ctx.domain != DomainMode::Real {
            return Ok(Some(base));
        }
        return Ok(Some(rcx.arena.apply_builtin(BuiltinFn::Abs, vec![base])?));
    }
    if const_sign(rcx.arena, id) == Some(1) {
        let s = rcx.arena.sqrt(id)?;
        return Ok(Some(simplify_silent(rcx, s)?));
    }
    Ok(None)
}

pub(crate) fn make_log_abs(
    arena: &mut Arena,
    inner: ExprId,
    domain: DomainMode,
) -> Result<ExprId, Interrupted> {
    let arg = if domain == DomainMode::Real {
        arena.apply_builtin(BuiltinFn::Abs, vec![inner])?
    } else {
        inner
    };
    arena.apply_builtin(BuiltinFn::Ln, vec![arg])
}

fn split_quotient(
    arena: &mut Arena,
    expr: ExprId,
) -> Result<Option<(ExprId, ExprId)>, Interrupted> {
    match arena.get(expr).clone() {
        Node::Pow(base, exp) => {
            if let Node::Integer(k) = arena.get(exp).clone()
                && k.is_negative()
            {
                let one = arena.int(1i64)?;
                let pos = arena.int(k.abs())?;
                let den = if k.is_neg_one() {
                    base
                } else {
                    arena.pow(base, pos)?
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
                    && let Node::Integer(k) = arena.get(e).clone()
                    && k.is_negative()
                {
                    let d = if k.is_neg_one() {
                        b
                    } else {
                        let pos = arena.int(k.abs())?;
                        arena.pow(b, pos)?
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

fn const_sign(arena: &Arena, id: ExprId) -> Option<i8> {
    match arena.get(id) {
        Node::Integer(i) => Some(match i.cmp(&Integer::zero()) {
            Ordering::Greater => 1,
            Ordering::Equal => 0,
            Ordering::Less => -1,
        }),
        Node::Rational(r) => Some(match r.cmp(&Rational::zero()) {
            Ordering::Greater => 1,
            Ordering::Equal => 0,
            Ordering::Less => -1,
        }),
        Node::Constant(Constant::Pi | Constant::E | Constant::EulerGamma | Constant::Infinity) => {
            Some(1)
        }
        Node::Constant(_) => None,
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

pub(crate) fn simplify_silent(rcx: &mut RewriteCtx<'_>, id: ExprId) -> Result<ExprId, Interrupted> {
    let mut noop = NoopSink;
    let mut tmp = RewriteCtx::new(
        rcx.arena, rcx.syms, rcx.ctx, rcx.budget, rcx.cancel, &mut noop,
    );
    simplify(&mut tmp, id, SimplifyGoal::Auto)
}

fn expand_silent(rcx: &mut RewriteCtx<'_>, id: ExprId) -> Result<ExprId, Interrupted> {
    let mut noop = NoopSink;
    let mut tmp = RewriteCtx::new(
        rcx.arena, rcx.syms, rcx.ctx, rcx.budget, rcx.cancel, &mut noop,
    );
    simplify(&mut tmp, id, SimplifyGoal::Expand)
}

fn diff_silent(rcx: &mut RewriteCtx<'_>, id: ExprId, var: SymbolId) -> Result<ExprId, Interrupted> {
    let mut noop = NoopSink;
    let mut tmp = RewriteCtx::new(
        rcx.arena, rcx.syms, rcx.ctx, rcx.budget, rcx.cancel, &mut noop,
    );
    diff(&mut tmp, id, var)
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
            let mut next = Vec::with_capacity(entries.len());
            for &e in &entries {
                next.push(subst_var_rec(arena, e, var, replacement, memo)?);
            }
            arena.matrix(rows, cols, next)?
        }
        Node::Add(xs) => {
            let mut next = Vec::with_capacity(xs.len());
            for &c in &xs {
                next.push(subst_var_rec(arena, c, var, replacement, memo)?);
            }
            arena.add(next)?
        }
        Node::Mul(xs) => {
            let mut next = Vec::with_capacity(xs.len());
            for &c in &xs {
                next.push(subst_var_rec(arena, c, var, replacement, memo)?);
            }
            arena.mul(next)?
        }
        Node::Pow(b, e) => {
            let nb = subst_var_rec(arena, b, var, replacement, memo)?;
            let ne = subst_var_rec(arena, e, var, replacement, memo)?;
            arena.pow(nb, ne)?
        }
        Node::Apply(f, args) => {
            let mut next = Vec::with_capacity(args.len());
            for &a in &args {
                next.push(subst_var_rec(arena, a, var, replacement, memo)?);
            }
            arena.intern(Node::Apply(f, next.into_boxed_slice()))?
        }
        Node::Rel(op, l, r) => {
            let nl = subst_var_rec(arena, l, var, replacement, memo)?;
            let nr = subst_var_rec(arena, r, var, replacement, memo)?;
            arena.rel(op, nl, nr)?
        }
    };
    memo.insert(id, out);
    Ok(out)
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

fn sum_list(arena: &mut Arena, items: &[ExprId]) -> Result<ExprId, Interrupted> {
    if items.is_empty() {
        arena.int(0i64)
    } else if items.len() == 1 {
        Ok(items[0])
    } else {
        arena.add(items.to_vec())
    }
}

pub(crate) fn is_zero_node(arena: &Arena, id: ExprId) -> bool {
    matches!(arena.get(id), Node::Integer(i) if i.is_zero())
}

fn is_neg_one_node(arena: &Arena, id: ExprId) -> bool {
    matches!(arena.get(id), Node::Integer(i) if i.is_neg_one())
}

fn is_neg_two_node(arena: &Arena, id: ExprId) -> bool {
    matches!(arena.get(id), Node::Integer(i) if i.to_i64() == Some(-2))
}

fn is_neg_half_node(arena: &Arena, id: ExprId) -> bool {
    matches!(arena.get(id), Node::Rational(r) if *r == Rational::from_i64_pair(-1, 2).expect("-1/2"))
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

pub(crate) fn record_int_step(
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
