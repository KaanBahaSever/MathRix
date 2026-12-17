use mathrix_ir::{Arena, DomainMode, ExprId, Interrupted, Node, SymbolTable};
use mathrix_num::{Integer, Rational};

/// Maximum bit length allowed when eagerly folding `Integer ^ Integer` (64 Mbit, Contract §6).
pub const MAX_FOLD_POW_BITS: u64 = 64 * 1024 * 1024;

/// Maximum positive integer exponent for `Rational ^ k` folding and binomial expansion.
pub(crate) const MAX_BINOMIAL_EXP: u32 = 64;

/// Extracts a numeric node (`Integer` or `Rational`) as an exact [`Rational`].
pub(crate) fn as_rational(arena: &Arena, id: ExprId) -> Option<Rational> {
    match arena.get(id) {
        Node::Integer(i) => Some(Rational::from_integer(i.clone())),
        Node::Rational(r) => Some(r.clone()),
        _ => None,
    }
}

/// Interns a [`Rational`] (automatically becoming [`Node::Integer`] if integral).
pub(crate) fn intern_rational(arena: &mut Arena, r: Rational) -> Result<ExprId, Interrupted> {
    arena.rat(r)
}

/// Splits a multiplicative term into `(numeric_coeff, remaining_base_factors)`.
///
/// Examples:
/// - `2 * x` → `(2, [x])`
/// - `x` → `(1, [x])`
/// - `-x^2` (`Mul(-1, x^2)`) → `(-1, [x^2])`
/// - `3/2 * x * y` → `(3/2, [x, y])`
/// - `5` → `(5, [])`
pub(crate) fn split_coeff_and_base(arena: &Arena, id: ExprId) -> (Rational, Vec<ExprId>) {
    if let Some(q) = as_rational(arena, id) {
        return (q, Vec::new());
    }
    match arena.get(id) {
        Node::Mul(factors) => {
            let mut coeff = Rational::one();
            let mut rest = Vec::with_capacity(factors.len());
            for &f in factors {
                if let Some(q) = as_rational(arena, f) {
                    coeff = coeff * q;
                } else {
                    rest.push(f);
                }
            }
            (coeff, rest)
        }
        _ => (Rational::one(), vec![id]),
    }
}

/// Rebuilds `coeff * prod(base_factors)` cleanly in SNF (sorted by `Arena::cmp`).
pub(crate) fn rebuild_term(
    arena: &mut Arena,
    syms: &SymbolTable,
    coeff: Rational,
    mut base: Vec<ExprId>,
) -> Result<ExprId, Interrupted> {
    if coeff.is_zero() {
        return arena.int(0i64);
    }
    if base.is_empty() {
        return intern_rational(arena, coeff);
    }
    base.sort_by(|&a, &b| arena.cmp(syms, a, b));
    if coeff.is_one() {
        return arena.mul(base);
    }
    let c_id = intern_rational(arena, coeff)?;
    let mut factors = Vec::with_capacity(base.len() + 1);
    factors.push(c_id);
    factors.extend(base);
    arena.mul(factors)
}

/// Splits a factor into `(base, exponent)` where plain `x` has exponent `1`.
pub(crate) fn split_base_and_exp(arena: &Arena, id: ExprId) -> (ExprId, Option<ExprId>) {
    match arena.get(id) {
        Node::Pow(base, exp) => (*base, Some(*exp)),
        _ => (id, None),
    }
}

/// Returns `true` if `id` is provably non-zero from syntax or recorded symbol assumptions.
pub(crate) fn is_provably_nonzero(arena: &Arena, syms: &SymbolTable, id: ExprId) -> bool {
    match arena.get(id) {
        Node::Integer(i) => !i.is_zero(),
        Node::Rational(r) => !r.is_zero(),
        Node::Constant(c) => !matches!(
            c,
            mathrix_ir::Constant::Undefined
                | mathrix_ir::Constant::True
                | mathrix_ir::Constant::False
        ),
        Node::Symbol(s) => syms.assumptions(*s).is_nonzero(),
        Node::Mul(xs) => xs.iter().all(|&c| is_provably_nonzero(arena, syms, c)),
        Node::Pow(b, _) => is_provably_nonzero(arena, syms, *b),
        _ => false,
    }
}

/// Returns `true` if `id` is provably non-negative (`>= 0`) under the active `domain`.
///
/// In `DomainMode::Complex`, `exp(z)` and even powers `z^(2k)` are NOT necessarily non-negative
/// (e.g. `exp(i*pi) = -1` and `i^2 = -1`), so only literal non-negative numbers, positive real
/// constants, `|...|`, and symbols explicitly assumed non-negative qualify.
pub(crate) fn is_provably_nonnegative(
    arena: &Arena,
    syms: &SymbolTable,
    id: ExprId,
    domain: DomainMode,
) -> bool {
    match arena.get(id) {
        Node::Integer(i) => !i.is_negative(),
        Node::Rational(r) => !r.is_negative(),
        Node::Constant(mathrix_ir::Constant::Pi | mathrix_ir::Constant::E)
        | Node::Apply(mathrix_ir::Func::Builtin(mathrix_ir::BuiltinFn::Abs), _) => true,
        Node::Apply(mathrix_ir::Func::Builtin(mathrix_ir::BuiltinFn::Exp), _) => {
            domain == DomainMode::Real
        }
        Node::Symbol(s) => syms.assumptions(*s).is_nonnegative(),
        Node::Pow(_, exp) => {
            domain == DomainMode::Real
                && matches!(
                    arena.get(*exp),
                    Node::Integer(k) if k.to_i64().is_some_and(|v| v > 0 && v % 2 == 0)
                )
        }
        _ => false,
    }
}

/// Returns `true` if `r`'s reduced denominator is even (e.g., `1/2`, `3/4`).
pub(crate) fn has_even_denom(r: &Rational) -> bool {
    (&r.denom() % &Integer::from(2i64)).is_zero()
}

/// Checks if `id` is the exact rational `1/2`.
pub(crate) fn is_half(arena: &Arena, id: ExprId) -> bool {
    matches!(arena.get(id), Node::Rational(r) if r.numer().is_one() && r.denom() == 2i64)
}

/// Extracts `(outer, inner)` such that `n = outer^k * inner` with `outer >= 1` maximal for
/// small-to-medium positive integers (`n > 0`, `k >= 2`).
///
/// Uses trial division up to `10_000` plus exact `integer_root(k)` check on the cofactor so
/// numbers like `sqrt(8) = 2*sqrt(2)`, `sqrt(72) = 6*sqrt(2)`, `sqrt(10^12 * 3) = 10^6 * sqrt(3)`,
/// and `cbrt(54) = 3*cbrt(2)` all simplify cleanly without hanging on giant composites.
pub(crate) fn extract_perfect_power_factor(n: &Integer, k: u32) -> (Integer, Integer) {
    if n.is_zero() || n.is_one() || k < 2 {
        return (Integer::one(), n.clone());
    }
    // Fast path: check if n itself is an exact k-th power.
    if let Ok((r, true)) = n.integer_root(k) {
        return (r, Integer::one());
    }

    let mut outer = Integer::one();
    let mut leftover_prod = Integer::one();
    let mut rem = n.clone();
    let mut p = 2i64;
    let limit = 10_000i64;

    while p <= limit {
        let p_int = Integer::from(p);
        let pk = p_int.pow_u32(k);
        if pk > rem {
            break;
        }
        let mut count = 0u32;
        while (&rem % &p_int).is_zero() {
            rem = &rem / &p_int;
            count += 1;
        }
        if count > 0 {
            let groups = count / k;
            let leftover = count % k;
            if groups > 0 {
                outer = outer * p_int.pow_u32(groups);
            }
            if leftover > 0 {
                leftover_prod = leftover_prod * p_int.pow_u32(leftover);
            }
            // Check if the unfactored cofactor `rem` is itself a perfect k-th power.
            // Keeping `leftover_prod` separate ensures e.g. `2 * 10007^2` exposes `rem = 10007^2`
            // right after dividing out `p = 2`.
            if !rem.is_one()
                && let Ok((r, true)) = rem.integer_root(k)
            {
                outer = outer * r;
                rem = Integer::one();
                break;
            }
        }
        p = if p == 2 { 3 } else { p + 2 };
    }

    (outer, leftover_prod * rem)
}
