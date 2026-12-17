//! Candidate root verification, extraneous-root filtering, deduplication, and strict total-order
//! ascending real root ordering (ADR-0004, ADR-0008).

use std::cmp::Ordering;

use mathrix_ir::{Constant, DomainMode, ExprId, Interrupted, Node, SymbolId};
use mathrix_num::{Ball, Precision};
use mathrix_rules::RewriteCtx;
use mathrix_simplify::{SimplifyGoal, eval_ball, simplify, substitute_symbols};
use mathrix_steps::Assume;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::poly::{contains_undefined, is_exact_zero};

/// Outcome of verifying a single candidate root against the original equation and denominators.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum RootCheck {
    /// Candidate satisfies the original equation and all domain/denominator constraints.
    Valid,
    /// Candidate violates a denominator, real-domain constraint, or fails substitution.
    Extraneous,
    /// Verification could not rigorously decide whether the candidate satisfies the equation or
    /// denominator constraints (caller must refuse honestly when strict verification is required).
    Undecided,
}

/// Verifies `candidate` by substituting `var -> candidate` into every explicit denominator and
/// separately into `orig_lhs` and `orig_rhs` of the original equation.
pub(crate) fn verify_candidate_root(
    rcx: &mut RewriteCtx<'_>,
    orig_lhs: ExprId,
    orig_rhs: ExprId,
    denominators: &[ExprId],
    had_radicals: bool,
    var: SymbolId,
    candidate: ExprId,
) -> Result<RootCheck, Interrupted> {
    rcx.tick()?;
    if contains_undefined(rcx.arena, candidate) {
        return Ok(RootCheck::Extraneous);
    }

    let mut map = FxHashMap::default();
    map.insert(var, candidate);

    // 1. Every original variable-dependent denominator must evaluate to non-zero and defined.
    for &den in denominators {
        let sub_den = substitute_symbols(rcx.arena, den, &map)?;
        let simp_den = simplify(rcx, sub_den, SimplifyGoal::Auto)?;
        if contains_undefined(rcx.arena, simp_den) || is_exact_zero(rcx.arena, simp_den) {
            return Ok(RootCheck::Extraneous);
        }
        let expanded_den = match simplify(rcx, simp_den, SimplifyGoal::Expand) {
            Ok(v) => v,
            Err(Interrupted::BudgetExceeded) => simp_den,
            Err(e) => return Err(e),
        };
        if contains_undefined(rcx.arena, expanded_den) || is_exact_zero(rcx.arena, expanded_den) {
            return Ok(RootCheck::Extraneous);
        }
        let den_free = rcx.arena.free_symbols(rcx.syms, expanded_den);
        let den_has_i = contains_imaginary(rcx.arena, expanded_den);
        if den_free.is_empty() && !den_has_i {
            let empty_env = FxHashMap::default();
            if let Some(ball) =
                eval_ball(rcx.arena, expanded_den, &empty_env, Precision::clamped(384))
            {
                if ball.is_exact_zero() {
                    return Ok(RootCheck::Extraneous);
                }
                if ball.contains_zero() {
                    return Ok(RootCheck::Undecided);
                }
            }
        } else if den_free.is_empty() && den_has_i {
            if let Some((re, im)) = split_complex_linear(rcx, expanded_den)? {
                let empty_env = FxHashMap::default();
                let prec = Precision::clamped(384);
                if let (Some(br), Some(bi)) = (
                    eval_ball(rcx.arena, re, &empty_env, prec),
                    eval_ball(rcx.arena, im, &empty_env, prec),
                ) {
                    if br.is_exact_zero() && bi.is_exact_zero() {
                        return Ok(RootCheck::Extraneous);
                    }
                    if br.contains_zero() && bi.contains_zero() {
                        return Ok(RootCheck::Undecided);
                    }
                }
            }
        } else {
            // Symbolic denominator (depends on parameters): record explicit non-zero assumption.
            rcx.record_assumption(Assume::NonZero(expanded_den));
        }
    }

    // 2. Substitute into `orig_lhs` and `orig_rhs` SEPARATELY so domain errors (e.g. `sqrt(-1)`
    //    in Real mode) cannot cancel out in `lhs - rhs`.
    let sub_lhs = substitute_symbols(rcx.arena, orig_lhs, &map)?;
    let sub_rhs = substitute_symbols(rcx.arena, orig_rhs, &map)?;

    let simp_lhs = simplify(rcx, sub_lhs, SimplifyGoal::Radicals)?;
    let simp_rhs = simplify(rcx, sub_rhs, SimplifyGoal::Radicals)?;

    if contains_undefined(rcx.arena, simp_lhs) || contains_undefined(rcx.arena, simp_rhs) {
        return Ok(RootCheck::Extraneous);
    }

    let diff_raw = rcx.arena.sub(simp_lhs, simp_rhs)?;
    let diff_auto = simplify(rcx, diff_raw, SimplifyGoal::Auto)?;
    if contains_undefined(rcx.arena, diff_auto) {
        return Ok(RootCheck::Extraneous);
    }
    if is_exact_zero(rcx.arena, diff_auto) {
        return Ok(RootCheck::Valid);
    }

    let diff_exp = match simplify(rcx, diff_auto, SimplifyGoal::Expand) {
        Ok(v) => v,
        Err(Interrupted::BudgetExceeded) => diff_auto,
        Err(e) => return Err(e),
    };
    if is_exact_zero(rcx.arena, diff_exp) {
        return Ok(RootCheck::Valid);
    }
    if matches!(
        rcx.arena.get(diff_exp),
        Node::Integer(_) | Node::Rational(_)
    ) {
        return Ok(RootCheck::Extraneous);
    }

    // 3. Rigorous verification for constant real, constant complex, and symbolic residuals.
    let lhs_const = rcx.arena.free_symbols(rcx.syms, simp_lhs).is_empty();
    let rhs_const = rcx.arena.free_symbols(rcx.syms, simp_rhs).is_empty();
    let has_i = contains_imaginary(rcx.arena, simp_lhs)
        || contains_imaginary(rcx.arena, simp_rhs)
        || contains_imaginary(rcx.arena, diff_exp);

    if lhs_const && rhs_const && !has_i {
        let empty_env: FxHashMap<SymbolId, Ball> = FxHashMap::default();
        for bits in [192u32, 384u32] {
            let prec = Precision::clamped(bits);
            let (Some(bl), Some(br)) = (
                eval_ball(rcx.arena, simp_lhs, &empty_env, prec),
                eval_ball(rcx.arena, simp_rhs, &empty_env, prec),
            ) else {
                if rcx.ctx.domain == DomainMode::Real {
                    return Ok(RootCheck::Extraneous);
                }
                return Ok(RootCheck::Undecided);
            };
            if !bl.is_finite() || !br.is_finite() {
                return Ok(RootCheck::Extraneous);
            }
            let diff_ball = bl.sub(&br, prec);
            if diff_ball.excludes_zero() {
                return Ok(RootCheck::Extraneous);
            }
            if bits == 384 && diff_ball.contains_zero() {
                return Ok(RootCheck::Valid);
            }
        }
        return Ok(RootCheck::Undecided);
    }

    if lhs_const && rhs_const && has_i {
        if let Some((re, im)) = split_complex_linear(rcx, diff_exp)? {
            let empty_env: FxHashMap<SymbolId, Ball> = FxHashMap::default();
            for bits in [192u32, 384u32] {
                let prec = Precision::clamped(bits);
                let (Some(br), Some(bi)) = (
                    eval_ball(rcx.arena, re, &empty_env, prec),
                    eval_ball(rcx.arena, im, &empty_env, prec),
                ) else {
                    return Ok(RootCheck::Undecided);
                };
                if !br.is_finite() || !bi.is_finite() {
                    return Ok(RootCheck::Extraneous);
                }
                if br.excludes_zero() || bi.excludes_zero() {
                    return Ok(RootCheck::Extraneous);
                }
                if bits == 384 && br.contains_zero() && bi.contains_zero() {
                    return Ok(RootCheck::Valid);
                }
            }
        }
        return Ok(RootCheck::Undecided);
    }

    // Symbolic expression with unbound parameters: if the equation involved radicals (squaring
    // can introduce parameter-dependent extraneous roots like `sqrt(x) = -1 - a^2`), refuse to
    // blindly accept an unverified residual.
    if had_radicals {
        return Ok(RootCheck::Undecided);
    }
    Ok(RootCheck::Valid)
}

/// Splits an expanded linear complex expression `a + b*i` into `(a, b)` where neither part
/// contains `Constant::I`. Returns `None` if `Constant::I` appears nonlinearly (e.g. inside a
/// radical or transcendent function).
pub(crate) fn split_complex_linear(
    rcx: &mut RewriteCtx<'_>,
    expr: ExprId,
) -> Result<Option<(ExprId, ExprId)>, Interrupted> {
    let terms: Vec<ExprId> = match rcx.arena.get(expr).clone() {
        Node::Add(xs) => xs.to_vec(),
        _ => vec![expr],
    };
    let mut re_terms: Vec<ExprId> = Vec::new();
    let mut im_terms: Vec<ExprId> = Vec::new();
    for t in terms {
        if !contains_imaginary(rcx.arena, t) {
            re_terms.push(t);
            continue;
        }
        match rcx.arena.get(t).clone() {
            Node::Constant(Constant::I) => im_terms.push(rcx.arena.int(1i64)?),
            Node::Mul(fs) => {
                let mut i_count = 0usize;
                let mut coeff_fs = Vec::with_capacity(fs.len());
                for &f in &fs {
                    if matches!(rcx.arena.get(f), Node::Constant(Constant::I)) {
                        i_count += 1;
                    } else if contains_imaginary(rcx.arena, f) {
                        return Ok(None);
                    } else {
                        coeff_fs.push(f);
                    }
                }
                if i_count != 1 {
                    return Ok(None);
                }
                im_terms.push(rcx.arena.mul(coeff_fs)?);
            }
            _ => return Ok(None),
        }
    }
    let re = rcx.arena.add(re_terms)?;
    let im = rcx.arena.add(im_terms)?;
    Ok(Some((re, im)))
}

/// Deduplicates exact/equivalent roots and sorts roots under a strict total order (ascending
/// numerical order for real constants, conjugate sign order for complex constants, deterministic
/// `Arena::cmp` for symbolic roots).
pub(crate) fn sort_and_dedup_roots(
    rcx: &mut RewriteCtx<'_>,
    mut roots: Vec<ExprId>,
) -> Result<Vec<ExprId>, Interrupted> {
    if roots.len() <= 1 {
        return Ok(roots);
    }

    // Deduplicate exact and algebraically equal roots (checking both `Auto` and `Expand` so
    // `(1 + sqrt(2))/2` and `1/2 + sqrt(2)/2` collapse cleanly).
    let mut unique: Vec<ExprId> = Vec::with_capacity(roots.len());
    for r in roots.drain(..) {
        let mut duplicate = false;
        for &u in &unique {
            if u == r {
                duplicate = true;
                break;
            }
            let diff = rcx.arena.sub(u, r)?;
            let simp = simplify(rcx, diff, SimplifyGoal::Auto)?;
            if is_exact_zero(rcx.arena, simp) {
                duplicate = true;
                break;
            }
            let exp_diff = match simplify(rcx, simp, SimplifyGoal::Expand) {
                Ok(v) => v,
                Err(Interrupted::BudgetExceeded) => simp,
                Err(e) => return Err(e),
            };
            if is_exact_zero(rcx.arena, exp_diff) {
                duplicate = true;
                break;
            }
        }
        if !duplicate {
            unique.push(r);
        }
    }

    let arena = &*rcx.arena;
    let syms = rcx.syms;
    unique.sort_by(|&a, &b| cmp_roots_ascending(arena, syms, a, b));
    Ok(unique)
}

/// Strict total-order key partitioning roots into 3 disjoint classes:
/// - Rank `0`: real constants evaluable to a finite 192-bit [`Ball`] (ordered by exact `Ball::mid`).
/// - Rank `1`: complex constants (ordered by imaginary sign `-1 < 0 < +1`).
/// - Rank `2`: symbolic or non-evaluable expressions.
///
/// Every class tie-breaks with deterministic `Arena::cmp`, guaranteeing transitivity and
/// antisymmetry for `slice::sort_by` across arbitrary mixtures of real, complex, and symbolic roots.
enum RootSortClass {
    Real(Ball),
    Complex(i8),
    Symbolic,
}

impl RootSortClass {
    const fn rank(&self) -> u8 {
        match self {
            Self::Real(_) => 0,
            Self::Complex(_) => 1,
            Self::Symbolic => 2,
        }
    }
}

fn classify_root_sort_class(
    arena: &mathrix_ir::Arena,
    syms: &mathrix_ir::SymbolTable,
    id: ExprId,
) -> RootSortClass {
    if !arena.free_symbols(syms, id).is_empty() {
        return RootSortClass::Symbolic;
    }
    if contains_imaginary(arena, id) {
        return RootSortClass::Complex(extract_imag_sign(arena, id).unwrap_or(0));
    }
    let empty_env: FxHashMap<SymbolId, Ball> = FxHashMap::default();
    if let Some(ball) = eval_ball(arena, id, &empty_env, Precision::clamped(192))
        && ball.is_finite()
    {
        return RootSortClass::Real(ball);
    }
    RootSortClass::Symbolic
}

pub(crate) fn cmp_roots_ascending(
    arena: &mathrix_ir::Arena,
    syms: &mathrix_ir::SymbolTable,
    a: ExprId,
    b: ExprId,
) -> Ordering {
    if a == b {
        return Ordering::Equal;
    }
    let ca = classify_root_sort_class(arena, syms, a);
    let cb = classify_root_sort_class(arena, syms, b);
    let rank_ord = ca.rank().cmp(&cb.rank());
    if rank_ord != Ordering::Equal {
        return rank_ord;
    }
    match (ca, cb) {
        (RootSortClass::Real(ba), RootSortClass::Real(bb)) => {
            let mid_ord = ba.mid().partial_cmp(bb.mid()).unwrap_or(Ordering::Equal);
            if mid_ord != Ordering::Equal {
                return mid_ord;
            }
        }
        (RootSortClass::Complex(ia), RootSortClass::Complex(ib)) => {
            let im_ord = ia.cmp(&ib);
            if im_ord != Ordering::Equal {
                return im_ord;
            }
        }
        _ => {}
    }
    arena.cmp(syms, a, b)
}

fn extract_imag_sign(arena: &mathrix_ir::Arena, id: ExprId) -> Option<i8> {
    match arena.get(id) {
        Node::Constant(Constant::I) => Some(1),
        Node::Mul(xs)
            if xs
                .iter()
                .any(|&f| matches!(arena.get(f), Node::Constant(Constant::I))) =>
        {
            let neg = xs.iter().any(|&f| match arena.get(f) {
                Node::Integer(i) => i.is_negative(),
                Node::Rational(r) => r.is_negative(),
                _ => false,
            });
            Some(if neg { -1 } else { 1 })
        }
        Node::Add(terms) => {
            for &t in terms {
                if let Some(sign) = extract_imag_sign(arena, t) {
                    return Some(sign);
                }
            }
            None
        }
        _ => None,
    }
}

pub(crate) fn contains_imaginary(arena: &mathrix_ir::Arena, root: ExprId) -> bool {
    let mut visited = FxHashSet::default();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match arena.get(id) {
            Node::Constant(Constant::I) => return true,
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
