use mathrix_ir::{BuiltinFn, Constant, DomainMode, ExprId, Func, Interrupted, Node};
use mathrix_num::{Integer, Rational, pow_result_bits};
use mathrix_rules::{Rewrite, RewriteCtx, Rule};
use mathrix_steps::{Assume, RuleId, StepLevel, Template};
use rustc_hash::FxHashSet;
use smallvec::SmallVec;

use crate::helpers::{
    MAX_BINOMIAL_EXP, MAX_FOLD_POW_BITS, as_rational, has_even_denom, intern_rational, is_half,
    is_provably_nonnegative, is_provably_nonzero, rebuild_term, split_base_and_exp,
    split_coeff_and_base,
};

/// Folds exact numerical terms inside `Add`, drops `0`, combines like terms (`x + x → 2x`),
/// and canonically orders terms by `Arena::cmp`.
///
/// Emits `arith.fold_add` when pure numeric folding dominates or `alg.combine_like_terms` when
/// symbolic like terms combine.
pub(crate) struct SimplifyAddRule;

impl Rule for SimplifyAddRule {
    fn id(&self) -> RuleId {
        RuleId("alg.combine_like_terms")
    }

    fn level(&self) -> StepLevel {
        StepLevel::Student
    }

    fn apply(&self, cx: &mut RewriteCtx<'_>, e: ExprId) -> Result<Option<Rewrite>, Interrupted> {
        let Node::Add(terms) = cx.arena.get(e).clone() else {
            return Ok(None);
        };
        if terms
            .iter()
            .any(|&t| matches!(cx.arena.get(t), Node::Matrix { .. }))
        {
            return Ok(None);
        }

        // Propagate Undefined.
        if terms
            .iter()
            .any(|&t| matches!(cx.arena.get(t), Node::Constant(Constant::Undefined)))
        {
            let u = cx.arena.constant(Constant::Undefined)?;
            return Ok(Some(Rewrite::simple(u, "arith.fold_add")));
        }

        let mut const_sum = Rational::zero();
        let mut const_count = 0usize;
        let mut had_zero = false;
        let mut had_pos_inf = false;
        let mut had_neg_inf = false;
        let mut groups: Vec<(Vec<ExprId>, Rational, usize)> = Vec::new();

        for &t in &terms {
            if let Some(q) = as_rational(cx.arena, t) {
                if q.is_zero() {
                    had_zero = true;
                } else {
                    const_sum = const_sum + q;
                    const_count += 1;
                }
                continue;
            }
            let (coeff, mut base) = split_coeff_and_base(cx.arena, t);
            base.sort_by(|&a, &b| cx.arena.cmp(cx.syms, a, b));
            if base.len() == 1
                && matches!(cx.arena.get(base[0]), Node::Constant(Constant::Infinity))
            {
                if coeff.is_positive() {
                    had_pos_inf = true;
                } else if coeff.is_negative() {
                    had_neg_inf = true;
                }
            }
            if let Some(existing) = groups.iter_mut().find(|(b, _, _)| *b == base) {
                existing.1 = &existing.1 + &coeff;
                existing.2 += 1;
            } else {
                groups.push((base, coeff, 1));
            }
        }

        // Indeterminate form `∞ - ∞` must yield `Undefined`, never `0`.
        if had_pos_inf && had_neg_inf {
            let u = cx.arena.constant(Constant::Undefined)?;
            return Ok(Some(Rewrite::simple(u, "arith.fold_add")));
        }

        let combined_symbolic = groups.iter().any(|(_, _, cnt)| *cnt > 1);
        let folded_numeric = const_count > 1 || had_zero;

        let mut out_terms: Vec<ExprId> = Vec::with_capacity(groups.len() + 1);
        let mut assumptions: SmallVec<[Assume; 2]> = SmallVec::new();
        if !const_sum.is_zero() {
            out_terms.push(intern_rational(cx.arena, const_sum)?);
        }
        for (base, coeff, cnt) in groups {
            if !coeff.is_zero() {
                out_terms.push(rebuild_term(cx.arena, cx.syms, coeff, base)?);
            } else if cnt > 1 {
                // `f(x) - f(x) -> 0` cancels `base`; record all domain constraints of the
                // cancelled subexpression so domain-restricted identities never masquerade as
                // unconditional across ℝ.
                for factor in base {
                    collect_domain_assumptions(cx, factor, &mut assumptions)?;
                }
            }
        }

        out_terms.sort_by(|&a, &b| cx.arena.cmp(cx.syms, a, b));
        let after = cx.arena.add(out_terms)?;
        if after == e {
            return Ok(None);
        }

        let key = if combined_symbolic {
            "alg.combine_like_terms"
        } else if folded_numeric {
            "arith.fold_add"
        } else {
            // Pure canonical reordering (kept concise).
            "alg.combine_like_terms"
        };
        Ok(Some(Rewrite {
            after,
            why: Template::simple(key),
            assumptions,
        }))
    }
}

/// Walks an eliminated/cancelled subexpression (from `0 * expr -> 0` or `expr - expr -> 0`) and
/// records every domain restriction required for `expr` to be defined under `cx.ctx.domain`.
fn collect_domain_assumptions(
    cx: &mut RewriteCtx<'_>,
    root: ExprId,
    out: &mut SmallVec<[Assume; 2]>,
) -> Result<(), Interrupted> {
    let mut visited = FxHashSet::default();
    let mut stack = vec![root];
    let push_unique = |a: Assume, out: &mut SmallVec<[Assume; 2]>| {
        if !out.contains(&a) {
            out.push(a);
        }
    };

    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match cx.arena.get(id).clone() {
            Node::Pow(base, exp) => {
                if let Some(r) = as_rational(cx.arena, exp) {
                    if r.is_zero() {
                        if !is_provably_nonzero(cx.arena, cx.syms, base) {
                            push_unique(Assume::NonZero(base), out);
                        }
                    } else if has_even_denom(&r) && cx.ctx.domain == DomainMode::Real {
                        if r.is_negative() {
                            if !is_provably_positive_simple(cx.arena, cx.syms, base, cx.ctx.domain)
                            {
                                push_unique(Assume::Positive(base), out);
                            }
                        } else if !is_provably_nonnegative(cx.arena, cx.syms, base, cx.ctx.domain) {
                            push_unique(Assume::NonNegative(base), out);
                        }
                    } else if r.is_negative() && !is_provably_nonzero(cx.arena, cx.syms, base) {
                        push_unique(Assume::NonZero(base), out);
                    }
                } else if cx.ctx.domain == DomainMode::Real {
                    // Non-constant / non-rational exponent (e.g. `x^y`, `0^x`, `x^(1/n)`):
                    // require `base > 0` in Real mode unless already provably positive.
                    if !is_provably_positive_simple(cx.arena, cx.syms, base, cx.ctx.domain) {
                        push_unique(Assume::Positive(base), out);
                    }
                }
                stack.push(base);
                stack.push(exp);
            }
            Node::Apply(Func::Builtin(bf), args) => {
                match (bf, args.as_ref()) {
                    (BuiltinFn::Ln | BuiltinFn::Log10, [a])
                        if cx.ctx.domain == DomainMode::Real =>
                    {
                        if !is_provably_positive_simple(cx.arena, cx.syms, *a, cx.ctx.domain) {
                            push_unique(Assume::Positive(*a), out);
                        }
                    }
                    (BuiltinFn::LogBase, [b, a]) if cx.ctx.domain == DomainMode::Real => {
                        if !is_provably_positive_simple(cx.arena, cx.syms, *a, cx.ctx.domain) {
                            push_unique(Assume::Positive(*a), out);
                        }
                        if !is_provably_positive_simple(cx.arena, cx.syms, *b, cx.ctx.domain) {
                            push_unique(Assume::Positive(*b), out);
                        }
                        let one = cx.arena.int(1i64)?;
                        let b_minus_1 = cx.arena.sub(*b, one)?;
                        if !is_provably_nonzero(cx.arena, cx.syms, b_minus_1) {
                            push_unique(Assume::NonZero(b_minus_1), out);
                        }
                    }
                    (BuiltinFn::Tan, [a]) => {
                        let cos_a = cx.arena.apply_builtin(BuiltinFn::Cos, vec![*a])?;
                        push_unique(Assume::NonZero(cos_a), out);
                    }
                    _ => {}
                }
                stack.extend(args.iter().copied());
            }
            Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => {
                stack.extend(xs.iter().copied());
            }
            Node::Rel(_, a, b) => {
                stack.push(a);
                stack.push(b);
            }
            Node::Integer(_)
            | Node::Rational(_)
            | Node::Symbol(_)
            | Node::Constant(_)
            | Node::Matrix { .. }
            | Node::Str(_) => {}
        }
    }
    Ok(())
}

fn is_provably_positive_simple(
    arena: &mathrix_ir::Arena,
    syms: &mathrix_ir::SymbolTable,
    id: ExprId,
    domain: DomainMode,
) -> bool {
    match arena.get(id) {
        Node::Integer(i) => i.is_positive(),
        Node::Rational(r) => r.is_positive(),
        Node::Constant(Constant::Pi | Constant::E) => true,
        Node::Apply(Func::Builtin(BuiltinFn::Exp), _) => domain == DomainMode::Real,
        Node::Symbol(s) => syms.assumptions(*s).is_positive(),
        _ => false,
    }
}

/// Folds exact numerical factors inside `Mul`, handles `0` annihilation and `1` identity,
/// combines powers with the same base (`x * x → x^2`, `x^2 * x^3 → x^5`), and sorts factors by
/// `Arena::cmp`.
///
/// Emits `arith.fold_mul` or `alg.combine_like_bases`.
pub(crate) struct SimplifyMulRule;

impl Rule for SimplifyMulRule {
    fn id(&self) -> RuleId {
        RuleId("alg.combine_like_bases")
    }

    fn level(&self) -> StepLevel {
        StepLevel::Student
    }

    fn apply(&self, cx: &mut RewriteCtx<'_>, e: ExprId) -> Result<Option<Rewrite>, Interrupted> {
        let Node::Mul(factors) = cx.arena.get(e).clone() else {
            return Ok(None);
        };
        // Matrices are non-commutative and evaluated by `mathrix-linalg`.
        if factors
            .iter()
            .any(|&f| matches!(cx.arena.get(f), Node::Matrix { .. }))
        {
            return Ok(None);
        }

        if factors
            .iter()
            .any(|&f| matches!(cx.arena.get(f), Node::Constant(Constant::Undefined)))
        {
            let u = cx.arena.constant(Constant::Undefined)?;
            return Ok(Some(Rewrite::simple(u, "arith.fold_mul")));
        }

        let has_infinity = factors
            .iter()
            .any(|&f| matches!(cx.arena.get(f), Node::Constant(Constant::Infinity)));

        let mut num_prod = Rational::one();
        let mut num_count = 0usize;
        let mut had_one = false;
        let mut base_groups: Vec<(ExprId, Vec<ExprId>)> = Vec::new();
        let mut assumptions: SmallVec<[Assume; 2]> = SmallVec::new();

        for &f in &factors {
            if let Some(q) = as_rational(cx.arena, f) {
                if q.is_zero() {
                    // Indeterminate `0 * ∞` must yield `Undefined`, never `0`.
                    if has_infinity {
                        let out = cx.arena.constant(Constant::Undefined)?;
                        return Ok(Some(Rewrite::simple(out, "arith.fold_mul")));
                    }
                    // Record all domain constraints for subexpressions annihilated by `0`
                    // (e.g. `0 * (1/x) -> 0` requires `x != 0`, `0 * ln(x) -> 0` requires `x > 0`,
                    // `0 * tan(x) -> 0` requires `cos(x) != 0`, `0 * sqrt(x) -> 0` requires `x >= 0`).
                    for &other in &factors {
                        if !as_rational(cx.arena, other).is_some_and(|r| r.is_zero()) {
                            collect_domain_assumptions(cx, other, &mut assumptions)?;
                        }
                    }
                    let out = cx.arena.int(0i64)?;
                    return Ok(Some(Rewrite {
                        after: out,
                        why: Template::simple("arith.fold_mul"),
                        assumptions,
                    }));
                }
                if q.is_one() {
                    had_one = true;
                } else {
                    num_prod = num_prod * q;
                    num_count += 1;
                }
                continue;
            }
            let (base, exp_opt) = split_base_and_exp(cx.arena, f);
            let exp = match exp_opt {
                Some(ex) => ex,
                None => cx.arena.int(1i64)?,
            };
            if let Some(group) = base_groups.iter_mut().find(|(b, _)| *b == base) {
                group.1.push(exp);
            } else {
                base_groups.push((base, vec![exp]));
            }
        }

        let mut combined_bases = false;
        let folded_numeric = num_count > 1 || had_one;

        let mut out_factors: Vec<ExprId> = Vec::with_capacity(base_groups.len() + 1);
        if !num_prod.is_one() || base_groups.is_empty() {
            out_factors.push(intern_rational(cx.arena, num_prod)?);
        }

        for (base, exps) in base_groups {
            if exps.len() == 1 {
                out_factors.push(cx.arena.pow(base, exps[0])?);
            } else {
                // Sum exponents (fold numeric exponents immediately if all rational).
                let all_rat: Option<Vec<Rational>> =
                    exps.iter().map(|&ex| as_rational(cx.arena, ex)).collect();
                if let Some(rats) = all_rat {
                    let mut sum = Rational::zero();
                    let mut had_neg = false;
                    let mut had_even_denom = false;
                    for r in rats {
                        if r.is_negative() {
                            had_neg = true;
                        }
                        if has_even_denom(&r) {
                            had_even_denom = true;
                        }
                        sum = sum + r;
                    }
                    // In Real mode, never collapse even-denominator fractional powers into a
                    // non-even-denominator power (e.g. `sqrt(x)*sqrt(x) -> x` or
                    // `sqrt(x)*x^(-1/2) -> 1`) unless `base` is provably non-negative.
                    if cx.ctx.domain == DomainMode::Real
                        && had_even_denom
                        && !has_even_denom(&sum)
                        && !is_provably_nonnegative(cx.arena, cx.syms, base, cx.ctx.domain)
                    {
                        for ex in exps {
                            out_factors.push(cx.arena.pow(base, ex)?);
                        }
                        continue;
                    }
                    combined_bases = true;
                    // Indeterminate `∞ / ∞` (`∞^a * ∞^-b`) must yield `Undefined`.
                    if had_neg
                        && !sum.is_negative()
                        && matches!(cx.arena.get(base), Node::Constant(Constant::Infinity))
                    {
                        let u = cx.arena.constant(Constant::Undefined)?;
                        return Ok(Some(Rewrite::simple(u, "arith.fold_mul")));
                    }
                    // Whenever a negative power cancels partially or completely (`x/x -> 1`,
                    // `(x-1)^2/(x-1) -> x-1`), record `base != 0`.
                    if had_neg
                        && !sum.is_negative()
                        && !is_provably_nonzero(cx.arena, cx.syms, base)
                    {
                        assumptions.push(Assume::NonZero(base));
                    }
                    if !sum.is_zero() {
                        let sum_id = intern_rational(cx.arena, sum)?;
                        out_factors.push(cx.arena.pow(base, sum_id)?);
                    }
                } else {
                    combined_bases = true;
                    let exp_sum = cx.arena.add(exps)?;
                    out_factors.push(cx.arena.pow(base, exp_sum)?);
                }
            }
        }

        // Combine distinct positive-integer square roots `sqrt(a) * sqrt(b) -> sqrt(a * b)`
        // (valid in both ℝ and ℂ because `a, b > 0`), guarded by `MAX_FOLD_POW_BITS`.
        let mut pos_sqrt_indices: Vec<(usize, Integer)> = Vec::new();
        let mut total_sqrt_bits: u64 = 0;
        for (idx, &f) in out_factors.iter().enumerate() {
            if let Node::Pow(b, ex) = cx.arena.get(f)
                && is_half(cx.arena, *ex)
                && let Node::Integer(n) = cx.arena.get(*b)
                && *n > 1i64
            {
                total_sqrt_bits = total_sqrt_bits.saturating_add(n.bit_len() as u64);
                pos_sqrt_indices.push((idx, n.clone()));
            }
        }
        if pos_sqrt_indices.len() >= 2 && total_sqrt_bits <= MAX_FOLD_POW_BITS {
            let mut rad_prod = Integer::one();
            for (_, n) in &pos_sqrt_indices {
                rad_prod = &rad_prod * n;
            }
            let mut merged: Vec<ExprId> =
                Vec::with_capacity(out_factors.len() - pos_sqrt_indices.len() + 1);
            for (idx, &f) in out_factors.iter().enumerate() {
                if !pos_sqrt_indices.iter().any(|(i, _)| *i == idx) {
                    merged.push(f);
                }
            }
            let rad_id = cx.arena.int(rad_prod)?;
            merged.push(cx.arena.sqrt(rad_id)?);
            out_factors = merged;
            combined_bases = true;
        }

        out_factors.sort_by(|&a, &b| cx.arena.cmp(cx.syms, a, b));
        let after = cx.arena.mul(out_factors)?;
        if after == e {
            return Ok(None);
        }

        let key = if combined_bases {
            "alg.combine_like_bases"
        } else if folded_numeric {
            "arith.fold_mul"
        } else {
            "alg.combine_like_bases"
        };
        Ok(Some(Rewrite {
            after,
            why: Template::simple(key),
            assumptions,
        }))
    }
}

/// Simplifies powers:
/// - `x^1 → x` (`alg.pow_one`, also enforced by SNF)
/// - `0^0 → Undefined`, `0^(negative) → Undefined`, `0^(positive) → 0`
/// - `x^0 → 1` with `Assume::NonZero(x)` (`alg.pow_zero`)
/// - `1^y → 1`
/// - `(x^a)^b → x^(a*b)` when `b` is an integer
/// - `(a*b)^n → a^n * b^n` when `n` is an integer
/// - Exact numeric `q^n` folding **guarded by [`MAX_FOLD_POW_BITS`] (64 Mbit)** so `2^(2^30)`
///   stays symbolic and never OOMs!
pub(crate) struct SimplifyPowRule;

impl Rule for SimplifyPowRule {
    fn id(&self) -> RuleId {
        RuleId("arith.fold_pow")
    }

    fn level(&self) -> StepLevel {
        StepLevel::Student
    }

    fn apply(&self, cx: &mut RewriteCtx<'_>, e: ExprId) -> Result<Option<Rewrite>, Interrupted> {
        let Node::Pow(base, exp) = cx.arena.get(e).clone() else {
            return Ok(None);
        };
        if matches!(cx.arena.get(base), Node::Matrix { .. }) {
            return Ok(None);
        }

        if matches!(cx.arena.get(base), Node::Constant(Constant::Undefined))
            || matches!(cx.arena.get(exp), Node::Constant(Constant::Undefined))
        {
            let u = cx.arena.constant(Constant::Undefined)?;
            return Ok(Some(Rewrite::simple(u, "arith.fold_pow")));
        }

        // Exponent is 0.
        if let Some(q_exp) = as_rational(cx.arena, exp) {
            if q_exp.is_zero() {
                let (_, base_factors) = split_coeff_and_base(cx.arena, base);
                let is_indeterminate_base = base_factors
                    .iter()
                    .any(|&f| matches!(cx.arena.get(f), Node::Constant(Constant::Infinity)))
                    || as_rational(cx.arena, base).is_some_and(|q| q.is_zero());
                if is_indeterminate_base {
                    let u = cx.arena.constant(Constant::Undefined)?;
                    return Ok(Some(Rewrite::simple(u, "arith.fold_pow")));
                }
                let one = cx.arena.int(1i64)?;
                let mut assumptions = SmallVec::new();
                if !is_provably_nonzero(cx.arena, cx.syms, base) {
                    assumptions.push(Assume::NonZero(base));
                }
                return Ok(Some(Rewrite {
                    after: one,
                    why: Template::with_expr("alg.pow_zero", base),
                    assumptions,
                }));
            }
            if q_exp.is_one() {
                return Ok(Some(Rewrite::simple(base, "alg.pow_one")));
            }
        }

        // Base is 0 or 1.
        if let Some(q_base) = as_rational(cx.arena, base) {
            if q_base.is_zero()
                && let Some(q_exp) = as_rational(cx.arena, exp)
            {
                let after = if q_exp.is_positive() {
                    cx.arena.int(0i64)?
                } else {
                    cx.arena.constant(Constant::Undefined)?
                };
                return Ok(Some(Rewrite::simple(after, "arith.fold_pow")));
            }
            if q_base.is_one() {
                // Indeterminate `1^∞` / `1^(-∞)` must yield `Undefined`, never `1`.
                let (_, exp_base) = split_coeff_and_base(cx.arena, exp);
                if exp_base
                    .iter()
                    .any(|&f| matches!(cx.arena.get(f), Node::Constant(Constant::Infinity)))
                {
                    let u = cx.arena.constant(Constant::Undefined)?;
                    return Ok(Some(Rewrite::simple(u, "arith.fold_pow")));
                }
                let one = cx.arena.int(1i64)?;
                return Ok(Some(Rewrite::simple(one, "arith.fold_pow")));
            }
        }

        // Exact numeric integer/rational power with strict 64 Mbit size guard!
        if let (Some(q_base), Node::Integer(k)) =
            (as_rational(cx.arena, base), cx.arena.get(exp).clone())
        {
            let numer = q_base.numer();
            let denom = q_base.denom();
            let num_bits = pow_result_bits(&numer, &k);
            let den_bits = pow_result_bits(&denom, &k);
            let within_budget = matches!(
                (num_bits, den_bits),
                (Some(nb), Some(db)) if nb <= MAX_FOLD_POW_BITS && db <= MAX_FOLD_POW_BITS
            );
            if within_budget
                && let Some(k_i32) = k.to_i64().and_then(|v| i32::try_from(v).ok())
                && let Ok(val) = q_base.pow_i32(k_i32)
            {
                let after = intern_rational(cx.arena, val)?;
                return Ok(Some(Rewrite::simple(after, "arith.fold_pow")));
            }
            // Exceeded 64 Mbit cap (e.g. `2^(2^30)` or `2^(-(2^30))`): leave symbolic!
            return Ok(None);
        }

        // Exact integer powers of the imaginary unit: `i^k` reduces modulo 4 (`1, i, -1, -i`).
        if matches!(cx.arena.get(base), Node::Constant(Constant::I))
            && let Node::Integer(k) = cx.arena.get(exp).clone()
        {
            let four = Integer::from(4i64);
            let mut rem = &k % &four;
            if rem.is_negative() {
                rem = rem + four;
            }
            let after = match rem.to_i64() {
                Some(0) => cx.arena.int(1i64)?,
                Some(1) => cx.arena.constant(Constant::I)?,
                Some(2) => cx.arena.int(-1i64)?,
                Some(3) => {
                    let neg_one = cx.arena.int(-1i64)?;
                    let imag = cx.arena.constant(Constant::I)?;
                    cx.arena.mul(vec![neg_one, imag])?
                }
                _ => return Ok(None),
            };
            return Ok(Some(Rewrite::simple(after, "arith.fold_pow")));
        }

        // `(a^b)^k -> a^(b*k)` for exact integer `k`, ONLY when mathematically sound:
        // - `b` is an exact integer (e.g. `(x^2)^3 = x^6`), OR
        // - `a` is provably non-negative under the active domain (e.g. `(sqrt(2))^2 = 2`), OR
        // - `b` is an odd-denominator rational in `DomainMode::Real` (e.g. `(cbrt(x))^3 = x`).
        // Never silently collapse `(sqrt(x))^2 -> x` when `x` could be negative in `ℝ`.
        if let (Node::Pow(inner_base, inner_exp), Node::Integer(k)) =
            (cx.arena.get(base).clone(), cx.arena.get(exp).clone())
        {
            let sound = matches!(cx.arena.get(inner_exp), Node::Integer(_))
                || is_provably_nonnegative(cx.arena, cx.syms, inner_base, cx.ctx.domain)
                || (k.is_neg_one()
                    && as_rational(cx.arena, inner_exp).is_some_and(|r| r.is_positive()))
                || (cx.ctx.domain == DomainMode::Real
                    && matches!(
                        cx.arena.get(inner_exp),
                        Node::Rational(r) if !has_even_denom(r)
                    ));
            if sound {
                let mut assumptions = SmallVec::new();
                if as_rational(cx.arena, inner_exp).is_some_and(|r| r.is_negative())
                    && !k.is_positive()
                    && !is_provably_nonzero(cx.arena, cx.syms, inner_base)
                {
                    assumptions.push(Assume::NonZero(inner_base));
                }
                let new_exp = cx.arena.mul(vec![inner_exp, exp])?;
                let after = cx.arena.pow(inner_base, new_exp)?;
                return Ok(Some(Rewrite {
                    after,
                    why: Template::simple("alg.combine_like_bases"),
                    assumptions,
                }));
            }
        }

        // `(a * b)^k -> a^k * b^k` for small integer `k` (keeps monomials normalized).
        if let (Node::Mul(factors), Node::Integer(k)) =
            (cx.arena.get(base).clone(), cx.arena.get(exp).clone())
            && let Some(kv) = k.to_i64()
            && kv.abs() <= i64::from(MAX_BINOMIAL_EXP)
        {
            let mut out = Vec::with_capacity(factors.len());
            for &f in &factors {
                out.push(cx.arena.pow(f, exp)?);
            }
            let after = cx.arena.mul(out)?;
            return Ok(Some(Rewrite::simple(after, "alg.distribute")));
        }

        Ok(None)
    }
}

/// Distributes products over sums: `a * (b + c) → a*b + a*c`.
/// Only runs under `SimplifyGoal::Expand` (minimal auto-simplification never expands unasked).
pub(crate) struct DistributeRule;

impl Rule for DistributeRule {
    fn id(&self) -> RuleId {
        RuleId("alg.distribute")
    }

    fn level(&self) -> StepLevel {
        StepLevel::Standard
    }

    fn apply(&self, cx: &mut RewriteCtx<'_>, e: ExprId) -> Result<Option<Rewrite>, Interrupted> {
        let Node::Mul(factors) = cx.arena.get(e).clone() else {
            return Ok(None);
        };
        // Matrices are non-commutative and evaluated by `mathrix-linalg`.
        if factors
            .iter()
            .any(|&f| matches!(cx.arena.get(f), Node::Matrix { .. }))
        {
            return Ok(None);
        }
        let Some(sum_idx) = factors
            .iter()
            .position(|&f| matches!(cx.arena.get(f), Node::Add(_)))
        else {
            return Ok(None);
        };
        let Node::Add(sum_terms) = cx.arena.get(factors[sum_idx]).clone() else {
            return Ok(None);
        };
        let other_factors: Vec<ExprId> = factors
            .iter()
            .enumerate()
            .filter_map(|(i, &f)| if i == sum_idx { None } else { Some(f) })
            .collect();

        let mut distributed = Vec::with_capacity(sum_terms.len());
        for &term in &sum_terms {
            cx.tick()?;
            let mut prod = Vec::with_capacity(other_factors.len() + 1);
            prod.extend_from_slice(&other_factors);
            prod.push(term);
            distributed.push(cx.arena.mul(prod)?);
        }
        let after = cx.arena.add(distributed)?;
        Ok(Some(Rewrite::simple(after, "alg.distribute")))
    }
}

/// Expands positive integer powers of sums `(a + b + ...)^n` for `2 <= n <= MAX_BINOMIAL_EXP`.
/// Only runs under `SimplifyGoal::Expand`.
pub(crate) struct BinomialExpandRule;

impl Rule for BinomialExpandRule {
    fn id(&self) -> RuleId {
        RuleId("alg.binomial_expand")
    }

    fn level(&self) -> StepLevel {
        StepLevel::Standard
    }

    fn apply(&self, cx: &mut RewriteCtx<'_>, e: ExprId) -> Result<Option<Rewrite>, Interrupted> {
        let Node::Pow(base, exp) = cx.arena.get(e).clone() else {
            return Ok(None);
        };
        if matches!(cx.arena.get(base), Node::Matrix { .. }) {
            return Ok(None);
        }
        let Node::Add(terms) = cx.arena.get(base).clone() else {
            return Ok(None);
        };
        let Node::Integer(k) = cx.arena.get(exp).clone() else {
            return Ok(None);
        };
        let Some(n) = k.to_u32() else {
            return Ok(None);
        };
        if !(2..=MAX_BINOMIAL_EXP).contains(&n) {
            return Ok(None);
        }

        // Fast exact binomial formula for 2 terms: sum_{j=0..=n} C(n, j) * a^(n-j) * b^j.
        if terms.len() == 2 {
            let a = terms[0];
            let b = terms[1];
            let mut sum_terms = Vec::with_capacity((n + 1) as usize);
            let mut binom = Integer::one();
            for j in 0..=n {
                cx.tick()?;
                let mut factors = Vec::with_capacity(3);
                if !binom.is_one() {
                    factors.push(cx.arena.int(binom.clone())?);
                }
                let exp_a = n - j;
                if exp_a > 0 {
                    let ea = cx.arena.int(i64::from(exp_a))?;
                    factors.push(cx.arena.pow(a, ea)?);
                }
                if j > 0 {
                    let ej = cx.arena.int(i64::from(j))?;
                    factors.push(cx.arena.pow(b, ej)?);
                }
                sum_terms.push(cx.arena.mul(factors)?);
                if j < n {
                    // C(n, j+1) = C(n, j) * (n - j) / (j + 1)
                    let numer = &binom * &Integer::from(i64::from(n - j));
                    binom = &numer / &Integer::from(i64::from(j + 1));
                }
            }
            let after = cx.arena.add(sum_terms)?;
            return Ok(Some(Rewrite::simple(after, "alg.binomial_expand")));
        }

        // Multinomial: rewrite `(sum)^n` as `sum * sum^(n-1)` so `DistributeRule` expands cleanly
        // under budget control.
        let n_minus_1 = cx.arena.int(i64::from(n - 1))?;
        let rest = cx.arena.pow(base, n_minus_1)?;
        let after = cx.arena.mul(vec![base, rest])?;
        Ok(Some(Rewrite::simple(after, "alg.binomial_expand")))
    }
}

/// Evaluates explicit `expand(x)` / `simplify(x)` calls inside an expression and simplifies
/// `abs(numeric)`, `ln(1)`, `ln(e)`, `exp(0)`, `log(1)`, `log(10)`, `factorial(small n)`.
pub(crate) struct BuiltinEvalRule;

impl Rule for BuiltinEvalRule {
    fn id(&self) -> RuleId {
        RuleId("arith.fold_pow")
    }

    fn level(&self) -> StepLevel {
        StepLevel::Standard
    }

    fn apply(&self, cx: &mut RewriteCtx<'_>, e: ExprId) -> Result<Option<Rewrite>, Interrupted> {
        let Node::Apply(mathrix_ir::Func::Builtin(bf), args) = cx.arena.get(e).clone() else {
            return Ok(None);
        };
        // Propagate `Undefined` through every built-in function call (e.g. `sin(1/0) -> undefined`).
        if args
            .iter()
            .any(|&a| matches!(cx.arena.get(a), Node::Constant(Constant::Undefined)))
        {
            let u = cx.arena.constant(Constant::Undefined)?;
            return Ok(Some(Rewrite::simple(u, "arith.fold_pow")));
        }
        match (bf, args.as_ref()) {
            (mathrix_ir::BuiltinFn::Abs, [x]) => {
                if let Some(q) = as_rational(cx.arena, *x) {
                    let after = intern_rational(cx.arena, q.abs())?;
                    return Ok(Some(Rewrite::simple(after, "arith.fold_mul")));
                }
                // `abs(u) -> u` whenever `u` is provably non-negative under the active domain
                // (e.g. `abs(e) -> e`, `abs(pi) -> pi`, `abs(abs(v)) -> abs(v)`).
                if is_provably_nonnegative(cx.arena, cx.syms, *x, cx.ctx.domain) {
                    return Ok(Some(Rewrite::simple(*x, "arith.fold_mul")));
                }
                // `abs(-u) -> abs(u)` and `abs(c * u) -> |c| * abs(u)` for negative rational `c`
                // (sound in both ℝ and ℂ because `|c * z| = |c| * |z|` for real `c`).
                if matches!(cx.arena.get(*x), Node::Mul(_)) {
                    let (coeff, base) = split_coeff_and_base(cx.arena, *x);
                    if coeff.is_negative() && !base.is_empty() {
                        let inner = rebuild_term(cx.arena, cx.syms, Rational::one(), base)?;
                        let abs_inner = cx
                            .arena
                            .apply_builtin(mathrix_ir::BuiltinFn::Abs, vec![inner])?;
                        let abs_c = coeff.abs();
                        let after = if abs_c.is_one() {
                            abs_inner
                        } else {
                            let c_id = intern_rational(cx.arena, abs_c)?;
                            cx.arena.mul(vec![c_id, abs_inner])?
                        };
                        return Ok(Some(Rewrite::simple(after, "arith.fold_mul")));
                    }
                }
            }
            (mathrix_ir::BuiltinFn::Exp, [x]) => {
                if let Some(q) = as_rational(cx.arena, *x)
                    && q.is_zero()
                {
                    let one = cx.arena.int(1i64)?;
                    return Ok(Some(Rewrite::simple(one, "arith.fold_pow")));
                }
            }
            (mathrix_ir::BuiltinFn::Ln, [x]) => {
                if let Some(q) = as_rational(cx.arena, *x) {
                    if !q.is_positive() && cx.ctx.domain == DomainMode::Real {
                        let u = cx.arena.constant(Constant::Undefined)?;
                        return Ok(Some(Rewrite::simple(u, "arith.fold_pow")));
                    }
                    if q.is_one() {
                        let z = cx.arena.int(0i64)?;
                        return Ok(Some(Rewrite::simple(z, "arith.fold_pow")));
                    }
                }
                if matches!(cx.arena.get(*x), Node::Constant(Constant::E)) {
                    let one = cx.arena.int(1i64)?;
                    return Ok(Some(Rewrite::simple(one, "arith.fold_pow")));
                }
                if let Node::Pow(base, exp) = cx.arena.get(*x).clone()
                    && matches!(cx.arena.get(base), Node::Constant(Constant::E))
                    && as_rational(cx.arena, exp).is_some()
                {
                    return Ok(Some(Rewrite::simple(exp, "arith.fold_pow")));
                }
                if let Node::Apply(mathrix_ir::Func::Builtin(mathrix_ir::BuiltinFn::Exp), e_args) =
                    cx.arena.get(*x).clone()
                    && e_args.len() == 1
                    && as_rational(cx.arena, e_args[0]).is_some()
                {
                    return Ok(Some(Rewrite::simple(e_args[0], "arith.fold_pow")));
                }
            }
            (mathrix_ir::BuiltinFn::Log10, [x]) => {
                if let Some(q) = as_rational(cx.arena, *x) {
                    if !q.is_positive() && cx.ctx.domain == DomainMode::Real {
                        let u = cx.arena.constant(Constant::Undefined)?;
                        return Ok(Some(Rewrite::simple(u, "arith.fold_pow")));
                    }
                    if let Some(k) = exact_log_rational(&q, &Integer::from(10i64)) {
                        let out = cx.arena.int(k)?;
                        return Ok(Some(Rewrite::simple(out, "arith.fold_pow")));
                    }
                }
            }
            (mathrix_ir::BuiltinFn::LogBase, [b, x]) => {
                if let (Some(qb), Some(qx)) = (as_rational(cx.arena, *b), as_rational(cx.arena, *x))
                {
                    if cx.ctx.domain == DomainMode::Real
                        && (!qb.is_positive() || qb.is_one() || !qx.is_positive())
                    {
                        let u = cx.arena.constant(Constant::Undefined)?;
                        return Ok(Some(Rewrite::simple(u, "arith.fold_pow")));
                    }
                    if qx.is_one() && qb.is_positive() && !qb.is_one() {
                        let z = cx.arena.int(0i64)?;
                        return Ok(Some(Rewrite::simple(z, "arith.fold_pow")));
                    }
                    if qb.is_integer() && qb.numer() > Integer::one() {
                        let base_int = qb.numer();
                        if let Some(k) = exact_log_rational(&qx, &base_int) {
                            let out = cx.arena.int(k)?;
                            return Ok(Some(Rewrite::simple(out, "arith.fold_pow")));
                        }
                    }
                }
            }
            (mathrix_ir::BuiltinFn::Factorial, [x]) => {
                if let Node::Integer(n) = cx.arena.get(*x).clone() {
                    if n.is_negative() {
                        let u = cx.arena.constant(Constant::Undefined)?;
                        return Ok(Some(Rewrite::simple(u, "arith.fold_mul")));
                    }
                    if let Some(nv) = n.to_u32()
                        && nv <= 10_000
                    {
                        let mut acc = Integer::one();
                        for i in 2..=nv {
                            cx.tick()?;
                            acc = acc * Integer::from(i);
                        }
                        let after = cx.arena.int(acc)?;
                        return Ok(Some(Rewrite::simple(after, "arith.fold_mul")));
                    }
                }
            }
            (mathrix_ir::BuiltinFn::Comb, [n_id, k_id]) => {
                let n_node = cx.arena.get(*n_id).clone();
                let k_node = cx.arena.get(*k_id).clone();
                match (n_node, k_node) {
                    (Node::Rational(_), _) | (_, Node::Rational(_)) => {
                        let u = cx.arena.constant(Constant::Undefined)?;
                        return Ok(Some(Rewrite::simple(u, "arith.comb")));
                    }
                    (Node::Integer(n), Node::Integer(_)) if n.is_negative() => {
                        let u = cx.arena.constant(Constant::Undefined)?;
                        return Ok(Some(Rewrite::simple(u, "arith.comb")));
                    }
                    (Node::Integer(n), Node::Integer(k)) => {
                        if let Some(val) = eval_exact_comb(&n, &k, Some(cx))? {
                            let after = cx.arena.int(val)?;
                            return Ok(Some(Rewrite::simple(after, "arith.comb")));
                        }
                    }
                    _ => {}
                }
            }
            (mathrix_ir::BuiltinFn::Perm, [n_id, k_id]) => {
                let n_node = cx.arena.get(*n_id).clone();
                let k_node = cx.arena.get(*k_id).clone();
                match (n_node, k_node) {
                    (Node::Rational(_), _) | (_, Node::Rational(_)) => {
                        let u = cx.arena.constant(Constant::Undefined)?;
                        return Ok(Some(Rewrite::simple(u, "arith.perm")));
                    }
                    (Node::Integer(n), Node::Integer(_)) if n.is_negative() => {
                        let u = cx.arena.constant(Constant::Undefined)?;
                        return Ok(Some(Rewrite::simple(u, "arith.perm")));
                    }
                    (Node::Integer(n), Node::Integer(k)) => {
                        if let Some(val) = eval_exact_perm(&n, &k, Some(cx))? {
                            let after = cx.arena.int(val)?;
                            return Ok(Some(Rewrite::simple(after, "arith.perm")));
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        Ok(None)
    }
}

/// If positive rational `q` equals `base^k` for an exact integer `k` (`base >= 2`), returns
/// `Some(k)`. Handles both integer powers (`100 = 10^2`) and reciprocals (`1/100 = 10^-2`).
fn exact_log_rational(q: &Rational, base: &Integer) -> Option<i64> {
    if !q.is_positive() || base <= &Integer::one() {
        return None;
    }
    if q.is_one() {
        return Some(0);
    }
    if q.is_integer() {
        exact_log_integer(&q.numer(), base)
    } else if q.numer().is_one() {
        exact_log_integer(&q.denom(), base).map(|k| -k)
    } else {
        None
    }
}

fn exact_log_integer(n: &Integer, base: &Integer) -> Option<i64> {
    let mut cur = n.clone();
    let mut k = 0i64;
    while cur > Integer::one() {
        if !(&cur % base).is_zero() {
            return None;
        }
        cur = &cur / base;
        k = k.checked_add(1)?;
        if k > 10_000 {
            return None;
        }
    }
    if cur.is_one() { Some(k) } else { None }
}

/// Maximum estimated result bit-length for exact `comb(n, k)` / `perm(n, k)` folding (~300k digits)
/// so inputs like `comb(10^9, 5*10^8)` never OOM the worker and remain cleanly symbolic.
const MAX_COMB_PERM_BITS: f64 = 1_000_000.0;
const MAX_COMB_STEPS: u64 = 100_000;
const MAX_PERM_STEPS: u64 = 50_000;

/// Evaluates exact `comb(n, k)` for `n >= 0` using the multiplicative recurrence with OOM bit guard.
/// Returns `Ok(None)` when the exact result would exceed the safe bit/iteration ceiling.
pub(crate) fn eval_exact_comb(
    n: &Integer,
    k: &Integer,
    mut cx: Option<&mut RewriteCtx<'_>>,
) -> Result<Option<Integer>, Interrupted> {
    if n.is_negative() {
        return Ok(None);
    }
    if k.is_negative() || k > n {
        return Ok(Some(Integer::zero()));
    }
    let n_minus_k = n - k;
    let r = if k <= &n_minus_k { k } else { &n_minus_k };
    if r.is_zero() {
        return Ok(Some(Integer::one()));
    }
    if r.is_one() {
        return Ok(Some(n.clone()));
    }
    let Some(r_u64) = r.to_u64() else {
        return Ok(None);
    };
    if r_u64 > MAX_COMB_STEPS {
        return Ok(None);
    }
    // Conservative binary-entropy bit-length bound: `log2(C(n, r)) <= r * log2(e * n / r)`.
    let n_bits = n.bit_len() as f64;
    let r_f = r_u64 as f64;
    let est_bits = r_f * (n_bits - r_f.log2() + std::f64::consts::LOG2_E).max(1.0);
    if !est_bits.is_finite() || est_bits > MAX_COMB_PERM_BITS {
        return Ok(None);
    }

    let base_minus_r = n - r;
    let mut acc = Integer::one();
    for i in 1..=r_u64 {
        if let Some(rcx) = cx.as_deref_mut() {
            rcx.tick()?;
        }
        let step_i = Integer::from(i);
        let num = &base_minus_r + &step_i;
        let prod = acc * num;
        acc = &prod / &step_i;
    }
    Ok(Some(acc))
}

/// Evaluates exact `perm(n, k)` for `n >= 0` with OOM bit/step guard.
/// Returns `Ok(None)` when the exact result would exceed the safe bit/iteration ceiling.
pub(crate) fn eval_exact_perm(
    n: &Integer,
    k: &Integer,
    mut cx: Option<&mut RewriteCtx<'_>>,
) -> Result<Option<Integer>, Interrupted> {
    if n.is_negative() {
        return Ok(None);
    }
    if k.is_negative() || k > n {
        return Ok(Some(Integer::zero()));
    }
    if k.is_zero() {
        return Ok(Some(Integer::one()));
    }
    if k.is_one() {
        return Ok(Some(n.clone()));
    }
    let Some(k_u64) = k.to_u64() else {
        return Ok(None);
    };
    if k_u64 > MAX_PERM_STEPS {
        return Ok(None);
    }
    let est_bits = (k_u64 as f64) * (n.bit_len().max(1) as f64);
    if !est_bits.is_finite() || est_bits > MAX_COMB_PERM_BITS {
        return Ok(None);
    }

    let mut acc = Integer::one();
    for i in 0..k_u64 {
        if let Some(rcx) = cx.as_deref_mut() {
            rcx.tick()?;
        }
        let step_i = Integer::from(i);
        let factor = n - &step_i;
        acc = acc * factor;
    }
    Ok(Some(acc))
}
