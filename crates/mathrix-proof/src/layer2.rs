//! Layer 2 Interactive Proof Notebook checker (`proof_check(steps)`):
//! verifies line-by-line equational chains, inequality chains, induction (base + step), and
//! 1D `ε-δ` limit proofs, pinpointing the exact first invalid step and concrete counterexample.

use mathrix_ir::{Arena, Budget, CancelToken, EvalContext, Node, RelOp, SymbolTable, lower};
use mathrix_num::{Ball, Precision, Rational};
use mathrix_rules::RewriteCtx;
use mathrix_simplify::{SimplifyGoal, eval_ball_in_domain, simplify, substitute_symbols};
use mathrix_steps::NoopSink;
use mathrix_syntax::{ParseConfig, parse};
use rustc_hash::FxHashMap;

use crate::Verdict;
use crate::layer1::{collect_free_syms, decide, decide_algebraic_relation};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChainDir {
    Ge,
    Le,
}

/// Result of verifying a single proof step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepCheck {
    /// 1-based step index.
    pub step_number: usize,
    pub step_text: String,
    pub verdict: Verdict,
}

/// Complete verification result for an interactive proof notebook sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProofCheckResult {
    pub verdict: Verdict,
    pub steps_checked: usize,
    /// 1-based index of the first invalid / unverified step (when not fully proven).
    pub failed_step: Option<usize>,
    pub step_verdicts: Vec<StepCheck>,
}

/// Checks a sequence of structured proof steps line-by-line.
///
/// Supported step formats:
/// - Standalone equalities/inequalities: `"x^2 - 1 = (x - 1)*(x + 1)"`, `"x^2 + 1 > 0"`
/// - Chained transitions: `["(x + 1)^2 - 1", "x^2 + 2*x + 1 - 1", "x*(x + 2)"]` or
///   `["x^2 - 2*x + 2", "(x - 1)^2 + 1", ">= 1"]`
/// - Induction: `["base: 0*(0+1)/2 = 0", "step: (n+1)*(n+2)/2 - n*(n+1)/2 = n + 1"]`
/// - 1D `ε-δ` limit transitions: `"eps_delta: 2*x + 3, x, 1, 5, delta = eps/2"`
pub fn proof_check(steps: &[String], ctx: EvalContext, cancel: &CancelToken) -> ProofCheckResult {
    if steps.is_empty() {
        return ProofCheckResult {
            verdict: Verdict::Unknown {
                reason: "proof contains zero steps".to_owned(),
            },
            steps_checked: 0,
            failed_step: None,
            step_verdicts: Vec::new(),
        };
    }

    let mut step_verdicts = Vec::with_capacity(steps.len());
    let mut prev_expr: Option<String> = None;
    let mut chain_dir: Option<ChainDir> = None;
    let mut saw_base = false;
    let mut saw_step = false;
    let mut first_failure: Option<(usize, Verdict)> = None;

    for (idx, raw_step) in steps.iter().enumerate() {
        let step_no = idx + 1;
        let trimmed = raw_step.trim();
        let verdict = if let Some(rest) = trimmed.strip_prefix("eps_delta:") {
            prev_expr = None;
            chain_dir = None;
            check_eps_delta(rest.trim(), ctx, cancel)
        } else if let Some(rest) = trimmed.strip_prefix("base:") {
            prev_expr = None;
            chain_dir = None;
            saw_base = true;
            check_induction_base(rest.trim(), ctx, cancel)
        } else if let Some(rest) = trimmed
            .strip_prefix("step:")
            .or_else(|| trimmed.strip_prefix("inductive:"))
        {
            prev_expr = None;
            chain_dir = None;
            saw_step = true;
            check_induction_step(rest.trim(), ctx, cancel)
        } else if let Some((op_str, op, rhs)) = strip_leading_rel(trimmed) {
            if let Some(prev) = &prev_expr {
                let dir_err = match (chain_dir, op) {
                    (Some(ChainDir::Ge), RelOp::Le | RelOp::Lt) => Some(
                        "inequality chain direction reversed (cannot follow >=/> with <=/<)"
                            .to_owned(),
                    ),
                    (Some(ChainDir::Le), RelOp::Ge | RelOp::Gt) => Some(
                        "inequality chain direction reversed (cannot follow <=/< with >=/>)"
                            .to_owned(),
                    ),
                    (_, RelOp::Ne) => {
                        Some("`!=` is not transitive in an equational/inequality chain".to_owned())
                    }
                    _ => None,
                };
                if let Some(reason) = dir_err {
                    Verdict::Unknown { reason }
                } else {
                    match op {
                        RelOp::Ge | RelOp::Gt => chain_dir = Some(ChainDir::Ge),
                        RelOp::Le | RelOp::Lt => chain_dir = Some(ChainDir::Le),
                        RelOp::Eq | RelOp::Ne => {}
                    }
                    let claim = format!("({prev}) {op_str} ({rhs})");
                    prev_expr = Some(rhs.to_owned());
                    decide_algebraic_relation(&claim, ctx, cancel)
                }
            } else {
                Verdict::Unknown {
                    reason: format!(
                        "step {step_no} starts with `{op_str}` without a preceding expression"
                    ),
                }
            }
        } else if has_top_level_relation(trimmed) {
            // Standalone equality/inequality step; record RHS & direction as chain anchor.
            if let Some((op, rhs)) = split_top_level_rel(trimmed) {
                match op {
                    RelOp::Ge | RelOp::Gt => {
                        prev_expr = Some(rhs.to_owned());
                        chain_dir = Some(ChainDir::Ge);
                    }
                    RelOp::Le | RelOp::Lt => {
                        prev_expr = Some(rhs.to_owned());
                        chain_dir = Some(ChainDir::Le);
                    }
                    RelOp::Eq => {
                        prev_expr = Some(rhs.to_owned());
                        chain_dir = None;
                    }
                    RelOp::Ne => {
                        prev_expr = None;
                        chain_dir = None;
                    }
                }
            }
            decide(trimmed, ctx, cancel)
        } else if let Some(prev) = &prev_expr {
            // Implicit equational chain: `prev = trimmed` (preserves `chain_dir`).
            let claim = format!("({prev}) = ({trimmed})");
            prev_expr = Some(trimmed.to_owned());
            decide_algebraic_relation(&claim, ctx, cancel)
        } else if steps.len() == 1 {
            // Single bare step (e.g. `is_closed(harmonic)` or `p & !p`) MUST be decided, NEVER
            // rubber-stamped as `chain_anchor` Proven!
            decide(trimmed, ctx, cancel)
        } else {
            // First bare expression of a multi-step chain: must parse cleanly as an algebraic
            // expression (never a failing predicate or garbage syntax).
            let parsed = parse(trimmed, &ParseConfig::default());
            if trimmed.is_empty() || parsed.ast.has_errors() {
                Verdict::Unknown {
                    reason: format!("invalid starting expression `{trimmed}`"),
                }
            } else {
                prev_expr = Some(trimmed.to_owned());
                chain_dir = None;
                Verdict::Proven {
                    method: "chain_anchor".to_owned(),
                    certificate: Some("starting expression".to_owned()),
                }
            }
        };

        if first_failure.is_none() && !matches!(verdict, Verdict::Proven { .. }) {
            first_failure = Some((step_no, verdict.clone()));
        }

        step_verdicts.push(StepCheck {
            step_number: step_no,
            step_text: trimmed.to_owned(),
            verdict,
        });
    }

    // Structural induction soundness: require BOTH `base:` and `step:` when either is present.
    if first_failure.is_none() && (saw_base ^ saw_step) {
        let missing = if saw_base { "step:" } else { "base:" };
        first_failure = Some((
            steps.len(),
            Verdict::Unknown {
                reason: format!("incomplete induction proof: missing `{missing}` clause"),
            },
        ));
    }

    match first_failure {
        None => ProofCheckResult {
            verdict: Verdict::Proven {
                method: "proof_notebook_verified".to_owned(),
                certificate: Some(format!("all {} proof steps verified", steps.len())),
            },
            steps_checked: steps.len(),
            failed_step: None,
            step_verdicts,
        },
        Some((step_no, fail_verdict)) => {
            let overall = match fail_verdict {
                Verdict::Refuted {
                    method,
                    counterexample,
                } => Verdict::Refuted {
                    method,
                    counterexample: format!("step {step_no} failed: {counterexample}"),
                },
                Verdict::Unknown { reason } => Verdict::Unknown {
                    reason: format!("step {step_no} unverified: {reason}"),
                },
                Verdict::Proven { .. } => unreachable!(),
            };
            ProofCheckResult {
                verdict: overall,
                steps_checked: steps.len(),
                failed_step: Some(step_no),
                step_verdicts,
            }
        }
    }
}

/// Checks a 1D `ε-δ` limit transition: `expr, var, x0, L, delta = delta_expr(eps)`.
fn check_eps_delta(spec: &str, ctx: EvalContext, cancel: &CancelToken) -> Verdict {
    let parts: Vec<&str> = spec.split(',').map(str::trim).collect();
    if parts.len() != 5 {
        return Verdict::Unknown {
            reason:
                "eps_delta requires 5 comma-separated fields: `expr, var, x0, L, delta = expr(eps)`"
                    .to_owned(),
        };
    }
    let expr_src = parts[0];
    let var_name = parts[1];
    let x0_src = parts[2];
    let limit_src = parts[3];
    let delta_src = parts[4]
        .strip_prefix("delta")
        .map(str::trim)
        .and_then(|s| s.strip_prefix('='))
        .map_or(parts[4], str::trim);

    let mut arena = Arena::default();
    let mut syms = SymbolTable::new();
    let parse_one = |s: &str, arena: &mut Arena, syms: &mut SymbolTable| {
        let p = parse(s, &ParseConfig::default());
        if p.ast.has_errors() {
            return None;
        }
        lower(&p.ast, arena, syms, &ctx).ok()
    };

    let Some(f_id) = parse_one(expr_src, &mut arena, &mut syms) else {
        return Verdict::Unknown {
            reason: "invalid expression in eps_delta".to_owned(),
        };
    };
    let Some(x0_id) = parse_one(x0_src, &mut arena, &mut syms) else {
        return Verdict::Unknown {
            reason: "invalid x0 in eps_delta".to_owned(),
        };
    };
    let Some(l_id) = parse_one(limit_src, &mut arena, &mut syms) else {
        return Verdict::Unknown {
            reason: "invalid limit L in eps_delta".to_owned(),
        };
    };
    let Some(delta_id) = parse_one(delta_src, &mut arena, &mut syms) else {
        return Verdict::Unknown {
            reason: "invalid delta expression in eps_delta".to_owned(),
        };
    };

    let var_sym = syms.intern(var_name);
    let h_sym = syms.intern("__h");
    let eps_sym = syms.intern("eps");

    let Ok(h_node) = arena.sym(h_sym) else {
        return Verdict::Unknown {
            reason: "arena limit".to_owned(),
        };
    };
    let Ok(x0_plus_h) = arena.add(vec![x0_id, h_node]) else {
        return Verdict::Unknown {
            reason: "arena limit".to_owned(),
        };
    };
    let mut map = FxHashMap::default();
    map.insert(var_sym, x0_plus_h);
    let Ok(f_shifted) = substitute_symbols(&mut arena, f_id, &map) else {
        return Verdict::Unknown {
            reason: "substitution failed".to_owned(),
        };
    };
    let Ok(err_raw) = arena.sub(f_shifted, l_id) else {
        return Verdict::Unknown {
            reason: "arena limit".to_owned(),
        };
    };

    let budget = Budget::default();
    let mut noop = NoopSink;
    let (err_simp, delta_simp) = {
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, cancel, &mut noop);
        let e = simplify(&mut rcx, err_raw, SimplifyGoal::Expand).unwrap_or(err_raw);
        let d = simplify(&mut rcx, delta_id, SimplifyGoal::Auto).unwrap_or(delta_id);
        (e, d)
    };

    // Validate `delta(eps) > 0` FIRST (even for constant functions `f(x) = L`!).
    let delta_linear = extract_signed_linear_coeff(&arena, delta_simp, eps_sym);
    let delta_const = extract_const_rational(&arena, delta_simp);
    let delta_proven_pos = if let Some(k) = &delta_linear {
        if !k.is_positive() {
            return Verdict::Refuted {
                method: "eps_delta_nonpositive".to_owned(),
                counterexample: format!("delta coefficient {k} <= 0"),
            };
        }
        true
    } else if let Some(d) = &delta_const {
        if !d.is_positive() {
            return Verdict::Refuted {
                method: "eps_delta_nonpositive".to_owned(),
                counterexample: format!("constant delta = {d} <= 0"),
            };
        }
        true
    } else {
        // Probe positivity on `eps = 1, 1/10, 1/100`.
        let prec = Precision::clamped(128);
        for &(en, ed) in &[(1i64, 1i64), (1, 10), (1, 100)] {
            let eps_q = Rational::from_i64_pair(en, ed).expect("non-zero denom");
            let mut env = FxHashMap::default();
            env.insert(eps_sym, Ball::from_rational(&eps_q, prec));
            if let Some(d_ball) = eval_ball_in_domain(&arena, delta_simp, &env, prec, ctx.domain)
                && d_ball.is_finite()
                && (d_ball.is_exact_zero() || d_ball.is_strictly_negative())
            {
                return Verdict::Refuted {
                    method: "eps_delta_nonpositive".to_owned(),
                    counterexample: format!("at eps = {eps_q}, delta <= 0"),
                };
            }
        }
        false
    };

    // Case 1: Exact affine error `f(x0 + h) - L = c * h` (`|c| * delta <= eps`).
    if let Some(c_signed) = extract_signed_linear_coeff(&arena, err_simp, h_sym) {
        let c_abs = c_signed.abs();
        if c_abs.is_zero() {
            return if delta_proven_pos {
                Verdict::Proven {
                    method: "eps_delta_constant".to_owned(),
                    certificate: Some("|f(x) - L| = 0 < eps for verified delta > 0".to_owned()),
                }
            } else {
                Verdict::Unknown {
                    reason: "cannot symbolically verify delta > 0 for all eps > 0".to_owned(),
                }
            };
        }
        // Check `delta(eps)` = `k * eps` with `k > 0`.
        if let Some(k_rat) = delta_linear {
            let product = c_abs.clone() * k_rat.clone();
            if product <= Rational::one() {
                return Verdict::Proven {
                    method: "eps_delta_lipschitz".to_owned(),
                    certificate: Some(format!(
                        "|f(x) - L| = {c_abs}*|x - {x0_src}| < {c_abs}*({delta_src}) = {product}*eps <= eps"
                    )),
                };
            }
            // Exact midpoint `h = (k + 1/|c|) / 2`: guarantees BOTH `0 < h < delta(1) = k`
            // AND `|c| * h = (|c| * k + 1) / 2 > 1 = eps` for ALL `|c| * k > 1`!
            let inv_c = Rational::one()
                .checked_div(&c_abs)
                .expect("c_abs is non-zero");
            let half = Rational::from_i64_pair(1, 2).expect("non-zero denom");
            let h_val = (k_rat + inv_c) * half;
            let err_val = c_abs * h_val.clone();
            return Verdict::Refuted {
                method: "eps_delta_counterexample".to_owned(),
                counterexample: format!(
                    "at eps = 1, |{var_name} - ({x0_src})| = {h_val} < delta = {delta_src}, yet |f({var_name}) - ({limit_src})| = {err_val} > 1"
                ),
            };
        }
        // Constant positive `delta = d > 0` fails whenever `eps < |c| * d / 2`!
        if let Some(d_rat) = delta_const {
            let half = Rational::from_i64_pair(1, 2).expect("non-zero denom");
            let quarter = Rational::from_i64_pair(1, 4).expect("non-zero denom");
            let h_val = d_rat.clone() * half;
            let err_val = c_abs.clone() * h_val.clone();
            let eps_bad = c_abs * d_rat.clone() * quarter;
            return Verdict::Refuted {
                method: "eps_delta_counterexample".to_owned(),
                counterexample: format!(
                    "at eps = {eps_bad}, |{var_name} - ({x0_src})| = {h_val} < delta = {d_rat}, yet |f({var_name}) - ({limit_src})| = {err_val} > {eps_bad}"
                ),
            };
        }
    }

    // Case 2: Concrete numeric violation probe at `eps = 1` and `eps = 1/10`.
    let prec = Precision::clamped(128);
    for &(en, ed) in &[(1i64, 1i64), (1, 10), (1, 100)] {
        let eps_q = Rational::from_i64_pair(en, ed).unwrap();
        let mut env = FxHashMap::default();
        env.insert(eps_sym, Ball::from_rational(&eps_q, prec));
        if let Some(d_ball) = eval_ball_in_domain(&arena, delta_id, &env, prec, ctx.domain)
            && d_ball.is_finite()
            && let Some(d_val) = d_ball
                .to_decimal(14)
                .and_then(|d| d.to_canonical_string().parse::<f64>().ok())
        {
            if d_val <= 0.0 {
                return Verdict::Refuted {
                    method: "eps_delta_nonpositive".to_owned(),
                    counterexample: format!("at eps = {eps_q}, delta ≈ {d_val} <= 0"),
                };
            }
            for &sign in &[1.0_f64, -1.0_f64] {
                let h_f = sign * 0.75 * d_val;
                let Ok(h_rat) = Rational::from_decimal_str(&format!("{h_f:.12}")) else {
                    continue;
                };
                let mut h_env = FxHashMap::default();
                h_env.insert(h_sym, Ball::from_rational(&h_rat, prec));
                if let Some(e_ball) =
                    eval_ball_in_domain(&arena, err_simp, &h_env, prec, ctx.domain)
                    && e_ball.is_finite()
                    && let Some(err_val) = e_ball
                        .to_decimal(14)
                        .and_then(|d| d.to_canonical_string().parse::<f64>().ok())
                {
                    let err_abs = err_val.abs();
                    let eps_f = (en as f64) / (ed as f64);
                    if err_abs > eps_f * 1.000_001 {
                        return Verdict::Refuted {
                            method: "eps_delta_counterexample".to_owned(),
                            counterexample: format!(
                                "at eps = {eps_q}, h = {h_f:.6} (|h| < delta ≈ {d_val:.6}), |f(x) - L| ≈ {err_abs:.6} > {eps_q}"
                            ),
                        };
                    }
                }
            }
        }
    }

    Verdict::Unknown {
        reason: "could not symbolically prove this nonlinear ε-δ bound".to_owned(),
    }
}

/// Extracts exact signed `c` if `expr` is strictly of the form `c * sym` (or `0`) for rational `c`.
fn extract_signed_linear_coeff(
    arena: &Arena,
    id: mathrix_ir::ExprId,
    sym: mathrix_ir::SymbolId,
) -> Option<Rational> {
    match arena.get(id) {
        Node::Integer(i) if i.is_zero() => Some(Rational::zero()),
        Node::Symbol(s) if *s == sym => Some(Rational::one()),
        Node::Mul(xs) if xs.len() == 2 => {
            let (a, b) = (arena.get(xs[0]), arena.get(xs[1]));
            match (a, b) {
                (Node::Integer(i), Node::Symbol(s)) | (Node::Symbol(s), Node::Integer(i))
                    if *s == sym =>
                {
                    Some(Rational::from_integer(i.clone()))
                }
                (Node::Rational(r), Node::Symbol(s)) | (Node::Symbol(s), Node::Rational(r))
                    if *s == sym =>
                {
                    Some(r.clone())
                }
                _ => None,
            }
        }
        _ => None,
    }
}

fn extract_const_rational(arena: &Arena, id: mathrix_ir::ExprId) -> Option<Rational> {
    match arena.get(id) {
        Node::Integer(i) => Some(Rational::from_integer(i.clone())),
        Node::Rational(r) => Some(r.clone()),
        _ => None,
    }
}

fn check_induction_base(claim: &str, ctx: EvalContext, cancel: &CancelToken) -> Verdict {
    let normalized = claim.replace("==", "=");
    let parsed = parse(&normalized, &ParseConfig::default());
    if parsed.ast.has_errors() {
        return Verdict::Unknown {
            reason: format!("invalid induction base case `{claim}`"),
        };
    }
    let mut arena = Arena::default();
    let mut syms = SymbolTable::new();
    let Ok(expr) = lower(&parsed.ast, &mut arena, &mut syms, &ctx) else {
        return Verdict::Unknown {
            reason: format!("failed lowering induction base case `{claim}`"),
        };
    };
    if !collect_free_syms(&arena, expr).is_empty() {
        return Verdict::Unknown {
            reason: "induction base case must be a ground claim with no free variables".to_owned(),
        };
    }
    decide(claim, ctx, cancel)
}

fn check_induction_step(claim: &str, ctx: EvalContext, cancel: &CancelToken) -> Verdict {
    let normalized = claim.replace("==", "=");
    let parsed = parse(&normalized, &ParseConfig::default());
    if parsed.ast.has_errors() {
        return Verdict::Unknown {
            reason: format!("invalid induction step `{claim}`"),
        };
    }
    let mut arena = Arena::default();
    let mut syms = SymbolTable::new();
    let Ok(expr) = lower(&parsed.ast, &mut arena, &mut syms, &ctx) else {
        return Verdict::Unknown {
            reason: format!("failed lowering induction step `{claim}`"),
        };
    };
    if !contains_shifted_induction_var(&arena, expr) {
        return Verdict::Unknown {
            reason: "induction step must involve a shifted induction variable (e.g. n + 1)"
                .to_owned(),
        };
    }
    decide(claim, ctx, cancel)
}

fn contains_shifted_induction_var(arena: &Arena, root: mathrix_ir::ExprId) -> bool {
    let mut stack = vec![root];
    let mut visited = rustc_hash::FxHashSet::default();
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match arena.get(id) {
            Node::Add(xs) => {
                let has_sym = xs.iter().any(|&x| matches!(arena.get(x), Node::Symbol(_)));
                let has_pos_int = xs
                    .iter()
                    .any(|&x| matches!(arena.get(x), Node::Integer(k) if k.is_positive()));
                if has_sym && has_pos_int {
                    return true;
                }
                stack.extend_from_slice(xs);
            }
            Node::Mul(xs) | Node::Apply(_, xs) => stack.extend_from_slice(xs),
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

fn strip_leading_rel(s: &str) -> Option<(&'static str, RelOp, &str)> {
    for &(tok, norm, op) in &[
        (">=", ">=", RelOp::Ge),
        ("<=", "<=", RelOp::Le),
        ("==", "=", RelOp::Eq),
        ("!=", "!=", RelOp::Ne),
        (">", ">", RelOp::Gt),
        ("<", "<", RelOp::Lt),
        ("=", "=", RelOp::Eq),
    ] {
        if let Some(rest) = s.strip_prefix(tok) {
            return Some((norm, op, rest.trim()));
        }
    }
    None
}

fn has_top_level_relation(s: &str) -> bool {
    split_top_level_rel(s).is_some()
}

fn split_top_level_rel(s: &str) -> Option<(RelOp, &str)> {
    let mut depth = 0i32;
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ if depth == 0 => {
                if bytes[i..].starts_with(b">=") {
                    return Some((RelOp::Ge, s[i + 2..].trim()));
                }
                if bytes[i..].starts_with(b"<=") {
                    return Some((RelOp::Le, s[i + 2..].trim()));
                }
                if bytes[i..].starts_with(b"==") {
                    return Some((RelOp::Eq, s[i + 2..].trim()));
                }
                if bytes[i..].starts_with(b"!=") {
                    return Some((RelOp::Ne, s[i + 2..].trim()));
                }
                if bytes[i] == b'>' {
                    return Some((RelOp::Gt, s[i + 1..].trim()));
                }
                if bytes[i] == b'<' {
                    return Some((RelOp::Lt, s[i + 1..].trim()));
                }
                if bytes[i] == b'=' {
                    return Some((RelOp::Eq, s[i + 1..].trim()));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}
