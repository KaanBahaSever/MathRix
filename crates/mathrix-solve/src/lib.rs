#![forbid(unsafe_code)]

//! Step-by-step exact algebraic equation solver with mandatory extraneous-root verification
//! (ADR-0005, ADR-0008).
//!
//! Supported equation classes (Sprint 3):
//! 1. Constant identities (`0 = 0` → `AllReals`) and contradictions (`0 = 5` → `NoSolution`).
//! 2. Linear equations (`a·x + b = 0`, exact numeric or symbolic coefficients).
//! 3. Quadratic equations (`a·x² + b·x + c = 0`, exact simplified radical roots in ascending
//!    order; `DomainMode::Real` sets `complex_hint = true` when `Δ < 0`, `DomainMode::Complex`
//!    emits exact conjugate roots using `Constant::I`).
//! 4. Factored products (`P·Q = 0` → deduplicated ascending union).
//! 5. Pure powers (`a·x^n + b = 0`), common `x^k` factors, and biquadratics (`a·x^4 + b·x^2 + c`).
//! 6. Rational equations (denominator clearing + mandatory non-zero denominator filter).
//! 7. Square-root radical equations (`sqrt(A) = B`, `sqrt(A) = sqrt(B)` + mandatory substitution
//!    extraneous-root filter).
//! 8. Absolute-value equations (`|A| = c` case split).

mod poly;
mod verify;

use mathrix_ir::{
    BuiltinFn, Constant, DomainMode, ExprId, Func, Interrupted, Node, RelOp, SymbolId,
};
use mathrix_num::{Ball, Integer, Precision, Rational};
use mathrix_rules::RewriteCtx;
use mathrix_simplify::{SimplifyGoal, eval_ball, simplify};
use mathrix_steps::{Assume, ExprPath, RuleId, Step, StepKind, StepLevel, Template};
use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use crate::poly::{
    RealSign, classify_real_sign, collect_var_denominators, contains_undefined, contains_var_sqrt,
    depends_on, extract_polynomial, has_var_domain_restriction, is_exact_zero, is_half_rat,
};
use crate::verify::{
    RootCheck, contains_imaginary, sort_and_dedup_roots, split_complex_linear,
    verify_candidate_root,
};

/// Maximum recursive solver depth (guards nested absolute-value / radical / factored splits).
const MAX_SOLVE_DEPTH: u32 = 12;

/// Canonical Sprint 3 solver `RuleId`s that must exist in `locales/{en,tr}.toml` under `[steps]`.
pub const SPRINT3_SOLVE_RULE_IDS: &[RuleId] = &[
    RuleId("solve.move_to_lhs"),
    RuleId("solve.constant_identity"),
    RuleId("solve.constant_contradiction"),
    RuleId("solve.linear_isolate"),
    RuleId("solve.quadratic_discriminant"),
    RuleId("solve.quadratic_formula"),
    RuleId("solve.quadratic_double_root"),
    RuleId("solve.quadratic_no_real_roots"),
    RuleId("solve.quadratic_complex_roots"),
    RuleId("solve.zero_product"),
    RuleId("solve.pure_power"),
    RuleId("solve.clear_denominators"),
    RuleId("solve.square_radical"),
    RuleId("solve.abs_split"),
    RuleId("solve.abs_negative"),
    RuleId("solve.extraneous_check"),
    RuleId("solve.extraneous_reject"),
];

/// Result set returned by [`solve`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SolutionSet {
    /// Finite set of exact verified roots (sorted in ascending real order when real).
    Finite(Vec<ExprId>),
    /// Equation is an identity satisfied for all valid values in the domain (e.g. `0 = 0`).
    AllReals,
    /// Equation has no solution in the active domain.
    NoSolution,
    /// Outside the exact solver's current scope (honest refusal, never guesses).
    Unsupported,
}

/// Full outcome of [`solve`], including rejected extraneous candidates and complex-domain hint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SolveOutcome {
    /// Verified exact solution set.
    pub solutions: SolutionSet,
    /// Candidate roots rejected by substitution or denominator/domain verification.
    pub extraneous: Vec<ExprId>,
    /// `true` when `DomainMode::Real` found no real solutions due to a negative discriminant or
    /// even root of a negative number (prompts the calm `"Compute in ℂ"` chip).
    pub complex_hint: bool,
}

impl SolveOutcome {
    fn no_solution(complex_hint: bool) -> Self {
        Self {
            solutions: SolutionSet::NoSolution,
            extraneous: Vec::new(),
            complex_hint,
        }
    }

    fn unsupported() -> Self {
        Self {
            solutions: SolutionSet::Unsupported,
            extraneous: Vec::new(),
            complex_hint: false,
        }
    }
}

/// Solves `equation` for `var`, recording localized pedagogical steps into `rcx.sink`.
///
/// Accepts either an explicit equality `Rel(RelOp::Eq, lhs, rhs)` or a bare expression `expr`
/// (interpreted as `expr = 0`). Rejects non-equality relations honestly as
/// [`SolutionSet::Unsupported`].
pub fn solve(
    rcx: &mut RewriteCtx<'_>,
    equation: ExprId,
    var: SymbolId,
) -> Result<SolveOutcome, Interrupted> {
    rcx.tick()?;
    let (orig_lhs, orig_rhs) = match rcx.arena.get(equation).clone() {
        Node::Rel(RelOp::Eq, lhs, rhs) => (lhs, rhs),
        Node::Rel(_, _, _) => return Ok(SolveOutcome::unsupported()),
        _ => (equation, rcx.arena.int(0i64)?),
    };

    if contains_undefined(rcx.arena, orig_lhs) || contains_undefined(rcx.arena, orig_rhs) {
        return Ok(SolveOutcome::no_solution(false));
    }

    // Collect variable-dependent denominators from the ORIGINAL equation so extraneous roots
    // causing division by zero are always caught, even if algebraic simplification cancels them.
    let mut orig_denoms: Vec<ExprId> = collect_var_denominators(rcx.arena, orig_lhs, var)
        .into_iter()
        .map(|(b, _)| b)
        .collect();
    for (b, _) in collect_var_denominators(rcx.arena, orig_rhs, var) {
        if !orig_denoms.contains(&b) {
            orig_denoms.push(b);
        }
    }
    let had_radicals =
        contains_var_sqrt(rcx.arena, orig_lhs, var) || contains_var_sqrt(rcx.arena, orig_rhs, var);
    let has_domain_restriction =
        has_var_domain_restriction(rcx.arena, orig_lhs, var, rcx.ctx.domain)
            || has_var_domain_restriction(rcx.arena, orig_rhs, var, rcx.ctx.domain);

    let mut outcome = solve_inner(rcx, orig_lhs, orig_rhs, var, 0)?;

    // Domain-restricted identities (`(x-1)/(x-1) = 1`, `sqrt(x) = sqrt(x)`, `ln(x) = ln(x)`,
    // `0*ln(x) = 0`, `x^0 = 1`, `tan(x) - tan(x) = 0`, `x^(1/4) - x^(1/4) = 0`) hold ONLY on
    // a restricted/punctured subset of the domain, NEVER unconditionally on all of ℝ / ℂ.
    if outcome.solutions == SolutionSet::AllReals
        && (!orig_denoms.is_empty()
            || had_radicals
            || has_domain_restriction
            || !rcx.assumptions().is_empty())
    {
        return Ok(SolveOutcome::unsupported());
    }

    // Mandatory verification pass whenever denominators, radicals, or finite candidates exist.
    if let SolutionSet::Finite(candidates) = outcome.solutions {
        let needs_strict_check = !orig_denoms.is_empty() || had_radicals;
        if needs_strict_check && !candidates.is_empty() {
            record_step(
                rcx,
                "solve.extraneous_check",
                StepKind::Verify,
                StepLevel::Standard,
                equation,
                equation,
                Template::simple("solve.extraneous_check"),
            );
        }

        let mut verified = Vec::with_capacity(candidates.len());
        let mut extraneous = outcome.extraneous;
        for cand in candidates {
            rcx.tick()?;
            match verify_candidate_root(
                rcx,
                orig_lhs,
                orig_rhs,
                &orig_denoms,
                had_radicals,
                var,
                cand,
            )? {
                RootCheck::Valid => verified.push(cand),
                RootCheck::Undecided => {
                    if needs_strict_check {
                        return Ok(SolveOutcome::unsupported());
                    }
                    verified.push(cand);
                }
                RootCheck::Extraneous => {
                    record_step(
                        rcx,
                        "solve.extraneous_reject",
                        StepKind::Verify,
                        StepLevel::Standard,
                        cand,
                        cand,
                        Template::with_expr("solve.extraneous_reject", cand),
                    );
                    if !extraneous.contains(&cand) {
                        extraneous.push(cand);
                    }
                }
            }
        }

        verified = sort_and_dedup_roots(rcx, verified)?;
        extraneous = sort_and_dedup_roots(rcx, extraneous)?;
        outcome.extraneous = extraneous;
        outcome.solutions = if verified.is_empty() {
            SolutionSet::NoSolution
        } else {
            SolutionSet::Finite(verified)
        };
    }

    Ok(outcome)
}

fn solve_inner(
    rcx: &mut RewriteCtx<'_>,
    lhs: ExprId,
    rhs: ExprId,
    var: SymbolId,
    depth: u32,
) -> Result<SolveOutcome, Interrupted> {
    rcx.tick()?;
    if depth >= MAX_SOLVE_DEPTH {
        return Ok(SolveOutcome::unsupported());
    }

    // 1. Absolute-value equation `|A| = c` / `c = |A|` / `|A| - c = 0`.
    if let Some(res) = try_solve_abs(rcx, lhs, rhs, var, depth)? {
        return Ok(res);
    }

    // 2. Move everything to LHS: `diff = lhs - rhs = 0`.
    let diff_raw = if is_exact_zero(rcx.arena, rhs) {
        lhs
    } else {
        let d = rcx.arena.sub(lhs, rhs)?;
        let zero = rcx.arena.int(0i64)?;
        let before = rcx.arena.rel(RelOp::Eq, lhs, rhs)?;
        let after = rcx.arena.rel(RelOp::Eq, d, zero)?;
        record_step(
            rcx,
            "solve.move_to_lhs",
            StepKind::Rewrite,
            StepLevel::Student,
            before,
            after,
            Template::simple("solve.move_to_lhs"),
        );
        d
    };

    let diff = simplify(rcx, diff_raw, SimplifyGoal::Auto)?;
    if contains_undefined(rcx.arena, diff) {
        return Ok(SolveOutcome::no_solution(false));
    }

    // 3. Radical equation `k*sqrt(A) + B = 0` or `k1*sqrt(A) + k2*sqrt(B) = 0`.
    if contains_var_sqrt(rcx.arena, diff, var)
        && let Some(res) = try_solve_radical(rcx, diff, var, depth)?
    {
        return Ok(res);
    }

    // 4. Rational equation: clear variable-dependent denominators.
    //    Cancel per-term under `SimplifyGoal::Auto` BEFORE expanding so `DistributeRule` never
    //    splits `(x - 1)` before `(x - 1) * (x - 1)^(-1) = 1` cancels!
    let denoms = collect_var_denominators(rcx.arena, diff, var);
    if !denoms.is_empty() {
        let lcd = build_minimal_lcd(rcx, &denoms)?;
        let lcd_expanded = match simplify(rcx, lcd, SimplifyGoal::Expand) {
            Ok(v) => v,
            Err(Interrupted::BudgetExceeded) => lcd,
            Err(e) => return Err(e),
        };
        let raw_terms: Vec<ExprId> = match rcx.arena.get(diff).clone() {
            Node::Add(xs) => xs.to_vec(),
            _ => vec![diff],
        };
        let mut cleared_terms = Vec::with_capacity(raw_terms.len());
        for t in raw_terms {
            // Try cancelling against factored `lcd` first; if any denominator still remains
            // (e.g., `(x^2 - 1)^(-1)` against `(x - 1)*(x + 1)`), retry with `lcd_expanded`.
            let prod1 = rcx.arena.mul(vec![t, lcd])?;
            let c1 = simplify(rcx, prod1, SimplifyGoal::Auto)?;
            let cleared_t = if collect_var_denominators(rcx.arena, c1, var).is_empty() {
                c1
            } else {
                let prod2 = rcx.arena.mul(vec![t, lcd_expanded])?;
                simplify(rcx, prod2, SimplifyGoal::Auto)?
            };
            cleared_terms.push(cleared_t);
        }
        let cleared_sum = rcx.arena.add(cleared_terms)?;
        let cleared = simplify(rcx, cleared_sum, SimplifyGoal::Expand)?;
        record_step(
            rcx,
            "solve.clear_denominators",
            StepKind::Rewrite,
            StepLevel::Engineer,
            diff,
            cleared,
            Template::simple("solve.clear_denominators"),
        );
        // Only recurse if denominators actually disappeared (avoid infinite loop).
        if collect_var_denominators(rcx.arena, cleared, var).is_empty() {
            let zero = rcx.arena.int(0i64)?;
            return solve_inner(rcx, cleared, zero, var, depth + 1);
        }
        return Ok(SolveOutcome::unsupported());
    }

    // 5. Factored product `P * Q * ... = 0` or positive integer power `P^k = 0`.
    match rcx.arena.get(diff).clone() {
        Node::Mul(factors) => {
            let mut const_factors = Vec::new();
            let mut var_factors = Vec::new();
            for &f in &factors {
                if depends_on(rcx.arena, f, var) {
                    var_factors.push(f);
                } else {
                    const_factors.push(f);
                }
            }
            // Before stripping any non-`var` factor, verify it cannot silently be 0!
            if !var_factors.is_empty() {
                for cf in const_factors {
                    match guard_nonzero_coeff(rcx, cf)? {
                        CoeffGuard::Zero => {
                            return Ok(SolveOutcome {
                                solutions: SolutionSet::AllReals,
                                extraneous: Vec::new(),
                                complex_hint: false,
                            });
                        }
                        CoeffGuard::UndecidedConstant => return Ok(SolveOutcome::unsupported()),
                        CoeffGuard::NonZero => {}
                    }
                }
            }
            if var_factors.len() >= 2 {
                record_step(
                    rcx,
                    "solve.zero_product",
                    StepKind::Strategy,
                    StepLevel::Standard,
                    diff,
                    diff,
                    Template::simple("solve.zero_product"),
                );
                let zero = rcx.arena.int(0i64)?;
                let mut all_roots = Vec::new();
                let mut all_extra = Vec::new();
                let mut any_complex_hint = false;
                let mut any_unsupported = false;
                let mut any_all_reals = false;

                for fac in var_factors {
                    let sub = solve_inner(rcx, fac, zero, var, depth + 1)?;
                    any_complex_hint |= sub.complex_hint;
                    all_extra.extend(sub.extraneous);
                    match sub.solutions {
                        SolutionSet::AllReals => any_all_reals = true,
                        SolutionSet::Finite(rs) => all_roots.extend(rs),
                        SolutionSet::NoSolution => {}
                        SolutionSet::Unsupported => any_unsupported = true,
                    }
                }
                if any_unsupported {
                    return Ok(SolveOutcome::unsupported());
                }
                if any_all_reals {
                    return Ok(SolveOutcome {
                        solutions: SolutionSet::AllReals,
                        extraneous: all_extra,
                        complex_hint: false,
                    });
                }
                let sorted = sort_and_dedup_roots(rcx, all_roots)?;
                let is_empty = sorted.is_empty();
                return Ok(SolveOutcome {
                    solutions: if is_empty {
                        SolutionSet::NoSolution
                    } else {
                        SolutionSet::Finite(sorted)
                    },
                    extraneous: all_extra,
                    complex_hint: any_complex_hint && is_empty,
                });
            }
        }
        Node::Pow(base, exp) => {
            if depends_on(rcx.arena, base, var)
                && let Node::Integer(k) = rcx.arena.get(exp)
                && k.is_positive()
            {
                let zero = rcx.arena.int(0i64)?;
                return solve_inner(rcx, base, zero, var, depth + 1);
            }
        }
        _ => {}
    }

    // 6. Expand into polynomial form `c_0 + c_1*x + ... + c_d*x^d = 0`.
    let expanded = match simplify(rcx, diff, SimplifyGoal::Expand) {
        Ok(v) => v,
        Err(Interrupted::BudgetExceeded) => diff,
        Err(e) => return Err(e),
    };

    let Some(coeffs) = extract_polynomial(rcx, expanded, var)? else {
        return Ok(SolveOutcome::unsupported());
    };

    solve_polynomial(rcx, expanded, &coeffs, var, depth)
}

fn solve_polynomial(
    rcx: &mut RewriteCtx<'_>,
    poly_expr: ExprId,
    coeffs: &[ExprId],
    var: SymbolId,
    depth: u32,
) -> Result<SolveOutcome, Interrupted> {
    rcx.tick()?;
    if depth >= MAX_SOLVE_DEPTH {
        return Ok(SolveOutcome::unsupported());
    }
    let deg = coeffs.len().saturating_sub(1);

    match deg {
        // Constant equation `c_0 = 0`.
        0 => solve_constant_zero(rcx, coeffs[0]),
        // Linear equation `c_1 * x + c_0 = 0` => `x = -c_0 / c_1`.
        1 => {
            let c0 = coeffs[0];
            let c1 = coeffs[1];
            match guard_nonzero_coeff(rcx, c1)? {
                CoeffGuard::Zero => return solve_constant_zero(rcx, c0),
                CoeffGuard::UndecidedConstant => return Ok(SolveOutcome::unsupported()),
                CoeffGuard::NonZero => {}
            }
            let neg_c0 = rcx.arena.neg(c0)?;
            let raw_root = rcx.arena.div(neg_c0, c1)?;
            let root = simplify(rcx, raw_root, SimplifyGoal::Radicals)?;
            record_step(
                rcx,
                "solve.linear_isolate",
                StepKind::Rewrite,
                StepLevel::Standard,
                poly_expr,
                root,
                Template::simple("solve.linear_isolate"),
            );
            Ok(SolveOutcome {
                solutions: SolutionSet::Finite(vec![root]),
                extraneous: Vec::new(),
                complex_hint: false,
            })
        }
        // Quadratic equation `a*x^2 + b*x + c = 0`.
        2 => solve_quadratic(rcx, poly_expr, coeffs[2], coeffs[1], coeffs[0]),
        // Higher-degree structured cases: common `x^k`, pure power `a*x^n + c_0 = 0`, biquadratic.
        _ => {
            // Factor out `x^k` if `c_0 == 0`.
            if is_exact_zero(rcx.arena, coeffs[0]) {
                let first_nz = coeffs
                    .iter()
                    .position(|&c| !is_exact_zero(rcx.arena, c))
                    .unwrap_or(coeffs.len());
                let zero_root = rcx.arena.int(0i64)?;
                let mut roots = vec![zero_root];
                let reduced_coeffs = &coeffs[first_nz..];
                let reduced_poly = build_poly_expr(rcx, reduced_coeffs, var)?;
                record_step(
                    rcx,
                    "solve.zero_product",
                    StepKind::Strategy,
                    StepLevel::Standard,
                    poly_expr,
                    reduced_poly,
                    Template::simple("solve.zero_product"),
                );
                let sub = solve_polynomial(rcx, reduced_poly, reduced_coeffs, var, depth + 1)?;
                match sub.solutions {
                    SolutionSet::Finite(rs) => roots.extend(rs),
                    SolutionSet::NoSolution => {}
                    SolutionSet::AllReals => return Ok(sub),
                    SolutionSet::Unsupported => return Ok(SolveOutcome::unsupported()),
                }
                let sorted = sort_and_dedup_roots(rcx, roots)?;
                return Ok(SolveOutcome {
                    solutions: SolutionSet::Finite(sorted),
                    extraneous: sub.extraneous,
                    complex_hint: false,
                });
            }

            // Pure power `a*x^n + c_0 = 0` (all middle coefficients 0).
            let middle_zero = coeffs[1..deg].iter().all(|&c| is_exact_zero(rcx.arena, c));
            if middle_zero {
                return solve_pure_power(rcx, poly_expr, coeffs[deg], coeffs[0], deg as u32);
            }

            // Biquadratic `a*x^4 + b*x^2 + c = 0`.
            if deg == 4
                && is_exact_zero(rcx.arena, coeffs[1])
                && is_exact_zero(rcx.arena, coeffs[3])
            {
                let u_outcome = solve_quadratic(rcx, poly_expr, coeffs[4], coeffs[2], coeffs[0])?;
                return match u_outcome.solutions {
                    SolutionSet::Finite(u_roots) => {
                        let mut x_roots = Vec::new();
                        let mut any_complex = false;
                        let one = rcx.arena.int(1i64)?;
                        for u in u_roots {
                            let neg_u = rcx.arena.neg(u)?;
                            let sub = solve_pure_power(rcx, poly_expr, one, neg_u, 2)?;
                            any_complex |= sub.complex_hint;
                            match sub.solutions {
                                SolutionSet::Finite(rs) => x_roots.extend(rs),
                                SolutionSet::NoSolution => {}
                                SolutionSet::AllReals => {
                                    return Ok(SolveOutcome {
                                        solutions: SolutionSet::AllReals,
                                        extraneous: Vec::new(),
                                        complex_hint: false,
                                    });
                                }
                                SolutionSet::Unsupported => return Ok(SolveOutcome::unsupported()),
                            }
                        }
                        let sorted = sort_and_dedup_roots(rcx, x_roots)?;
                        let is_empty = sorted.is_empty();
                        Ok(SolveOutcome {
                            solutions: if is_empty {
                                SolutionSet::NoSolution
                            } else {
                                SolutionSet::Finite(sorted)
                            },
                            extraneous: Vec::new(),
                            complex_hint: any_complex && is_empty,
                        })
                    }
                    other => Ok(SolveOutcome {
                        solutions: other,
                        extraneous: u_outcome.extraneous,
                        complex_hint: u_outcome.complex_hint,
                    }),
                };
            }

            Ok(SolveOutcome::unsupported())
        }
    }
}

/// Classification of a leading or constant factor before dividing/stripping it.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum CoeffGuard {
    /// Provably non-zero, or symbolic parameter with `Assume::NonZero` recorded.
    NonZero,
    /// Provably zero.
    Zero,
    /// Constant expression whose zero-equivalence could not be decided rigorously.
    UndecidedConstant,
}

fn guard_nonzero_coeff(rcx: &mut RewriteCtx<'_>, coeff: ExprId) -> Result<CoeffGuard, Interrupted> {
    match classify_real_sign(rcx.arena, coeff) {
        RealSign::Positive | RealSign::Negative => Ok(CoeffGuard::NonZero),
        RealSign::Zero => Ok(CoeffGuard::Zero),
        RealSign::Unknown => {
            if rcx.arena.free_symbols(rcx.syms, coeff).is_empty() {
                if contains_imaginary(rcx.arena, coeff)
                    && let Some((re, im)) = split_complex_linear(rcx, coeff)?
                {
                    let empty_env: FxHashMap<SymbolId, Ball> = FxHashMap::default();
                    let prec = Precision::clamped(256);
                    if let (Some(br), Some(bi)) = (
                        eval_ball(rcx.arena, re, &empty_env, prec),
                        eval_ball(rcx.arena, im, &empty_env, prec),
                    ) {
                        if br.excludes_zero() || bi.excludes_zero() {
                            return Ok(CoeffGuard::NonZero);
                        }
                        if br.is_exact_zero() && bi.is_exact_zero() {
                            return Ok(CoeffGuard::Zero);
                        }
                    }
                }
                Ok(CoeffGuard::UndecidedConstant)
            } else {
                rcx.record_assumption(Assume::NonZero(coeff));
                Ok(CoeffGuard::NonZero)
            }
        }
    }
}

fn solve_constant_zero(rcx: &mut RewriteCtx<'_>, c0: ExprId) -> Result<SolveOutcome, Interrupted> {
    let zero = rcx.arena.int(0i64)?;
    match classify_real_sign(rcx.arena, c0) {
        RealSign::Zero => {
            record_step(
                rcx,
                "solve.constant_identity",
                StepKind::Rewrite,
                StepLevel::Standard,
                c0,
                zero,
                Template::simple("solve.constant_identity"),
            );
            Ok(SolveOutcome {
                solutions: SolutionSet::AllReals,
                extraneous: Vec::new(),
                complex_hint: false,
            })
        }
        RealSign::Positive | RealSign::Negative => {
            record_step(
                rcx,
                "solve.constant_contradiction",
                StepKind::Rewrite,
                StepLevel::Standard,
                c0,
                zero,
                Template::simple("solve.constant_contradiction"),
            );
            Ok(SolveOutcome::no_solution(false))
        }
        RealSign::Unknown => {
            if rcx.arena.free_symbols(rcx.syms, c0).is_empty()
                && contains_imaginary(rcx.arena, c0)
                && let Some((re, im)) = split_complex_linear(rcx, c0)?
            {
                let empty_env: FxHashMap<SymbolId, Ball> = FxHashMap::default();
                let prec = Precision::clamped(256);
                if let (Some(br), Some(bi)) = (
                    eval_ball(rcx.arena, re, &empty_env, prec),
                    eval_ball(rcx.arena, im, &empty_env, prec),
                ) && (br.excludes_zero() || bi.excludes_zero())
                {
                    record_step(
                        rcx,
                        "solve.constant_contradiction",
                        StepKind::Rewrite,
                        StepLevel::Standard,
                        c0,
                        zero,
                        Template::simple("solve.constant_contradiction"),
                    );
                    return Ok(SolveOutcome::no_solution(false));
                }
            }
            // Never claim `NoSolution` when `c0 = 0` could be a hidden identity (e.g.
            // `sin(2) - 2*sin(1)*cos(1) = 0`) or depends on a free parameter (`a = 0`).
            Ok(SolveOutcome::unsupported())
        }
    }
}

fn solve_quadratic(
    rcx: &mut RewriteCtx<'_>,
    poly_expr: ExprId,
    a: ExprId,
    b: ExprId,
    c: ExprId,
) -> Result<SolveOutcome, Interrupted> {
    match guard_nonzero_coeff(rcx, a)? {
        CoeffGuard::Zero => {
            // Leading quadratic coefficient collapsed to 0 -> degenerate linear equation `b*x + c = 0`.
            match guard_nonzero_coeff(rcx, b)? {
                CoeffGuard::Zero => return solve_constant_zero(rcx, c),
                CoeffGuard::UndecidedConstant => return Ok(SolveOutcome::unsupported()),
                CoeffGuard::NonZero => {
                    let neg_c = rcx.arena.neg(c)?;
                    let raw_root = rcx.arena.div(neg_c, b)?;
                    let root = simplify(rcx, raw_root, SimplifyGoal::Radicals)?;
                    record_step(
                        rcx,
                        "solve.linear_isolate",
                        StepKind::Rewrite,
                        StepLevel::Standard,
                        poly_expr,
                        root,
                        Template::simple("solve.linear_isolate"),
                    );
                    return Ok(SolveOutcome {
                        solutions: SolutionSet::Finite(vec![root]),
                        extraneous: Vec::new(),
                        complex_hint: false,
                    });
                }
            }
        }
        CoeffGuard::UndecidedConstant => return Ok(SolveOutcome::unsupported()),
        CoeffGuard::NonZero => {}
    }

    let two = rcx.arena.int(2i64)?;
    let four = rcx.arena.int(4i64)?;
    let b_sq = rcx.arena.pow(b, two)?;
    let four_ac = rcx.arena.mul(vec![four, a, c])?;
    let disc_raw = rcx.arena.sub(b_sq, four_ac)?;
    let disc_exp = match simplify(rcx, disc_raw, SimplifyGoal::Expand) {
        Ok(v) => v,
        Err(Interrupted::BudgetExceeded) => disc_raw,
        Err(e) => return Err(e),
    };
    let disc = simplify(rcx, disc_exp, SimplifyGoal::Radicals)?;
    record_step(
        rcx,
        "solve.quadratic_discriminant",
        StepKind::Rewrite,
        StepLevel::Standard,
        poly_expr,
        disc,
        Template::simple("solve.quadratic_discriminant"),
    );

    let two_a_raw = rcx.arena.mul(vec![two, a])?;
    let two_a = simplify(rcx, two_a_raw, SimplifyGoal::Auto)?;
    let neg_b = rcx.arena.neg(b)?;
    let re_raw = rcx.arena.div(neg_b, two_a)?;
    let re = simplify(rcx, re_raw, SimplifyGoal::Radicals)?;

    match classify_real_sign(rcx.arena, disc) {
        RealSign::Zero => {
            record_step(
                rcx,
                "solve.quadratic_double_root",
                StepKind::Rewrite,
                StepLevel::Standard,
                poly_expr,
                re,
                Template::simple("solve.quadratic_double_root"),
            );
            Ok(SolveOutcome {
                solutions: SolutionSet::Finite(vec![re]),
                extraneous: Vec::new(),
                complex_hint: false,
            })
        }
        RealSign::Negative => {
            if rcx.ctx.domain == DomainMode::Real {
                record_step(
                    rcx,
                    "solve.quadratic_no_real_roots",
                    StepKind::Rewrite,
                    StepLevel::Standard,
                    poly_expr,
                    disc,
                    Template::simple("solve.quadratic_no_real_roots"),
                );
                return Ok(SolveOutcome::no_solution(true));
            }
            // Complex conjugate roots `re ± im * i`.
            let neg_disc_raw = rcx.arena.neg(disc)?;
            let neg_disc = simplify(rcx, neg_disc_raw, SimplifyGoal::Radicals)?;
            let sqrt_nd_raw = rcx.arena.sqrt(neg_disc)?;
            let sqrt_nd = simplify(rcx, sqrt_nd_raw, SimplifyGoal::Radicals)?;
            // Use positive magnitude of `2*a` for clean `re - im*i`, `re + im*i`.
            let abs_two_a = if classify_real_sign(rcx.arena, two_a) == RealSign::Negative {
                let neg_ta = rcx.arena.neg(two_a)?;
                simplify(rcx, neg_ta, SimplifyGoal::Auto)?
            } else {
                two_a
            };
            let im_raw = rcx.arena.div(sqrt_nd, abs_two_a)?;
            let im = simplify(rcx, im_raw, SimplifyGoal::Radicals)?;
            let imag_unit = rcx.arena.constant(Constant::I)?;
            let im_i = rcx.arena.mul(vec![im, imag_unit])?;

            let r1_raw = rcx.arena.sub(re, im_i)?;
            let r2_raw = rcx.arena.add(vec![re, im_i])?;
            let r1 = simplify(rcx, r1_raw, SimplifyGoal::Auto)?;
            let r2 = simplify(rcx, r2_raw, SimplifyGoal::Auto)?;
            record_step(
                rcx,
                "solve.quadratic_complex_roots",
                StepKind::Rewrite,
                StepLevel::Engineer,
                poly_expr,
                r2,
                Template::simple("solve.quadratic_complex_roots"),
            );
            Ok(SolveOutcome {
                solutions: SolutionSet::Finite(vec![r1, r2]),
                extraneous: Vec::new(),
                complex_hint: false,
            })
        }
        RealSign::Positive | RealSign::Unknown => {
            if classify_real_sign(rcx.arena, disc) == RealSign::Unknown {
                if rcx.arena.free_symbols(rcx.syms, disc).is_empty()
                    && !contains_imaginary(rcx.arena, disc)
                {
                    // Constant real discriminant whose sign cannot be decided (e.g. near-zero
                    // transcendental identity): refuse honestly rather than guessing real roots.
                    if rcx.ctx.domain == DomainMode::Real {
                        return Ok(SolveOutcome::unsupported());
                    }
                } else if rcx.ctx.domain == DomainMode::Real {
                    rcx.record_assumption(Assume::NonNegative(disc));
                }
            }
            let sqrt_d_raw = rcx.arena.sqrt(disc)?;
            let sqrt_d = simplify(rcx, sqrt_d_raw, SimplifyGoal::Radicals)?;
            let delta_raw = rcx.arena.div(sqrt_d, two_a)?;
            let delta = simplify(rcx, delta_raw, SimplifyGoal::Radicals)?;

            let r1_raw = rcx.arena.sub(re, delta)?;
            let r2_raw = rcx.arena.add(vec![re, delta])?;
            let r1 = simplify(rcx, r1_raw, SimplifyGoal::Radicals)?;
            let r2 = simplify(rcx, r2_raw, SimplifyGoal::Radicals)?;
            record_step(
                rcx,
                "solve.quadratic_formula",
                StepKind::Rewrite,
                StepLevel::Engineer,
                poly_expr,
                r2,
                Template::simple("solve.quadratic_formula"),
            );
            let sorted = sort_and_dedup_roots(rcx, vec![r1, r2])?;
            Ok(SolveOutcome {
                solutions: SolutionSet::Finite(sorted),
                extraneous: Vec::new(),
                complex_hint: false,
            })
        }
    }
}

fn solve_pure_power(
    rcx: &mut RewriteCtx<'_>,
    poly_expr: ExprId,
    a: ExprId,
    c0: ExprId,
    n: u32,
) -> Result<SolveOutcome, Interrupted> {
    match guard_nonzero_coeff(rcx, a)? {
        CoeffGuard::Zero => return solve_constant_zero(rcx, c0),
        CoeffGuard::UndecidedConstant => return Ok(SolveOutcome::unsupported()),
        CoeffGuard::NonZero => {}
    }

    let neg_c0 = rcx.arena.neg(c0)?;
    let rhs_raw = rcx.arena.div(neg_c0, a)?;
    let rhs = simplify(rcx, rhs_raw, SimplifyGoal::Radicals)?;

    let rhs_sign = classify_real_sign(rcx.arena, rhs);
    match rhs_sign {
        RealSign::Zero => {
            let zero = rcx.arena.int(0i64)?;
            record_step(
                rcx,
                "solve.pure_power",
                StepKind::Rewrite,
                StepLevel::Standard,
                poly_expr,
                zero,
                Template::simple("solve.pure_power"),
            );
            Ok(SolveOutcome {
                solutions: SolutionSet::Finite(vec![zero]),
                extraneous: Vec::new(),
                complex_hint: false,
            })
        }
        RealSign::Negative => {
            if n % 2 == 0 {
                if rcx.ctx.domain == DomainMode::Real {
                    return Ok(SolveOutcome::no_solution(true));
                }
                if n == 2 {
                    let neg_rhs_raw = rcx.arena.neg(rhs)?;
                    let neg_rhs = simplify(rcx, neg_rhs_raw, SimplifyGoal::Radicals)?;
                    let sq_raw = rcx.arena.sqrt(neg_rhs)?;
                    let sq = simplify(rcx, sq_raw, SimplifyGoal::Radicals)?;
                    let imag = rcx.arena.constant(Constant::I)?;
                    let pos_raw = rcx.arena.mul(vec![sq, imag])?;
                    let pos = simplify(rcx, pos_raw, SimplifyGoal::Auto)?;
                    let neg_raw = rcx.arena.neg(pos)?;
                    let neg = simplify(rcx, neg_raw, SimplifyGoal::Auto)?;
                    return Ok(SolveOutcome {
                        solutions: SolutionSet::Finite(vec![neg, pos]),
                        extraneous: Vec::new(),
                        complex_hint: false,
                    });
                }
                return Ok(SolveOutcome::unsupported());
            }
            // Odd n with negative RHS in Real mode: real odd root `-((-rhs)^(1/n))`.
            if rcx.ctx.domain != DomainMode::Real {
                return Ok(SolveOutcome::unsupported());
            }
            let inv_n = rcx
                .arena
                .rat(Rational::new(Integer::one(), Integer::from(i64::from(n))).expect("n >= 2"))?;
            let neg_rhs = rcx.arena.neg(rhs)?;
            let pos_val = simplify(rcx, neg_rhs, SimplifyGoal::Radicals)?;
            let pos_pow = rcx.arena.pow(pos_val, inv_n)?;
            let pos_root = simplify(rcx, pos_pow, SimplifyGoal::Radicals)?;
            let neg_root = rcx.arena.neg(pos_root)?;
            let root = simplify(rcx, neg_root, SimplifyGoal::Auto)?;
            record_step(
                rcx,
                "solve.pure_power",
                StepKind::Rewrite,
                StepLevel::Standard,
                poly_expr,
                root,
                Template::simple("solve.pure_power"),
            );
            Ok(SolveOutcome {
                solutions: SolutionSet::Finite(vec![root]),
                extraneous: Vec::new(),
                complex_hint: false,
            })
        }
        RealSign::Positive | RealSign::Unknown => {
            if rhs_sign == RealSign::Unknown {
                if rcx.arena.free_symbols(rcx.syms, rhs).is_empty()
                    && !contains_imaginary(rcx.arena, rhs)
                {
                    return Ok(SolveOutcome::unsupported());
                }
                if n % 2 == 0 && rcx.ctx.domain == DomainMode::Real {
                    rcx.record_assumption(Assume::NonNegative(rhs));
                }
            }
            if rcx.ctx.domain == DomainMode::Complex && n > 2 {
                // Returning only real roots in ℂ would silently drop complex n-th roots of unity.
                return Ok(SolveOutcome::unsupported());
            }
            let inv_n = rcx
                .arena
                .rat(Rational::new(Integer::one(), Integer::from(i64::from(n))).expect("n >= 2"))?;
            let pos_pow = rcx.arena.pow(rhs, inv_n)?;
            let pos_root = simplify(rcx, pos_pow, SimplifyGoal::Radicals)?;
            record_step(
                rcx,
                "solve.pure_power",
                StepKind::Rewrite,
                StepLevel::Standard,
                poly_expr,
                pos_root,
                Template::simple("solve.pure_power"),
            );
            if n % 2 == 0 {
                let neg_raw = rcx.arena.neg(pos_root)?;
                let neg_root = simplify(rcx, neg_raw, SimplifyGoal::Auto)?;
                let sorted = sort_and_dedup_roots(rcx, vec![neg_root, pos_root])?;
                Ok(SolveOutcome {
                    solutions: SolutionSet::Finite(sorted),
                    extraneous: Vec::new(),
                    complex_hint: false,
                })
            } else {
                Ok(SolveOutcome {
                    solutions: SolutionSet::Finite(vec![pos_root]),
                    extraneous: Vec::new(),
                    complex_hint: false,
                })
            }
        }
    }
}

/// Handles `|A| = c`, `c = |A|`, and `|A| - c = 0` where `c` is free of `var`.
fn try_solve_abs(
    rcx: &mut RewriteCtx<'_>,
    lhs: ExprId,
    rhs: ExprId,
    var: SymbolId,
    depth: u32,
) -> Result<Option<SolveOutcome>, Interrupted> {
    let extracted = extract_abs_eq(rcx.arena, lhs, rhs, var)?;
    let Some((inner, rhs_const)) = extracted else {
        return Ok(None);
    };
    let c = simplify(rcx, rhs_const, SimplifyGoal::Auto)?;
    let c_sign = classify_real_sign(rcx.arena, c);
    match c_sign {
        RealSign::Negative => {
            record_step(
                rcx,
                "solve.abs_negative",
                StepKind::CaseSplit,
                StepLevel::Standard,
                lhs,
                c,
                Template::simple("solve.abs_negative"),
            );
            Ok(Some(SolveOutcome::no_solution(false)))
        }
        RealSign::Zero => {
            let zero = rcx.arena.int(0i64)?;
            record_step(
                rcx,
                "solve.abs_split",
                StepKind::CaseSplit,
                StepLevel::Standard,
                lhs,
                inner,
                Template::simple("solve.abs_split"),
            );
            Ok(Some(solve_inner(rcx, inner, zero, var, depth + 1)?))
        }
        RealSign::Positive | RealSign::Unknown => {
            if c_sign == RealSign::Unknown {
                if rcx.arena.free_symbols(rcx.syms, c).is_empty() {
                    return Ok(Some(SolveOutcome::unsupported()));
                }
                rcx.record_assumption(Assume::NonNegative(c));
            }
            let neg_c = rcx.arena.neg(c)?;
            record_step(
                rcx,
                "solve.abs_split",
                StepKind::CaseSplit,
                StepLevel::Standard,
                lhs,
                inner,
                Template::simple("solve.abs_split"),
            );
            let s1 = solve_inner(rcx, inner, c, var, depth + 1)?;
            let s2 = solve_inner(rcx, inner, neg_c, var, depth + 1)?;
            let mut roots = Vec::new();
            let mut extraneous = Vec::new();
            extraneous.extend(s1.extraneous);
            extraneous.extend(s2.extraneous);
            match (s1.solutions, s2.solutions) {
                (SolutionSet::Unsupported, _) | (_, SolutionSet::Unsupported) => {
                    Ok(Some(SolveOutcome::unsupported()))
                }
                (SolutionSet::AllReals, _) | (_, SolutionSet::AllReals) => Ok(Some(SolveOutcome {
                    solutions: SolutionSet::AllReals,
                    extraneous,
                    complex_hint: false,
                })),
                (a, b) => {
                    if let SolutionSet::Finite(rs) = a {
                        roots.extend(rs);
                    }
                    if let SolutionSet::Finite(rs) = b {
                        roots.extend(rs);
                    }
                    let sorted = sort_and_dedup_roots(rcx, roots)?;
                    Ok(Some(SolveOutcome {
                        solutions: if sorted.is_empty() {
                            SolutionSet::NoSolution
                        } else {
                            SolutionSet::Finite(sorted)
                        },
                        extraneous,
                        complex_hint: false,
                    }))
                }
            }
        }
    }
}

fn extract_abs_eq(
    arena: &mut mathrix_ir::Arena,
    lhs: ExprId,
    rhs: ExprId,
    var: SymbolId,
) -> Result<Option<(ExprId, ExprId)>, Interrupted> {
    if let Node::Apply(Func::Builtin(BuiltinFn::Abs), args) = arena.get(lhs).clone()
        && args.len() == 1
        && depends_on(arena, args[0], var)
        && !depends_on(arena, rhs, var)
    {
        return Ok(Some((args[0], rhs)));
    }
    if let Node::Apply(Func::Builtin(BuiltinFn::Abs), args) = arena.get(rhs).clone()
        && args.len() == 1
        && depends_on(arena, args[0], var)
        && !depends_on(arena, lhs, var)
    {
        return Ok(Some((args[0], lhs)));
    }
    // Also handle bare `|A| - c = 0` when `rhs == 0`.
    if is_exact_zero(arena, rhs)
        && let Node::Add(terms) = arena.get(lhs).clone()
    {
        let mut abs_inner = None;
        let mut abs_neg = false;
        let mut rest = Vec::new();
        for &t in &terms {
            if let Node::Apply(Func::Builtin(BuiltinFn::Abs), args) = arena.get(t).clone()
                && args.len() == 1
                && depends_on(arena, args[0], var)
            {
                if abs_inner.is_some() {
                    return Ok(None);
                }
                abs_inner = Some(args[0]);
            } else if let Node::Mul(fs) = arena.get(t).clone()
                && fs.len() == 2
                && matches!(arena.get(fs[0]), Node::Integer(i) if i.is_neg_one())
                && let Node::Apply(Func::Builtin(BuiltinFn::Abs), args) = arena.get(fs[1]).clone()
                && args.len() == 1
                && depends_on(arena, args[0], var)
            {
                if abs_inner.is_some() {
                    return Ok(None);
                }
                abs_inner = Some(args[0]);
                abs_neg = true;
            } else if depends_on(arena, t, var) {
                return Ok(None);
            } else {
                rest.push(t);
            }
        }
        if let Some(inner) = abs_inner {
            let rest_sum = arena.add(rest)?;
            let rhs_val = if abs_neg {
                rest_sum
            } else {
                arena.neg(rest_sum)?
            };
            return Ok(Some((inner, rhs_val)));
        }
    }
    Ok(None)
}

/// Isolates a single square root `k*sqrt(A) + B = 0` or pair `k1*sqrt(A) + k2*sqrt(B) = 0`,
/// squares both sides, and solves recursively (caller enforces extraneous-root filtering).
fn try_solve_radical(
    rcx: &mut RewriteCtx<'_>,
    diff: ExprId,
    var: SymbolId,
    depth: u32,
) -> Result<Option<SolveOutcome>, Interrupted> {
    let terms: Vec<ExprId> = match rcx.arena.get(diff).clone() {
        Node::Add(xs) => xs.to_vec(),
        _ => vec![diff],
    };

    let mut sqrt_terms: Vec<(ExprId, ExprId)> = Vec::new(); // (coeff, radicand)
    let mut non_sqrt: Vec<ExprId> = Vec::new();

    for t in terms {
        if let Some((coeff, rad)) = extract_var_sqrt_term(rcx.arena, t, var)? {
            sqrt_terms.push((coeff, rad));
        } else if contains_var_sqrt(rcx.arena, t, var) {
            // Nested or multiplied radical outside Sprint 3 single-square isolation.
            return Ok(None);
        } else {
            non_sqrt.push(t);
        }
    }

    let two = rcx.arena.int(2i64)?;
    let zero = rcx.arena.int(0i64)?;

    // Case 1: Single square root `k * sqrt(A) + B = 0` => `k^2 * A - B^2 = 0`.
    if sqrt_terms.len() == 1 {
        let (k, rad) = sqrt_terms[0];
        let k_sq = rcx.arena.pow(k, two)?;
        let lhs_sq = rcx.arena.mul(vec![k_sq, rad])?;
        let rhs_sum = rcx.arena.add(non_sqrt)?;
        let rhs_sq = rcx.arena.pow(rhs_sum, two)?;
        let squared_raw = rcx.arena.sub(lhs_sq, rhs_sq)?;
        let squared = simplify(rcx, squared_raw, SimplifyGoal::Expand)?;
        record_step(
            rcx,
            "solve.square_radical",
            StepKind::Rewrite,
            StepLevel::Engineer,
            diff,
            squared,
            Template::simple("solve.square_radical"),
        );
        let mut sub = solve_inner(rcx, squared, zero, var, depth + 1)?;
        // Squaring can turn a restricted-domain or impossible radical equation (e.g.
        // `sqrt(4x^2+4) + 2*sqrt(x^2+1) = 0` or `sqrt(x^2) = x`) into `0 = 0`; never claim
        // `AllReals` after squaring!
        if sub.solutions == SolutionSet::AllReals {
            sub = SolveOutcome::unsupported();
        }
        return Ok(Some(sub));
    }

    // Case 2: Two square roots with no other terms `k1*sqrt(A) + k2*sqrt(B) = 0` => `k1^2*A - k2^2*B = 0`.
    if sqrt_terms.len() == 2 && non_sqrt.is_empty() {
        let (k1, rad1) = sqrt_terms[0];
        let (k2, rad2) = sqrt_terms[1];
        let k1_sq = rcx.arena.pow(k1, two)?;
        let k2_sq = rcx.arena.pow(k2, two)?;
        let s1 = rcx.arena.mul(vec![k1_sq, rad1])?;
        let s2 = rcx.arena.mul(vec![k2_sq, rad2])?;
        let squared_raw = rcx.arena.sub(s1, s2)?;
        let squared = simplify(rcx, squared_raw, SimplifyGoal::Expand)?;
        record_step(
            rcx,
            "solve.square_radical",
            StepKind::Rewrite,
            StepLevel::Engineer,
            diff,
            squared,
            Template::simple("solve.square_radical"),
        );
        let mut sub = solve_inner(rcx, squared, zero, var, depth + 1)?;
        if sub.solutions == SolutionSet::AllReals {
            sub = SolveOutcome::unsupported();
        }
        return Ok(Some(sub));
    }

    Ok(None)
}

/// Extracts `(coeff, radicand)` from `coeff * sqrt(radicand)` where `radicand` depends on `var`
/// (and does not contain nested variable sqrts) and `coeff` is free of variable sqrts.
fn extract_var_sqrt_term(
    arena: &mut mathrix_ir::Arena,
    term: ExprId,
    var: SymbolId,
) -> Result<Option<(ExprId, ExprId)>, Interrupted> {
    if let Node::Pow(rad, exp) = arena.get(term).clone()
        && is_half_rat(arena, exp)
        && depends_on(arena, rad, var)
        && !contains_var_sqrt(arena, rad, var)
    {
        return Ok(Some((arena.int(1i64)?, rad)));
    }
    if let Node::Mul(factors) = arena.get(term).clone() {
        let mut rad_found = None;
        let mut coeff_factors = Vec::with_capacity(factors.len());
        for &f in &factors {
            if let Node::Pow(rad, exp) = arena.get(f).clone()
                && is_half_rat(arena, exp)
                && depends_on(arena, rad, var)
                && !contains_var_sqrt(arena, rad, var)
            {
                if rad_found.is_some() {
                    return Ok(None);
                }
                rad_found = Some(rad);
            } else if contains_var_sqrt(arena, f, var) {
                return Ok(None);
            } else {
                coeff_factors.push(f);
            }
        }
        if let Some(rad) = rad_found {
            let coeff = arena.mul(coeff_factors)?;
            return Ok(Some((coeff, rad)));
        }
    }
    Ok(None)
}

/// Builds a minimal LCD product from collected `(base, power)` denominators, dropping any
/// composite denominator whose expanded form equals the product of the remaining factors
/// (e.g. `(x^2 - 1)` when both `(x - 1)` and `(x + 1)` are already present).
fn build_minimal_lcd(
    rcx: &mut RewriteCtx<'_>,
    denoms: &[(ExprId, u32)],
) -> Result<ExprId, Interrupted> {
    let mut factors: Vec<ExprId> = Vec::with_capacity(denoms.len());
    for &(base, power) in denoms {
        let p_id = rcx.arena.int(i64::from(power))?;
        factors.push(rcx.arena.pow(base, p_id)?);
    }
    if factors.len() >= 3 {
        let mut keep = vec![true; factors.len()];
        for i in 0..factors.len() {
            let others: Vec<ExprId> = factors
                .iter()
                .enumerate()
                .filter_map(|(j, &f)| if j != i && keep[j] { Some(f) } else { None })
                .collect();
            if others.len() < 2 {
                continue;
            }
            let prod = rcx.arena.mul(others)?;
            let prod_exp = match simplify(rcx, prod, SimplifyGoal::Expand) {
                Ok(v) => v,
                Err(Interrupted::BudgetExceeded) => continue,
                Err(e) => return Err(e),
            };
            let fi_exp = match simplify(rcx, factors[i], SimplifyGoal::Expand) {
                Ok(v) => v,
                Err(Interrupted::BudgetExceeded) => continue,
                Err(e) => return Err(e),
            };
            if prod_exp == fi_exp {
                keep[i] = false;
                continue;
            }
            let diff = rcx.arena.sub(prod_exp, fi_exp)?;
            if let Ok(simp) = simplify(rcx, diff, SimplifyGoal::Expand)
                && is_exact_zero(rcx.arena, simp)
            {
                keep[i] = false;
            }
        }
        let filtered: Vec<ExprId> = factors
            .into_iter()
            .enumerate()
            .filter_map(|(i, f)| if keep[i] { Some(f) } else { None })
            .collect();
        return rcx.arena.mul(filtered);
    }
    rcx.arena.mul(factors)
}

fn build_poly_expr(
    rcx: &mut RewriteCtx<'_>,
    coeffs: &[ExprId],
    var: SymbolId,
) -> Result<ExprId, Interrupted> {
    let x = rcx.arena.sym(var)?;
    let mut terms = Vec::new();
    for (deg, &c) in coeffs.iter().enumerate() {
        if is_exact_zero(rcx.arena, c) {
            continue;
        }
        if deg == 0 {
            terms.push(c);
        } else if deg == 1 {
            terms.push(rcx.arena.mul(vec![c, x])?);
        } else {
            let d_id = rcx.arena.int(deg as i64)?;
            let xp = rcx.arena.pow(x, d_id)?;
            terms.push(rcx.arena.mul(vec![c, xp])?);
        }
    }
    rcx.arena.add(terms)
}

fn record_step(
    rcx: &mut RewriteCtx<'_>,
    rule_key: &'static str,
    kind: StepKind,
    level: StepLevel,
    before: ExprId,
    after: ExprId,
    why: Template,
) {
    if rcx.sink.enabled() {
        rcx.sink.record(Step {
            rule: RuleId(rule_key),
            kind,
            path: ExprPath::root(),
            before,
            after,
            why,
            level,
            assumptions: SmallVec::new(),
            children: Vec::new(),
        });
    }
}

#[cfg(test)]
mod tests {
    use mathrix_ir::{
        Arena, Budget, CancelToken, DisplayOptions, EvalContext, SymbolTable, lower, to_display,
    };
    use mathrix_num::{Ball, Precision};
    use mathrix_simplify::{eval_ball, substitute_symbols};
    use mathrix_steps::{Lang, Localizer, NoopSink, TraceSink};
    use mathrix_syntax::{ParseConfig, parse, print_code};
    use proptest::prelude::*;
    use rustc_hash::FxHashMap;

    use super::*;

    fn solve_str(
        src: &str,
        var_name: &str,
        domain: DomainMode,
    ) -> (Arena, SymbolTable, SolveOutcome, TraceSink) {
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext {
            domain,
            ..EvalContext::default()
        };
        let parsed = parse(src, &ParseConfig::default());
        assert!(
            !parsed.ast.has_errors(),
            "parse error on `{src}`: {:?}",
            parsed.diagnostics
        );
        let eq = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
        let var = syms.intern(var_name);
        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = TraceSink::default();
        let outcome = {
            let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
            solve(&mut rcx, eq, var).unwrap()
        };
        (arena, syms, outcome, sink)
    }

    fn codes(arena: &Arena, syms: &SymbolTable, ids: &[ExprId]) -> Vec<String> {
        ids.iter()
            .map(|&id| print_code(&to_display(arena, syms, id, &DisplayOptions::default())))
            .collect()
    }

    #[test]
    fn golden_linear_quadratic_complex_factored_and_pure_power() {
        // Constant identity & contradiction.
        let (_, _, id_out, _) = solve_str("2*x - 2*x = 0", "x", DomainMode::Real);
        assert_eq!(id_out.solutions, SolutionSet::AllReals);
        let (_, _, no_out, _) = solve_str("0 = 5", "x", DomainMode::Real);
        assert_eq!(no_out.solutions, SolutionSet::NoSolution);
        assert!(!no_out.complex_hint);

        // Linear (numeric & symbolic).
        let (a, s, out, sink) = solve_str("3*x - 7 = 5", "x", DomainMode::Real);
        let SolutionSet::Finite(rs) = out.solutions else {
            panic!("expected finite");
        };
        assert_eq!(codes(&a, &s, &rs), vec!["4"]);
        assert!(!sink.steps.is_empty());

        let (a, s, out, _) = solve_str("a*x + b = 0", "x", DomainMode::Real);
        let SolutionSet::Finite(rs) = out.solutions else {
            panic!("expected finite");
        };
        assert_eq!(codes(&a, &s, &rs), vec!["-(b/a)"]);

        // Quadratic ascending real radical roots: x^2 - 4*x + 2 = 0 => [2 - sqrt(2), 2 + sqrt(2)].
        let (a, s, out, _) = solve_str("x^2 - 4*x + 2 = 0", "x", DomainMode::Real);
        let SolutionSet::Finite(rs) = out.solutions else {
            panic!("expected finite");
        };
        assert_eq!(codes(&a, &s, &rs), vec!["2 - sqrt(2)", "2 + sqrt(2)"]);

        // Quadratic Δ < 0 in Real => NoSolution + complex_hint = true.
        let (_, _, out_r, _) = solve_str("x^2 + 1 = 0", "x", DomainMode::Real);
        assert_eq!(out_r.solutions, SolutionSet::NoSolution);
        assert!(out_r.complex_hint);

        // Quadratic Δ < 0 in Complex => [-i, i] and [1 - 2*i, 1 + 2*i].
        let (a, s, out_c, _) = solve_str("x^2 + 1 = 0", "x", DomainMode::Complex);
        let SolutionSet::Finite(rs) = out_c.solutions else {
            panic!("expected complex finite");
        };
        assert_eq!(codes(&a, &s, &rs), vec!["-i", "i"]);

        let (a, s, out_c2, _) = solve_str("x^2 - 2*x + 5 = 0", "x", DomainMode::Complex);
        let SolutionSet::Finite(rs) = out_c2.solutions else {
            panic!("expected complex finite");
        };
        assert_eq!(codes(&a, &s, &rs), vec!["1 - 2*i", "1 + 2*i"]);

        // Factored & biquadratic & pure powers.
        let (a, s, out_f, _) = solve_str("(x - 3) * (x^2 - 2) = 0", "x", DomainMode::Real);
        let SolutionSet::Finite(rs) = out_f.solutions else {
            panic!("expected finite");
        };
        assert_eq!(codes(&a, &s, &rs), vec!["-sqrt(2)", "sqrt(2)", "3"]);

        let (a, s, out_b, _) = solve_str("x^4 - 5*x^2 + 4 = 0", "x", DomainMode::Real);
        let SolutionSet::Finite(rs) = out_b.solutions else {
            panic!("expected finite");
        };
        assert_eq!(codes(&a, &s, &rs), vec!["-2", "-1", "1", "2"]);

        let (a, s, out_p3, _) = solve_str("x^3 + 8 = 0", "x", DomainMode::Real);
        let SolutionSet::Finite(rs) = out_p3.solutions else {
            panic!("expected finite");
        };
        assert_eq!(codes(&a, &s, &rs), vec!["-2"]);
    }

    #[test]
    fn golden_rational_radical_and_abs_with_extraneous_filtering() {
        // Rational equation with extraneous root x = 1:
        // (x^2 - 1)/(x - 1) = 0 => only x = -1 valid, x = 1 extraneous!
        let (a, s, out, _) = solve_str("(x^2 - 1) / (x - 1) = 0", "x", DomainMode::Real);
        let SolutionSet::Finite(rs) = out.solutions else {
            panic!("expected finite");
        };
        assert_eq!(codes(&a, &s, &rs), vec!["-1"]);
        assert_eq!(codes(&a, &s, &out.extraneous), vec!["1"]);

        // Rational equation where ONLY candidate is extraneous:
        // 1/(x - 1) + 1/(x + 1) = 2/(x^2 - 1) => NoSolution, extraneous = [1]!
        let (a, s, out2, _) =
            solve_str("1/(x - 1) + 1/(x + 1) = 2/(x^2 - 1)", "x", DomainMode::Real);
        assert_eq!(out2.solutions, SolutionSet::NoSolution);
        assert_eq!(codes(&a, &s, &out2.extraneous), vec!["1"]);

        // Radical equation: sqrt(x + 2) = x => only x = 2 valid, x = -1 rejected!
        let (a, s, out_rad, _) = solve_str("sqrt(x + 2) = x", "x", DomainMode::Real);
        let SolutionSet::Finite(rs) = out_rad.solutions else {
            panic!("expected finite");
        };
        assert_eq!(codes(&a, &s, &rs), vec!["2"]);
        assert_eq!(codes(&a, &s, &out_rad.extraneous), vec!["-1"]);

        // Radical with negative domain violation: sqrt(x - 5) = sqrt(2*x - 3) => x = -2 rejected!
        let (a, s, out_rad2, _) = solve_str("sqrt(x - 5) = sqrt(2*x - 3)", "x", DomainMode::Real);
        assert_eq!(out_rad2.solutions, SolutionSet::NoSolution);
        assert_eq!(codes(&a, &s, &out_rad2.extraneous), vec!["-2"]);

        // Absolute-value equations:
        let (a, s, out_abs, _) = solve_str("abs(2*x - 1) = 5", "x", DomainMode::Real);
        let SolutionSet::Finite(rs) = out_abs.solutions else {
            panic!("expected finite");
        };
        assert_eq!(codes(&a, &s, &rs), vec!["-2", "3"]);

        let (_, _, out_abs_neg, _) = solve_str("abs(x + 1) = -3", "x", DomainMode::Real);
        assert_eq!(out_abs_neg.solutions, SolutionSet::NoSolution);
    }

    #[test]
    fn all_sprint3_solve_rule_ids_render_in_en_and_tr_without_unresolved_placeholders() {
        let mut arena = Arena::default();
        let neg_one = arena.int(-1i64).unwrap();
        let fmt_expr = |id: ExprId| {
            if id == neg_one {
                "-1".to_owned()
            } else {
                "x".to_owned()
            }
        };

        for lang in [Lang::En, Lang::Tr] {
            let loc = Localizer::load(lang);
            for &rule in SPRINT3_SOLVE_RULE_IDS {
                assert!(
                    loc.raw_template(rule.as_str()).is_some(),
                    "missing [steps] key `{}` in locale {lang:?}",
                    rule.as_str()
                );
                let tmpl = if rule.as_str() == "solve.extraneous_reject" {
                    Template::with_expr(rule.as_str(), neg_one)
                } else {
                    Template::simple(rule.as_str())
                };
                let rendered = loc.render(&tmpl, &fmt_expr);
                assert!(!rendered.is_empty());
                assert!(
                    !rendered.contains('{') && !rendered.contains('}'),
                    "unresolved placeholder in `{}` ({lang:?}): {rendered}",
                    rule.as_str()
                );
            }
        }
    }

    fn check_all_roots_satisfy_equation(src: &str) {
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext::default();
        let parsed = parse(src, &ParseConfig::default());
        assert!(!parsed.ast.has_errors(), "parse failed on `{src}`");
        let eq = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
        let var = syms.intern("x");
        let Node::Rel(RelOp::Eq, orig_lhs, orig_rhs) = arena.get(eq).clone() else {
            panic!("expected equation");
        };

        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = NoopSink;
        let outcome = {
            let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
            solve(&mut rcx, eq, var).unwrap()
        };

        let prec = Precision::clamped(192);
        let empty_env: FxHashMap<SymbolId, Ball> = FxHashMap::default();

        if let SolutionSet::Finite(roots) = &outcome.solutions {
            // Check ascending order and exact Ball satisfaction for every root!
            let mut prev_ball: Option<Ball> = None;
            for &r in roots {
                let b_r = eval_ball(&arena, r, &empty_env, prec).expect("real root evaluates");
                if let Some(pb) = prev_ball {
                    assert!(
                        b_r.sub(&pb, prec).is_strictly_positive(),
                        "roots not strictly ascending for `{src}`"
                    );
                }
                prev_ball = Some(b_r);

                let mut map = FxHashMap::default();
                map.insert(var, r);
                let l_sub = substitute_symbols(&mut arena, orig_lhs, &map).unwrap();
                let r_sub = substitute_symbols(&mut arena, orig_rhs, &map).unwrap();
                let bl = eval_ball(&arena, l_sub, &empty_env, prec).expect("lhs valid at root");
                let br = eval_ball(&arena, r_sub, &empty_env, prec).expect("rhs valid at root");
                assert!(
                    bl.sub(&br, prec).contains_zero(),
                    "root failed Ball residual check on `{src}`: lhs={bl:?}, rhs={br:?}"
                );
            }
        }

        // Check EVERY rejected extraneous root genuinely fails the original equation!
        for &ex in &outcome.extraneous {
            let mut map = FxHashMap::default();
            map.insert(var, ex);
            let l_sub = substitute_symbols(&mut arena, orig_lhs, &map).unwrap();
            let r_sub = substitute_symbols(&mut arena, orig_rhs, &map).unwrap();
            let valid = match (
                eval_ball(&arena, l_sub, &empty_env, prec),
                eval_ball(&arena, r_sub, &empty_env, prec),
            ) {
                (Some(bl), Some(br)) => bl.sub(&br, prec).contains_zero(),
                _ => false,
            };
            assert!(
                !valid,
                "valid root was falsely rejected as extraneous on `{src}`!"
            );
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        /// 512 randomized quadratic equations: every returned root satisfies `lhs - rhs == 0`
        /// via Ball arithmetic, sorted strictly ascending!
        #[test]
        fn prop_quadratic_roots_verified_by_ball(
            a in (-8i64..=8).prop_filter("nonzero a", |&v| v != 0),
            b in -12i64..=12,
            c in -12i64..=12,
        ) {
            let src = format!("({a})*x^2 + ({b})*x + ({c}) = 0");
            check_all_roots_satisfy_equation(&src);
        }

        /// 512 randomized radical, rational, factored, and absolute-value equations:
        /// every returned root satisfies the original equation AND every extraneous root genuinely fails!
        #[test]
        fn prop_radical_rational_abs_verified_by_ball(
            kind in 0u8..4,
            p in -8i64..=8,
            q in -8i64..=8,
            r in (1i64..=6),
        ) {
            let src = match kind {
                // Radical: sqrt(r*x + p) = x + q
                0 => format!("sqrt({r}*x + ({p})) = x + ({q})"),
                // Rational with possible removable hole at x = p: (x^2 - p^2)/(x - p) = q
                1 => format!("(x^2 - ({p})^2) / (x - ({p})) = ({q})"),
                // Absolute value: abs(r*x + p) = q
                2 => format!("abs({r}*x + ({p})) = ({q})"),
                // Factored product: (r*x + p) * (x - q) = 0
                _ => format!("({r}*x + ({p})) * (x - ({q})) = 0"),
            };
            check_all_roots_satisfy_equation(&src);
        }

        /// 512 randomized constructed-factor completeness cases across both Real and Complex modes:
        /// every constructed root MUST be present in the returned solution set (no silent drops).
        #[test]
        fn prop_constructed_factor_completeness_real_and_complex(
            kind in 0u8..4,
            r1 in -6i64..=6,
            r2 in -6i64..=6,
            q in 1i64..=5,
        ) {
            match kind {
                0 => {
                    // Expanded quadratic with known real roots `r1`, `r2`: `(x - r1)*(x - r2) = 0`.
                    let b = -(r1 + r2);
                    let c = r1 * r2;
                    let src = format!("x^2 + ({b})*x + ({c}) = 0");
                    let (a, s, out, _) = solve_str(&src, "x", DomainMode::Real);
                    let SolutionSet::Finite(rs) = out.solutions else {
                        panic!("expected finite roots for `{src}`");
                    };
                    let mut expected = vec![r1, r2];
                    expected.sort_unstable();
                    expected.dedup();
                    let exp_codes: Vec<String> = expected.iter().map(ToString::to_string).collect();
                    prop_assert_eq!(codes(&a, &s, &rs), exp_codes);
                }
                1 => {
                    // Complex conjugate quadratic: `x^2 - 2*r1*x + (r1^2 + q^2) = 0`.
                    let b = -2 * r1;
                    let c = r1 * r1 + q * q;
                    let src = format!("x^2 + ({b})*x + ({c}) = 0");
                    let (_, _, out_r, _) = solve_str(&src, "x", DomainMode::Real);
                    prop_assert_eq!(out_r.solutions, SolutionSet::NoSolution);
                    prop_assert!(out_r.complex_hint);

                    let (_, _, out_c, _) = solve_str(&src, "x", DomainMode::Complex);
                    let SolutionSet::Finite(rs) = out_c.solutions else {
                        panic!("expected 2 complex roots for `{src}`");
                    };
                    prop_assert_eq!(rs.len(), 2);
                }
                2 => {
                    // Factored product `(x - r1) * (x - r2) * (x - q) = 0` in Real mode.
                    let src = format!("(x - ({r1})) * (x - ({r2})) * (x - ({q})) = 0");
                    let (a, s, out, _) = solve_str(&src, "x", DomainMode::Real);
                    let SolutionSet::Finite(rs) = out.solutions else {
                        panic!("expected finite roots for `{src}`");
                    };
                    let mut expected = vec![r1, r2, q];
                    expected.sort_unstable();
                    expected.dedup();
                    let exp_codes: Vec<String> = expected.iter().map(ToString::to_string).collect();
                    prop_assert_eq!(codes(&a, &s, &rs), exp_codes);
                }
                _ => {
                    // Biquadratic `(x^2 - a^2)*(x^2 - b^2) = 0` with `a = |r1|`, `b = q`.
                    let a_val = r1.abs();
                    let s_sum = a_val * a_val + q * q;
                    let prod = a_val * a_val * q * q;
                    let src = format!("x^4 - ({s_sum})*x^2 + ({prod}) = 0");
                    let (a, s, out, _) = solve_str(&src, "x", DomainMode::Real);
                    let SolutionSet::Finite(rs) = out.solutions else {
                        panic!("expected finite biquadratic roots for `{src}`");
                    };
                    let mut expected = vec![-a_val, a_val, -q, q];
                    expected.sort_unstable();
                    expected.dedup();
                    let exp_codes: Vec<String> = expected.iter().map(ToString::to_string).collect();
                    prop_assert_eq!(codes(&a, &s, &rs), exp_codes);
                }
            }
        }

        /// 512 randomized biquadratic/pure-power/radical/rational `AllReals` & `NoSolution`
        /// Ball-probe soundness checks: `AllReals` must hold at every probe point, `NoSolution`
        /// must fail at every probe point, and `Finite` roots must satisfy the original equation!
        #[test]
        fn prop_all_reals_and_no_solution_verified_by_ball_probes(
            kind in 0u8..5,
            a in -5i64..=5,
            b in -5i64..=5,
            c in -5i64..=5,
        ) {
            let src = match kind {
                0 => format!("({a})*x^4 + ({b})*x^2 + ({c}) = 0"),
                1 => format!("({a})*x^3 + ({b}) = ({c})"),
                2 => format!("sqrt(x^2 + ({a})*x + 10) + ({b})*sqrt(x^2 + ({a})*x + 10) = 0"),
                3 => format!("(x - ({a})) / (x - ({b})) = ({c})"),
                _ => format!("abs(({a})*x + ({b})) = ({c})"),
            };
            let mut syms = SymbolTable::new();
            let mut arena = Arena::default();
            let ctx = EvalContext::default();
            let parsed = parse(&src, &ParseConfig::default());
            let eq = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
            let var = syms.intern("x");
            let Node::Rel(RelOp::Eq, orig_lhs, orig_rhs) = arena.get(eq).clone() else {
                panic!("expected equation");
            };
            let budget = Budget::default();
            let cancel = CancelToken::new();
            let mut sink = NoopSink;
            let outcome = {
                let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
                solve(&mut rcx, eq, var).unwrap()
            };
            let prec = Precision::clamped(192);
            let probe_rats: [(i64, i64); 10] = [
                (-3, 1),
                (-5, 2),
                (-3, 2),
                (-1, 2),
                (0, 1),
                (1, 3),
                (1, 2),
                (1, 1),
                (3, 2),
                (5, 2),
            ];
            let probes: Vec<Ball> = probe_rats
                .iter()
                .map(|&(n, d)| {
                    Ball::from_rational(&Rational::from_i64_pair(n, d).unwrap(), prec)
                })
                .collect();
            match &outcome.solutions {
                SolutionSet::AllReals => {
                    for (idx, p) in probes.iter().enumerate() {
                        let mut env = FxHashMap::default();
                        env.insert(var, p.clone());
                        let bl = eval_ball(&arena, orig_lhs, &env, prec);
                        let br = eval_ball(&arena, orig_rhs, &env, prec);
                        prop_assert!(
                            matches!((bl, br), (Some(l), Some(r)) if l.sub(&r, prec).contains_zero()),
                            "AllReals failed at probe {:?} on `{}`",
                            probe_rats[idx],
                            src
                        );
                    }
                }
                SolutionSet::NoSolution => {
                    for (idx, p) in probes.iter().enumerate() {
                        let mut env = FxHashMap::default();
                        env.insert(var, p.clone());
                        if let (Some(l), Some(r)) = (
                            eval_ball(&arena, orig_lhs, &env, prec),
                            eval_ball(&arena, orig_rhs, &env, prec),
                        ) {
                            prop_assert!(
                                l.sub(&r, prec).excludes_zero(),
                                "NoSolution missed real root {:?} on `{}`",
                                probe_rats[idx],
                                src
                            );
                        }
                    }
                }
                SolutionSet::Finite(_) => {
                    check_all_roots_satisfy_equation(&src);
                }
                SolutionSet::Unsupported => {}
            }
        }

        /// 512 randomized mixed real/complex/symbolic triples verifying `cmp_roots_ascending`
        /// satisfies strict total-order axioms (irreflexivity, antisymmetry, transitivity).
        #[test]
        fn prop_cmp_roots_ascending_is_strict_total_order(
            ia in 0usize..12,
            ib in 0usize..12,
            ic in 0usize..12,
        ) {
            let pool = [
                "-sqrt(19)",
                "-2",
                "0",
                "1/2",
                "sqrt(2)",
                "2",
                "pi",
                "-i",
                "i",
                "1 - 2*i",
                "a",
                "a + sqrt(2)",
            ];
            let mut syms = SymbolTable::new();
            let mut arena = Arena::default();
            let ctx = EvalContext {
                domain: DomainMode::Complex,
                ..EvalContext::default()
            };
            let ids: Vec<ExprId> = pool
                .iter()
                .map(|src| {
                    let p = parse(src, &ParseConfig::default());
                    lower(&p.ast, &mut arena, &mut syms, &ctx).unwrap()
                })
                .collect();
            let x = ids[ia];
            let y = ids[ib];
            let z = ids[ic];

            let cmp = |u, v| verify::cmp_roots_ascending(&arena, &syms, u, v);
            prop_assert_eq!(cmp(x, x), std::cmp::Ordering::Equal);
            prop_assert_eq!(cmp(x, y), cmp(y, x).reverse());
            prop_assert_eq!(cmp(y, z), cmp(z, y).reverse());
            prop_assert_eq!(cmp(x, z), cmp(z, x).reverse());
            if cmp(x, y) != std::cmp::Ordering::Greater && cmp(y, z) != std::cmp::Ordering::Greater {
                prop_assert!(
                    cmp(x, z) != std::cmp::Ordering::Greater,
                    "transitivity cycle among ({}, {}, {})",
                    pool[ia],
                    pool[ib],
                    pool[ic]
                );
            }
        }
    }

    #[test]
    fn audit_regressions_solve_soundness_matrix() {
        // #1: Impossible or restricted-domain equations MUST NEVER return AllReals!
        let (_, _, o_rad_imp, _) = solve_str(
            "sqrt(4*x^2 + 4) + 2*sqrt(x^2 + 1) = 0",
            "x",
            DomainMode::Real,
        );
        assert_ne!(o_rad_imp.solutions, SolutionSet::AllReals);
        let (_, _, o_rad_dom, _) = solve_str("sqrt(x^2) = x", "x", DomainMode::Real);
        assert_ne!(o_rad_dom.solutions, SolutionSet::AllReals);
        for restricted in [
            "(x - 1)/(x - 1) = 1",
            "ln(x) = ln(x)",
            "ln(x) - ln(x) = 0",
            "0 * ln(x) = 0",
            "log(x) = log(x)",
            "x^0 = 1",
            "tan(x) - tan(x) = 0",
            "x^(1/4) - x^(1/4) = 0",
            "x^(3/2) - x^(3/2) = 0",
            "0^x = 0^x",
            "x^x = x^x",
        ] {
            let (_, _, out_r, _) = solve_str(restricted, "x", DomainMode::Real);
            assert_eq!(
                out_r.solutions,
                SolutionSet::Unsupported,
                "domain-restricted identity `{restricted}` must return Unsupported, not {:?}",
                out_r.solutions
            );
        }

        // #2: Partial Unsupported in zero-product & abs MUST propagate Unsupported (no silent drops)!
        let (_, _, o_mul_u, _) = solve_str("(x - 1) * (x^5 - x - 1) = 0", "x", DomainMode::Real);
        assert_eq!(o_mul_u.solutions, SolutionSet::Unsupported);
        let (_, _, o_abs_u, _) = solve_str("abs(x^5 - x) = 2", "x", DomainMode::Real);
        assert_eq!(o_abs_u.solutions, SolutionSet::Unsupported);

        // #3: Constant/symbolic zero-equivalence unknown MUST return Unsupported, NEVER NoSolution or
        // bogus division by hidden zero!
        let (_, _, o_trig0, _) = solve_str("sin(2) - 2*sin(1)*cos(1) = 0", "x", DomainMode::Real);
        assert_eq!(o_trig0.solutions, SolutionSet::Unsupported);
        let (_, _, o_sym0, _) = solve_str("a = 0", "x", DomainMode::Real);
        assert_eq!(o_sym0.solutions, SolutionSet::Unsupported);
        let (_, _, o_lead0, _) = solve_str(
            "(sin(2) - 2*sin(1)*cos(1))*x + 1 = 0",
            "x",
            DomainMode::Real,
        );
        assert_eq!(o_lead0.solutions, SolutionSet::Unsupported);
        let (_, _, o_mul0, _) = solve_str(
            "(sin(2) - 2*sin(1)*cos(1))*(x - 1) = 0",
            "x",
            DomainMode::Real,
        );
        assert_eq!(o_mul0.solutions, SolutionSet::Unsupported);

        // #6: Complex radical extraneous root `sqrt(x) = -i` rejected (`x = -1` extraneous);
        // symbolic radical `sqrt(x) = -1 - a^2` refused honestly as Unsupported!
        let (a, s, o_ci, _) = solve_str("sqrt(x) = -i", "x", DomainMode::Complex);
        assert_eq!(o_ci.solutions, SolutionSet::NoSolution);
        assert_eq!(codes(&a, &s, &o_ci.extraneous), vec!["-1"]);

        let (_, _, o_sym_rad, _) = solve_str("sqrt(x) = -1 - a^2", "x", DomainMode::Real);
        assert_eq!(o_sym_rad.solutions, SolutionSet::Unsupported);

        // #7: Mixed real/symbolic roots `(x - 2)*(x - a)*(x + sqrt(19)) = 0` sorts without panic!
        let (a, s, o_mix, _) = solve_str(
            "(x - 2) * (x - a) * (x + sqrt(19)) = 0",
            "x",
            DomainMode::Real,
        );
        let SolutionSet::Finite(rs) = o_mix.solutions else {
            panic!("expected 3 roots");
        };
        assert_eq!(codes(&a, &s, &rs), vec!["-sqrt(19)", "2", "a"]);

        // #8: Equivalent non-expanded roots deduplicate cleanly via Expand fallback!
        let (a, s, o_dup, _) = solve_str(
            "(2*x - (1 + sqrt(2))) * (x - 1/2 - sqrt(2)/2) = 0",
            "x",
            DomainMode::Real,
        );
        let SolutionSet::Finite(rs) = o_dup.solutions else {
            panic!("expected 1 deduplicated root");
        };
        assert_eq!(rs.len(), 1, "expected 1 root, got {:?}", codes(&a, &s, &rs));

        // #9: Parametric equations record explicit NonZero / NonNegative assumptions!
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext::default();
        let eq = lower(
            &parse("a*x^2 + b*x + c = 0", &ParseConfig::default()).ast,
            &mut arena,
            &mut syms,
            &ctx,
        )
        .unwrap();
        let x_sym = syms.intern("x");
        let a_sym = syms.intern("a");
        let a_id = arena.sym(a_sym).unwrap();
        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = NoopSink;
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        let out = solve(&mut rcx, eq, x_sym).unwrap();
        assert!(matches!(out.solutions, SolutionSet::Finite(ref rs) if rs.len() == 2));
        assert!(
            rcx.assumptions().contains(&Assume::NonZero(a_id)),
            "expected Assume::NonZero(a), got {:?}",
            rcx.assumptions()
        );
        assert!(
            rcx.assumptions()
                .iter()
                .any(|asmp| matches!(asmp, Assume::NonNegative(_))),
            "expected Assume::NonNegative(discriminant), got {:?}",
            rcx.assumptions()
        );
    }
}
