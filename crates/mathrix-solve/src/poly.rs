//! Polynomial coefficient extraction, denominator scanning, and real-sign helpers for
//! [`crate::solve`].

use mathrix_ir::{
    Arena, BuiltinFn, Constant, DomainMode, ExprId, Func, Interrupted, Node, SymbolId,
};
use mathrix_num::{Ball, Integer, Precision};
use mathrix_rules::RewriteCtx;
use mathrix_simplify::{SimplifyGoal, eval_ball, simplify};
use rustc_hash::{FxHashMap, FxHashSet};

/// Maximum polynomial degree extracted directly into a coefficient vector.
pub(crate) const MAX_POLY_DEGREE: usize = 16;

/// Three-valued real sign classification of a `CoreIR` expression.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum RealSign {
    Positive,
    Zero,
    Negative,
    Unknown,
}

/// Returns `true` if `id` contains `var` anywhere in its DAG (iterative, stack-safe).
pub(crate) fn depends_on(arena: &Arena, root: ExprId, var: SymbolId) -> bool {
    let mut visited = FxHashSet::default();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match arena.get(id) {
            Node::Symbol(s) if *s == var => return true,
            Node::Symbol(_)
            | Node::Integer(_)
            | Node::Rational(_)
            | Node::Constant(_)
            | Node::Str(_) => {}
            Node::Matrix { entries, .. } => stack.extend(entries.iter().copied()),
            Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => {
                stack.extend(xs.iter().copied());
            }
            Node::Pow(a, b) | Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
        }
    }
    false
}

/// Returns `true` if `id` contains `Constant::Undefined` anywhere in its DAG.
pub(crate) fn contains_undefined(arena: &Arena, root: ExprId) -> bool {
    let mut visited = FxHashSet::default();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match arena.get(id) {
            Node::Constant(Constant::Undefined) => return true,
            Node::Constant(_)
            | Node::Integer(_)
            | Node::Rational(_)
            | Node::Symbol(_)
            | Node::Str(_) => {}
            Node::Matrix { entries, .. } => stack.extend(entries.iter().copied()),
            Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => {
                stack.extend(xs.iter().copied());
            }
            Node::Pow(a, b) | Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
        }
    }
    false
}

/// Returns `true` if `id` is exact integer `0`.
#[inline]
pub(crate) fn is_exact_zero(arena: &Arena, id: ExprId) -> bool {
    matches!(arena.get(id), Node::Integer(i) if i.is_zero())
}

/// Classifies the real sign of `expr` using exact numeric inspection and rigorous Ball arithmetic.
pub(crate) fn classify_real_sign(arena: &Arena, expr: ExprId) -> RealSign {
    match arena.get(expr) {
        Node::Integer(i) => {
            if i.is_zero() {
                return RealSign::Zero;
            }
            return if i.is_positive() {
                RealSign::Positive
            } else {
                RealSign::Negative
            };
        }
        Node::Rational(r) => {
            if r.is_zero() {
                return RealSign::Zero;
            }
            return if r.is_positive() {
                RealSign::Positive
            } else {
                RealSign::Negative
            };
        }
        Node::Constant(Constant::Undefined) => return RealSign::Unknown,
        _ => {}
    }

    let empty_env: FxHashMap<SymbolId, Ball> = FxHashMap::default();
    for bits in [128u32, 256u32] {
        let prec = Precision::clamped(bits);
        let Some(ball) = eval_ball(arena, expr, &empty_env, prec) else {
            return RealSign::Unknown;
        };
        if !ball.is_finite() {
            return RealSign::Unknown;
        }
        if ball.is_exact_zero() {
            return RealSign::Zero;
        }
        if ball.is_strictly_positive() {
            return RealSign::Positive;
        }
        if ball.is_strictly_negative() {
            return RealSign::Negative;
        }
    }
    RealSign::Unknown
}

/// Extracts polynomial coefficients `[c_0, c_1, ..., c_d]` (in `var`) from an expanded `CoreIR`
/// expression, where every `c_k` is free of `var` and `c_d != 0` (or `[0]` for the zero
/// polynomial). Returns `None` if `expr` is non-polynomial in `var` or exceeds `MAX_POLY_DEGREE`.
pub(crate) fn extract_polynomial(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
) -> Result<Option<Vec<ExprId>>, Interrupted> {
    let mut buckets: Vec<Vec<ExprId>> = Vec::new();
    let terms: Vec<ExprId> = match rcx.arena.get(expr).clone() {
        Node::Add(xs) => xs.to_vec(),
        _ => vec![expr],
    };

    for term in terms {
        rcx.tick()?;
        let Some((deg, coeff)) = split_monomial(rcx.arena, term, var)? else {
            return Ok(None);
        };
        if deg > MAX_POLY_DEGREE {
            return Ok(None);
        }
        if buckets.len() <= deg {
            buckets.resize_with(deg + 1, Vec::new);
        }
        buckets[deg].push(coeff);
    }

    let mut coeffs = Vec::with_capacity(buckets.len().max(1));
    for bucket in buckets {
        let sum = if bucket.is_empty() {
            rcx.arena.int(0i64)?
        } else {
            let raw = rcx.arena.add(bucket)?;
            simplify(rcx, raw, SimplifyGoal::Auto)?
        };
        coeffs.push(sum);
    }

    while coeffs.len() > 1 && is_exact_zero(rcx.arena, *coeffs.last().expect("len > 1")) {
        coeffs.pop();
    }
    if coeffs.is_empty() {
        coeffs.push(rcx.arena.int(0i64)?);
    }
    Ok(Some(coeffs))
}

fn split_monomial(
    arena: &mut Arena,
    term: ExprId,
    var: SymbolId,
) -> Result<Option<(usize, ExprId)>, Interrupted> {
    if !depends_on(arena, term, var) {
        return Ok(Some((0, term)));
    }
    match arena.get(term).clone() {
        Node::Symbol(s) if s == var => Ok(Some((1, arena.int(1i64)?))),
        Node::Pow(base, exp) => {
            if matches!(arena.get(base), Node::Symbol(s) if *s == var)
                && let Node::Integer(k) = arena.get(exp)
                && let Some(d) = k.to_u32()
                && (d as usize) <= MAX_POLY_DEGREE
            {
                return Ok(Some((d as usize, arena.int(1i64)?)));
            }
            Ok(None)
        }
        Node::Mul(factors) => {
            let mut deg: usize = 0;
            let mut coeff_factors = Vec::with_capacity(factors.len());
            for &f in &factors {
                if !depends_on(arena, f, var) {
                    coeff_factors.push(f);
                    continue;
                }
                match arena.get(f) {
                    Node::Symbol(s) if *s == var => {
                        deg = deg.saturating_add(1);
                    }
                    Node::Pow(base, exp) if matches!(arena.get(*base), Node::Symbol(s) if *s == var) =>
                    {
                        let Node::Integer(k) = arena.get(*exp) else {
                            return Ok(None);
                        };
                        let Some(d) = k.to_u32() else {
                            return Ok(None);
                        };
                        deg = deg.saturating_add(d as usize);
                    }
                    _ => return Ok(None),
                }
                if deg > MAX_POLY_DEGREE {
                    return Ok(None);
                }
            }
            let coeff = arena.mul(coeff_factors)?;
            Ok(Some((deg, coeff)))
        }
        _ => Ok(None),
    }
}

/// Collects all variable-dependent denominators `(base, max_positive_power)` arising from
/// `Pow(base, -k)` (positive integer `k`) anywhere in `root`.
pub(crate) fn collect_var_denominators(
    arena: &Arena,
    root: ExprId,
    var: SymbolId,
) -> Vec<(ExprId, u32)> {
    let mut visited = FxHashSet::default();
    let mut stack = vec![root];
    let mut out: Vec<(ExprId, u32)> = Vec::new();

    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match arena.get(id) {
            Node::Pow(base, exp) => {
                if depends_on(arena, *base, var)
                    && let Node::Integer(k) = arena.get(*exp)
                    && k.is_negative()
                    && let Some(pos_k) = (-k.clone()).to_u32()
                    && pos_k <= 8
                {
                    if let Some(entry) = out.iter_mut().find(|(b, _)| *b == *base) {
                        entry.1 = entry.1.max(pos_k);
                    } else {
                        out.push((*base, pos_k));
                    }
                }
                stack.push(*base);
                stack.push(*exp);
            }
            Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => {
                stack.extend(xs.iter().copied());
            }
            Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
            Node::Integer(_)
            | Node::Rational(_)
            | Node::Symbol(_)
            | Node::Constant(_)
            | Node::Str(_) => {}
            Node::Matrix { entries, .. } => stack.extend(entries.iter().copied()),
        }
    }
    out
}

/// Checks if `expr` contains a square root (`Pow(_, 1/2)`) whose radicand depends on `var`.
pub(crate) fn contains_var_sqrt(arena: &Arena, root: ExprId, var: SymbolId) -> bool {
    let mut visited = FxHashSet::default();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match arena.get(id) {
            Node::Pow(base, exp) => {
                if is_half_rat(arena, *exp) && depends_on(arena, *base, var) {
                    return true;
                }
                stack.push(*base);
                stack.push(*exp);
            }
            Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => {
                stack.extend(xs.iter().copied());
            }
            Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
            Node::Integer(_)
            | Node::Rational(_)
            | Node::Symbol(_)
            | Node::Constant(_)
            | Node::Str(_) => {}
            Node::Matrix { entries, .. } => stack.extend(entries.iter().copied()),
        }
    }
    false
}

/// Returns `true` if `id` is the exact rational `1/2`.
#[inline]
pub(crate) fn is_half_rat(arena: &Arena, id: ExprId) -> bool {
    matches!(arena.get(id), Node::Rational(r) if r.numer().is_one() && r.denom() == 2i64)
}

/// Returns `true` if `root` contains ANY `var`-dependent subexpression whose natural domain is
/// strictly smaller than the full active `domain` (preventing false `SolutionSet::AllReals`
/// claims on domain-restricted identities like `ln(x) = ln(x)`, `0*ln(x) = 0`, `x^0 = 1`,
/// `tan(x) - tan(x) = 0`, `x^(1/4) - x^(1/4) = 0`, `0^x = 0^x`, `(x-1)/(x-1) = 1`).
pub(crate) fn has_var_domain_restriction(
    arena: &Arena,
    root: ExprId,
    var: SymbolId,
    domain: DomainMode,
) -> bool {
    let mut visited = FxHashSet::default();
    let mut stack = vec![root];
    let two = Integer::from(2i64);

    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match arena.get(id) {
            Node::Pow(base, exp) => {
                let base_dep = depends_on(arena, *base, var);
                let exp_dep = depends_on(arena, *exp, var);
                if base_dep || exp_dep {
                    match arena.get(*exp) {
                        Node::Integer(k) => {
                            // `f(x)^(-k)` excludes `f(x) = 0`; `f(x)^0` excludes `f(x) = 0`.
                            if !k.is_positive() && base_dep {
                                return true;
                            }
                        }
                        Node::Rational(r) => {
                            // Negative rational power excludes `base = 0`; even-denominator power
                            // (`x^(1/2)`, `x^(1/4)`, `x^(3/2)`) excludes `base < 0` in Real mode.
                            if r.is_negative() && base_dep {
                                return true;
                            }
                            if domain == DomainMode::Real
                                && (&r.denom() % &two).is_zero()
                                && base_dep
                            {
                                return true;
                            }
                        }
                        _ => {
                            // Variable or non-integer exponent (e.g. `0^x`, `x^x`, `x^(1/4)` before
                            // rational folding, `x^(a)`): domain-restricted!
                            return true;
                        }
                    }
                }
                stack.push(*base);
                stack.push(*exp);
            }
            Node::Apply(Func::Builtin(bf), args) => {
                let any_dep = args.iter().any(|&a| depends_on(arena, a, var));
                if any_dep
                    && matches!(
                        bf,
                        BuiltinFn::Ln | BuiltinFn::Log10 | BuiltinFn::LogBase | BuiltinFn::Tan
                    )
                {
                    return true;
                }
                stack.extend(args.iter().copied());
            }
            Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => {
                stack.extend(xs.iter().copied());
            }
            Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
            Node::Integer(_)
            | Node::Rational(_)
            | Node::Symbol(_)
            | Node::Constant(_)
            | Node::Str(_) => {}
            Node::Matrix { entries, .. } => stack.extend(entries.iter().copied()),
        }
    }
    false
}
