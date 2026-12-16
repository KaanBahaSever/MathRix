use mathrix_ir::{BuiltinFn, Constant, DomainMode, ExprId, Interrupted, Node};
use mathrix_num::{Integer, Rational};
use mathrix_rules::{Rewrite, RewriteCtx, Rule};
use mathrix_steps::{RuleId, StepLevel};

use crate::helpers::{
    as_rational, extract_perfect_power_factor, intern_rational, is_half, is_provably_nonnegative,
    split_coeff_and_base,
};

/// Simplifies `√(n)` and `ⁿ√(n)` by extracting perfect-power factors, and `√(a^2 * b) → |a|*√b`
/// (or `a*√b` when `a >= 0`).
///
/// Emits `RuleId("radical.extract_square")` or `RuleId("radical.extract_power")`.
pub(crate) struct ExtractRadicalRule;

impl Rule for ExtractRadicalRule {
    fn id(&self) -> RuleId {
        RuleId("radical.extract_square")
    }

    fn level(&self) -> StepLevel {
        StepLevel::Standard
    }

    fn apply(&self, cx: &mut RewriteCtx<'_>, e: ExprId) -> Result<Option<Rewrite>, Interrupted> {
        let Node::Pow(base, exp) = cx.arena.get(e).clone() else {
            return Ok(None);
        };
        let Node::Rational(r) = cx.arena.get(exp).clone() else {
            return Ok(None);
        };
        if !r.is_positive() {
            return Ok(None);
        }
        let Some(k) = r.denom().to_u32() else {
            return Ok(None);
        };
        if k < 2 || !r.numer().is_one() {
            return Ok(None);
        }

        let rule_key = if k == 2 {
            "radical.extract_square"
        } else {
            "radical.extract_power"
        };

        // Case 1: Integer radicand `n^(1/k)`.
        if let Node::Integer(n) = cx.arena.get(base).clone() {
            if n.is_zero() {
                let z = cx.arena.int(0i64)?;
                return Ok(Some(Rewrite::simple(z, rule_key)));
            }
            if n.is_one() {
                let one = cx.arena.int(1i64)?;
                return Ok(Some(Rewrite::simple(one, rule_key)));
            }
            if n.is_negative() {
                if k % 2 == 1 {
                    // Real odd root: cbrt(-8) = -2 (ADR-0008).
                    if cx.ctx.domain == DomainMode::Real {
                        let (outer, inner) = extract_perfect_power_factor(&n.abs(), k);
                        let neg_outer = cx.arena.int(-outer)?;
                        let after = if inner.is_one() {
                            neg_outer
                        } else {
                            let inner_id = cx.arena.int(inner)?;
                            let rad = cx.arena.pow(inner_id, exp)?;
                            cx.arena.mul(vec![neg_outer, rad])?
                        };
                        return Ok(Some(Rewrite::simple(after, rule_key)));
                    }
                } else if cx.ctx.domain == DomainMode::Real {
                    // Even root of a negative real constant is undefined in ℝ (ADR-0008).
                    // Prevents `sqrt(-1)*sqrt(-1)` from combining into real values in ℝ mode.
                    let u = cx.arena.constant(Constant::Undefined)?;
                    return Ok(Some(Rewrite::simple(u, rule_key)));
                }
                return Ok(None);
            }

            let (outer, inner) = extract_perfect_power_factor(&n, k);
            if outer.is_one() {
                return Ok(None);
            }
            let outer_id = cx.arena.int(outer)?;
            let after = if inner.is_one() {
                outer_id
            } else {
                let inner_id = cx.arena.int(inner)?;
                let rad = cx.arena.pow(inner_id, exp)?;
                cx.arena.mul(vec![outer_id, rad])?
            };
            return Ok(Some(Rewrite::simple(after, rule_key)));
        }

        // Case 2: Rational radicand `(p/q)^(1/k)`.
        if let Node::Rational(q) = cx.arena.get(base).clone() {
            if q.is_negative() && k % 2 == 0 && cx.ctx.domain == DomainMode::Real {
                let u = cx.arena.constant(Constant::Undefined)?;
                return Ok(Some(Rewrite::simple(u, rule_key)));
            }
            if k == 2 && q.is_positive() {
                let num = q.numer();
                let den = q.denom();
                let prod = &num * &den;
                let (outer, inner) = extract_perfect_power_factor(&prod, 2);
                let Ok(coeff) = Rational::new(outer, den) else {
                    return Ok(None);
                };
                let coeff_id = cx.arena.rat(coeff)?;
                let after = if inner.is_one() {
                    coeff_id
                } else {
                    let inner_id = cx.arena.int(inner)?;
                    let rad = cx.arena.pow(inner_id, exp)?;
                    cx.arena.mul(vec![coeff_id, rad])?
                };
                return Ok(Some(Rewrite::simple(after, "radical.rationalize")));
            }
        }

        // Case 3: `sqrt(a^2) -> |a|` (or `a` when `a >= 0`).
        // Valid in `DomainMode::Real` (in `ℂ`, `sqrt(i^2) = i != |i| = 1`).
        if k == 2
            && let Node::Pow(inner_base, inner_exp) = cx.arena.get(base).clone()
            && let Node::Integer(p) = cx.arena.get(inner_exp).clone()
            && p == 2i64
        {
            if is_provably_nonnegative(cx.arena, cx.syms, inner_base) {
                return Ok(Some(Rewrite::simple(inner_base, "radical.extract_square")));
            }
            if cx.ctx.domain == DomainMode::Real {
                let after = cx.arena.apply_builtin(BuiltinFn::Abs, vec![inner_base])?;
                return Ok(Some(Rewrite::simple(after, "radical.extract_square")));
            }
        }

        // Case 4: `sqrt(a^2 * b * ...)` — extract squared factors from a product (Real domain).
        if k == 2
            && cx.ctx.domain == DomainMode::Real
            && let Node::Mul(factors) = cx.arena.get(base).clone()
        {
            let mut extracted: Vec<ExprId> = Vec::new();
            let mut remaining: Vec<ExprId> = Vec::new();
            for &f in &factors {
                if let Node::Pow(fb, fe) = cx.arena.get(f).clone()
                    && let Node::Integer(p) = cx.arena.get(fe).clone()
                    && p == 2i64
                {
                    let term = if is_provably_nonnegative(cx.arena, cx.syms, fb) {
                        fb
                    } else {
                        cx.arena.apply_builtin(BuiltinFn::Abs, vec![fb])?
                    };
                    extracted.push(term);
                } else {
                    remaining.push(f);
                }
            }
            if !extracted.is_empty() {
                if !remaining.is_empty() {
                    let rem_prod = cx.arena.mul(remaining)?;
                    let rad = cx.arena.sqrt(rem_prod)?;
                    extracted.push(rad);
                }
                let after = cx.arena.mul(extracted)?;
                return Ok(Some(Rewrite::simple(after, "radical.extract_square")));
            }
        }

        Ok(None)
    }
}

/// Rationalizes single square-root denominators: `n^(-1/2) → sqrt(n) / n` (for positive integer
/// `n > 1`) and `a / sqrt(n) → (a / n) * sqrt(n)`.
///
/// Emits `RuleId("radical.rationalize")`.
pub(crate) struct RationalizeRule;

impl Rule for RationalizeRule {
    fn id(&self) -> RuleId {
        RuleId("radical.rationalize")
    }

    fn level(&self) -> StepLevel {
        StepLevel::Standard
    }

    fn apply(&self, cx: &mut RewriteCtx<'_>, e: ExprId) -> Result<Option<Rewrite>, Interrupted> {
        let Node::Pow(base, exp) = cx.arena.get(e).clone() else {
            return Ok(None);
        };

        // Case A: Binomial square-root conjugate denominator `1 / (c1*sqrt(d1) + c2*sqrt(d2))`
        // (e.g. `1 / (sqrt(2) - 1) -> 1 + sqrt(2)`, `1 / (sqrt(3) - sqrt(2)) -> sqrt(3) + sqrt(2)`).
        if let Node::Integer(k) = cx.arena.get(exp)
            && k.is_neg_one()
            && let Node::Add(terms) = cx.arena.get(base).clone()
            && terms.len() == 2
            && let (Some((c1, d1)), Some((c2, d2))) = (
                extract_rational_or_sqrt(cx.arena, terms[0]),
                extract_rational_or_sqrt(cx.arena, terms[1]),
            )
            && d1.is_positive()
            && d2.is_positive()
            && (!d1.is_one() || !d2.is_one())
        {
            // (c1*sqrt(d1) + c2*sqrt(d2)) * (c1*sqrt(d1) - c2*sqrt(d2)) = c1^2*d1 - c2^2*d2
            let denom = (&(&c1 * &c1) * &d1) - (&(&c2 * &c2) * &d2);
            if !denom.is_zero() {
                let Ok(inv_denom) = Rational::new(denom.denom(), denom.numer()) else {
                    return Ok(None);
                };
                let k1 = &c1 * &inv_denom;
                let k2 = -(&c2 * &inv_denom);
                let t1 = build_rat_times_sqrt(cx.arena, k1, d1)?;
                let t2 = build_rat_times_sqrt(cx.arena, k2, d2)?;
                let after = cx.arena.add(vec![t1, t2])?;
                return Ok(Some(Rewrite::simple(after, "radical.rationalize")));
            }
        }

        // Case B: Single square-root denominator `n^(-1/2) -> (1/n) * sqrt(n)`.
        let Node::Rational(r) = cx.arena.get(exp).clone() else {
            return Ok(None);
        };
        if !(r.is_negative() && r.numer().is_neg_one() && r.denom() == 2i64) {
            return Ok(None);
        }
        let Node::Integer(n) = cx.arena.get(base).clone() else {
            return Ok(None);
        };
        if !n.is_positive() {
            return Ok(None);
        }
        let Ok(inv_n) = Rational::new(Integer::one(), n) else {
            return Ok(None);
        };
        let inv_id = cx.arena.rat(inv_n)?;
        let root_id = cx.arena.sqrt(base)?;
        let after = cx.arena.mul(vec![inv_id, root_id])?;
        Ok(Some(Rewrite::simple(after, "radical.rationalize")))
    }
}

/// Extracts `(c, d)` from either a pure rational `c` (returning `(c, 1)`) or `c * sqrt(d)`.
fn extract_rational_or_sqrt(arena: &mathrix_ir::Arena, id: ExprId) -> Option<(Rational, Rational)> {
    if let Some(q) = as_rational(arena, id) {
        return Some((q, Rational::one()));
    }
    extract_rational_times_sqrt(arena, id)
}

fn build_rat_times_sqrt(
    arena: &mut mathrix_ir::Arena,
    coeff: Rational,
    radicand: Rational,
) -> Result<ExprId, Interrupted> {
    if coeff.is_zero() {
        return arena.int(0i64);
    }
    if radicand.is_one() {
        return intern_rational(arena, coeff);
    }
    let rad_id = intern_rational(arena, radicand)?;
    let root = arena.sqrt(rad_id)?;
    if coeff.is_one() {
        Ok(root)
    } else {
        let c_id = intern_rational(arena, coeff)?;
        arena.mul(vec![c_id, root])
    }
}

/// Denests nested square roots of the form `sqrt(a ± c * sqrt(d))` where `a, c, d ∈ ℚ`, `a > 0`,
/// `d > 0`, and `disc = a² - c² * d` is a perfect rational square `s²` (`s >= 0`):
///
/// `sqrt(a ± c * sqrt(d)) = sqrt((a + s)/2) ± sqrt((a - s)/2)`.
///
/// Example: `sqrt(3 + 2*sqrt(2))`: `a = 3, b = 8, disc = 1 = 1²` → `sqrt(2) + 1 = 1 + sqrt(2)`.
///
/// Emits `RuleId("radical.denest")`.
pub(crate) struct DenestSqrtRule;

impl Rule for DenestSqrtRule {
    fn id(&self) -> RuleId {
        RuleId("radical.denest")
    }

    fn level(&self) -> StepLevel {
        StepLevel::Engineer
    }

    fn apply(&self, cx: &mut RewriteCtx<'_>, e: ExprId) -> Result<Option<Rewrite>, Interrupted> {
        let Node::Pow(radicand, exp) = cx.arena.get(e).clone() else {
            return Ok(None);
        };
        if !is_half(cx.arena, exp) {
            return Ok(None);
        }
        let Node::Add(terms) = cx.arena.get(radicand).clone() else {
            return Ok(None);
        };
        if terms.len() != 2 {
            return Ok(None);
        }

        // Identify rational part `a` and single-sqrt part `c * sqrt(d)`.
        let (a, c, d) = if let (Some(a), Some((c, d))) = (
            as_rational(cx.arena, terms[0]),
            extract_rational_times_sqrt(cx.arena, terms[1]),
        ) {
            (a, c, d)
        } else if let (Some((c, d)), Some(a)) = (
            extract_rational_times_sqrt(cx.arena, terms[0]),
            as_rational(cx.arena, terms[1]),
        ) {
            (a, c, d)
        } else {
            return Ok(None);
        };

        if !a.is_positive() || !d.is_positive() || c.is_zero() {
            return Ok(None);
        }

        // disc = a^2 - c^2 * d
        let disc = (&a * &a) - (&(&c * &c) * &d);
        if disc.is_negative() {
            return Ok(None);
        }
        let Some(s) = exact_rational_sqrt(&disc) else {
            return Ok(None);
        };

        let half = Rational::from_i64_pair(1, 2).expect("1/2");
        let u = &(&a + &s) * &half;
        let v = &(&a - &s) * &half;
        if u.is_negative() || v.is_negative() {
            return Ok(None);
        }

        let u_id = cx.arena.rat(u)?;
        let v_id = cx.arena.rat(v)?;
        let su = cx.arena.sqrt(u_id)?;
        let sv = cx.arena.sqrt(v_id)?;
        let after = if c.is_positive() {
            cx.arena.add(vec![su, sv])?
        } else {
            cx.arena.sub(su, sv)?
        };
        Ok(Some(Rewrite::simple(after, "radical.denest")))
    }
}

/// Extracts `(c, d)` from `c * sqrt(d)` where `c, d ∈ ℚ`.
fn extract_rational_times_sqrt(
    arena: &mathrix_ir::Arena,
    id: ExprId,
) -> Option<(Rational, Rational)> {
    let (coeff, base) = split_coeff_and_base(arena, id);
    if base.len() != 1 {
        return None;
    }
    let Node::Pow(rad, exp) = arena.get(base[0]) else {
        return None;
    };
    if !is_half(arena, *exp) {
        return None;
    }
    let d = as_rational(arena, *rad)?;
    Some((coeff, d))
}

/// Returns `Some(sqrt(q))` if non-negative rational `q` is an exact square of a rational.
fn exact_rational_sqrt(q: &Rational) -> Option<Rational> {
    if q.is_negative() {
        return None;
    }
    let (rn, ok_n) = q.numer().integer_root(2).ok()?;
    let (rd, ok_d) = q.denom().integer_root(2).ok()?;
    if ok_n && ok_d {
        Rational::new(rn, rd).ok()
    } else {
        None
    }
}
