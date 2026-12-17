#![forbid(unsafe_code)]

//! Symbolic simplification engine for MathRix (ADR-0003, ADR-0004, ADR-0005).
//!
//! Provides:
//! - [`SimplifyGoal::Auto`]: Cohen's minimal Automatically Simplified Form (ASF): exact numeric
//!   folding, like-term/like-base combination, `x^0 = 1` (recording `x != 0`), canonical
//!   `Arena::cmp` ordering, exact special-angle trig tables, square/power radical extraction,
//!   and 64 Mbit power-folding size guard (`2^(2^30)` stays symbolic with a [`SizeEstimate`]).
//! - [`SimplifyGoal::Expand`]: polynomial distribution and binomial expansion under budget.
//! - [`SimplifyGoal::Radicals`]: square/power extraction, rationalization, and nested square-root
//!   denesting (`sqrt(3 + 2*sqrt(2)) → 1 + sqrt(2)`).
//! - [`eval_ball`]: rigorous arbitrary-precision ball evaluation of constant `CoreIR` expressions
//!   (zero platform `libm`).
//! - [`detect_huge_power`]: pre-evaluation size estimator for unmaterialized huge powers.

mod algebra;
mod helpers;
mod radicals;
mod trig;

use std::collections::HashMap;
use std::hash::BuildHasher;

use mathrix_ir::{
    Arena, BuiltinFn, Constant, DomainMode, ExprId, Func, Interrupted, Node, SymbolId,
};
use mathrix_num::{
    Ball, Integer, Precision, Rational, SizeEstimate, estimate_pow_decimal, pow_result_bits,
};
use mathrix_rules::{RewriteCtx, Rule, fixpoint};
use rustc_hash::FxHashMap;

use crate::algebra::{
    BinomialExpandRule, BuiltinEvalRule, DistributeRule, SimplifyAddRule, SimplifyMulRule,
    SimplifyPowRule,
};
pub use crate::helpers::MAX_FOLD_POW_BITS;
use crate::radicals::{DenestSqrtRule, ExtractRadicalRule, RationalizeRule};
use crate::trig::ExactTrigRule;

/// Simplification goal selected by the caller or derived from an explicit call (`expand(...)`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum SimplifyGoal {
    /// Minimal Automatically Simplified Form (ASF): numeric folding, like terms/bases,
    /// special-angle trig, canonical ordering, and clean radical extraction.
    #[default]
    Auto,
    /// ASF plus algebraic distribution and integer binomial expansion.
    Expand,
    /// ASF plus full radical extraction, rationalization, and nested square-root denesting.
    Radicals,
}

/// Simplifies `e` according to `goal`, recording pedagogical steps into `cx.sink`.
///
/// Explicit wrapper calls at the root (`expand(inner)` or `simplify(inner)`) are unwrapped and
/// dispatched automatically.
pub fn simplify(
    cx: &mut RewriteCtx<'_>,
    mut e: ExprId,
    mut goal: SimplifyGoal,
) -> Result<ExprId, Interrupted> {
    // Unwrap top-level `expand(...)` or `simplify(...)` directives.
    if let Node::Apply(Func::Builtin(BuiltinFn::Expand), args) = cx.arena.get(e).clone()
        && args.len() == 1
    {
        e = args[0];
        goal = SimplifyGoal::Expand;
    } else if let Node::Apply(Func::Builtin(BuiltinFn::Simplify), args) = cx.arena.get(e).clone()
        && args.len() == 1
    {
        e = args[0];
    }

    let add_r = SimplifyAddRule;
    let mul_r = SimplifyMulRule;
    let pow_r = SimplifyPowRule;
    let trig_r = ExactTrigRule;
    let extract_r = ExtractRadicalRule;
    let rat_r = RationalizeRule;
    let denest_r = DenestSqrtRule;
    let builtin_r = BuiltinEvalRule;
    let dist_r = DistributeRule;
    let binom_r = BinomialExpandRule;

    match goal {
        SimplifyGoal::Auto => {
            let rules: &[&dyn Rule] = &[
                &pow_r, &mul_r, &add_r, &trig_r, &extract_r, &rat_r, &denest_r, &builtin_r,
            ];
            fixpoint(cx, e, rules, 64)
        }
        SimplifyGoal::Expand => {
            let rules: &[&dyn Rule] = &[
                &binom_r, &dist_r, &pow_r, &mul_r, &add_r, &trig_r, &extract_r, &rat_r, &denest_r,
                &builtin_r,
            ];
            fixpoint(cx, e, rules, 128)
        }
        SimplifyGoal::Radicals => {
            let rules: &[&dyn Rule] = &[
                &denest_r, &extract_r, &rat_r, &pow_r, &mul_r, &add_r, &trig_r, &builtin_r,
            ];
            fixpoint(cx, e, rules, 64)
        }
    }
}

/// Checks if `id` is an unmaterialized integer power `base ^ exp` exceeding [`MAX_FOLD_POW_BITS`]
/// (e.g. `2^(2^30)` or `2^(-(2^30))`), returning a guaranteed [`SizeEstimate`] without allocating
/// the giant integer.
pub fn detect_huge_power(arena: &Arena, id: ExprId) -> Option<SizeEstimate> {
    let Node::Pow(base, exp) = arena.get(id) else {
        return None;
    };
    let Node::Integer(b) = arena.get(*base) else {
        return None;
    };
    let Node::Integer(e) = arena.get(*exp) else {
        return None;
    };
    let bits = pow_result_bits(b, e);
    let oversized = match bits {
        None => true,
        Some(n) => n > MAX_FOLD_POW_BITS,
    };
    if !oversized {
        return None;
    }
    estimate_pow_decimal(b, e, 10)
}

/// Evaluates a `CoreIR` expression to a rigorous [`Ball`] at binary precision `prec` in
/// [`DomainMode::Real`], substituting any symbols from `env` (empty map for constant expressions).
///
/// For domain-sensitive evaluation (e.g. refusing real-branch `(-8)^(1/3) = -2` when
/// [`DomainMode::Complex`] is active), use [`eval_ball_in_domain`].
pub fn eval_ball<S: BuildHasher>(
    arena: &Arena,
    id: ExprId,
    env: &HashMap<SymbolId, Ball, S>,
    prec: Precision,
) -> Option<Ball> {
    eval_ball_in_domain(arena, id, env, prec, DomainMode::Real)
}

/// Evaluates a `CoreIR` expression to a rigorous real [`Ball`] at binary precision `prec` under
/// `domain`, substituting any symbols from `env` (empty map for constant expressions).
///
/// In [`DomainMode::Complex`], negative-base non-integer rational powers (such as `(-1)^(1/3)` or
/// `(-8)^(1/3)`) return `None` because the principal complex branch is non-real and cannot be
/// honestly represented by a real-valued [`Ball`].
///
/// Never calls platform `libm`.
pub fn eval_ball_in_domain<S: BuildHasher>(
    arena: &Arena,
    id: ExprId,
    env: &HashMap<SymbolId, Ball, S>,
    prec: Precision,
    domain: DomainMode,
) -> Option<Ball> {
    match arena.get(id) {
        Node::Integer(i) => Some(Ball::from_integer(i, prec)),
        Node::Rational(r) => Some(Ball::from_rational(r, prec)),
        Node::Symbol(s) => env.get(s).cloned(),
        Node::Constant(c) => match c {
            Constant::Pi => Some(Ball::pi(prec)),
            Constant::E => Some(Ball::e(prec)),
            Constant::EulerGamma
            | Constant::I
            | Constant::Infinity
            | Constant::Undefined
            | Constant::True
            | Constant::False => None,
        },
        Node::Add(terms) => {
            let mut acc = eval_ball_in_domain(arena, terms[0], env, prec, domain)?;
            for &t in &terms[1..] {
                let v = eval_ball_in_domain(arena, t, env, prec, domain)?;
                acc = acc.add(&v, prec);
            }
            Some(acc)
        }
        Node::Mul(factors) => {
            let mut acc = eval_ball_in_domain(arena, factors[0], env, prec, domain)?;
            for &f in &factors[1..] {
                let v = eval_ball_in_domain(arena, f, env, prec, domain)?;
                acc = acc.mul(&v, prec);
            }
            Some(acc)
        }
        Node::Pow(base, exp) => {
            // Fast exact paths: integer exponent or 1/2 exponent (`sqrt`).
            if let Node::Integer(k) = arena.get(*exp) {
                if let Some(ki) = k.to_i64() {
                    let b = eval_ball_in_domain(arena, *base, env, prec, domain)?;
                    return b.pow_i64(ki, prec);
                }
                return None;
            }
            if helpers::is_half(arena, *exp) {
                let b = eval_ball_in_domain(arena, *base, env, prec, domain)?;
                return b.sqrt(prec);
            }
            // Exact odd-denominator rational exponent `b^(p/q)` handles negative real bases ONLY
            // in `DomainMode::Real` (in `Complex`, the principal branch `e^(i*pi*p/q)` is non-real).
            if let Some(r) = extract_exact_rational(arena, *exp)
                && !helpers::has_even_denom(&r)
            {
                let b = eval_ball_in_domain(arena, *base, env, prec, domain)?;
                if b.is_exact_zero() {
                    return if r.is_positive() {
                        Some(Ball::zero())
                    } else {
                        None
                    };
                }
                let e = Ball::from_rational(&r, prec);
                if b.is_strictly_positive() {
                    let ln_b = b.ln(prec)?;
                    return Some(e.mul(&ln_b, prec).exp(prec));
                }
                if b.is_strictly_negative() {
                    if domain == DomainMode::Complex {
                        return None;
                    }
                    let ln_nb = b.neg().ln(prec)?;
                    let mag = e.mul(&ln_nb, prec).exp(prec);
                    let odd_numer = !(&r.numer() % &Integer::from(2i64)).is_zero();
                    return Some(if odd_numer { mag.neg() } else { mag });
                }
                return None;
            }
            // General positive real power: `0^(pos) = 0`, otherwise `b^e = exp(e * ln(b))`.
            let b = eval_ball_in_domain(arena, *base, env, prec, domain)?;
            let e = eval_ball_in_domain(arena, *exp, env, prec, domain)?;
            if b.is_exact_zero() {
                return if e.is_strictly_positive() {
                    Some(Ball::zero())
                } else {
                    None
                };
            }
            let ln_b = b.ln(prec)?;
            let prod = e.mul(&ln_b, prec);
            Some(prod.exp(prec))
        }
        Node::Apply(Func::Builtin(bf), args) => match (bf, args.as_ref()) {
            (BuiltinFn::Abs, [x]) => Some(eval_ball_in_domain(arena, *x, env, prec, domain)?.abs()),
            (BuiltinFn::Sin, [x]) => {
                Some(eval_ball_in_domain(arena, *x, env, prec, domain)?.sin(prec))
            }
            (BuiltinFn::Cos, [x]) => {
                Some(eval_ball_in_domain(arena, *x, env, prec, domain)?.cos(prec))
            }
            (BuiltinFn::Tan, [x]) => eval_ball_in_domain(arena, *x, env, prec, domain)?.tan(prec),
            (BuiltinFn::Cot, [x]) => eval_ball_in_domain(arena, *x, env, prec, domain)?.cot(prec),
            (BuiltinFn::Asin, [x]) => eval_ball_in_domain(arena, *x, env, prec, domain)?.asin(prec),
            (BuiltinFn::Acos, [x]) => eval_ball_in_domain(arena, *x, env, prec, domain)?.acos(prec),
            (BuiltinFn::Atan, [x]) => {
                Some(eval_ball_in_domain(arena, *x, env, prec, domain)?.atan(prec))
            }
            (BuiltinFn::Sinh, [x]) => {
                Some(eval_ball_in_domain(arena, *x, env, prec, domain)?.sinh(prec))
            }
            (BuiltinFn::Cosh, [x]) => {
                Some(eval_ball_in_domain(arena, *x, env, prec, domain)?.cosh(prec))
            }
            (BuiltinFn::Tanh, [x]) => eval_ball_in_domain(arena, *x, env, prec, domain)?.tanh(prec),
            (BuiltinFn::Exp, [x]) => {
                Some(eval_ball_in_domain(arena, *x, env, prec, domain)?.exp(prec))
            }
            (BuiltinFn::Ln, [x]) => eval_ball_in_domain(arena, *x, env, prec, domain)?.ln(prec),
            (BuiltinFn::Log10, [x]) => {
                eval_ball_in_domain(arena, *x, env, prec, domain)?.log10(prec)
            }
            (BuiltinFn::LogBase, [b, x]) => {
                let vb = eval_ball_in_domain(arena, *b, env, prec, domain)?;
                let vx = eval_ball_in_domain(arena, *x, env, prec, domain)?;
                let ln_b = vb.ln(prec)?;
                let ln_x = vx.ln(prec)?;
                ln_x.div(&ln_b, prec)
            }
            (BuiltinFn::Factorial, [x]) => {
                if let Node::Integer(n) = arena.get(*x)
                    && !n.is_negative()
                    && let Some(nv) = n.to_u32()
                    && nv <= 10_000
                {
                    let mut acc = Integer::one();
                    for i in 2..=nv {
                        acc = acc * Integer::from(i);
                    }
                    return Some(Ball::from_integer(&acc, prec));
                }
                None
            }
            (BuiltinFn::Comb, [n_id, k_id]) => {
                if let (Node::Integer(n), Node::Integer(k)) = (arena.get(*n_id), arena.get(*k_id))
                    && let Ok(Some(val)) = algebra::eval_exact_comb(n, k, None)
                {
                    return Some(Ball::from_integer(&val, prec));
                }
                None
            }
            (BuiltinFn::Perm, [n_id, k_id]) => {
                if let (Node::Integer(n), Node::Integer(k)) = (arena.get(*n_id), arena.get(*k_id))
                    && let Ok(Some(val)) = algebra::eval_exact_perm(n, k, None)
                {
                    return Some(Ball::from_integer(&val, prec));
                }
                None
            }
            _ => None,
        },
        Node::Apply(Func::User(_), _) | Node::Rel(_, _, _) | Node::Matrix { .. } | Node::Str(_) => {
            None
        }
    }
}

/// Extracts an exact [`Rational`] from either a simplified `Node::Rational` or a raw lowered
/// rational fraction `q^(-1)` / `p * q^(-1)` (e.g. `1/3` or `2/3` before simplification).
fn extract_exact_rational(arena: &Arena, id: ExprId) -> Option<Rational> {
    match arena.get(id) {
        Node::Rational(r) => Some(r.clone()),
        Node::Pow(q_node, neg_exp) if matches!(arena.get(*neg_exp), Node::Integer(k) if k.is_neg_one()) =>
        {
            let Node::Integer(q) = arena.get(*q_node) else {
                return None;
            };
            if q.is_zero() {
                return None;
            }
            Rational::new(Integer::one(), q.clone()).ok()
        }
        Node::Mul(factors) => {
            let mut acc = Rational::one();
            for &f in factors {
                match arena.get(f) {
                    Node::Integer(k) => acc = acc * Rational::from_integer(k.clone()),
                    Node::Rational(r) => acc = acc * r.clone(),
                    Node::Pow(q_node, neg_exp) if matches!(arena.get(*neg_exp), Node::Integer(k) if k.is_neg_one()) =>
                    {
                        let Node::Integer(q) = arena.get(*q_node) else {
                            return None;
                        };
                        if q.is_zero() {
                            return None;
                        }
                        acc = acc * Rational::new(Integer::one(), q.clone()).ok()?;
                    }
                    _ => return None,
                }
            }
            Some(acc)
        }
        _ => None,
    }
}

/// Evaluates a constant `CoreIR` expression to `sig_digits` guaranteed significant decimal digits
/// in [`DomainMode::Real`] by doubling ball precision up to `p_max = 64 * sig_digits + 256` bits.
///
/// For domain-aware evaluation (e.g. refusing real-branch odd roots of negatives in
/// [`DomainMode::Complex`]), use [`eval_guaranteed_decimal_in_domain`].
pub fn eval_guaranteed_decimal(
    arena: &Arena,
    id: ExprId,
    sig_digits: u32,
) -> Option<(String, String)> {
    eval_guaranteed_decimal_in_domain(arena, id, sig_digits, DomainMode::Real)
}

/// Evaluates a constant `CoreIR` expression to `sig_digits` guaranteed significant decimal digits
/// under `domain` by doubling ball precision up to `p_max = 64 * sig_digits + 256` bits (ADR-0004).
///
/// Returns `Some((canonical_decimal_string, error_bound_string))` when certified, or `None` if
/// non-constant, undefined, non-real in `Complex` mode, or precision ceiling `p_max` was reached
/// without deciding rounding.
pub fn eval_guaranteed_decimal_in_domain(
    arena: &Arena,
    id: ExprId,
    sig_digits: u32,
    domain: DomainMode,
) -> Option<(String, String)> {
    let sig_digits = sig_digits.clamp(1, 2000);
    let p_max = Precision::max_for_digits(sig_digits);
    let mut prec = Precision::clamped((sig_digits.saturating_mul(4)).saturating_add(64));
    let empty_env = FxHashMap::default();

    loop {
        let ball = eval_ball_in_domain(arena, id, &empty_env, prec, domain)?;
        if let Some(dec) = ball.to_decimal(sig_digits) {
            let err_exp = dec.exp10.saturating_sub(i64::from(sig_digits));
            let err_bound = if ball.radius().is_zero() {
                "0".to_owned()
            } else {
                format!("1e{err_exp}")
            };
            return Some((dec.to_canonical_string(), err_bound));
        }
        if prec.0 >= p_max.0 {
            return None;
        }
        prec = prec.doubled_capped(p_max);
    }
}

/// Convenience helper for substituting exact rational values into a `CoreIR` expression.
pub fn substitute_symbols<S: BuildHasher>(
    arena: &mut Arena,
    id: ExprId,
    map: &HashMap<SymbolId, ExprId, S>,
) -> Result<ExprId, Interrupted> {
    let mut memo: FxHashMap<ExprId, ExprId> = FxHashMap::default();
    subst_rec(arena, id, map, &mut memo)
}

fn subst_rec<S: BuildHasher>(
    arena: &mut Arena,
    id: ExprId,
    map: &HashMap<SymbolId, ExprId, S>,
    memo: &mut FxHashMap<ExprId, ExprId>,
) -> Result<ExprId, Interrupted> {
    if let Some(&v) = memo.get(&id) {
        return Ok(v);
    }
    let out = match arena.get(id).clone() {
        Node::Symbol(s) => map.get(&s).copied().unwrap_or(id),
        Node::Integer(_) | Node::Rational(_) | Node::Constant(_) | Node::Str(_) => id,
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut next = Vec::with_capacity(entries.len());
            for &e in &entries {
                next.push(subst_rec(arena, e, map, memo)?);
            }
            arena.matrix(rows, cols, next)?
        }
        Node::Add(xs) => {
            let mut next = Vec::with_capacity(xs.len());
            for &c in &xs {
                next.push(subst_rec(arena, c, map, memo)?);
            }
            arena.add(next)?
        }
        Node::Mul(xs) => {
            let mut next = Vec::with_capacity(xs.len());
            for &c in &xs {
                next.push(subst_rec(arena, c, map, memo)?);
            }
            arena.mul(next)?
        }
        Node::Pow(b, e) => {
            let nb = subst_rec(arena, b, map, memo)?;
            let ne = subst_rec(arena, e, map, memo)?;
            arena.pow(nb, ne)?
        }
        Node::Apply(f, args) => {
            let mut next = Vec::with_capacity(args.len());
            for &a in &args {
                next.push(subst_rec(arena, a, map, memo)?);
            }
            arena.intern(Node::Apply(f, next.into_boxed_slice()))?
        }
        Node::Rel(op, l, r) => {
            let nl = subst_rec(arena, l, map, memo)?;
            let nr = subst_rec(arena, r, map, memo)?;
            arena.rel(op, nl, nr)?
        }
    };
    memo.insert(id, out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use mathrix_ir::{
        AngleMode, Arena, Budget, CancelToken, DisplayOptions, EvalContext, SymbolTable, lower,
        to_display,
    };
    use mathrix_steps::{NoopSink, TraceSink};
    use mathrix_syntax::{NumberFormat, ParseConfig, parse, print_code, print_unicode};
    use proptest::prelude::*;

    use super::*;

    fn run_simplify(src: &str, goal: SimplifyGoal, angle: AngleMode) -> (String, String, usize) {
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext {
            angle,
            ..EvalContext::default()
        };
        let parsed = parse(src, &ParseConfig::default());
        assert!(
            !parsed.ast.has_errors(),
            "parse failed: {:?}",
            parsed.diagnostics
        );
        let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = TraceSink::default();
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        let res = simplify(&mut rcx, id, goal).unwrap();
        let d = to_display(&arena, &syms, res, &DisplayOptions::default());
        (
            print_code(&d),
            print_unicode(&d, &NumberFormat::default()),
            sink.steps.len(),
        )
    }

    #[test]
    fn golden_sqrt8_plus_2_exact_and_20_digits() {
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext::default();
        let parsed = parse("sqrt(8) + 2", &ParseConfig::default());
        let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = TraceSink::default();
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        let res = simplify(&mut rcx, id, SimplifyGoal::Auto).unwrap();

        let d = to_display(&arena, &syms, res, &DisplayOptions::default());
        assert_eq!(print_code(&d), "2 + 2*sqrt(2)");
        assert_eq!(print_unicode(&d, &NumberFormat::default()), "2 + 2√2");
        assert!(!sink.steps.is_empty());

        let (dec, _err) = eval_guaranteed_decimal(&arena, res, 20).unwrap();
        assert_eq!(dec, "4.8284271247461900976");
    }

    #[test]
    fn golden_nested_radical_denest() {
        let (code, uni, steps) = run_simplify(
            "sqrt(3 + 2*sqrt(2))",
            SimplifyGoal::Radicals,
            AngleMode::Radian,
        );
        assert_eq!(code, "1 + sqrt(2)");
        assert_eq!(uni, "1 + √2");
        assert!(steps >= 1);
    }

    #[test]
    fn golden_special_trig_values_rad_and_deg() {
        assert_eq!(
            run_simplify("sin(30°)", SimplifyGoal::Auto, AngleMode::Radian).0,
            "1/2"
        );
        assert_eq!(
            run_simplify("sin(30°)", SimplifyGoal::Auto, AngleMode::Degree).0,
            "1/2"
        );
        assert_eq!(
            run_simplify("sin(30)", SimplifyGoal::Auto, AngleMode::Degree).0,
            "1/2"
        );
        assert_eq!(
            run_simplify("cos(60°)", SimplifyGoal::Auto, AngleMode::Radian).0,
            "1/2"
        );
        assert_eq!(
            run_simplify("sin(45°)", SimplifyGoal::Auto, AngleMode::Radian).0,
            "sqrt(2)/2"
        );
        assert_eq!(
            run_simplify("tan(45°)", SimplifyGoal::Auto, AngleMode::Radian).0,
            "1"
        );
        assert_eq!(
            run_simplify("sin(pi/6)", SimplifyGoal::Auto, AngleMode::Radian).0,
            "1/2"
        );
    }

    #[test]
    fn golden_expand_binomial_and_polynomial_order() {
        let (code, uni, steps) = run_simplify("(x + 1)^2", SimplifyGoal::Expand, AngleMode::Radian);
        assert_eq!(code, "x^2 + 2*x + 1");
        assert_eq!(uni, "x² + 2x + 1");
        assert!(steps >= 1);

        let (code2, _, _) =
            run_simplify("expand((x + 1)^2)", SimplifyGoal::Auto, AngleMode::Radian);
        assert_eq!(code2, "x^2 + 2*x + 1");
    }

    #[test]
    fn golden_huge_power_2_pow_2_pow_30_does_not_oom() {
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext::default();
        let parsed = parse("2^(2^30)", &ParseConfig::default());
        let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = NoopSink;
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        let res = simplify(&mut rcx, id, SimplifyGoal::Auto).unwrap();

        let est = detect_huge_power(&arena, res).expect("2^(2^30) must trigger SizeEstimate");
        assert_eq!(est.digits, 323_228_497);
        assert!(est.leading.starts_with("4.1971"), "got {}", est.leading);
        assert!(!est.is_reciprocal);
    }

    #[test]
    fn pow_zero_records_nonzero_assumption_and_0_pow_0_is_undefined() {
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext::default();
        let budget = Budget::default();
        let cancel = CancelToken::new();

        let p_x0 = parse("x^0", &ParseConfig::default());
        let id_x0 = lower(&p_x0.ast, &mut arena, &mut syms, &ctx).unwrap();
        let mut sink = TraceSink::default();
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        let r_x0 = simplify(&mut rcx, id_x0, SimplifyGoal::Auto).unwrap();
        assert!(!rcx.assumptions().is_empty());
        assert_eq!(
            print_code(&to_display(&arena, &syms, r_x0, &DisplayOptions::default())),
            "1"
        );

        assert_eq!(
            run_simplify("0^0", SimplifyGoal::Auto, AngleMode::Radian).0,
            "undefined"
        );
    }

    #[test]
    fn rationalizing_and_like_terms() {
        assert_eq!(
            run_simplify("1/sqrt(2)", SimplifyGoal::Radicals, AngleMode::Radian).0,
            "sqrt(2)/2"
        );
        assert_eq!(
            run_simplify("x + x + 3*x", SimplifyGoal::Auto, AngleMode::Radian).0,
            "5*x"
        );
        assert_eq!(
            run_simplify("x^2 * x^3", SimplifyGoal::Auto, AngleMode::Radian).0,
            "x^5"
        );
        assert_eq!(
            run_simplify("cbrt(-8)", SimplifyGoal::Auto, AngleMode::Radian).0,
            "-2"
        );
    }

    proptest! {
        /// Simplification must be idempotent and preserve numerical value at random rational points.
        #[test]
        fn prop_simplify_idempotent_and_value_preserving(
            a in -8i64..=8,
            b in -8i64..=8,
            c in 1i64..=6,
            x_num in -5i64..=5,
            x_den in 1i64..=4,
        ) {
            let src = format!("({a}*x + {b})^2 + {c}*x + {a}*x - {b}");
            let mut syms = SymbolTable::new();
            let mut arena = Arena::default();
            let ctx = EvalContext::default();
            let parsed = parse(&src, &ParseConfig::default());
            let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();

            let budget = Budget::default();
            let cancel = CancelToken::new();
            let mut sink = NoopSink;

            let s1 = {
                let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
                simplify(&mut rcx, id, SimplifyGoal::Expand).unwrap()
            };
            let s2 = {
                let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
                simplify(&mut rcx, s1, SimplifyGoal::Expand).unwrap()
            };
            // Idempotence
            prop_assert_eq!(s1, s2);

            // Value preservation via overlapping balls
            let prec = Precision::DEFAULT;
            let x_val = mathrix_num::Rational::from_i64_pair(x_num, x_den).unwrap();
            let mut env = FxHashMap::default();
            if let Some(xsym) = syms.get("x") {
                env.insert(xsym, Ball::from_rational(&x_val, prec));
            }
            let b_orig = eval_ball(&arena, id, &env, prec).unwrap();
            let b_simp = eval_ball(&arena, s1, &env, prec).unwrap();
            prop_assert!(b_orig.overlaps(&b_simp));
        }
    }

    fn run_simplify_domain(
        src: &str,
        goal: SimplifyGoal,
        angle: AngleMode,
        domain: mathrix_ir::DomainMode,
    ) -> String {
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext {
            angle,
            domain,
            ..EvalContext::default()
        };
        let parsed = parse(src, &ParseConfig::default());
        assert!(!parsed.ast.has_errors(), "parse error on `{src}`");
        let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = NoopSink;
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        let res = simplify(&mut rcx, id, goal).unwrap();
        print_code(&to_display(&arena, &syms, res, &DisplayOptions::default()))
    }

    #[test]
    fn adversarial_undefined_and_indeterminate_forms() {
        let r = mathrix_ir::DomainMode::Real;
        for expr in [
            "0 * (1/0)",
            "0 * undefined",
            "0 * inf",
            "inf - inf",
            "inf / inf",
            "1^inf",
            "inf^0",
            "0^0",
            "0^(-1)",
            "1/0",
            "tan(pi/2)",
            "ln(0)",
            "ln(-1)",
            "log(0)",
            "log(-5)",
        ] {
            assert_eq!(
                run_simplify_domain(expr, SimplifyGoal::Auto, AngleMode::Radian, r),
                "undefined",
                "expected `undefined` for `{expr}`"
            );
        }
    }

    #[test]
    fn adversarial_domain_radicals_and_power_soundness() {
        let real = mathrix_ir::DomainMode::Real;
        let complex = mathrix_ir::DomainMode::Complex;

        // `sqrt(x^2)` and `(x^2)^(1/2)` MUST be `abs(x)` in Real mode, NEVER `x`!
        assert_eq!(
            run_simplify_domain("sqrt(x^2)", SimplifyGoal::Auto, AngleMode::Radian, real),
            "abs(x)"
        );
        assert_eq!(
            run_simplify_domain("(x^2)^(1/2)", SimplifyGoal::Auto, AngleMode::Radian, real),
            "abs(x)"
        );
        // In Complex mode, `sqrt(x^2)` MUST NOT wrongly become `abs(x)`.
        assert_ne!(
            run_simplify_domain("sqrt(x^2)", SimplifyGoal::Auto, AngleMode::Radian, complex),
            "abs(x)"
        );
        // `(sqrt(x))^2` MUST NOT silently drop `x >= 0` in Real mode.
        assert_ne!(
            run_simplify_domain("(sqrt(x))^2", SimplifyGoal::Auto, AngleMode::Radian, real),
            "x"
        );
        // `(x^a)^b` MUST NOT combine for non-integer `b`.
        assert_eq!(
            run_simplify_domain("(x^a)^b", SimplifyGoal::Auto, AngleMode::Radian, real),
            "(x^a)^b"
        );

        // Numeric roots in Real vs Complex.
        assert_eq!(
            run_simplify_domain("sqrt((-3)^2)", SimplifyGoal::Auto, AngleMode::Radian, real),
            "3"
        );
        assert_eq!(
            run_simplify_domain("cbrt(-8)", SimplifyGoal::Auto, AngleMode::Radian, real),
            "-2"
        );
        assert_eq!(
            run_simplify_domain("(-8)^(1/3)", SimplifyGoal::Auto, AngleMode::Radian, real),
            "-2"
        );
        assert_ne!(
            run_simplify_domain("(-8)^(1/3)", SimplifyGoal::Auto, AngleMode::Radian, complex),
            "-2"
        );
        assert_eq!(
            run_simplify_domain("sqrt(-4)", SimplifyGoal::Auto, AngleMode::Radian, real),
            "undefined"
        );
        // `sqrt(-1)*sqrt(-1)` MUST NOT become `1` in either mode!
        assert_eq!(
            run_simplify_domain(
                "sqrt(-1) * sqrt(-1)",
                SimplifyGoal::Auto,
                AngleMode::Radian,
                real
            ),
            "undefined"
        );
        assert_eq!(
            run_simplify_domain(
                "sqrt(-1) * sqrt(-1)",
                SimplifyGoal::Auto,
                AngleMode::Radian,
                complex
            ),
            "-1"
        );
    }

    #[test]
    fn adversarial_radical_denesting_sign_and_conjugate_rationalization() {
        let real = mathrix_ir::DomainMode::Real;

        // `sqrt(3 - 2*sqrt(2))` MUST be `sqrt(2) - 1` (positive!), NEVER `1 - sqrt(2)`!
        let denest_neg = run_simplify_domain(
            "sqrt(3 - 2*sqrt(2))",
            SimplifyGoal::Radicals,
            AngleMode::Radian,
            real,
        );
        assert_eq!(denest_neg, "-1 + sqrt(2)");
        // Verify positive sign numerically via guaranteed decimal!
        {
            let mut syms = SymbolTable::new();
            let mut arena = Arena::default();
            let id = lower(
                &parse(&denest_neg, &ParseConfig::default()).ast,
                &mut arena,
                &mut syms,
                &EvalContext::default(),
            )
            .unwrap();
            let (dec, _) = eval_guaranteed_decimal(&arena, id, 10).unwrap();
            assert!(dec.starts_with("0.41421356"), "got {dec}");
        }

        assert_eq!(
            run_simplify_domain(
                "sqrt(5 + 2*sqrt(6))",
                SimplifyGoal::Radicals,
                AngleMode::Radian,
                real
            ),
            "sqrt(2) + sqrt(3)"
        );
        assert_eq!(
            run_simplify_domain(
                "sqrt(5 - 2*sqrt(6))",
                SimplifyGoal::Radicals,
                AngleMode::Radian,
                real
            ),
            "sqrt(3) - sqrt(2)"
        );
        assert_eq!(
            run_simplify_domain(
                "sqrt(12) + sqrt(27)",
                SimplifyGoal::Auto,
                AngleMode::Radian,
                real
            ),
            "5*sqrt(3)"
        );
        assert_eq!(
            run_simplify_domain(
                "1 / (sqrt(2) - 1)",
                SimplifyGoal::Auto,
                AngleMode::Radian,
                real
            ),
            "1 + sqrt(2)"
        );
        assert_eq!(
            run_simplify_domain(
                "1 / (sqrt(3) - sqrt(2))",
                SimplifyGoal::Auto,
                AngleMode::Radian,
                real
            ),
            "sqrt(2) + sqrt(3)"
        );
        assert_eq!(
            run_simplify_domain("1 / sqrt(2)", SimplifyGoal::Auto, AngleMode::Radian, real),
            "sqrt(2)/2"
        );
    }

    #[test]
    fn adversarial_trig_log_and_expand_identities() {
        let real = mathrix_ir::DomainMode::Real;
        let auto_cases = [
            ("sin(0)", AngleMode::Radian, "0"),
            ("cos(0)", AngleMode::Radian, "1"),
            ("tan(0)", AngleMode::Radian, "0"),
            ("sin(pi)", AngleMode::Radian, "0"),
            ("cos(pi)", AngleMode::Radian, "-1"),
            ("sin(30°)", AngleMode::Radian, "1/2"),
            ("cos(60°)", AngleMode::Radian, "1/2"),
            ("tan(45°)", AngleMode::Radian, "1"),
            ("sin(30° + 60°)", AngleMode::Radian, "1"),
            ("sin(30° + 60°)", AngleMode::Degree, "1"),
            ("ln(1)", AngleMode::Radian, "0"),
            ("ln(e)", AngleMode::Radian, "1"),
            ("ln(e^3)", AngleMode::Radian, "3"),
            ("log(1)", AngleMode::Radian, "0"),
            ("log(10)", AngleMode::Radian, "1"),
            ("log(100)", AngleMode::Radian, "2"),
            ("log(1/100)", AngleMode::Radian, "-2"),
            ("log(2, 8)", AngleMode::Radian, "3"),
            ("exp(0)", AngleMode::Radian, "1"),
            ("-2^2", AngleMode::Radian, "-4"),
            ("(-2)^2", AngleMode::Radian, "4"),
            ("2^3^2", AngleMode::Radian, "512"),
            ("2^-3", AngleMode::Radian, "1/8"),
        ];
        for (src, angle, expected) in auto_cases {
            assert_eq!(
                run_simplify_domain(src, SimplifyGoal::Auto, angle, real),
                expected,
                "identity mismatch for `{src}` ({angle:?})"
            );
        }

        // Expand checks + `(x + 1)^1000` budget/non-OOM guard.
        assert_eq!(
            run_simplify_domain(
                "(x - 1) * (x + 1)",
                SimplifyGoal::Expand,
                AngleMode::Radian,
                real
            ),
            "x^2 - 1"
        );
        assert_eq!(
            run_simplify_domain("(2*x + 3)^2", SimplifyGoal::Expand, AngleMode::Radian, real),
            "4*x^2 + 12*x + 9"
        );
        assert_eq!(
            run_simplify_domain("(x + y)^3", SimplifyGoal::Expand, AngleMode::Radian, real),
            "x^3 + y^3 + 3*y*x^2 + 3*x*y^2"
        );
        // Huge binomial exponent stays unexpanded instantaneously (no hang / no OOM).
        assert_eq!(
            run_simplify_domain(
                "(x + 1)^1000",
                SimplifyGoal::Expand,
                AngleMode::Radian,
                real
            ),
            "(x + 1)^1000"
        );
    }

    #[test]
    fn audit_regressions_simplify_soundness_matrix() {
        let real = mathrix_ir::DomainMode::Real;
        let complex = mathrix_ir::DomainMode::Complex;

        // #5a: In Complex mode, `exp(z)` and `z^2` are NOT non-negative (`sqrt(exp(i*pi)^2) != exp(i*pi)`).
        assert_ne!(
            run_simplify_domain(
                "sqrt(exp(i*pi)^2)",
                SimplifyGoal::Radicals,
                AngleMode::Radian,
                complex
            ),
            "exp(pi*i)"
        );
        // #5b: In Real mode, `sqrt(x)*sqrt(x)` and `sqrt(-x^2-1)*sqrt(-x^2-1)` MUST NOT drop domain guard!
        assert_ne!(
            run_simplify_domain(
                "sqrt(x) * sqrt(x)",
                SimplifyGoal::Auto,
                AngleMode::Radian,
                real
            ),
            "x"
        );
        assert_ne!(
            run_simplify_domain(
                "sqrt(-x^2 - 1) * sqrt(-x^2 - 1)",
                SimplifyGoal::Auto,
                AngleMode::Radian,
                real
            ),
            "-1 - x^2"
        );
        // Positive constant radicands still combine cleanly in Real mode.
        assert_eq!(
            run_simplify_domain(
                "sqrt(2) * sqrt(2)",
                SimplifyGoal::Auto,
                AngleMode::Radian,
                real
            ),
            "2"
        );

        // #6a: Exact `i^k` reduction modulo 4 and Complex `sqrt(-n)` simplification!
        assert_eq!(
            run_simplify_domain("i^2", SimplifyGoal::Auto, AngleMode::Radian, complex),
            "-1"
        );
        assert_eq!(
            run_simplify_domain("i^3", SimplifyGoal::Auto, AngleMode::Radian, complex),
            "-i"
        );
        assert_eq!(
            run_simplify_domain("i^4", SimplifyGoal::Auto, AngleMode::Radian, complex),
            "1"
        );
        assert_eq!(
            run_simplify_domain("i^(-1)", SimplifyGoal::Auto, AngleMode::Radian, complex),
            "-i"
        );
        assert_eq!(
            run_simplify_domain(
                "sqrt(-1)",
                SimplifyGoal::Radicals,
                AngleMode::Radian,
                complex
            ),
            "i"
        );
        assert_eq!(
            run_simplify_domain(
                "sqrt(-4)",
                SimplifyGoal::Radicals,
                AngleMode::Radian,
                complex
            ),
            "2*i"
        );
        assert_eq!(
            run_simplify_domain(
                "sqrt(-8)",
                SimplifyGoal::Radicals,
                AngleMode::Radian,
                complex
            ),
            "2*i*sqrt(2)"
        );

        // #14a: Domain assumptions recorded on `0*(1/x)`, `(x-1)^2/(x-1)`, and `(1/x)^(-1)`.
        for (src, expected_out) in [
            ("0 * (1/x)", "0"),
            ("(x - 1)^2 / (x - 1)", "x - 1"),
            ("(1/x)^(-1)", "x"),
        ] {
            let mut syms = SymbolTable::new();
            let mut arena = Arena::default();
            let ctx = EvalContext::default();
            let id = lower(
                &parse(src, &ParseConfig::default()).ast,
                &mut arena,
                &mut syms,
                &ctx,
            )
            .unwrap();
            let budget = Budget::default();
            let cancel = CancelToken::new();
            let mut sink = NoopSink;
            let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
            let out = simplify(&mut rcx, id, SimplifyGoal::Auto).unwrap();
            let code = print_code(&to_display(
                rcx.arena,
                rcx.syms,
                out,
                &DisplayOptions::default(),
            ));
            assert_eq!(code, expected_out, "for `{src}`");
            assert!(
                rcx.assumptions()
                    .iter()
                    .any(|a| matches!(a, mathrix_steps::Assume::NonZero(_))),
                "expected Assume::NonZero for `{src}`, got {:?}",
                rcx.assumptions()
            );
        }

        // #14b: `eval_ball` handles `0^(pos)` and negative odd-denominator powers like `(-pi)^(1/3)`.
        {
            let mut syms = SymbolTable::new();
            let mut arena = Arena::default();
            let ctx = EvalContext::default();
            let empty = FxHashMap::default();
            let prec = Precision::clamped(128);

            let z_third = lower(
                &parse("0^(1/3)", &ParseConfig::default()).ast,
                &mut arena,
                &mut syms,
                &ctx,
            )
            .unwrap();
            let b_z = eval_ball(&arena, z_third, &empty, prec).expect("0^(1/3) evaluates");
            assert!(b_z.is_exact_zero());

            let z_pi = lower(
                &parse("0^pi", &ParseConfig::default()).ast,
                &mut arena,
                &mut syms,
                &ctx,
            )
            .unwrap();
            let b_zp = eval_ball(&arena, z_pi, &empty, prec).expect("0^pi evaluates");
            assert!(b_zp.is_exact_zero());

            let neg_pi_cbrt = lower(
                &parse("(-pi)^(1/3)", &ParseConfig::default()).ast,
                &mut arena,
                &mut syms,
                &ctx,
            )
            .unwrap();
            let b_np = eval_ball(&arena, neg_pi_cbrt, &empty, prec).expect("(-pi)^(1/3) evaluates");
            assert!(b_np.is_strictly_negative());
            let dec = b_np.to_decimal(6).unwrap().to_canonical_string();
            assert!(dec.starts_with("-1.46459"), "got {dec}");
        }

        // Opus 5.5 verification #1: Nested mixed degree lowering in `AngleMode::Degree` & `Radian`!
        assert_eq!(
            run_simplify_domain(
                "sin(2*(30° + 15))",
                SimplifyGoal::Auto,
                AngleMode::Degree,
                real
            ),
            "1"
        );
        assert_eq!(
            run_simplify_domain(
                "sin((30° + 60)/2)",
                SimplifyGoal::Auto,
                AngleMode::Degree,
                real
            ),
            "sqrt(2)/2"
        );
        assert_eq!(
            run_simplify_domain("sin(30° + 15)", SimplifyGoal::Auto, AngleMode::Degree, real),
            "sqrt(2)/2"
        );
        assert_eq!(
            run_simplify_domain("sin(30°)", SimplifyGoal::Auto, AngleMode::Degree, real),
            "1/2"
        );
        assert_eq!(
            run_simplify_domain("sin(cos(60°))", SimplifyGoal::Auto, AngleMode::Degree, real),
            "sin(pi/360)"
        );
        assert_eq!(
            run_simplify_domain("sin(30°)", SimplifyGoal::Auto, AngleMode::Radian, real),
            "1/2"
        );
        assert_eq!(
            run_simplify_domain(
                "sin(2*(30° + pi/12))",
                SimplifyGoal::Auto,
                AngleMode::Radian,
                real
            ),
            "1"
        );

        // Opus 5.5 verification #2: `eval_ball_in_domain` & `eval_guaranteed_decimal_in_domain`
        // refuse real-branch negative odd roots in `DomainMode::Complex`!
        {
            let mut syms = SymbolTable::new();
            let mut arena = Arena::default();
            let empty = FxHashMap::default();
            let prec = Precision::clamped(128);
            for (src, expected_real) in [("(-1)^(1/3)", "-1"), ("(-8)^(1/3)", "-2")] {
                let id = lower(
                    &parse(src, &ParseConfig::default()).ast,
                    &mut arena,
                    &mut syms,
                    &EvalContext::default(),
                )
                .unwrap();
                let real_b = eval_ball_in_domain(&arena, id, &empty, prec, DomainMode::Real)
                    .expect("real branch evaluates");
                assert!(real_b.is_strictly_negative());
                let (dec_r, _) =
                    eval_guaranteed_decimal_in_domain(&arena, id, 10, DomainMode::Real)
                        .expect("real decimal certifies");
                assert!(dec_r.starts_with(expected_real), "got {dec_r}");
                assert!(
                    eval_ball_in_domain(&arena, id, &empty, prec, DomainMode::Complex).is_none(),
                    "`{src}` must return None in Complex eval_ball_in_domain"
                );
                assert!(
                    eval_guaranteed_decimal_in_domain(&arena, id, 10, DomainMode::Complex)
                        .is_none(),
                    "`{src}` must return None in Complex eval_guaranteed_decimal_in_domain"
                );
            }
        }

        // Opus 5.5 verification #3: `0 * expr -> 0` and `expr - expr -> 0` record domain assumptions!
        for (src, expect_positive, expect_nonneg, expect_nonzero) in [
            ("0 * ln(x)", true, false, false),
            ("ln(x) - ln(x)", true, false, false),
            ("0 * log(x)", true, false, false),
            ("0 * tan(x)", false, false, true),
            ("tan(x) - tan(x)", false, false, true),
            ("0 * sqrt(x)", false, true, false),
            ("sqrt(x) - sqrt(x)", false, true, false),
            ("x^(1/4) - x^(1/4)", false, true, false),
            ("0 * x^0", false, false, true),
        ] {
            let mut syms = SymbolTable::new();
            let mut arena = Arena::default();
            let ctx = EvalContext::default();
            let id = lower(
                &parse(src, &ParseConfig::default()).ast,
                &mut arena,
                &mut syms,
                &ctx,
            )
            .unwrap();
            let budget = Budget::default();
            let cancel = CancelToken::new();
            let mut sink = NoopSink;
            let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
            let out = simplify(&mut rcx, id, SimplifyGoal::Auto).unwrap();
            assert_eq!(
                print_code(&to_display(
                    rcx.arena,
                    rcx.syms,
                    out,
                    &DisplayOptions::default()
                )),
                "0",
                "for `{src}`"
            );
            if expect_positive {
                assert!(
                    rcx.assumptions()
                        .iter()
                        .any(|a| matches!(a, mathrix_steps::Assume::Positive(_))),
                    "expected Assume::Positive for `{src}`, got {:?}",
                    rcx.assumptions()
                );
            }
            if expect_nonneg {
                assert!(
                    rcx.assumptions()
                        .iter()
                        .any(|a| matches!(a, mathrix_steps::Assume::NonNegative(_))),
                    "expected Assume::NonNegative for `{src}`, got {:?}",
                    rcx.assumptions()
                );
            }
            if expect_nonzero {
                assert!(
                    rcx.assumptions()
                        .iter()
                        .any(|a| matches!(a, mathrix_steps::Assume::NonZero(_))),
                    "expected Assume::NonZero for `{src}`, got {:?}",
                    rcx.assumptions()
                );
            }
        }
    }

    #[derive(Clone, Debug)]
    enum GenSimpExpr {
        Int(i8),
        VarX,
        Imag,
        Pi,
        Add(Box<GenSimpExpr>, Box<GenSimpExpr>),
        Mul(Box<GenSimpExpr>, Box<GenSimpExpr>),
        Div(Box<GenSimpExpr>, Box<GenSimpExpr>),
        PowInt(Box<GenSimpExpr>, i8),
        Sqrt(Box<GenSimpExpr>),
        Cbrt(Box<GenSimpExpr>),
        Abs(Box<GenSimpExpr>),
        Sin(Box<GenSimpExpr>),
        Tan(Box<GenSimpExpr>),
        Ln(Box<GenSimpExpr>),
        Log10(Box<GenSimpExpr>),
        Exp(Box<GenSimpExpr>),
    }

    impl GenSimpExpr {
        fn to_code(&self) -> String {
            match self {
                Self::Int(n) => format!("({n})"),
                Self::VarX => "x".to_owned(),
                Self::Imag => "i".to_owned(),
                Self::Pi => "pi".to_owned(),
                Self::Add(a, b) => format!("({} + {})", a.to_code(), b.to_code()),
                Self::Mul(a, b) => format!("({} * {})", a.to_code(), b.to_code()),
                Self::Div(a, b) => format!("({}) / ({})", a.to_code(), b.to_code()),
                Self::PowInt(a, k) => format!("({})^({k})", a.to_code()),
                Self::Sqrt(a) => format!("sqrt({})", a.to_code()),
                Self::Cbrt(a) => format!("cbrt({})", a.to_code()),
                Self::Abs(a) => format!("abs({})", a.to_code()),
                Self::Sin(a) => format!("sin({})", a.to_code()),
                Self::Tan(a) => format!("tan({})", a.to_code()),
                Self::Ln(a) => format!("ln({})", a.to_code()),
                Self::Log10(a) => format!("log({})", a.to_code()),
                Self::Exp(a) => format!("exp(({}) / 4)", a.to_code()),
            }
        }
    }

    fn arb_simp_expr(allow_i: bool) -> impl Strategy<Value = GenSimpExpr> {
        let leaf = if allow_i {
            prop_oneof![
                (-4i8..=4).prop_map(GenSimpExpr::Int),
                Just(GenSimpExpr::VarX),
                Just(GenSimpExpr::Imag),
                Just(GenSimpExpr::Pi),
            ]
            .boxed()
        } else {
            prop_oneof![
                (-4i8..=4).prop_map(GenSimpExpr::Int),
                Just(GenSimpExpr::VarX),
                Just(GenSimpExpr::Pi),
            ]
            .boxed()
        };
        leaf.prop_recursive(3, 16, 2, |inner| {
            prop_oneof![
                (inner.clone(), inner.clone())
                    .prop_map(|(a, b)| GenSimpExpr::Add(Box::new(a), Box::new(b))),
                (inner.clone(), inner.clone())
                    .prop_map(|(a, b)| GenSimpExpr::Mul(Box::new(a), Box::new(b))),
                (inner.clone(), inner.clone())
                    .prop_map(|(a, b)| GenSimpExpr::Div(Box::new(a), Box::new(b))),
                (inner.clone(), -2i8..=3).prop_map(|(a, k)| GenSimpExpr::PowInt(Box::new(a), k)),
                inner.clone().prop_map(|a| GenSimpExpr::Sqrt(Box::new(a))),
                inner.clone().prop_map(|a| GenSimpExpr::Cbrt(Box::new(a))),
                inner.clone().prop_map(|a| GenSimpExpr::Abs(Box::new(a))),
                inner.clone().prop_map(|a| GenSimpExpr::Sin(Box::new(a))),
                inner.clone().prop_map(|a| GenSimpExpr::Tan(Box::new(a))),
                inner.clone().prop_map(|a| GenSimpExpr::Ln(Box::new(a))),
                inner.clone().prop_map(|a| GenSimpExpr::Log10(Box::new(a))),
                inner.prop_map(|a| GenSimpExpr::Exp(Box::new(a))),
            ]
        })
    }

    /// Returns `true` iff `id` hits a **strict** real-domain violation at `env` (strictly
    /// negative even-root radicand, `<= 0` log argument, exact zero denominator, or `0^0`/`0^(-k)`),
    /// distinguishing genuine domain errors from exact-zero Ball straddling like `sqrt(sin(pi))`.
    fn is_provably_undefined_at(
        arena: &Arena,
        id: ExprId,
        env: &FxHashMap<SymbolId, Ball>,
        prec: Precision,
    ) -> bool {
        match arena.get(id) {
            Node::Constant(c) => matches!(c, Constant::Undefined | Constant::Infinity),
            Node::Add(xs) | Node::Mul(xs) => xs
                .iter()
                .any(|&child| is_provably_undefined_at(arena, child, env, prec)),
            Node::Pow(base, exp) => {
                if is_provably_undefined_at(arena, *base, env, prec)
                    || is_provably_undefined_at(arena, *exp, env, prec)
                {
                    return true;
                }
                if let Some(b) = eval_ball(arena, *base, env, prec) {
                    if helpers::is_half(arena, *exp) {
                        return b.is_strictly_negative();
                    }
                    if let Node::Integer(k) = arena.get(*exp) {
                        return !k.is_positive() && b.is_exact_zero();
                    }
                    if let Some(r) = extract_exact_rational(arena, *exp) {
                        if helpers::has_even_denom(&r) {
                            return b.is_strictly_negative()
                                || (r.is_negative() && b.is_exact_zero());
                        }
                        if r.is_negative() {
                            return b.is_exact_zero();
                        }
                    }
                }
                false
            }
            Node::Apply(Func::Builtin(bf), args) => {
                if args
                    .iter()
                    .any(|&a| is_provably_undefined_at(arena, a, env, prec))
                {
                    return true;
                }
                match (bf, args.as_ref()) {
                    (BuiltinFn::Ln | BuiltinFn::Log10, [a]) => eval_ball(arena, *a, env, prec)
                        .is_some_and(|b| b.is_strictly_negative() || b.is_exact_zero()),
                    (BuiltinFn::Tan, [a]) => {
                        eval_ball(arena, *a, env, prec).is_some_and(|b| b.cos(prec).is_exact_zero())
                    }
                    _ => false,
                }
            }
            Node::Integer(_)
            | Node::Rational(_)
            | Node::Symbol(_)
            | Node::Apply(Func::User(_), _)
            | Node::Rel(_, _, _)
            | Node::Matrix { .. }
            | Node::Str(_) => false,
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]

        /// 1,024 randomized DAG simplification tests across `Auto`/`Expand`/`Radicals` ×
        /// `Real`/`Complex`: verifies idempotence, Ball value preservation, AND strict
        /// non-widening domain preservation (a provably undefined `orig` NEVER silently becomes
        /// finite without recording a matching violated assumption!).
        #[test]
        fn prop_arbitrary_dag_idempotent_and_domain_preserving(
            goal_idx in 0u8..3,
            complex_mode in any::<bool>(),
            expr in arb_simp_expr(false),
            with_imag in any::<bool>(),
        ) {
            let goal = match goal_idx {
                0 => SimplifyGoal::Auto,
                1 => SimplifyGoal::Expand,
                _ => SimplifyGoal::Radicals,
            };
            let domain = if complex_mode {
                mathrix_ir::DomainMode::Complex
            } else {
                mathrix_ir::DomainMode::Real
            };
            let code = if complex_mode && with_imag {
                format!("({}) + i", expr.to_code())
            } else {
                expr.to_code()
            };

            let mut syms = SymbolTable::new();
            let mut arena = Arena::default();
            let ctx = EvalContext {
                domain,
                ..EvalContext::default()
            };
            let parsed = parse(&code, &ParseConfig::default());
            let Ok(id) = lower(&parsed.ast, &mut arena, &mut syms, &ctx) else {
                return Ok(());
            };
            let budget = Budget {
                max_steps: 2_000,
                ..Budget::default()
            };
            let cancel = CancelToken::new();
            let mut sink = NoopSink;

            let (s1, assumptions) = {
                let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
                let Ok(res) = simplify(&mut rcx, id, goal) else {
                    return Ok(());
                };
                (res, rcx.assumptions().to_vec())
            };
            let s2 = {
                let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
                let Ok(res) = simplify(&mut rcx, s1, goal) else {
                    return Ok(());
                };
                res
            };
            prop_assert_eq!(
                s1,
                s2,
                "non-idempotent simplification ({:?}, {:?}) for `{}`: s1=`{}`, s2=`{}`",
                goal,
                domain,
                code,
                print_code(&to_display(&arena, &syms, s1, &DisplayOptions::default())),
                print_code(&to_display(&arena, &syms, s2, &DisplayOptions::default()))
            );

            // Real value & domain preservation via 128-bit Ball probes.
            if domain == mathrix_ir::DomainMode::Real {
                let x_sym = syms.intern("x");
                let prec = Precision::clamped(128);
                for probe in [-2i64, 2i64] {
                    let mut env = FxHashMap::default();
                    env.insert(x_sym, Ball::from_i64(probe));
                    // Skip probe if any recorded assumption (NonZero, NonNegative, Positive)
                    // is violated or cannot be certified at this probe point.
                    let assumption_violated = assumptions.iter().any(|a| match a {
                        mathrix_steps::Assume::NonZero(aid) => {
                            eval_ball(&arena, *aid, &env, prec).is_none_or(|b| b.contains_zero())
                        }
                        mathrix_steps::Assume::NonNegative(aid) => {
                            eval_ball(&arena, *aid, &env, prec)
                                .is_none_or(|b| !b.is_non_negative())
                        }
                        mathrix_steps::Assume::Positive(aid) => {
                            eval_ball(&arena, *aid, &env, prec)
                                .is_none_or(|b| !b.is_strictly_positive())
                        }
                    });
                    if assumption_violated {
                        continue;
                    }
                    let orig_b = eval_ball(&arena, id, &env, prec);
                    let simp_b = eval_ball(&arena, s1, &env, prec);
                    match (orig_b, simp_b) {
                        (Some(b_orig), Some(b_simp)) if b_orig.is_finite() && b_simp.is_finite() => {
                            prop_assert!(
                                b_orig.sub(&b_simp, prec).contains_zero(),
                                "value mismatch at x={} ({:?}) for `{}` -> `{}`",
                                probe,
                                goal,
                                code,
                                print_code(&to_display(&arena, &syms, s1, &DisplayOptions::default()))
                            );
                        }
                        (None, Some(b_simp)) if b_simp.is_finite() => {
                            let mut env_hi = FxHashMap::default();
                            env_hi.insert(x_sym, Ball::from_i64(probe));
                            if is_provably_undefined_at(&arena, id, &env_hi, Precision::clamped(192)) {
                                prop_assert!(
                                    false,
                                    "silent domain widening at x={} ({:?}): `{}` was provably undefined, simplified to `{}` with assumptions {:?}",
                                    probe,
                                    goal,
                                    code,
                                    print_code(&to_display(&arena, &syms, s1, &DisplayOptions::default())),
                                    assumptions
                                );
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    #[test]
    fn exact_comb_and_perm_and_oom_guard() {
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext::default();
        let eval_str = |src: &str, arena: &mut Arena, syms: &mut SymbolTable| -> String {
            let parsed = parse(src, &ParseConfig::default());
            assert!(!parsed.ast.has_errors(), "parse failed for `{src}`");
            let id = lower(&parsed.ast, arena, syms, &ctx).unwrap();
            let cancel = CancelToken::new();
            let budget = Budget::default();
            let mut sink = NoopSink;
            let mut rcx = RewriteCtx::new(arena, syms, &ctx, &budget, &cancel, &mut sink);
            let out = simplify(&mut rcx, id, SimplifyGoal::Auto).unwrap();
            print_code(&to_display(arena, syms, out, &DisplayOptions::default()))
        };

        assert_eq!(eval_str("comb(10, 3)", &mut arena, &mut syms), "120");
        assert_eq!(eval_str("perm(10, 3)", &mut arena, &mut syms), "720");
        assert_eq!(
            eval_str("comb(100, 50)", &mut arena, &mut syms),
            "100891344545564193334812497256"
        );
        assert_eq!(eval_str("comb(5, 0)", &mut arena, &mut syms), "1");
        assert_eq!(eval_str("comb(5, 5)", &mut arena, &mut syms), "1");
        assert_eq!(eval_str("comb(5, 7)", &mut arena, &mut syms), "0");
        assert_eq!(eval_str("comb(5, -1)", &mut arena, &mut syms), "0");
        assert_eq!(eval_str("perm(5, 0)", &mut arena, &mut syms), "1");
        assert_eq!(eval_str("perm(5, 7)", &mut arena, &mut syms), "0");
        assert_eq!(eval_str("comb(-3, 2)", &mut arena, &mut syms), "undefined");
        assert_eq!(eval_str("perm(-3, 2)", &mut arena, &mut syms), "undefined");
        assert_eq!(eval_str("comb(5, 1/2)", &mut arena, &mut syms), "undefined");
        assert_eq!(eval_str("perm(5, 1/2)", &mut arena, &mut syms), "undefined");

        // Huge OOM-bait combinations stay cleanly symbolic without blowing up memory!
        let huge = eval_str("comb(10^9, 5 * 10^8)", &mut arena, &mut syms);
        assert!(
            huge.starts_with("comb("),
            "huge comb must stay guarded symbolic, got `{huge}`"
        );
        let huge_p = eval_str("perm(10^9, 5 * 10^8)", &mut arena, &mut syms);
        assert!(
            huge_p.starts_with("perm("),
            "huge perm must stay guarded symbolic, got `{huge_p}`"
        );
    }
}
