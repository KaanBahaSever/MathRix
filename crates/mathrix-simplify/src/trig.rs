use mathrix_ir::{BuiltinFn, Constant, ExprId, Func, Interrupted, Node};
use mathrix_num::{Integer, Rational};
use mathrix_rules::{Rewrite, RewriteCtx, Rule};
use mathrix_steps::{RuleId, StepLevel};

use crate::helpers::as_rational;

/// Evaluates exact trigonometric values for special angles (multiples of `π/12`, `π/10`, `π/8`,
/// `π/6`, `π/4`, `π/3`, `π/2`, `π` — covering `0°, 15°, 30°, 45°, 60°, 75°, 90°, ...`).
///
/// Emits `RuleId("trig.exact_value")`.
pub(crate) struct ExactTrigRule;

impl Rule for ExactTrigRule {
    fn id(&self) -> RuleId {
        RuleId("trig.exact_value")
    }

    fn level(&self) -> StepLevel {
        StepLevel::Standard
    }

    fn apply(&self, cx: &mut RewriteCtx<'_>, e: ExprId) -> Result<Option<Rewrite>, Interrupted> {
        let Node::Apply(Func::Builtin(bf), args) = cx.arena.get(e).clone() else {
            return Ok(None);
        };
        if args.len() != 1 {
            return Ok(None);
        }

        // Exact special values for inverse trig and hyperbolic functions (`atan`, `asin`, `acos`,
        // `sinh`, `cosh`, `tanh`).
        if matches!(
            bf,
            BuiltinFn::Asin
                | BuiltinFn::Acos
                | BuiltinFn::Atan
                | BuiltinFn::Sinh
                | BuiltinFn::Cosh
                | BuiltinFn::Tanh
        ) {
            if let Some(after) = eval_inverse_or_hyperbolic_exact(cx, bf, args[0])? {
                return Ok(Some(Rewrite::simple(after, "trig.exact_value")));
            }
            return Ok(None);
        }

        if !bf.is_forward_trig() {
            return Ok(None);
        }

        let Some(pi_coeff) = extract_rational_multiple_of_pi(cx.arena, args[0]) else {
            return Ok(None);
        };

        // Reduce `pi_coeff` modulo 2 into [0, 2) using exact floor division.
        let two = Integer::from(2i64);
        let num = pi_coeff.numer();
        let den = pi_coeff.denom();
        let period_num = &two * &den;
        let Ok((_, rem)) = num.divrem_floor(&period_num) else {
            return Ok(None);
        };
        let Ok(reduced) = Rational::new(rem, den) else {
            return Ok(None);
        };

        // Convert to multiples of π/12 if exact (denominator divides 12).
        let twelve = Integer::from(12i64);
        let d = reduced.denom();
        if !(&twelve % &d).is_zero() {
            return Ok(None);
        }
        let scale = &twelve / &d;
        let k_int = reduced.numer() * scale;
        let Some(k) = k_int.to_i64() else {
            return Ok(None);
        };
        // k in 0..24 represents angle k * π / 12 = k * 15°.
        let val = match bf {
            BuiltinFn::Sin => eval_sin_twelfths(cx, k)?,
            BuiltinFn::Cos => eval_sin_twelfths(cx, (k + 6) % 24)?,
            BuiltinFn::Tan => eval_tan_twelfths(cx, k)?,
            BuiltinFn::Cot => eval_tan_twelfths(cx, (6 - k).rem_euclid(12))?,
            _ => None,
        };

        Ok(val.map(|after| Rewrite::simple(after, "trig.exact_value")))
    }
}

/// Checks if `expr` is `0` or `q * pi` for an exact rational `q`.
fn extract_rational_multiple_of_pi(arena: &mathrix_ir::Arena, expr: ExprId) -> Option<Rational> {
    match arena.get(expr) {
        Node::Integer(i) if i.is_zero() => Some(Rational::zero()),
        Node::Constant(Constant::Pi) => Some(Rational::one()),
        Node::Mul(factors) => {
            let mut coeff = Rational::one();
            let mut pi_count = 0u32;
            for &f in factors {
                if let Some(q) = as_rational(arena, f) {
                    coeff = coeff * q;
                } else if matches!(arena.get(f), Node::Constant(Constant::Pi)) {
                    pi_count += 1;
                } else {
                    return None;
                }
            }
            if pi_count == 1 { Some(coeff) } else { None }
        }
        _ => None,
    }
}

fn sqrt_int(arena: &mut mathrix_ir::Arena, n: i64) -> Result<ExprId, Interrupted> {
    let id = arena.int(n)?;
    arena.sqrt(id)
}

/// Exact `sin(k * π / 12)` for `k ∈ [0, 24)`.
fn eval_sin_twelfths(cx: &mut RewriteCtx<'_>, k: i64) -> Result<Option<ExprId>, Interrupted> {
    let k = k.rem_euclid(24);
    let neg = k >= 12;
    let k_mod = k % 12; // 0..12
    let k_quad = if k_mod <= 6 { k_mod } else { 12 - k_mod }; // 0..=6

    let pos = match k_quad {
        0 => cx.arena.int(0i64)?,
        // sin(15°) = (√6 - √2) / 4
        1 => {
            let s6 = sqrt_int(cx.arena, 6)?;
            let s2 = sqrt_int(cx.arena, 2)?;
            let diff = cx.arena.sub(s6, s2)?;
            let quarter = cx.arena.rat(Rational::from_i64_pair(1, 4).expect("1/4"))?;
            cx.arena.mul(vec![quarter, diff])?
        }
        // sin(30°) = 1/2
        2 => cx.arena.rat(Rational::from_i64_pair(1, 2).expect("1/2"))?,
        // sin(45°) = √2 / 2
        3 => {
            let s2 = sqrt_int(cx.arena, 2)?;
            let half = cx.arena.rat(Rational::from_i64_pair(1, 2).expect("1/2"))?;
            cx.arena.mul(vec![half, s2])?
        }
        // sin(60°) = √3 / 2
        4 => {
            let s3 = sqrt_int(cx.arena, 3)?;
            let half = cx.arena.rat(Rational::from_i64_pair(1, 2).expect("1/2"))?;
            cx.arena.mul(vec![half, s3])?
        }
        // sin(75°) = (√6 + √2) / 4
        5 => {
            let s6 = sqrt_int(cx.arena, 6)?;
            let s2 = sqrt_int(cx.arena, 2)?;
            let sum = cx.arena.add(vec![s6, s2])?;
            let quarter = cx.arena.rat(Rational::from_i64_pair(1, 4).expect("1/4"))?;
            cx.arena.mul(vec![quarter, sum])?
        }
        // sin(90°) = 1
        6 => cx.arena.int(1i64)?,
        _ => return Ok(None),
    };

    if neg && k_quad != 0 {
        let neg_one = cx.arena.int(-1i64)?;
        Ok(Some(cx.arena.mul(vec![neg_one, pos])?))
    } else {
        Ok(Some(pos))
    }
}

/// Exact `tan(k * π / 12)` for `k ∈ [0, 24)`.
fn eval_tan_twelfths(cx: &mut RewriteCtx<'_>, k: i64) -> Result<Option<ExprId>, Interrupted> {
    let k = k.rem_euclid(12); // tan has period π (12 * π/12)
    if k == 6 {
        return Ok(Some(cx.arena.constant(Constant::Undefined)?));
    }
    let neg = k > 6;
    let k_quad = if neg { 12 - k } else { k }; // 0..6

    let pos = match k_quad {
        0 => cx.arena.int(0i64)?,
        // tan(15°) = 2 - √3
        1 => {
            let two = cx.arena.int(2i64)?;
            let s3 = sqrt_int(cx.arena, 3)?;
            cx.arena.sub(two, s3)?
        }
        // tan(30°) = √3 / 3
        2 => {
            let s3 = sqrt_int(cx.arena, 3)?;
            let third = cx.arena.rat(Rational::from_i64_pair(1, 3).expect("1/3"))?;
            cx.arena.mul(vec![third, s3])?
        }
        // tan(45°) = 1
        3 => cx.arena.int(1i64)?,
        // tan(60°) = √3
        4 => sqrt_int(cx.arena, 3)?,
        // tan(75°) = 2 + √3
        5 => {
            let two = cx.arena.int(2i64)?;
            let s3 = sqrt_int(cx.arena, 3)?;
            cx.arena.add(vec![two, s3])?
        }
        _ => return Ok(None),
    };

    if neg && k_quad != 0 {
        let neg_one = cx.arena.int(-1i64)?;
        Ok(Some(cx.arena.mul(vec![neg_one, pos])?))
    } else {
        Ok(Some(pos))
    }
}

/// Evaluates exact standard values of `asin`, `acos`, `atan`, `sinh`, `cosh`, and `tanh`.
fn eval_inverse_or_hyperbolic_exact(
    cx: &mut RewriteCtx<'_>,
    bf: BuiltinFn,
    arg: ExprId,
) -> Result<Option<ExprId>, Interrupted> {
    let rat = as_rational(cx.arena, arg);
    let pi_frac =
        |arena: &mut mathrix_ir::Arena, num: i64, den: i64| -> Result<ExprId, Interrupted> {
            let pi = arena.constant(Constant::Pi)?;
            if num == 1 && den == 1 {
                return Ok(pi);
            }
            let q = arena.rat(Rational::from_i64_pair(num, den).expect("valid"))?;
            arena.mul(vec![q, pi])
        };
    match bf {
        BuiltinFn::Sinh | BuiltinFn::Tanh => {
            if rat.as_ref().is_some_and(Rational::is_zero) {
                return Ok(Some(cx.arena.int(0i64)?));
            }
            Ok(None)
        }
        BuiltinFn::Cosh => {
            if rat.as_ref().is_some_and(Rational::is_zero) {
                return Ok(Some(cx.arena.int(1i64)?));
            }
            Ok(None)
        }
        BuiltinFn::Atan => {
            if let Some(q) = rat {
                if q.is_zero() {
                    return Ok(Some(cx.arena.int(0i64)?));
                }
                if q.is_one() {
                    return Ok(Some(pi_frac(cx.arena, 1, 4)?));
                }
                if q == Rational::from(-1i64) {
                    return Ok(Some(pi_frac(cx.arena, -1, 4)?));
                }
            }
            Ok(None)
        }
        BuiltinFn::Asin => {
            if let Some(q) = rat {
                if cx.ctx.domain == mathrix_ir::DomainMode::Real && q.abs() > Rational::one() {
                    return Ok(Some(cx.arena.constant(Constant::Undefined)?));
                }
                if q.is_zero() {
                    return Ok(Some(cx.arena.int(0i64)?));
                }
                if q.is_one() {
                    return Ok(Some(pi_frac(cx.arena, 1, 2)?));
                }
                if q == Rational::from(-1i64) {
                    return Ok(Some(pi_frac(cx.arena, -1, 2)?));
                }
                if q == Rational::from_i64_pair(1, 2).expect("1/2") {
                    return Ok(Some(pi_frac(cx.arena, 1, 6)?));
                }
                if q == Rational::from_i64_pair(-1, 2).expect("-1/2") {
                    return Ok(Some(pi_frac(cx.arena, -1, 6)?));
                }
            }
            Ok(None)
        }
        BuiltinFn::Acos => {
            if let Some(q) = rat {
                if cx.ctx.domain == mathrix_ir::DomainMode::Real && q.abs() > Rational::one() {
                    return Ok(Some(cx.arena.constant(Constant::Undefined)?));
                }
                if q.is_one() {
                    return Ok(Some(cx.arena.int(0i64)?));
                }
                if q.is_zero() {
                    return Ok(Some(pi_frac(cx.arena, 1, 2)?));
                }
                if q == Rational::from(-1i64) {
                    return Ok(Some(pi_frac(cx.arena, 1, 1)?));
                }
                if q == Rational::from_i64_pair(1, 2).expect("1/2") {
                    return Ok(Some(pi_frac(cx.arena, 1, 3)?));
                }
                if q == Rational::from_i64_pair(-1, 2).expect("-1/2") {
                    return Ok(Some(pi_frac(cx.arena, 2, 3)?));
                }
            }
            Ok(None)
        }
        _ => Ok(None),
    }
}
