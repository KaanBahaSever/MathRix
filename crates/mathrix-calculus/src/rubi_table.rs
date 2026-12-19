//! Compile-time structured Rubi Phase 2 symbolic integration rule table (`v0.5`).
//!
//! Covers:
//! - Trigonometric integer powers & reductions (`sin^n(u)`, `cos^n(u)`, `tan^n(u)`).
//! - Trigonometric mixed power products (`sin^m(u) * cos^n(u)` — odd peel & even reduction).
//! - Product-to-sum trig products (`sin(a*x)*cos(b*x)`, `sin(a*x)*sin(b*x)`, `cos(a*x)*cos(b*x)`).
//! - Inverse-trig & hyperbolic products (`x*atan(a*x)`, `x*asin(a*x)`, `x*acos(a*x)`,
//!   `x*sinh(a*x)`, `x*cosh(a*x)`, `sinh^2(u)`, `cosh^2(u)`).
//! - Quadratic radical & rational substitutions (`1/sqrt(x^2 + a^2)`, `1/sqrt(x^2 - a^2)`,
//!   `sqrt(a^2 - x^2)`, `sqrt(x^2 + a^2)`, `sqrt(x^2 - a^2)`, `1/(x^2 - a^2)`).
//!
//! Every rule is cross-checked by automated `diff(F(x), x) == f(x)` verification in unit tests.

use mathrix_ir::{BuiltinFn, ExprId, Func, Interrupted, Node, SymbolId};
use mathrix_num::Rational;
use mathrix_rules::RewriteCtx;
use mathrix_steps::StepLevel;

use crate::integrate::{
    extract_affine, is_zero_node, make_log_abs, record_int_step, simplify_silent,
    symbolic_pos_sqrt, to_poly,
};

/// High-level category for a compile-time Rubi Phase 2 rule.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum RubiCategory {
    TrigPower,
    TrigProduct,
    ProductToSum,
    InverseTrigHyperbolic,
    QuadraticRadical,
}

type RuleFn = fn(&mut RewriteCtx<'_>, ExprId, SymbolId) -> Result<Option<ExprId>, Interrupted>;

/// Single compile-time Rubi Phase 2 rule entry.
#[derive(Copy, Clone)]
pub struct RubiRule {
    pub id: &'static str,
    pub category: RubiCategory,
    pub pattern: &'static str,
    pub apply: RuleFn,
}

impl std::fmt::Debug for RubiRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RubiRule")
            .field("id", &self.id)
            .field("category", &self.category)
            .field("pattern", &self.pattern)
            .finish_non_exhaustive()
    }
}

/// Compile-time ordered Rubi Phase 2 rule table dispatched inside `integrate_rec`.
pub static RUBI_PHASE2_RULES: &[RubiRule] = &[
    RubiRule {
        id: "rubi2.trig_power_sin_cos_tan",
        category: RubiCategory::TrigPower,
        pattern: "sin(a*x+b)^n | cos(a*x+b)^n | tan(a*x+b)^n",
        apply: rule_trig_power,
    },
    RubiRule {
        id: "rubi2.trig_mixed_sin_cos",
        category: RubiCategory::TrigProduct,
        pattern: "sin(a*x+b)^m * cos(a*x+b)^n",
        apply: rule_trig_mixed_power,
    },
    RubiRule {
        id: "rubi2.trig_product_to_sum",
        category: RubiCategory::ProductToSum,
        pattern: "sin(a*x+c)*cos(b*x+d) | sin*sin | cos*cos",
        apply: rule_product_to_sum,
    },
    RubiRule {
        id: "rubi2.hyperbolic_sq_and_x_prod",
        category: RubiCategory::InverseTrigHyperbolic,
        pattern: "sinh(u)^2 | cosh(u)^2 | x*sinh(a*x) | x*cosh(a*x)",
        apply: rule_hyperbolic_products,
    },
    RubiRule {
        id: "rubi2.x_inverse_trig",
        category: RubiCategory::InverseTrigHyperbolic,
        pattern: "x*atan(a*x) | x*asin(a*x) | x*acos(a*x)",
        apply: rule_x_inverse_trig,
    },
    RubiRule {
        id: "rubi2.quadratic_radical_and_diff_sq",
        category: RubiCategory::QuadraticRadical,
        pattern: "1/sqrt(x^2±a^2) | sqrt(a^2-x^2) | sqrt(x^2±a^2) | 1/(x^2-a^2)",
        apply: rule_quadratic_radical,
    },
];

/// Runs the compile-time [`RUBI_PHASE2_RULES`] table in order against `expr`.
pub(crate) fn apply_rubi_phase2(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
) -> Result<Option<ExprId>, Interrupted> {
    for rule in RUBI_PHASE2_RULES {
        rcx.tick()?;
        if let Some(raw) = (rule.apply)(rcx, expr, var)? {
            let out = simplify_silent(rcx, raw)?;
            record_int_step(rcx, "int.rubi_ph2", StepLevel::Standard, expr, out);
            return Ok(Some(out));
        }
    }
    Ok(None)
}

// ============================================================================
// Rule 1: `sin(u)^n`, `cos(u)^n`, `tan(u)^n` exact reduction formulas
// ============================================================================

fn rule_trig_power(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
) -> Result<Option<ExprId>, Interrupted> {
    let Node::Pow(base, exp) = rcx.arena.get(expr).clone() else {
        return Ok(None);
    };
    let Node::Integer(k) = rcx.arena.get(exp).clone() else {
        return Ok(None);
    };
    let Some(n) = k.to_i64() else {
        return Ok(None);
    };
    if !(2..=12).contains(&n) {
        return Ok(None);
    }
    let Node::Apply(Func::Builtin(bf), args) = rcx.arena.get(base).clone() else {
        return Ok(None);
    };
    if args.len() != 1 {
        return Ok(None);
    }
    let u = args[0];
    let Some((a, _)) = extract_affine(rcx, u, var)? else {
        return Ok(None);
    };

    let anti_u = match bf {
        BuiltinFn::Sin => integrate_sin_pow(rcx, u, n as u32)?,
        BuiltinFn::Cos => integrate_cos_pow(rcx, u, n as u32)?,
        BuiltinFn::Tan => integrate_tan_pow(rcx, u, n as u32)?,
        _ => return Ok(None),
    };
    Ok(Some(rcx.arena.div(anti_u, a)?))
}

fn integrate_sin_pow(rcx: &mut RewriteCtx<'_>, u: ExprId, n: u32) -> Result<ExprId, Interrupted> {
    let sin_u = rcx.arena.apply_builtin(BuiltinFn::Sin, vec![u])?;
    let cos_u = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![u])?;
    let (mut cur, mut k) = if n % 2 == 0 {
        (u, 2u32)
    } else {
        (rcx.arena.neg(cos_u)?, 3u32)
    };
    while k <= n {
        let sin_km1 = if k - 1 == 1 {
            sin_u
        } else {
            let e = rcx.arena.int(i64::from(k - 1))?;
            rcx.arena.pow(sin_u, e)?
        };
        let coeff1 = rcx
            .arena
            .rat(Rational::from_i64_pair(-1, i64::from(k)).unwrap())?;
        let t1 = rcx.arena.mul(vec![coeff1, sin_km1, cos_u])?;
        let coeff2 = rcx
            .arena
            .rat(Rational::from_i64_pair(i64::from(k - 1), i64::from(k)).unwrap())?;
        let t2 = rcx.arena.mul(vec![coeff2, cur])?;
        cur = rcx.arena.add(vec![t1, t2])?;
        k += 2;
    }
    Ok(cur)
}

fn integrate_cos_pow(rcx: &mut RewriteCtx<'_>, u: ExprId, n: u32) -> Result<ExprId, Interrupted> {
    let sin_u = rcx.arena.apply_builtin(BuiltinFn::Sin, vec![u])?;
    let cos_u = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![u])?;
    let (mut cur, mut k) = if n % 2 == 0 { (u, 2u32) } else { (sin_u, 3u32) };
    while k <= n {
        let cos_km1 = if k - 1 == 1 {
            cos_u
        } else {
            let e = rcx.arena.int(i64::from(k - 1))?;
            rcx.arena.pow(cos_u, e)?
        };
        let coeff1 = rcx
            .arena
            .rat(Rational::from_i64_pair(1, i64::from(k)).unwrap())?;
        let t1 = rcx.arena.mul(vec![coeff1, cos_km1, sin_u])?;
        let coeff2 = rcx
            .arena
            .rat(Rational::from_i64_pair(i64::from(k - 1), i64::from(k)).unwrap())?;
        let t2 = rcx.arena.mul(vec![coeff2, cur])?;
        cur = rcx.arena.add(vec![t1, t2])?;
        k += 2;
    }
    Ok(cur)
}

fn integrate_tan_pow(rcx: &mut RewriteCtx<'_>, u: ExprId, n: u32) -> Result<ExprId, Interrupted> {
    let tan_u = rcx.arena.apply_builtin(BuiltinFn::Tan, vec![u])?;
    let cos_u = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![u])?;
    let (mut cur, mut k) = if n % 2 == 0 {
        (u, 2u32)
    } else {
        let ln_c = make_log_abs(rcx.arena, cos_u, rcx.ctx.domain)?;
        (rcx.arena.neg(ln_c)?, 3u32)
    };
    while k <= n {
        let tan_km1 = if k - 1 == 1 {
            tan_u
        } else {
            let e = rcx.arena.int(i64::from(k - 1))?;
            rcx.arena.pow(tan_u, e)?
        };
        let coeff = rcx
            .arena
            .rat(Rational::from_i64_pair(1, i64::from(k - 1)).unwrap())?;
        let t1 = rcx.arena.mul(vec![coeff, tan_km1])?;
        cur = rcx.arena.sub(t1, cur)?;
        k += 2;
    }
    Ok(cur)
}

// ============================================================================
// Rule 2: `sin(u)^m * cos(u)^n` (`m >= 1, n >= 1`)
// ============================================================================

fn extract_trig_power(rcx: &RewriteCtx<'_>, id: ExprId) -> Option<(BuiltinFn, ExprId, u32)> {
    match rcx.arena.get(id) {
        Node::Apply(Func::Builtin(bf @ (BuiltinFn::Sin | BuiltinFn::Cos)), args)
            if args.len() == 1 =>
        {
            Some((*bf, args[0], 1))
        }
        Node::Pow(base, exp) => {
            let Node::Integer(k) = rcx.arena.get(*exp) else {
                return None;
            };
            let n = k.to_i64()?;
            if !(1..=10).contains(&n) {
                return None;
            }
            if let Node::Apply(Func::Builtin(bf @ (BuiltinFn::Sin | BuiltinFn::Cos)), args) =
                rcx.arena.get(*base)
                && args.len() == 1
            {
                Some((*bf, args[0], n as u32))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn rule_trig_mixed_power(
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
    let Some((bf1, u1, p1)) = extract_trig_power(rcx, factors[0]) else {
        return Ok(None);
    };
    let Some((bf2, u2, p2)) = extract_trig_power(rcx, factors[1]) else {
        return Ok(None);
    };
    if u1 != u2 || bf1 == bf2 {
        return Ok(None);
    }
    let (m, n) = if bf1 == BuiltinFn::Sin {
        (p1, p2)
    } else {
        (p2, p1)
    };
    if m + n > 12 {
        return Ok(None);
    }
    let Some((a, _)) = extract_affine(rcx, u1, var)? else {
        return Ok(None);
    };
    let anti_u = integrate_sin_cos_pow(rcx, u1, m, n)?;
    Ok(Some(rcx.arena.div(anti_u, a)?))
}

fn integrate_sin_cos_pow(
    rcx: &mut RewriteCtx<'_>,
    u: ExprId,
    m: u32,
    n: u32,
) -> Result<ExprId, Interrupted> {
    let sin_u = rcx.arena.apply_builtin(BuiltinFn::Sin, vec![u])?;
    let cos_u = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![u])?;

    // Odd `m = 2k + 1`: substitute `t = cos(u)`.
    if m % 2 == 1 {
        let k = (m - 1) / 2;
        let mut terms = Vec::with_capacity((k + 1) as usize);
        for j in 0..=k {
            let binom = binom_u64(u64::from(k), u64::from(j)) as i64;
            let sign = if j % 2 == 0 { -1i64 } else { 1i64 };
            let exp_val = i64::from(n + 2 * j + 1);
            let coeff = rcx
                .arena
                .rat(Rational::from_i64_pair(sign * binom, exp_val).unwrap())?;
            let exp_node = rcx.arena.int(exp_val)?;
            let cos_p = rcx.arena.pow(cos_u, exp_node)?;
            terms.push(rcx.arena.mul(vec![coeff, cos_p])?);
        }
        return rcx.arena.add(terms);
    }

    // Odd `n = 2k + 1`: substitute `s = sin(u)`.
    if n % 2 == 1 {
        let k = (n - 1) / 2;
        let mut terms = Vec::with_capacity((k + 1) as usize);
        for j in 0..=k {
            let binom = binom_u64(u64::from(k), u64::from(j)) as i64;
            let sign = if j % 2 == 0 { 1i64 } else { -1i64 };
            let exp_val = i64::from(m + 2 * j + 1);
            let coeff = rcx
                .arena
                .rat(Rational::from_i64_pair(sign * binom, exp_val).unwrap())?;
            let exp_node = rcx.arena.int(exp_val)?;
            let sin_p = rcx.arena.pow(sin_u, exp_node)?;
            terms.push(rcx.arena.mul(vec![coeff, sin_p])?);
        }
        return rcx.arena.add(terms);
    }

    // Both `m, n` even: reduction on `m` down to `m = 0` (`∫ cos^n u du`).
    let mut cur = integrate_cos_pow(rcx, u, n)?;
    let mut k = 2u32;
    while k <= m {
        let sin_km1 = if k - 1 == 1 {
            sin_u
        } else {
            let e = rcx.arena.int(i64::from(k - 1))?;
            rcx.arena.pow(sin_u, e)?
        };
        let cos_np1 = {
            let e = rcx.arena.int(i64::from(n + 1))?;
            rcx.arena.pow(cos_u, e)?
        };
        let c1 = rcx
            .arena
            .rat(Rational::from_i64_pair(-1, i64::from(k + n)).unwrap())?;
        let t1 = rcx.arena.mul(vec![c1, sin_km1, cos_np1])?;
        let c2 = rcx
            .arena
            .rat(Rational::from_i64_pair(i64::from(k - 1), i64::from(k + n)).unwrap())?;
        let t2 = rcx.arena.mul(vec![c2, cur])?;
        cur = rcx.arena.add(vec![t1, t2])?;
        k += 2;
    }
    Ok(cur)
}

fn binom_u64(n: u64, k: u64) -> u64 {
    let k = k.min(n - k);
    let mut res = 1u64;
    for i in 0..k {
        res = res * (n - i) / (i + 1);
    }
    res
}

// ============================================================================
// Rule 3: Product-to-sum `sin(a*x+c)*cos(b*x+d)` / `sin*sin` / `cos*cos`
// ============================================================================

fn rule_product_to_sum(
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
    let Node::Apply(Func::Builtin(bf1 @ (BuiltinFn::Sin | BuiltinFn::Cos)), args1) =
        rcx.arena.get(factors[0]).clone()
    else {
        return Ok(None);
    };
    let Node::Apply(Func::Builtin(bf2 @ (BuiltinFn::Sin | BuiltinFn::Cos)), args2) =
        rcx.arena.get(factors[1]).clone()
    else {
        return Ok(None);
    };
    if args1.len() != 1 || args2.len() != 1 {
        return Ok(None);
    }
    let u = args1[0];
    let v = args2[0];
    let Some((a, _)) = extract_affine(rcx, u, var)? else {
        return Ok(None);
    };
    let Some((b, _)) = extract_affine(rcx, v, var)? else {
        return Ok(None);
    };
    let sum_ab_raw = rcx.arena.add(vec![a, b])?;
    let sum_ab = simplify_silent(rcx, sum_ab_raw)?;
    let diff_ab_raw = rcx.arena.sub(a, b)?;
    let diff_ab = simplify_silent(rcx, diff_ab_raw)?;
    if is_zero_node(rcx.arena, sum_ab) || is_zero_node(rcx.arena, diff_ab) {
        return Ok(None);
    }

    let u_plus_v = {
        let raw = rcx.arena.add(vec![u, v])?;
        simplify_silent(rcx, raw)?
    };
    let u_minus_v = {
        let raw = rcx.arena.sub(u, v)?;
        simplify_silent(rcx, raw)?
    };
    let two = rcx.arena.int(2i64)?;
    let den_plus = rcx.arena.mul(vec![two, sum_ab])?;
    let den_minus = rcx.arena.mul(vec![two, diff_ab])?;

    let out = match (bf1, bf2) {
        (BuiltinFn::Sin, BuiltinFn::Cos) => {
            let cp = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![u_plus_v])?;
            let cm = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![u_minus_v])?;
            let t1 = rcx.arena.div(cp, den_plus)?;
            let t2 = rcx.arena.div(cm, den_minus)?;
            let s = rcx.arena.add(vec![t1, t2])?;
            rcx.arena.neg(s)?
        }
        (BuiltinFn::Cos, BuiltinFn::Sin) => {
            // `cos(u)*sin(v) = (1/2)*(sin(u + v) - sin(u - v))` -> `-cos(u+v)/(2(a+b)) + cos(u-v)/(2(a-b))`
            let cp = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![u_plus_v])?;
            let cm = rcx.arena.apply_builtin(BuiltinFn::Cos, vec![u_minus_v])?;
            let t1 = rcx.arena.div(cp, den_plus)?;
            let t2 = rcx.arena.div(cm, den_minus)?;
            rcx.arena.sub(t2, t1)?
        }
        (BuiltinFn::Sin, BuiltinFn::Sin) => {
            let sm = rcx.arena.apply_builtin(BuiltinFn::Sin, vec![u_minus_v])?;
            let sp = rcx.arena.apply_builtin(BuiltinFn::Sin, vec![u_plus_v])?;
            let t1 = rcx.arena.div(sm, den_minus)?;
            let t2 = rcx.arena.div(sp, den_plus)?;
            rcx.arena.sub(t1, t2)?
        }
        (BuiltinFn::Cos, BuiltinFn::Cos) => {
            let sm = rcx.arena.apply_builtin(BuiltinFn::Sin, vec![u_minus_v])?;
            let sp = rcx.arena.apply_builtin(BuiltinFn::Sin, vec![u_plus_v])?;
            let t1 = rcx.arena.div(sm, den_minus)?;
            let t2 = rcx.arena.div(sp, den_plus)?;
            rcx.arena.add(vec![t1, t2])?
        }
        _ => return Ok(None),
    };
    Ok(Some(out))
}

// ============================================================================
// Rule 4: Hyperbolic squares & `x * sinh(a*x)` / `x * cosh(a*x)`
// ============================================================================

fn rule_hyperbolic_products(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
) -> Result<Option<ExprId>, Interrupted> {
    // 4a. `sinh(u)^2` and `cosh(u)^2`
    if let Node::Pow(base, exp) = rcx.arena.get(expr).clone()
        && matches!(rcx.arena.get(exp), Node::Integer(k) if k.to_i64() == Some(2))
        && let Node::Apply(Func::Builtin(bf @ (BuiltinFn::Sinh | BuiltinFn::Cosh)), args) =
            rcx.arena.get(base).clone()
        && args.len() == 1
        && let Some((a, _)) = extract_affine(rcx, args[0], var)?
    {
        let u = args[0];
        let two = rcx.arena.int(2i64)?;
        let two_u = rcx.arena.mul(vec![two, u])?;
        let sh2u = rcx.arena.apply_builtin(BuiltinFn::Sinh, vec![two_u])?;
        let qtr = rcx.arena.rat(Rational::from_i64_pair(1, 4).unwrap())?;
        let half = rcx.arena.rat(Rational::from_i64_pair(1, 2).unwrap())?;
        let t1 = rcx.arena.mul(vec![qtr, sh2u])?;
        let t2 = rcx.arena.mul(vec![half, u])?;
        let anti_u = if bf == BuiltinFn::Sinh {
            rcx.arena.sub(t1, t2)?
        } else {
            rcx.arena.add(vec![t1, t2])?
        };
        return Ok(Some(rcx.arena.div(anti_u, a)?));
    }

    // 4b. `x * sinh(a*x)` and `x * cosh(a*x)`
    if let Node::Mul(factors) = rcx.arena.get(expr).clone()
        && factors.len() == 2
    {
        let var_e = rcx.arena.sym(var)?;
        let other = if factors[0] == var_e {
            factors[1]
        } else if factors[1] == var_e {
            factors[0]
        } else {
            return Ok(None);
        };
        if let Node::Apply(Func::Builtin(bf @ (BuiltinFn::Sinh | BuiltinFn::Cosh)), args) =
            rcx.arena.get(other).clone()
            && args.len() == 1
            && let Some((a, b)) = extract_affine(rcx, args[0], var)?
            && is_zero_node(rcx.arena, b)
        {
            let u = args[0];
            let two = rcx.arena.int(2i64)?;
            let a2 = rcx.arena.pow(a, two)?;
            let (outer_fn, inner_fn) = if bf == BuiltinFn::Sinh {
                (BuiltinFn::Cosh, BuiltinFn::Sinh)
            } else {
                (BuiltinFn::Sinh, BuiltinFn::Cosh)
            };
            let f1 = rcx.arena.apply_builtin(outer_fn, vec![u])?;
            let f2 = rcx.arena.apply_builtin(inner_fn, vec![u])?;
            let x_f1 = rcx.arena.mul(vec![var_e, f1])?;
            let t1 = rcx.arena.div(x_f1, a)?;
            let t2 = rcx.arena.div(f2, a2)?;
            return Ok(Some(rcx.arena.sub(t1, t2)?));
        }
    }

    Ok(None)
}

// ============================================================================
// Rule 5: `x * atan(a*x)`, `x * asin(a*x)`, `x * acos(a*x)`
// ============================================================================

fn rule_x_inverse_trig(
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
    let var_e = rcx.arena.sym(var)?;
    let other = if factors[0] == var_e {
        factors[1]
    } else if factors[1] == var_e {
        factors[0]
    } else {
        return Ok(None);
    };
    let Node::Apply(
        Func::Builtin(bf @ (BuiltinFn::Atan | BuiltinFn::Asin | BuiltinFn::Acos)),
        args,
    ) = rcx.arena.get(other).clone()
    else {
        return Ok(None);
    };
    if args.len() != 1 {
        return Ok(None);
    }
    let u = args[0];
    let Some((a, b)) = extract_affine(rcx, u, var)? else {
        return Ok(None);
    };
    if !is_zero_node(rcx.arena, b) {
        return Ok(None);
    }

    let one = rcx.arena.int(1i64)?;
    let two = rcx.arena.int(2i64)?;
    let four = rcx.arena.int(4i64)?;
    let a2 = rcx.arena.pow(a, two)?;
    let u2 = rcx.arena.pow(u, two)?;

    match bf {
        BuiltinFn::Atan => {
            // `((a^2 x^2 + 1) / (2 a^2)) * atan(a*x) - x / (2 a)`
            let num = rcx.arena.add(vec![u2, one])?;
            let den1 = rcx.arena.mul(vec![two, a2])?;
            let coeff = rcx.arena.div(num, den1)?;
            let t1 = rcx.arena.mul(vec![coeff, other])?;
            let den2 = rcx.arena.mul(vec![two, a])?;
            let t2 = rcx.arena.div(var_e, den2)?;
            Ok(Some(rcx.arena.sub(t1, t2)?))
        }
        BuiltinFn::Asin | BuiltinFn::Acos => {
            // `((2 u^2 - 1) / (4 a^2)) * f(u) ± (x / (4 a)) * sqrt(1 - u^2)`
            let two_u2 = rcx.arena.mul(vec![two, u2])?;
            let num = rcx.arena.sub(two_u2, one)?;
            let den1 = rcx.arena.mul(vec![four, a2])?;
            let coeff = rcx.arena.div(num, den1)?;
            let t1 = rcx.arena.mul(vec![coeff, other])?;

            let rad = rcx.arena.sub(one, u2)?;
            let root = rcx.arena.sqrt(rad)?;
            let den2 = rcx.arena.mul(vec![four, a])?;
            let x_over_4a = rcx.arena.div(var_e, den2)?;
            let t2 = rcx.arena.mul(vec![x_over_4a, root])?;

            let out = if bf == BuiltinFn::Asin {
                rcx.arena.add(vec![t1, t2])?
            } else {
                rcx.arena.sub(t1, t2)?
            };
            Ok(Some(out))
        }
        _ => Ok(None),
    }
}

// ============================================================================
// Rule 6: Quadratic radical & difference-of-squares substitutions
// ============================================================================

fn rule_quadratic_radical(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
) -> Result<Option<ExprId>, Interrupted> {
    let Node::Pow(base, exp) = rcx.arena.get(expr).clone() else {
        return Ok(None);
    };
    let Some(poly) = to_poly(rcx, base, var)? else {
        return Ok(None);
    };
    if poly.len() != 3 || !is_zero_node(rcx.arena, poly[1]) {
        return Ok(None);
    }
    let c = poly[0];
    let d = poly[2];
    let var_e = rcx.arena.sym(var)?;
    let two = rcx.arena.int(2i64)?;

    let is_neg_half = matches!(
        rcx.arena.get(exp),
        Node::Rational(r) if *r == Rational::from_i64_pair(-1, 2).unwrap()
    );
    let is_pos_half = matches!(
        rcx.arena.get(exp),
        Node::Rational(r) if *r == Rational::from_i64_pair(1, 2).unwrap()
    );
    let is_neg_one = matches!(rcx.arena.get(exp), Node::Integer(i) if i.is_neg_one());

    // 6a. `1 / sqrt(d*x^2 + c)` (`d > 0`, `c` positive or negative)
    if is_neg_half {
        if let Some(sr_d) = symbolic_pos_sqrt(rcx, d)? {
            let x_srd = rcx.arena.mul(vec![var_e, sr_d])?;
            let root = rcx.arena.sqrt(base)?;
            let arg = rcx.arena.add(vec![x_srd, root])?;
            let ln_arg = make_log_abs(rcx.arena, arg, rcx.ctx.domain)?;
            return Ok(Some(rcx.arena.div(ln_arg, sr_d)?));
        }
        return Ok(None);
    }

    // 6b. `sqrt(c - d*x^2)` or `sqrt(d*x^2 ± c)`
    if is_pos_half {
        // Case `sqrt(c - d*x^2)`: `c > 0`, `d < 0` (so `-d > 0`).
        let neg_d = {
            let r = rcx.arena.neg(d)?;
            simplify_silent(rcx, r)?
        };
        if let (Some(sr_c), Some(sr_nd)) =
            (symbolic_pos_sqrt(rcx, c)?, symbolic_pos_sqrt(rcx, neg_d)?)
        {
            // `(x/2) * sqrt(base) + (c / (2 * sr_nd)) * asin(x * sr_nd / sr_c)`
            let half_x = rcx.arena.div(var_e, two)?;
            let t1 = rcx.arena.mul(vec![half_x, expr])?;
            let two_sr = rcx.arena.mul(vec![two, sr_nd])?;
            let coeff = rcx.arena.div(c, two_sr)?;
            let x_sr = rcx.arena.mul(vec![var_e, sr_nd])?;
            let arg = rcx.arena.div(x_sr, sr_c)?;
            let arg_s = simplify_silent(rcx, arg)?;
            let asin_e = rcx.arena.apply_builtin(BuiltinFn::Asin, vec![arg_s])?;
            let t2 = rcx.arena.mul(vec![coeff, asin_e])?;
            return Ok(Some(rcx.arena.add(vec![t1, t2])?));
        }

        // Case `sqrt(d*x^2 + c)` (`d > 0`, any non-zero `c`):
        // `(x/2) * sqrt(base) + (c / (2 * sr_d)) * ln|x * sr_d + sqrt(base)|`
        if let Some(sr_d) = symbolic_pos_sqrt(rcx, d)? {
            let half_x = rcx.arena.div(var_e, two)?;
            let t1 = rcx.arena.mul(vec![half_x, expr])?;
            let two_sr = rcx.arena.mul(vec![two, sr_d])?;
            let coeff = rcx.arena.div(c, two_sr)?;
            let x_sr = rcx.arena.mul(vec![var_e, sr_d])?;
            let arg = rcx.arena.add(vec![x_sr, expr])?;
            let ln_arg = make_log_abs(rcx.arena, arg, rcx.ctx.domain)?;
            let t2 = rcx.arena.mul(vec![coeff, ln_arg])?;
            return Ok(Some(rcx.arena.add(vec![t1, t2])?));
        }
    }

    // 6c. `1 / (d*x^2 - c_pos)` (including symbolic `1 / (x^2 - a^2)`)
    if is_neg_one {
        let neg_c = {
            let r = rcx.arena.neg(c)?;
            simplify_silent(rcx, r)?
        };
        if let (Some(sr_d), Some(sr_nc)) =
            (symbolic_pos_sqrt(rcx, d)?, symbolic_pos_sqrt(rcx, neg_c)?)
        {
            // `(1 / (2 * sr_nc * sr_d)) * (ln|sr_d*x - sr_nc| - ln|sr_d*x + sr_nc|)`
            let denom = rcx.arena.mul(vec![two, sr_nc, sr_d])?;
            let x_srd = rcx.arena.mul(vec![var_e, sr_d])?;
            let f_minus = rcx.arena.sub(x_srd, sr_nc)?;
            let f_plus = rcx.arena.add(vec![x_srd, sr_nc])?;
            let l1 = make_log_abs(rcx.arena, f_minus, rcx.ctx.domain)?;
            let l2 = make_log_abs(rcx.arena, f_plus, rcx.ctx.domain)?;
            let diff_l = rcx.arena.sub(l1, l2)?;
            return Ok(Some(rcx.arena.div(diff_l, denom)?));
        }
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use mathrix_ir::{Arena, Budget, CancelToken, EvalContext, SymbolTable, lower};
    use mathrix_num::{Ball, Precision, Rational};
    use mathrix_rules::RewriteCtx;
    use mathrix_simplify::eval_ball;
    use mathrix_steps::NoopSink;
    use mathrix_syntax::{ParseConfig, parse};
    use rustc_hash::FxHashMap;

    use crate::{RUBI_PHASE2_RULES, diff, integrate};

    #[test]
    fn rubi_phase2_table_all_rules_verify_by_differentiation() {
        assert!(RUBI_PHASE2_RULES.len() >= 6);
        let cases: &[(&str, i64, i64)] = &[
            ("sin(x)^3", 2, 5),
            ("cos(x)^4", 3, 5),
            ("tan(x)^3", 2, 5),
            ("sin(x)^3 * cos(x)^2", 1, 2),
            ("sin(x)^2 * cos(x)^2", 3, 7),
            ("sin(2*x) * cos(3*x)", 2, 5),
            ("sin(3*x) * sin(5*x)", 2, 5),
            ("cos(2*x) * cos(4*x)", 2, 5),
            ("x * atan(x)", 1, 2),
            ("x * asin(x)", 1, 3),
            ("x * acos(x)", 1, 3),
            ("sinh(x)^2", 1, 2),
            ("cosh(x)^2", 1, 2),
            ("x * sinh(2*x)", 1, 2),
            ("x * cosh(2*x)", 1, 2),
            ("1 / sqrt(x^2 + 4)", 3, 2),
            ("1 / sqrt(x^2 - 1)", 5, 2),
            ("sqrt(9 - x^2)", 3, 2),
            ("sqrt(x^2 + 4)", 3, 2),
            ("sqrt(x^2 - 1)", 5, 2),
            ("1 / (x^2 - 9)", 5, 2),
        ];

        let prec = Precision::clamped(192);
        for &(src, xn, xd) in cases {
            let mut arena = Arena::default();
            let mut syms = SymbolTable::new();
            let ctx = EvalContext::default();
            let parsed = parse(src, &ParseConfig::default());
            assert!(!parsed.ast.has_errors(), "parse failed for `{src}`");
            let f_id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
            let x_sym = syms.intern("x");
            let budget = Budget::default();
            let cancel = CancelToken::new();
            let mut sink = NoopSink;

            let anti = {
                let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
                integrate(&mut rcx, f_id, x_sym)
                    .unwrap()
                    .unwrap_or_else(|| panic!("Rubi Phase 2 failed to integrate `{src}`"))
            };
            let d_anti = {
                let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
                diff(&mut rcx, anti, x_sym).unwrap()
            };

            let xq = Rational::from_i64_pair(xn, xd).unwrap();
            let mut env = FxHashMap::default();
            env.insert(x_sym, Ball::from_rational(&xq, prec));
            let orig = eval_ball(&arena, f_id, &env, prec)
                .unwrap_or_else(|| panic!("ball eval orig failed for `{src}`"));
            let deriv = eval_ball(&arena, d_anti, &env, prec)
                .unwrap_or_else(|| panic!("ball eval diff(F) failed for `{src}`"));
            let diff_b = orig.sub(&deriv, prec).abs();
            let tol =
                Ball::from_rational(&Rational::from_i64_pair(1, 1_000_000_000).unwrap(), prec);
            assert!(
                diff_b.contains_zero() || diff_b.sub(&tol, prec).is_strictly_negative(),
                "diff(integrate(`{src}`)) != `{src}` at x={xq}: orig={orig:?}, deriv={deriv:?}"
            );
        }
    }

    #[test]
    fn adversarial_rubi_negative_branch_and_negative_symbolic_parameter() {
        let prec = Precision::clamped(192);
        let tol = Ball::from_rational(&Rational::from_i64_pair(1, 1_000_000_000).unwrap(), prec);

        // 1. Negative branch `x = -5/2 < -1` for `1/sqrt(x^2 - 1)` and `sqrt(x^2 - 1)` MUST evaluate
        // cleanly in Real domain (via `ln|x + sqrt(x^2 - 1)|`) and differentiate back to f(x)!
        for src in ["1 / sqrt(x^2 - 1)", "sqrt(x^2 - 1)"] {
            let mut arena = Arena::default();
            let mut syms = SymbolTable::new();
            let ctx = EvalContext::default();
            let parsed = parse(src, &ParseConfig::default());
            let f_id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
            let x_sym = syms.intern("x");
            let budget = Budget::default();
            let cancel = CancelToken::new();
            let mut sink = NoopSink;

            let anti = {
                let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
                integrate(&mut rcx, f_id, x_sym).unwrap().unwrap()
            };
            let d_anti = {
                let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
                diff(&mut rcx, anti, x_sym).unwrap()
            };

            let xq = Rational::from_i64_pair(-5, 2).unwrap();
            let mut env = FxHashMap::default();
            env.insert(x_sym, Ball::from_rational(&xq, prec));
            let anti_val = eval_ball(&arena, anti, &env, prec)
                .unwrap_or_else(|| panic!("antiderivative of `{src}` undefined at x=-5/2!"));
            assert!(anti_val.is_finite());
            let orig = eval_ball(&arena, f_id, &env, prec).unwrap();
            let deriv = eval_ball(&arena, d_anti, &env, prec).unwrap();
            let diff_b = orig.sub(&deriv, prec).abs();
            assert!(
                diff_b.contains_zero() || diff_b.sub(&tol, prec).is_strictly_negative(),
                "diff(integrate(`{src}`)) != `{src}` at x=-5/2: orig={orig:?}, deriv={deriv:?}"
            );
        }

        // 2. Symbolic parameter `a = -3` (NEGATIVE!) in `sqrt(a^2 - x^2)` MUST differentiate back!
        {
            let mut arena = Arena::default();
            let mut syms = SymbolTable::new();
            let ctx = EvalContext::default();
            let parsed = parse("sqrt(a^2 - x^2)", &ParseConfig::default());
            let f_id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
            let x_sym = syms.intern("x");
            let a_sym = syms.intern("a");
            let budget = Budget::default();
            let cancel = CancelToken::new();
            let mut sink = NoopSink;

            let anti = {
                let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
                integrate(&mut rcx, f_id, x_sym).unwrap().unwrap()
            };
            let d_anti = {
                let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
                diff(&mut rcx, anti, x_sym).unwrap()
            };

            let mut env = FxHashMap::default();
            env.insert(a_sym, Ball::from_rational(&Rational::from(-3i64), prec));
            env.insert(
                x_sym,
                Ball::from_rational(&Rational::from_i64_pair(3, 2).unwrap(), prec),
            );
            let orig = eval_ball(&arena, f_id, &env, prec).unwrap();
            let deriv = eval_ball(&arena, d_anti, &env, prec).unwrap();
            let diff_b = orig.sub(&deriv, prec).abs();
            assert!(
                diff_b.contains_zero() || diff_b.sub(&tol, prec).is_strictly_negative(),
                "diff(integrate(sqrt(a^2-x^2))) failed for a=-3: orig={orig:?}, deriv={deriv:?}"
            );
        }
    }
}
