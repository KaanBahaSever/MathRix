#![forbid(unsafe_code)]

//! Three-valued proof & decision engine (`GPL-3.0-or-later`, `#![forbid(unsafe_code)]`):
//! - **Layer 1 (`v0.4`):** [`decide`] / [`prove`] returning [`Verdict::Proven`],
//!   [`Verdict::Refuted`] with concrete counterexample, or honest [`Verdict::Unknown`].
//! - **Layer 2 (`v0.5`):** [`proof_check`] verifying structured line-by-line algebraic,
//!   inequality, induction, and 1D `ε-δ` proof notebooks.

mod layer1;
mod layer2;

pub use layer1::{decide, prove};
pub use layer2::{ProofCheckResult, StepCheck, proof_check};

use mathrix_ir::{
    Arena, BuiltinFn, CancelToken, DisplayOptions, EvalContext, ExprId, Func, Interrupted, Node,
    SymbolTable, to_display,
};
use mathrix_syntax::print_code;
use thiserror::Error;

/// Three-valued mathematical decision outcome (zero false positives).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Proven {
        method: String,
        certificate: Option<String>,
    },
    Refuted {
        method: String,
        counterexample: String,
    },
    Unknown {
        reason: String,
    },
}

impl Verdict {
    /// Human-readable one-line summary for worksheet & CLI display.
    pub fn summary(&self) -> String {
        match self {
            Self::Proven {
                method,
                certificate,
            } => match certificate {
                Some(cert) => format!("proven ({method}: {cert})"),
                None => format!("proven ({method})"),
            },
            Self::Refuted {
                method,
                counterexample,
            } => format!("refuted ({method}): counterexample {counterexample}"),
            Self::Unknown { reason } => format!("unknown ({reason})"),
        }
    }
}

/// Errors raised by `mathrix-proof`.
#[derive(Debug, Error)]
pub enum ProofError {
    #[error("proof argument error: {0}")]
    InvalidArg(String),
    #[error("interrupted: {0}")]
    Interrupted(#[from] Interrupted),
}

/// Evaluates embedded `decide(...)`, `prove(...)`, and `proof_check(...)` calls inside `expr`.
pub fn eval_proof_calls(
    arena: &mut Arena,
    syms: &SymbolTable,
    expr: ExprId,
    ctx: EvalContext,
    cancel: &CancelToken,
) -> Result<ExprId, ProofError> {
    if cancel.is_cancelled() {
        return Err(ProofError::Interrupted(Interrupted::Cancelled));
    }
    match arena.get(expr).clone() {
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Str(_) => Ok(expr),
        Node::Add(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for &x in &xs {
                out.push(eval_proof_calls(arena, syms, x, ctx, cancel)?);
            }
            Ok(arena.add(out)?)
        }
        Node::Mul(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for &x in &xs {
                out.push(eval_proof_calls(arena, syms, x, ctx, cancel)?);
            }
            Ok(arena.mul(out)?)
        }
        Node::Pow(b, e) => {
            let nb = eval_proof_calls(arena, syms, b, ctx, cancel)?;
            let ne = eval_proof_calls(arena, syms, e, ctx, cancel)?;
            Ok(arena.pow(nb, ne)?)
        }
        Node::Rel(op, l, r) => {
            let nl = eval_proof_calls(arena, syms, l, ctx, cancel)?;
            let nr = eval_proof_calls(arena, syms, r, ctx, cancel)?;
            Ok(arena.rel(op, nl, nr)?)
        }
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut out = Vec::with_capacity(entries.len());
            for &x in &entries {
                out.push(eval_proof_calls(arena, syms, x, ctx, cancel)?);
            }
            Ok(arena.matrix(rows, cols, out)?)
        }
        Node::Apply(Func::Builtin(BuiltinFn::Decide | BuiltinFn::Prove), args)
            if args.len() == 1 =>
        {
            let claim_str = if let Node::Str(s) = arena.get(args[0]) {
                s.to_string()
            } else {
                let d = to_display(arena, syms, args[0], &DisplayOptions::default());
                print_code(&d)
            };
            let v = decide(&claim_str, ctx, cancel);
            Ok(arena.str_lit(v.summary())?)
        }
        Node::Apply(Func::Builtin(BuiltinFn::ProofCheck), args) if args.len() == 1 => {
            let steps = extract_step_strings(arena, syms, args[0])?;
            let res = proof_check(&steps, ctx, cancel);
            Ok(arena.str_lit(res.verdict.summary())?)
        }
        Node::Apply(f, args) => {
            let mut out = Vec::with_capacity(args.len());
            for &a in &args {
                out.push(eval_proof_calls(arena, syms, a, ctx, cancel)?);
            }
            Ok(arena.intern(Node::Apply(f, out.into_boxed_slice()))?)
        }
    }
}

fn extract_step_strings(
    arena: &Arena,
    syms: &SymbolTable,
    id: ExprId,
) -> Result<Vec<String>, ProofError> {
    let elem_to_str = |eid: ExprId| {
        if let Node::Str(s) = arena.get(eid) {
            s.to_string()
        } else {
            let d = to_display(arena, syms, eid, &DisplayOptions::default());
            print_code(&d)
        }
    };
    match arena.get(id) {
        Node::Matrix {
            rows: 1, entries, ..
        } => Ok(entries.iter().map(|&e| elem_to_str(e)).collect()),
        Node::Apply(Func::Builtin(BuiltinFn::List), args) => {
            Ok(args.iter().map(|&e| elem_to_str(e)).collect())
        }
        Node::Str(s) => Ok(s
            .split(';')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
            .collect()),
        _ => Err(ProofError::InvalidArg(
            "proof_check expects a vector/list of step strings `[\"step1\", \"step2\", ...]`"
                .to_owned(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer1_decides_sets_logic_identities_and_inequalities_with_zero_false_positives() {
        let ctx = EvalContext::default();
        let cancel = CancelToken::new();

        // RealSet & Lebesgue measure
        assert!(matches!(
            decide("measure(fat_cantor(1/3)) = 2/3", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        assert!(matches!(
            decide("is_compact(cantor)", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        assert!(matches!(
            decide("is_closed(harmonic)", ctx, &cancel),
            Verdict::Refuted { .. }
        ));
        assert!(matches!(
            decide("is_g_delta(Q)", ctx, &cancel),
            Verdict::Refuted { .. }
        ));

        // Propositional logic
        assert!(matches!(
            decide("(p -> q) <-> (!p | q)", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        assert!(matches!(
            decide("(p -> q) -> (q -> p)", ctx, &cancel),
            Verdict::Refuted { .. }
        ));

        // Algebraic identities & inequalities
        assert!(matches!(
            decide("x^2 - 1 = (x - 1)*(x + 1)", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        assert!(matches!(
            decide("x^2 - 2*x + 2 > 0", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        assert!(matches!(
            decide("x^4 + x^2 + 1 > 0", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        match decide("x^3 >= 0", ctx, &cancel) {
            Verdict::Refuted { counterexample, .. } => {
                assert!(counterexample.contains("x = -1"));
            }
            other => panic!("expected Refuted with x = -1, got {other:?}"),
        }
        assert!(matches!(
            decide("x^2 > 0", ctx, &cancel),
            Verdict::Refuted { .. }
        ));
    }

    #[test]
    fn layer2_proof_notebook_validates_chains_induction_and_eps_delta_and_catches_errors() {
        let ctx = EvalContext::default();
        let cancel = CancelToken::new();

        // 1. Valid algebraic + inequality chain.
        let good = proof_check(
            &[
                "x^2 - 2*x + 2".to_owned(),
                "(x - 1)^2 + 1".to_owned(),
                ">= 1".to_owned(),
            ],
            ctx,
            &cancel,
        );
        assert!(matches!(good.verdict, Verdict::Proven { .. }));
        assert_eq!(good.failed_step, None);

        // 2. Invalid step 2 (`(x + 1)^2` != `x^2 + 1`) caught with concrete counterexample!
        let bad = proof_check(
            &["(x + 1)^2".to_owned(), "x^2 + 1".to_owned()],
            ctx,
            &cancel,
        );
        assert_eq!(bad.failed_step, Some(2));
        assert!(matches!(bad.verdict, Verdict::Refuted { .. }));

        // 3. Induction proof for sum 1..n = n*(n+1)/2.
        let ind = proof_check(
            &[
                "base: 0*(0 + 1)/2 = 0".to_owned(),
                "step: (n + 1)*(n + 2)/2 - n*(n + 1)/2 = n + 1".to_owned(),
            ],
            ctx,
            &cancel,
        );
        assert!(matches!(ind.verdict, Verdict::Proven { .. }));

        // 4. Valid 1D ε-δ proof: lim_{x->1} (2*x + 3) = 5 with delta = eps/2.
        let ed_ok = proof_check(
            &["eps_delta: 2*x + 3, x, 1, 5, delta = eps/2".to_owned()],
            ctx,
            &cancel,
        );
        assert!(matches!(ed_ok.verdict, Verdict::Proven { .. }));

        // 5. Invalid 1D ε-δ proof: delta = eps is too big for slope 2!
        let ed_bad = proof_check(
            &["eps_delta: 2*x + 3, x, 1, 5, delta = eps".to_owned()],
            ctx,
            &cancel,
        );
        assert_eq!(ed_bad.failed_step, Some(1));
        assert!(matches!(ed_bad.verdict, Verdict::Refuted { .. }));
    }

    #[test]
    fn adversarial_domain_holes_never_return_proven() {
        let ctx = EvalContext::default();
        let cancel = CancelToken::new();

        for claim in [
            "x/x = 1",
            "1/x - 1/x = 0",
            "0*(1/x) = 0",
            "ln(x) - ln(x) = 0",
            "sqrt(x)^2 = x",
        ] {
            let v = decide(claim, ctx, &cancel);
            assert!(
                !matches!(v, Verdict::Proven { .. }),
                "domain-hole claim `{claim}` must NEVER return Proven, got {v:?}"
            );
        }

        // Globally safe denominator `x^2 + 1 > 0` on `ℝ` MUST still prove cleanly!
        assert!(matches!(
            decide("(x^2 + 1)/(x^2 + 1) = 1", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        // Constant valid domain `ln(2) - ln(2) = 0` still proves!
        assert!(matches!(
            decide("ln(2) - ln(2) = 0", ctx, &cancel),
            Verdict::Proven { .. }
        ));
    }

    #[test]
    fn adversarial_complex_domain_order_guard() {
        let complex_ctx = EvalContext {
            domain: mathrix_ir::DomainMode::Complex,
            ..EvalContext::default()
        };
        let cancel = CancelToken::new();

        for claim in ["x^2 >= 0", "x^2 + 1 > 0", "x^4 + 1 > 0", "i >= 0"] {
            let v = decide(claim, complex_ctx, &cancel);
            assert!(
                matches!(v, Verdict::Unknown { .. }),
                "Complex order claim `{claim}` must return Unknown, got {v:?}"
            );
        }

        // Real constant order `2 > 1` remains valid even in Complex mode.
        assert!(matches!(
            decide("2 > 1", complex_ctx, &cancel),
            Verdict::Proven { .. }
        ));
    }

    #[test]
    fn adversarial_measure_relational_operators_and_unicode_logic() {
        let ctx = EvalContext::default();
        let cancel = CancelToken::new();

        assert!(matches!(
            decide("measure([0, 1]) != 1", ctx, &cancel),
            Verdict::Refuted { .. }
        ));
        assert!(matches!(
            decide("measure([0, 1]) != 2", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        assert!(matches!(
            decide("measure([0, 1]) <= 2", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        assert!(matches!(
            decide("measure([0, 1]) < 2", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        assert!(matches!(
            decide("measure([0, 1]) >= 2", ctx, &cancel),
            Verdict::Refuted { .. }
        ));
        assert!(matches!(
            decide("measure(fat_cantor(1/3) U (2, 3)) = 5/3", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        assert!(matches!(
            decide("measure(R) > 100", ctx, &cancel),
            Verdict::Proven { .. }
        ));

        // Unicode propositional logic + `|x| >= 0` disambiguation.
        assert!(matches!(
            decide("p ∨ ¬p", ctx, &cancel),
            Verdict::Proven { .. }
        ));
        assert!(matches!(
            decide("p ∧ ¬p", ctx, &cancel),
            Verdict::Refuted { .. }
        ));
        // `|x| >= 0` must NOT be sent to propositional parser (would fail with syntax error).
        let abs_v = decide("|x| >= 0", ctx, &cancel);
        assert!(
            !matches!(abs_v, Verdict::Unknown { ref reason } if reason.contains("propositional")),
            "`|x| >= 0` was misrouted to propositional logic: {abs_v:?}"
        );
    }

    #[test]
    fn adversarial_eps_delta_sign_constant_and_tight_counterexample() {
        let ctx = EvalContext::default();
        let cancel = CancelToken::new();

        // Negative delta coefficient MUST be Refuted (not `.abs()`ed to positive!).
        let neg_k = proof_check(
            &["eps_delta: 2*x + 3, x, 1, 5, delta = -eps/2".to_owned()],
            ctx,
            &cancel,
        );
        assert!(matches!(neg_k.verdict, Verdict::Refuted { .. }));

        // Constant function with negative or zero delta MUST be Refuted!
        let const_neg = proof_check(
            &["eps_delta: 5, x, 1, 5, delta = -1".to_owned()],
            ctx,
            &cancel,
        );
        assert!(matches!(const_neg.verdict, Verdict::Refuted { .. }));

        let const_zero = proof_check(
            &["eps_delta: 5, x, 1, 5, delta = 0".to_owned()],
            ctx,
            &cancel,
        );
        assert!(matches!(const_zero.verdict, Verdict::Refuted { .. }));

        // Constant function with valid positive delta IS Proven.
        let const_ok = proof_check(
            &["eps_delta: 5, x, 1, 5, delta = 1".to_owned()],
            ctx,
            &cancel,
        );
        assert!(matches!(const_ok.verdict, Verdict::Proven { .. }));

        // Tight invalid delta `(3/5)*eps` for slope 2 (`2 * 3/5 = 6/5 > 1`):
        // midpoint h = (3/5 + 1/2)/2 = 11/20, error = 2 * 11/20 = 11/10 > 1 (TRUE counterexample!).
        let tight = proof_check(
            &["eps_delta: 2*x + 3, x, 1, 5, delta = (3/5)*eps".to_owned()],
            ctx,
            &cancel,
        );
        match tight.verdict {
            Verdict::Refuted { counterexample, .. } => {
                assert!(
                    counterexample.contains("11/10 > 1"),
                    "expected exact counterexample 11/10 > 1, got: {counterexample}"
                );
            }
            other => panic!("expected Refuted for delta=(3/5)*eps, got {other:?}"),
        }
    }

    #[test]
    fn adversarial_proof_check_single_step_induction_and_direction_reversal() {
        let ctx = EvalContext::default();
        let cancel = CancelToken::new();

        // Single bare false predicate must NEVER be Proven via chain_anchor!
        let bare1 = proof_check(&["is_closed(harmonic)".to_owned()], ctx, &cancel);
        assert!(matches!(bare1.verdict, Verdict::Refuted { .. }));

        let bare2 = proof_check(&["p & !p".to_owned()], ctx, &cancel);
        assert!(matches!(bare2.verdict, Verdict::Refuted { .. }));

        // Incomplete induction (missing step: or missing base:) MUST NOT be Proven!
        let only_base = proof_check(&["base: 0 = 0".to_owned()], ctx, &cancel);
        assert!(matches!(only_base.verdict, Verdict::Unknown { .. }));

        let only_step = proof_check(
            &["step: (n+1)*(n+2)/2 - n*(n+1)/2 = n + 1".to_owned()],
            ctx,
            &cancel,
        );
        assert!(matches!(only_step.verdict, Verdict::Unknown { .. }));

        // Unlinked step without shifted variable (`x + 0 = x`) MUST be rejected!
        let unlinked = proof_check(
            &["base: 0 = 0".to_owned(), "step: x + 0 = x".to_owned()],
            ctx,
            &cancel,
        );
        assert!(matches!(unlinked.verdict, Verdict::Unknown { .. }));

        // Base case with free variable MUST be rejected!
        let free_base = proof_check(
            &["base: x = x".to_owned(), "step: (n+1) - n = 1".to_owned()],
            ctx,
            &cancel,
        );
        assert!(matches!(free_base.verdict, Verdict::Unknown { .. }));

        // Inequality chain direction reversal `x^2 >= 0 <= 1` MUST be rejected!
        let rev = proof_check(
            &["x^2".to_owned(), ">= 0".to_owned(), "<= 1".to_owned()],
            ctx,
            &cancel,
        );
        assert!(matches!(rev.verdict, Verdict::Unknown { .. }));
        assert_eq!(rev.failed_step, Some(3));
    }

    proptest::proptest! {
        #[test]
        fn prop_quadratic_soundness(a in 1i64..=12, b in -20i64..=20, c in -20i64..=20) {
            let ctx = EvalContext::default();
            let cancel = CancelToken::new();
            let claim = format!("{a}*x^2 + ({b})*x + ({c}) >= 0");
            let disc = b * b - 4 * a * c;
            let v = decide(&claim, ctx, &cancel);
            if disc <= 0 {
                proptest::prop_assert!(matches!(v, Verdict::Proven { .. }), "expected Proven for {claim}, got {v:?}");
            } else {
                proptest::prop_assert!(matches!(v, Verdict::Refuted { .. }), "expected Refuted for {claim}, got {v:?}");
            }
        }

        #[test]
        fn prop_affine_eps_delta_exact(m in 1i64..=10, num in 1i64..=12, den in 1i64..=12) {
            let ctx = EvalContext::default();
            let cancel = CancelToken::new();
            let step = format!("eps_delta: {m}*x + 1, x, 0, 1, delta = ({num}/{den})*eps");
            let res = proof_check(&[step], ctx, &cancel);
            if m * num <= den {
                proptest::prop_assert!(
                    matches!(res.verdict, Verdict::Proven { .. }),
                    "expected Proven, got {:?}",
                    res.verdict
                );
            } else {
                proptest::prop_assert!(
                    matches!(res.verdict, Verdict::Refuted { .. }),
                    "expected Refuted, got {:?}",
                    res.verdict
                );
            }
        }
    }
}
