//! Layer 1 three-valued decision engine (`Proven | Refuted { counterexample } | Unknown`).
//!
//! Strict invariant: ZERO false `Proven` verdicts. Any claim outside exact algebraic, polynomial,
//! propositional, `RealSet`, or finite-structure decision procedures returns honest `Unknown`
//! unless a concrete counterexample refutes it.

use std::cmp::Ordering;

use mathrix_calculus::{eval_diff_calls, eval_integrate_calls, eval_limit_calls};
use mathrix_ir::{
    Arena, Budget, BuiltinFn, CancelToken, Constant, DomainMode, EvalContext, ExprId, Func, Node,
    RelOp, SymbolId, SymbolTable, lower,
};
use mathrix_num::{Ball, Precision, Rational};
use mathrix_rules::RewriteCtx;
use mathrix_simplify::{SimplifyGoal, eval_ball_in_domain, simplify, substitute_symbols};
use mathrix_steps::{Assume, NoopSink};
use mathrix_structures::{
    MeasureValue, RealSet, lebesgue_measure, parse_real_set, set_classify, tautology,
};
use mathrix_syntax::{ParseConfig, parse};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::Verdict;

const PROBE_POINTS: &[(i64, i64)] = &[
    (-1, 1),
    (0, 1),
    (1, 1),
    (1, 2),
    (-1, 2),
    (2, 1),
    (-2, 1),
    (3, 1),
    (-3, 1),
    (1, 3),
    (-1, 3),
    (5, 2),
    (-5, 2),
    (10, 1),
    (-10, 1),
];

/// Evaluates a mathematical claim to [`Verdict::Proven`], [`Verdict::Refuted`], or
/// [`Verdict::Unknown`].
pub fn decide(claim: &str, ctx: EvalContext, cancel: &CancelToken) -> Verdict {
    let raw = claim.trim();
    if raw.is_empty() {
        return Verdict::Unknown {
            reason: "empty claim".to_owned(),
        };
    }

    // 1. Explicit `tautology:` prefix or propositional logic syntax.
    if let Some(rest) = raw.strip_prefix("tautology:") {
        return decide_propositional(rest.trim());
    }
    if looks_propositional(raw) {
        return decide_propositional(raw);
    }

    // 2. RealSet / Lebesgue measure / topological predicate claims.
    if let Some(v) = try_decide_real_set_claim(raw) {
        return v;
    }

    // 3. Algebraic equality or inequality claim.
    decide_algebraic_relation(raw, ctx, cancel)
}

/// Alias for [`decide`].
pub fn prove(claim: &str, ctx: EvalContext, cancel: &CancelToken) -> Verdict {
    decide(claim, ctx, cancel)
}

fn looks_propositional(s: &str) -> bool {
    if s.contains("->")
        || s.contains("<->")
        || s.contains('&')
        || s.contains('~')
        || s.contains('∨')
        || s.contains('∧')
        || s.contains('¬')
        || s.contains('→')
        || s.contains('↔')
        || s.contains('⊕')
    {
        return true;
    }
    // `|` is propositional OR only when no algebraic comparison operator is present
    // (so `|x| >= 0` or `|x - 1| = 2` routes to algebraic decision, not boolean logic!).
    let has_cmp = s.contains('=') || s.contains('<') || s.contains('>');
    if !has_cmp && s.contains('|') {
        return true;
    }
    // Check `!` as unary prefix (e.g. `!p` or `!(p)`), NOT factorial (`5!`) or `!=`.
    let bytes = s.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'!' {
            let prev = i.checked_sub(1).and_then(|k| bytes.get(k)).copied();
            let next = bytes.get(i + 1).copied();
            let is_postfix = matches!(prev, Some(b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b')'));
            if !is_postfix && matches!(next, Some(b'a'..=b'z' | b'A'..=b'Z' | b'(')) {
                return true;
            }
        }
    }
    false
}

fn decide_propositional(formula: &str) -> Verdict {
    match tautology(formula) {
        Ok(res) if res.is_tautology => Verdict::Proven {
            method: "propositional_truth_table".to_owned(),
            certificate: Some("all truth assignments evaluate to true".to_owned()),
        },
        Ok(res) => Verdict::Refuted {
            method: "propositional_truth_table".to_owned(),
            counterexample: res
                .counterexample
                .unwrap_or_else(|| "falsifying model".to_owned()),
        },
        Err(e) => Verdict::Unknown {
            reason: format!("could not parse propositional claim: {e}"),
        },
    }
}

type SetPred = (
    &'static str,
    fn(&mathrix_structures::SetClassification) -> bool,
    &'static str,
);

fn find_matching_call_close(s: &str, open: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (idx, ch) in s[open..].char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn cmp_measure(a: &MeasureValue, b: &MeasureValue) -> Ordering {
    match (a, b) {
        (MeasureValue::Infinite, MeasureValue::Infinite) => Ordering::Equal,
        (MeasureValue::Infinite, MeasureValue::Finite(_)) => Ordering::Greater,
        (MeasureValue::Finite(_), MeasureValue::Infinite) => Ordering::Less,
        (MeasureValue::Finite(x), MeasureValue::Finite(y)) => x.cmp(y),
    }
}

fn try_decide_real_set_claim(raw: &str) -> Option<Verdict> {
    // Check `measure(S) <op> val` or `lebesgue_measure(S) <op> val` with full relational ops.
    let low = raw.to_ascii_lowercase();
    if low.starts_with("measure(") || low.starts_with("lebesgue_measure(") {
        let open = raw.find('(')?;
        let close = find_matching_call_close(raw, open)?;
        let set_src = raw[open + 1..close].trim().trim_matches('"');
        let rest = raw[close + 1..].trim();
        let (op, op_str, rhs) = if let Some(r) = rest.strip_prefix("!=") {
            (RelOp::Ne, "!=", r)
        } else if let Some(r) = rest.strip_prefix("<=") {
            (RelOp::Le, "<=", r)
        } else if let Some(r) = rest.strip_prefix(">=") {
            (RelOp::Ge, ">=", r)
        } else if let Some(r) = rest.strip_prefix("==") {
            (RelOp::Eq, "=", r)
        } else if let Some(r) = rest.strip_prefix('<') {
            (RelOp::Lt, "<", r)
        } else if let Some(r) = rest.strip_prefix('>') {
            (RelOp::Gt, ">", r)
        } else {
            let r = rest.strip_prefix('=')?;
            (RelOp::Eq, "=", r)
        };
        let set = match parse_real_set(set_src) {
            Ok(s) => s,
            Err(e) => {
                return Some(Verdict::Unknown {
                    reason: format!("invalid set `{set_src}`: {e}"),
                });
            }
        };
        let actual = lebesgue_measure(&set);
        let rhs_clean = rhs.trim().to_ascii_lowercase();
        let expected = if matches!(rhs_clean.as_str(), "inf" | "+inf" | "infinity" | "∞") {
            MeasureValue::Infinite
        } else if let Some((n, d)) = rhs_clean.split_once('/') {
            let nv = n.trim().parse::<i64>().ok()?;
            let dv = d.trim().parse::<i64>().ok()?;
            MeasureValue::Finite(Rational::from_i64_pair(nv, dv).ok()?)
        } else {
            MeasureValue::Finite(Rational::from_decimal_str(&rhs_clean).ok()?)
        };
        let ord = cmp_measure(&actual, &expected);
        let holds = match op {
            RelOp::Eq => ord == Ordering::Equal,
            RelOp::Ne => ord != Ordering::Equal,
            RelOp::Le => ord != Ordering::Greater,
            RelOp::Lt => ord == Ordering::Less,
            RelOp::Ge => ord != Ordering::Less,
            RelOp::Gt => ord == Ordering::Greater,
        };
        return if holds {
            Some(Verdict::Proven {
                method: "exact_lebesgue_measure".to_owned(),
                certificate: Some(format!(
                    "m({set_src}) = {actual} satisfies {op_str} {expected}"
                )),
            })
        } else {
            Some(Verdict::Refuted {
                method: "exact_lebesgue_measure".to_owned(),
                counterexample: format!("m({set_src}) = {actual} fails {op_str} {expected}"),
            })
        };
    }

    let preds: &[SetPred] = &[
        ("is_open(", |c| c.open, "open"),
        ("is_closed(", |c| c.closed, "closed"),
        ("is_clopen(", |c| c.clopen, "clopen"),
        ("is_bounded(", |c| c.bounded, "bounded"),
        ("is_compact(", |c| c.compact, "compact"),
        ("is_connected(", |c| c.connected, "connected"),
        ("is_dense(", |c| c.dense, "dense"),
        ("is_nowhere_dense(", |c| c.nowhere_dense, "nowhere_dense"),
        ("is_borel(", |c| c.borel, "borel"),
        ("is_f_sigma(", |c| c.f_sigma, "f_sigma"),
        ("is_g_delta(", |c| c.g_delta, "g_delta"),
    ];
    for &(prefix, check, label) in preds {
        if low.starts_with(prefix) && raw.ends_with(')') {
            let inner = raw[prefix.len()..raw.len() - 1].trim().trim_matches('"');
            let set = match parse_real_set(inner) {
                Ok(s) => s,
                Err(e) => {
                    return Some(Verdict::Unknown {
                        reason: format!("invalid set `{inner}`: {e}"),
                    });
                }
            };
            let cls = set_classify(&set);
            if check(&cls) {
                return Some(Verdict::Proven {
                    method: "real_set_classification".to_owned(),
                    certificate: Some(format!("{inner} is {label} ({})", cls.summary)),
                });
            }
            let witness = real_set_counterexample(&set, label, &cls.summary);
            return Some(Verdict::Refuted {
                method: "real_set_classification".to_owned(),
                counterexample: witness,
            });
        }
    }

    None
}

fn real_set_counterexample(set: &RealSet, prop: &str, summary: &str) -> String {
    match (set, prop) {
        (RealSet::Harmonic, "closed" | "compact") => {
            "0 is a limit point of {1/n} with 0 not in {1/n}".to_owned()
        }
        (RealSet::Rationals, "g_delta") => {
            "Q is countable and dense with dense complement R\\Q (Baire Category Theorem)"
                .to_owned()
        }
        (RealSet::Irrationals, "f_sigma") => {
            "R\\Q is dense with dense countable complement Q (Baire Category Theorem)".to_owned()
        }
        (RealSet::Cantor | RealSet::FatCantor(_), "connected") => {
            "Cantor-type set is totally disconnected (separated by removed open gaps)".to_owned()
        }
        (RealSet::Rationals, "open" | "closed") => {
            "every open interval contains both rationals and irrationals".to_owned()
        }
        _ => format!("property `{prop}` fails ({summary})"),
    }
}

pub(crate) fn decide_algebraic_relation(
    raw: &str,
    ctx: EvalContext,
    cancel: &CancelToken,
) -> Verdict {
    let normalized = raw.replace("==", "=");
    let parsed = parse(&normalized, &ParseConfig::default());
    if parsed.ast.has_errors() {
        return Verdict::Unknown {
            reason: format!("syntax error parsing claim `{raw}`"),
        };
    }

    let mut arena = Arena::default();
    let mut syms = SymbolTable::new();
    let Ok(expr) = lower(&parsed.ast, &mut arena, &mut syms, &ctx) else {
        return Verdict::Unknown {
            reason: format!("failed lowering claim `{raw}`"),
        };
    };

    let Node::Rel(op, lhs, rhs) = arena.get(expr).clone() else {
        return Verdict::Unknown {
            reason: format!("claim `{raw}` is not a relational equality or inequality"),
        };
    };

    decide_rel_expr(&mut arena, &syms, op, lhs, rhs, ctx, cancel)
}

pub(crate) fn decide_rel_expr(
    arena: &mut Arena,
    syms: &SymbolTable,
    op: RelOp,
    lhs: ExprId,
    rhs: ExprId,
    ctx: EvalContext,
    cancel: &CancelToken,
) -> Verdict {
    let budget = Budget::default();
    let mut noop = NoopSink;

    // Collect pre-simplification domain restrictions (e.g. `1/x`, `ln(x)`, `sqrt(x)`, `tan(x)`)
    // BEFORE simplification can cancel holes like `x/x -> 1`, `1/x - 1/x -> 0`, `0*(1/x) -> 0`!
    let mut restrictions = Vec::new();
    collect_domain_restrictions(arena, lhs, ctx.domain, &mut restrictions);
    collect_domain_restrictions(arena, rhs, ctx.domain, &mut restrictions);

    let diff_raw = match arena.sub(lhs, rhs) {
        Ok(d) => d,
        Err(e) => {
            return Verdict::Unknown {
                reason: format!("interrupted: {e}"),
            };
        }
    };

    let (diff_simp, simplify_assumptions) = {
        let mut rcx = RewriteCtx::new(arena, syms, &ctx, &budget, cancel, &mut noop);
        let c1 = match eval_diff_calls(&mut rcx, diff_raw) {
            Ok(v) => v,
            Err(e) => {
                return Verdict::Unknown {
                    reason: format!("{e}"),
                };
            }
        };
        let c2 = match eval_integrate_calls(&mut rcx, c1) {
            Ok(v) => v,
            Err(e) => {
                return Verdict::Unknown {
                    reason: format!("{e}"),
                };
            }
        };
        let c3 = match eval_limit_calls(&mut rcx, c2) {
            Ok(v) => v,
            Err(e) => {
                return Verdict::Unknown {
                    reason: format!("{e}"),
                };
            }
        };
        let auto = match simplify(&mut rcx, c3, SimplifyGoal::Auto) {
            Ok(v) => v,
            Err(e) => {
                return Verdict::Unknown {
                    reason: format!("{e}"),
                };
            }
        };
        let expanded = match simplify(&mut rcx, auto, SimplifyGoal::Expand) {
            Ok(v) => v,
            Err(_) => auto,
        };
        (expanded, rcx.assumptions().to_vec())
    };

    for assume in simplify_assumptions {
        restrictions.push(match assume {
            Assume::NonZero(id) => DomainRestriction::NonZero(id),
            Assume::NonNegative(id) => DomainRestriction::NonNegative(id),
            Assume::Positive(id) => DomainRestriction::Positive(id),
        });
    }

    if contains_undefined(arena, diff_simp) {
        return Verdict::Unknown {
            reason: "expression contains undefined value".to_owned(),
        };
    }

    let raw_verdict = match op {
        RelOp::Eq => decide_zero_eq(arena, syms, diff_simp, ctx, cancel),
        RelOp::Ne => match decide_zero_eq(arena, syms, diff_simp, ctx, cancel) {
            Verdict::Proven { .. } => Verdict::Refuted {
                method: "symbolic_identity".to_owned(),
                counterexample: "both sides are identically equal".to_owned(),
            },
            Verdict::Refuted { .. } => {
                // Only proven for all x if constant; otherwise unknown unless proven non-vanishing.
                if collect_free_syms(arena, diff_simp).is_empty() {
                    Verdict::Proven {
                        method: "constant_inequality".to_owned(),
                        certificate: Some("constant difference is non-zero".to_owned()),
                    }
                } else {
                    Verdict::Unknown {
                        reason: "non-equality may still vanish at some root".to_owned(),
                    }
                }
            }
            Verdict::Unknown { reason } => Verdict::Unknown { reason },
        },
        RelOp::Ge => decide_nonneg(arena, syms, diff_simp, false, ctx, cancel),
        RelOp::Gt => decide_nonneg(arena, syms, diff_simp, true, ctx, cancel),
        RelOp::Le => {
            let Ok(neg_d) = arena.neg(diff_simp) else {
                return Verdict::Unknown {
                    reason: "budget exceeded".to_owned(),
                };
            };
            let neg_s = {
                let mut rcx = RewriteCtx::new(arena, syms, &ctx, &budget, cancel, &mut noop);
                simplify(&mut rcx, neg_d, SimplifyGoal::Expand).unwrap_or(neg_d)
            };
            decide_nonneg(arena, syms, neg_s, false, ctx, cancel)
        }
        RelOp::Lt => {
            let Ok(neg_d) = arena.neg(diff_simp) else {
                return Verdict::Unknown {
                    reason: "budget exceeded".to_owned(),
                };
            };
            let neg_s = {
                let mut rcx = RewriteCtx::new(arena, syms, &ctx, &budget, cancel, &mut noop);
                simplify(&mut rcx, neg_d, SimplifyGoal::Expand).unwrap_or(neg_d)
            };
            decide_nonneg(arena, syms, neg_s, true, ctx, cancel)
        }
    };

    // Guard against domain-hole false positives: if the algebraic simplifier cancelled a
    // singularity (e.g. `x/x = 1`, `1/x - 1/x = 0`, `0*(1/x) = 0`, `ln(x) - ln(x) = 0`),
    // NEVER return unconditional `Proven`!
    if matches!(raw_verdict, Verdict::Proven { .. }) {
        if let Some(hole_verdict) = check_domain_restrictions(arena, syms, &restrictions, ctx) {
            return hole_verdict;
        }
    }

    raw_verdict
}

fn decide_zero_eq(
    arena: &mut Arena,
    syms: &SymbolTable,
    diff: ExprId,
    ctx: EvalContext,
    cancel: &CancelToken,
) -> Verdict {
    if matches!(arena.get(diff), Node::Integer(i) if i.is_zero()) {
        return Verdict::Proven {
            method: "symbolic_identity".to_owned(),
            certificate: Some("lhs - rhs simplifies identically to 0".to_owned()),
        };
    }

    let mut free = collect_free_syms(arena, diff);
    free.sort_by(|a, b| syms.name(*a).cmp(syms.name(*b)));

    // Complex-domain order guard: `ℂ` is not an ordered field, so inequalities involving
    // free complex variables or the imaginary unit `i` can NEVER be globally Proven over `ℂ`.
    if ctx.domain == DomainMode::Complex && (!free.is_empty() || contains_imaginary(arena, diff)) {
        return Verdict::Unknown {
            reason: "order inequalities are not globally valid over C".to_owned(),
        };
    }

    if free.is_empty() {
        let env: FxHashMap<SymbolId, Ball> = FxHashMap::default();
        let prec = Precision::clamped(256);
        if let Some(ball) = eval_ball_in_domain(arena, diff, &env, prec, ctx.domain)
            && ball.is_finite()
            && !ball.contains_zero()
        {
            return Verdict::Refuted {
                method: "ball_excludes_zero".to_owned(),
                counterexample: format!(
                    "constant difference is non-zero (≈ {})",
                    ball.to_decimal(12)
                        .map_or_else(|| "nonzero".to_owned(), |d| d.to_canonical_string())
                ),
            };
        }
        return Verdict::Unknown {
            reason: "constant residual could not be proven identically zero".to_owned(),
        };
    }

    // Deterministic rational counterexample probing.
    let prec = Precision::clamped(256);
    for (p_idx, _) in PROBE_POINTS.iter().enumerate() {
        if cancel.is_cancelled() {
            return Verdict::Unknown {
                reason: "cancelled".to_owned(),
            };
        }
        let mut env: FxHashMap<SymbolId, Ball> = FxHashMap::default();
        let mut assigns = Vec::with_capacity(free.len());
        for (v_idx, &sym) in free.iter().enumerate() {
            let (n, d) = PROBE_POINTS[(p_idx + v_idx * 3) % PROBE_POINTS.len()];
            let q = Rational::from_i64_pair(n, d).expect("non-zero denom");
            env.insert(sym, Ball::from_rational(&q, prec));
            assigns.push((sym, q));
        }
        if let Some(ball) = eval_ball_in_domain(arena, diff, &env, prec, ctx.domain)
            && ball.is_finite()
            && !ball.contains_zero()
        {
            return Verdict::Refuted {
                method: "rational_counterexample".to_owned(),
                counterexample: format_assigns(syms, &assigns),
            };
        }
    }

    Verdict::Unknown {
        reason: "expressions appear numerically consistent on probes, but no symbolic identity proof found".to_owned(),
    }
}

/// Decides `diff >= 0` (when `strict == false`) or `diff > 0` (when `strict == true`).
fn decide_nonneg(
    arena: &mut Arena,
    syms: &SymbolTable,
    diff: ExprId,
    strict: bool,
    ctx: EvalContext,
    cancel: &CancelToken,
) -> Verdict {
    // 1. Exact constant integer/rational.
    match arena.get(diff) {
        Node::Integer(i) => {
            let ok = if strict {
                i.is_positive()
            } else {
                !i.is_negative()
            };
            return if ok {
                Verdict::Proven {
                    method: "exact_constant_order".to_owned(),
                    certificate: Some(format!("constant difference {i} satisfies inequality")),
                }
            } else {
                Verdict::Refuted {
                    method: "exact_constant_order".to_owned(),
                    counterexample: format!("constant difference equals {i}"),
                }
            };
        }
        Node::Rational(r) => {
            let ok = if strict {
                r.is_positive()
            } else {
                !r.is_negative()
            };
            return if ok {
                Verdict::Proven {
                    method: "exact_constant_order".to_owned(),
                    certificate: Some(format!("constant difference {r} satisfies inequality")),
                }
            } else {
                Verdict::Refuted {
                    method: "exact_constant_order".to_owned(),
                    counterexample: format!("constant difference equals {r}"),
                }
            };
        }
        _ => {}
    }

    let mut free = collect_free_syms(arena, diff);
    free.sort_by(|a, b| syms.name(*a).cmp(syms.name(*b)));

    // Complex-domain order guard: `ℂ` is not an ordered field, so inequalities involving
    // free complex variables or the imaginary unit `i` can NEVER be globally Proven over `ℂ`.
    if ctx.domain == DomainMode::Complex && (!free.is_empty() || contains_imaginary(arena, diff)) {
        return Verdict::Unknown {
            reason: "order inequalities are not globally valid over C".to_owned(),
        };
    }

    if free.is_empty() {
        let env: FxHashMap<SymbolId, Ball> = FxHashMap::default();
        let prec = Precision::clamped(256);
        if let Some(ball) = eval_ball_in_domain(arena, diff, &env, prec, ctx.domain)
            && ball.is_finite()
        {
            if ball.is_strictly_positive() {
                return Verdict::Proven {
                    method: "ball_positive".to_owned(),
                    certificate: Some("rigorous ball strictly positive".to_owned()),
                };
            }
            if ball.is_strictly_negative() {
                return Verdict::Refuted {
                    method: "ball_negative".to_owned(),
                    counterexample: format!(
                        "constant difference is strictly negative (≈ {})",
                        ball.to_decimal(10)
                            .map_or_else(|| "< 0".to_owned(), |d| d.to_canonical_string())
                    ),
                };
            }
        }
        return Verdict::Unknown {
            reason: "constant inequality undecided".to_owned(),
        };
    }

    // 2. Univariate polynomial exact decision procedure over `ℚ`!
    if free.len() == 1 {
        let var = free[0];
        if let Some(coeffs) = extract_univariate_rat_poly(arena, diff, var) {
            if let Some(v) = decide_univariate_poly(syms.name(var), &coeffs, strict) {
                return v;
            }
        }
    }

    // 3. Deterministic rational counterexample probing (`x = -1` checked first!).
    let prec = Precision::clamped(256);
    for (p_idx, _) in PROBE_POINTS.iter().enumerate() {
        if cancel.is_cancelled() {
            return Verdict::Unknown {
                reason: "cancelled".to_owned(),
            };
        }
        let mut env: FxHashMap<SymbolId, Ball> = FxHashMap::default();
        let mut assigns = Vec::with_capacity(free.len());
        let mut subst: FxHashMap<SymbolId, ExprId> = FxHashMap::default();
        for (v_idx, &sym) in free.iter().enumerate() {
            let (n, d) = PROBE_POINTS[(p_idx + v_idx * 3) % PROBE_POINTS.len()];
            let q = Rational::from_i64_pair(n, d).expect("non-zero denom");
            env.insert(sym, Ball::from_rational(&q, prec));
            if let Ok(qid) = arena.rat(q.clone()) {
                subst.insert(sym, qid);
            }
            assigns.push((sym, q));
        }

        // Exact rational substitution catches strict `0 > 0` failures (e.g. `x^2 > 0` at `x = 0`)!
        if strict
            && subst.len() == free.len()
            && let Ok(subbed) = substitute_symbols(arena, diff, &subst)
        {
            let budget = Budget::default();
            let mut noop = NoopSink;
            let mut rcx = RewriteCtx::new(arena, syms, &ctx, &budget, cancel, &mut noop);
            if let Ok(simp) = simplify(&mut rcx, subbed, SimplifyGoal::Auto)
                && matches!(rcx.arena.get(simp), Node::Integer(i) if i.is_zero())
            {
                return Verdict::Refuted {
                    method: "exact_zero_on_strict_inequality".to_owned(),
                    counterexample: format_assigns(syms, &assigns),
                };
            }
        }

        if let Some(ball) = eval_ball_in_domain(arena, diff, &env, prec, ctx.domain)
            && ball.is_strictly_negative()
        {
            return Verdict::Refuted {
                method: "rational_counterexample".to_owned(),
                counterexample: format_assigns(syms, &assigns),
            };
        }
    }

    Verdict::Unknown {
        reason: "no global positivity proof or counterexample found for this inequality".to_owned(),
    }
}

/// Exact univariate polynomial positivity / non-negativity decision procedure over `ℚ`.
fn decide_univariate_poly(var_name: &str, coeffs: &[Rational], strict: bool) -> Option<Verdict> {
    let mut deg = coeffs.len();
    while deg > 0 && coeffs[deg - 1].is_zero() {
        deg -= 1;
    }
    if deg == 0 {
        return Some(if strict {
            Verdict::Refuted {
                method: "polynomial_zero".to_owned(),
                counterexample: format!("{var_name} = 0"),
            }
        } else {
            Verdict::Proven {
                method: "polynomial_zero".to_owned(),
                certificate: Some("0 >= 0".to_owned()),
            }
        });
    }
    let d = deg - 1;
    if d == 0 {
        let c0 = &coeffs[0];
        let ok = if strict {
            c0.is_positive()
        } else {
            !c0.is_negative()
        };
        return Some(if ok {
            Verdict::Proven {
                method: "constant_poly".to_owned(),
                certificate: Some(format!("{c0} satisfies inequality")),
            }
        } else {
            Verdict::Refuted {
                method: "constant_poly".to_owned(),
                counterexample: format!("{var_name} = 0 (value = {c0})"),
            }
        });
    }

    // Odd-degree polynomial is unbounded below -> always refutable!
    if d % 2 == 1 {
        let lead = &coeffs[d];
        let dir = if lead.is_positive() { -1i64 } else { 1i64 };
        let mut mag = 1i64;
        for _ in 0..40 {
            let x = Rational::from(dir * mag);
            let val = eval_poly(coeffs, &x);
            if val.is_negative() || (strict && val.is_zero()) {
                return Some(Verdict::Refuted {
                    method: "odd_degree_unbounded".to_owned(),
                    counterexample: format!("{var_name} = {x}"),
                });
            }
            mag = mag.saturating_mul(2);
        }
        return None;
    }

    // Quadratic `a x^2 + b x + c`: exact discriminant decision!
    if d == 2 {
        let c = &coeffs[0];
        let b = &coeffs[1];
        let a = &coeffs[2];
        let four = Rational::from(4i64);
        let disc = b.clone() * b.clone() - four * a.clone() * c.clone();
        if a.is_positive() {
            if (!strict && !disc.is_positive()) || (strict && disc.is_negative()) {
                return Some(Verdict::Proven {
                    method: "quadratic_complete_square".to_owned(),
                    certificate: Some(format!("a = {a} > 0 and discriminant Δ = {disc}")),
                });
            }
            // Vertex `x_v = -b / (2a)` violates inequality!
            let two_a = Rational::from(2i64) * a.clone();
            let xv = (-b.clone())
                .checked_div(&two_a)
                .unwrap_or_else(|_| Rational::zero());
            return Some(Verdict::Refuted {
                method: "quadratic_vertex_witness".to_owned(),
                counterexample: format!("{var_name} = {xv}"),
            });
        }
        // `a < 0`: goes to `-∞` -> find concrete integer witness!
        let mut mag = 0i64;
        for _ in 0..40 {
            for sign in [-1i64, 1i64] {
                let x = Rational::from(sign * mag);
                let val = eval_poly(coeffs, &x);
                if val.is_negative() || (strict && val.is_zero()) {
                    return Some(Verdict::Refuted {
                        method: "quadratic_negative_leading".to_owned(),
                        counterexample: format!("{var_name} = {x}"),
                    });
                }
            }
            mag = if mag == 0 { 1 } else { mag.saturating_mul(2) };
        }
        return None;
    }

    // Even degree >= 4 with negative leading coefficient -> unbounded below!
    if coeffs[d].is_negative() {
        let mut mag = 0i64;
        for _ in 0..40 {
            for sign in [-1i64, 1i64] {
                let x = Rational::from(sign * mag);
                let val = eval_poly(coeffs, &x);
                if val.is_negative() || (strict && val.is_zero()) {
                    return Some(Verdict::Refuted {
                        method: "even_degree_negative_leading".to_owned(),
                        counterexample: format!("{var_name} = {x}"),
                    });
                }
            }
            mag = if mag == 0 { 1 } else { mag.saturating_mul(2) };
        }
    }

    // Even-degree sum of non-negative even powers (`c_0 + c_2 x^2 + c_4 x^4 + ...`).
    let all_even_nonneg = coeffs.iter().enumerate().all(|(k, c)| {
        if k % 2 == 1 {
            c.is_zero()
        } else {
            !c.is_negative()
        }
    });
    if all_even_nonneg {
        if !strict || coeffs[0].is_positive() {
            return Some(Verdict::Proven {
                method: "sum_of_even_powers".to_owned(),
                certificate: Some(
                    "all odd coefficients are 0 and all even-power coefficients are non-negative"
                        .to_owned(),
                ),
            });
        }
        return Some(Verdict::Refuted {
            method: "strict_zero_at_origin".to_owned(),
            counterexample: format!("{var_name} = 0"),
        });
    }

    // Biquadratic `a x^4 + b x^2 + c` (all odd coefficients 0, `a > 0`): check quadratic on `u = x^2 >= 0`!
    if d == 4 && coeffs[1].is_zero() && coeffs[3].is_zero() && coeffs[4].is_positive() {
        let a = &coeffs[4];
        let b = &coeffs[2];
        let c = &coeffs[0];
        let disc = b.clone() * b.clone() - Rational::from(4i64) * a.clone() * c.clone();
        if (!strict && !disc.is_positive()) || (strict && disc.is_negative()) {
            return Some(Verdict::Proven {
                method: "biquadratic_sos".to_owned(),
                certificate: Some(format!("biquadratic discriminant Δ = {disc}")),
            });
        }
    }

    None
}

fn eval_poly(coeffs: &[Rational], x: &Rational) -> Rational {
    let mut acc = Rational::zero();
    for c in coeffs.iter().rev() {
        acc = acc * x.clone() + c.clone();
    }
    acc
}

fn extract_univariate_rat_poly(arena: &Arena, id: ExprId, var: SymbolId) -> Option<Vec<Rational>> {
    match arena.get(id) {
        Node::Integer(i) => Some(vec![Rational::from_integer(i.clone())]),
        Node::Rational(r) => Some(vec![r.clone()]),
        Node::Symbol(s) if *s == var => Some(vec![Rational::zero(), Rational::one()]),
        Node::Add(xs) => {
            let mut acc: Vec<Rational> = vec![Rational::zero()];
            for &x in xs {
                let p = extract_univariate_rat_poly(arena, x, var)?;
                if p.len() > acc.len() {
                    acc.resize(p.len(), Rational::zero());
                }
                for (i, c) in p.into_iter().enumerate() {
                    acc[i] = acc[i].clone() + c;
                }
            }
            Some(acc)
        }
        Node::Mul(xs) => {
            let mut acc = vec![Rational::one()];
            for &x in xs {
                let p = extract_univariate_rat_poly(arena, x, var)?;
                if acc.len() + p.len() > 32 {
                    return None;
                }
                let mut next = vec![Rational::zero(); acc.len() + p.len() - 1];
                for (i, a) in acc.iter().enumerate() {
                    for (j, b) in p.iter().enumerate() {
                        next[i + j] = next[i + j].clone() + a.clone() * b.clone();
                    }
                }
                acc = next;
            }
            Some(acc)
        }
        Node::Pow(b, e) => {
            let Node::Integer(k) = arena.get(*e) else {
                return None;
            };
            let exp = k.to_u32()?;
            if exp > 12 {
                return None;
            }
            let base = extract_univariate_rat_poly(arena, *b, var)?;
            let mut acc = vec![Rational::one()];
            for _ in 0..exp {
                let mut next = vec![Rational::zero(); acc.len() + base.len() - 1];
                for (i, a) in acc.iter().enumerate() {
                    for (j, bv) in base.iter().enumerate() {
                        next[i + j] = next[i + j].clone() + a.clone() * bv.clone();
                    }
                }
                acc = next;
            }
            Some(acc)
        }
        _ => None,
    }
}

pub(crate) fn collect_free_syms(arena: &Arena, root: ExprId) -> Vec<SymbolId> {
    let mut visited = FxHashSet::default();
    let mut out = FxHashSet::default();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match arena.get(id) {
            Node::Symbol(s) => {
                out.insert(*s);
            }
            Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => stack.extend_from_slice(xs),
            Node::Matrix { entries, .. } => stack.extend_from_slice(entries),
            Node::Pow(a, b) | Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
            Node::Integer(_) | Node::Rational(_) | Node::Constant(_) | Node::Str(_) => {}
        }
    }
    out.into_iter().collect()
}

#[derive(Clone, Copy, Debug)]
enum DomainRestriction {
    NonZero(ExprId),
    Positive(ExprId),
    NonNegative(ExprId),
    UnitInterval(ExprId),
    TanDomain(ExprId),
    CotDomain(ExprId),
}

fn is_even_denom(r: &Rational) -> bool {
    r.denom()
        .to_string()
        .as_bytes()
        .last()
        .is_some_and(|b| (b - b'0') % 2 == 0)
}

fn collect_domain_restrictions(
    arena: &Arena,
    root: ExprId,
    domain: DomainMode,
    out: &mut Vec<DomainRestriction>,
) {
    let mut visited = FxHashSet::default();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match arena.get(id) {
            Node::Pow(b, e) => {
                match arena.get(*e) {
                    Node::Integer(k) => {
                        if k.is_negative() {
                            out.push(DomainRestriction::NonZero(*b));
                        }
                    }
                    Node::Rational(r) => {
                        if domain == DomainMode::Real && is_even_denom(r) {
                            if r.is_negative() {
                                out.push(DomainRestriction::Positive(*b));
                            } else {
                                out.push(DomainRestriction::NonNegative(*b));
                            }
                        } else if r.is_negative() {
                            out.push(DomainRestriction::NonZero(*b));
                        }
                    }
                    _ => {
                        // Symbolic or transcendental exponent: guard non-positive base unless constant > 0.
                        let clearly_pos_const = matches!(
                            arena.get(*b),
                            Node::Integer(k) if k.is_positive()
                        ) || matches!(
                            arena.get(*b),
                            Node::Rational(r) if r.is_positive()
                        ) || matches!(
                            arena.get(*b),
                            Node::Constant(Constant::E | Constant::Pi)
                        );
                        if !clearly_pos_const {
                            if domain == DomainMode::Real {
                                out.push(DomainRestriction::Positive(*b));
                            } else {
                                out.push(DomainRestriction::NonZero(*b));
                            }
                        }
                    }
                }
                stack.push(*b);
                stack.push(*e);
            }
            Node::Apply(Func::Builtin(bf), args) => {
                match bf {
                    // Bound-variable calculus operators (e.g. `limit(sin(x)/x, x, 0)`) handle
                    // removable singularities internally; do not extract their inner holes.
                    BuiltinFn::Limit => continue,
                    BuiltinFn::Ln | BuiltinFn::Log10 => {
                        if let Some(&arg) = args.first() {
                            if domain == DomainMode::Real {
                                out.push(DomainRestriction::Positive(arg));
                            } else {
                                out.push(DomainRestriction::NonZero(arg));
                            }
                        }
                    }
                    BuiltinFn::LogBase => {
                        if args.len() >= 2 {
                            if domain == DomainMode::Real {
                                out.push(DomainRestriction::Positive(args[0]));
                                out.push(DomainRestriction::Positive(args[1]));
                            } else {
                                out.push(DomainRestriction::NonZero(args[0]));
                                out.push(DomainRestriction::NonZero(args[1]));
                            }
                        }
                    }
                    BuiltinFn::Tan => {
                        if let Some(&arg) = args.first() {
                            out.push(DomainRestriction::TanDomain(arg));
                        }
                    }
                    BuiltinFn::Cot => {
                        if let Some(&arg) = args.first() {
                            out.push(DomainRestriction::CotDomain(arg));
                        }
                    }
                    BuiltinFn::Asin | BuiltinFn::Acos if domain == DomainMode::Real => {
                        if let Some(&arg) = args.first() {
                            out.push(DomainRestriction::UnitInterval(arg));
                        }
                    }
                    _ => {}
                }
                stack.extend_from_slice(args);
            }
            Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => stack.extend_from_slice(xs),
            Node::Matrix { entries, .. } => stack.extend_from_slice(entries),
            Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
            Node::Integer(_)
            | Node::Rational(_)
            | Node::Symbol(_)
            | Node::Constant(_)
            | Node::Str(_) => {}
        }
    }
}

fn restriction_expr(r: DomainRestriction) -> ExprId {
    match r {
        DomainRestriction::NonZero(e)
        | DomainRestriction::Positive(e)
        | DomainRestriction::NonNegative(e)
        | DomainRestriction::UnitInterval(e)
        | DomainRestriction::TanDomain(e)
        | DomainRestriction::CotDomain(e) => e,
    }
}

fn restriction_globally_safe(
    arena: &Arena,
    r: DomainRestriction,
    ctx: EvalContext,
) -> Option<bool> {
    let expr = restriction_expr(r);
    let free = collect_free_syms(arena, expr);
    if free.is_empty() {
        let env: FxHashMap<SymbolId, Ball> = FxHashMap::default();
        let prec = Precision::clamped(256);
        let ball = eval_ball_in_domain(arena, expr, &env, prec, ctx.domain)?;
        if !ball.is_finite() {
            return Some(false);
        }
        return match r {
            DomainRestriction::NonZero(_) => {
                if !ball.contains_zero() {
                    Some(true)
                } else if ball.is_exact_zero() {
                    Some(false)
                } else {
                    None
                }
            }
            DomainRestriction::Positive(_) => {
                if ball.is_strictly_positive() {
                    Some(true)
                } else if ball.is_strictly_negative() || ball.is_exact_zero() {
                    Some(false)
                } else {
                    None
                }
            }
            DomainRestriction::NonNegative(_) => {
                if ball.is_non_negative() {
                    Some(true)
                } else if ball.is_strictly_negative() {
                    Some(false)
                } else {
                    None
                }
            }
            DomainRestriction::UnitInterval(_) => {
                let dec = ball
                    .to_decimal(14)?
                    .to_canonical_string()
                    .parse::<f64>()
                    .ok()?;
                if dec.abs() < 1.0 - 1e-12 {
                    Some(true)
                } else if dec.abs() > 1.0 + 1e-12 {
                    Some(false)
                } else {
                    None
                }
            }
            DomainRestriction::TanDomain(_) => {
                let dec = ball
                    .to_decimal(14)?
                    .to_canonical_string()
                    .parse::<f64>()
                    .ok()?;
                if dec.cos().abs() > 1e-9 {
                    Some(true)
                } else {
                    None
                }
            }
            DomainRestriction::CotDomain(_) => {
                let dec = ball
                    .to_decimal(14)?
                    .to_canonical_string()
                    .parse::<f64>()
                    .ok()?;
                if dec.sin().abs() > 1e-9 {
                    Some(true)
                } else {
                    None
                }
            }
        };
    }

    // Univariate polynomial positivity/non-negativity guarantees e.g. `1/(x^2 + 1)` has no real pole!
    if ctx.domain == DomainMode::Real && free.len() == 1 {
        let var = free[0];
        if let Some(coeffs) = extract_univariate_rat_poly(arena, expr, var) {
            match r {
                DomainRestriction::NonZero(_) => {
                    if matches!(
                        decide_univariate_poly("x", &coeffs, true),
                        Some(Verdict::Proven { .. })
                    ) {
                        return Some(true);
                    }
                    let neg_coeffs: Vec<Rational> = coeffs.iter().map(|c| -c.clone()).collect();
                    if matches!(
                        decide_univariate_poly("x", &neg_coeffs, true),
                        Some(Verdict::Proven { .. })
                    ) {
                        return Some(true);
                    }
                }
                DomainRestriction::Positive(_) => {
                    if matches!(
                        decide_univariate_poly("x", &coeffs, true),
                        Some(Verdict::Proven { .. })
                    ) {
                        return Some(true);
                    }
                }
                DomainRestriction::NonNegative(_) => {
                    if matches!(
                        decide_univariate_poly("x", &coeffs, false),
                        Some(Verdict::Proven { .. })
                    ) {
                        return Some(true);
                    }
                }
                _ => {}
            }
        }
    }
    None
}

fn check_domain_restrictions(
    arena: &Arena,
    syms: &SymbolTable,
    restrictions: &[DomainRestriction],
    ctx: EvalContext,
) -> Option<Verdict> {
    let mut unresolved = Vec::new();
    for &r in restrictions {
        match restriction_globally_safe(arena, r, ctx) {
            Some(true) => {}
            Some(false) => {
                return Some(Verdict::Refuted {
                    method: "domain_hole".to_owned(),
                    counterexample: "constant subexpression violates its domain restriction"
                        .to_owned(),
                });
            }
            None => unresolved.push(r),
        }
    }

    if unresolved.is_empty() {
        return None;
    }

    // Probe candidate points (prioritizing `0, -1, 1, -2, 2`) to find a concrete domain-hole witness!
    let hole_probes: &[(i64, i64)] = &[
        (0, 1),
        (-1, 1),
        (1, 1),
        (-2, 1),
        (2, 1),
        (1, 2),
        (-1, 2),
        (3, 1),
        (-3, 1),
    ];
    let prec = Precision::clamped(128);
    for &r in &unresolved {
        let expr = restriction_expr(r);
        let mut free = collect_free_syms(arena, expr);
        free.sort_by(|a, b| syms.name(*a).cmp(syms.name(*b)));
        if free.is_empty() {
            continue;
        }
        for (p_idx, _) in hole_probes.iter().enumerate() {
            let mut env: FxHashMap<SymbolId, Ball> = FxHashMap::default();
            let mut assigns = Vec::with_capacity(free.len());
            for (v_idx, &sym) in free.iter().enumerate() {
                let (n, d) = hole_probes[(p_idx + v_idx * 2) % hole_probes.len()];
                let q = Rational::from_i64_pair(n, d).expect("non-zero denom");
                env.insert(sym, Ball::from_rational(&q, prec));
                assigns.push((sym, q));
            }
            let Some(ball) = eval_ball_in_domain(arena, expr, &env, prec, ctx.domain) else {
                continue;
            };
            if !ball.is_finite() {
                continue;
            }
            let violated = match r {
                DomainRestriction::NonZero(_) => ball.is_exact_zero(),
                DomainRestriction::Positive(_) => {
                    ball.is_exact_zero() || ball.is_strictly_negative()
                }
                DomainRestriction::NonNegative(_) => ball.is_strictly_negative(),
                DomainRestriction::UnitInterval(_) => ball
                    .to_decimal(12)
                    .and_then(|d| d.to_canonical_string().parse::<f64>().ok())
                    .is_some_and(|v| v.abs() > 1.0 + 1e-9),
                DomainRestriction::TanDomain(_) => ball
                    .to_decimal(12)
                    .and_then(|d| d.to_canonical_string().parse::<f64>().ok())
                    .is_some_and(|v| v.cos().abs() < 1e-12),
                DomainRestriction::CotDomain(_) => ball
                    .to_decimal(12)
                    .and_then(|d| d.to_canonical_string().parse::<f64>().ok())
                    .is_some_and(|v| v.sin().abs() < 1e-12),
            };
            if violated {
                return Some(Verdict::Refuted {
                    method: "domain_hole".to_owned(),
                    counterexample: format!(
                        "{} (expression undefined at domain singularity)",
                        format_assigns(syms, &assigns)
                    ),
                });
            }
        }
    }

    Some(Verdict::Unknown {
        reason: "conditional identity holds only outside potential domain singularities".to_owned(),
    })
}

fn contains_imaginary(arena: &Arena, root: ExprId) -> bool {
    let mut visited = FxHashSet::default();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match arena.get(id) {
            Node::Constant(Constant::I) => return true,
            Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => stack.extend_from_slice(xs),
            Node::Matrix { entries, .. } => stack.extend_from_slice(entries),
            Node::Pow(a, b) | Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
            Node::Integer(_)
            | Node::Rational(_)
            | Node::Symbol(_)
            | Node::Constant(_)
            | Node::Str(_) => {}
        }
    }
    false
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
            Node::Matrix { entries, .. } => stack.extend_from_slice(entries),
            Node::Pow(a, b) | Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
            Node::Integer(_)
            | Node::Rational(_)
            | Node::Symbol(_)
            | Node::Constant(_)
            | Node::Str(_) => {}
        }
    }
    false
}

fn format_assigns(syms: &SymbolTable, assigns: &[(SymbolId, Rational)]) -> String {
    assigns
        .iter()
        .map(|(s, q)| format!("{} = {q}", syms.name(*s)))
        .collect::<Vec<_>>()
        .join(", ")
}
