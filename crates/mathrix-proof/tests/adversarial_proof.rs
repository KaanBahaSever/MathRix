use mathrix_ir::{CancelToken, DomainMode, EvalContext};
use mathrix_proof::{Verdict, decide, proof_check};
use proptest::prelude::*;

fn real_ctx() -> EvalContext {
    EvalContext::default()
}

fn complex_ctx() -> EvalContext {
    EvalContext {
        domain: DomainMode::Complex,
        ..EvalContext::default()
    }
}

#[test]
fn adv_domain_hole_div_zero_never_proves() {
    let c = CancelToken::new();
    for claim in [
        "x/x = 1",
        "(x^2 - 1)/(x - 1) = x + 1",
        "1/x - 1/x = 0",
        "0*(1/x) = 0",
    ] {
        let v = decide(claim, real_ctx(), &c);
        assert!(
            !matches!(v, Verdict::Proven { .. }),
            "domain hole claim `{claim}` must NEVER return Proven, got {v:?}"
        );
    }
}

#[test]
fn adv_domain_hole_log_and_sqrt_never_proves() {
    let c = CancelToken::new();
    for claim in ["ln(x) - ln(x) = 0", "sqrt(x)^2 = x", "ln(x^2) = 2*ln(x)"] {
        let v = decide(claim, real_ctx(), &c);
        assert!(
            !matches!(v, Verdict::Proven { .. }),
            "real-domain restricted claim `{claim}` must NEVER return Proven, got {v:?}"
        );
    }
}

#[test]
fn adv_globally_positive_denom_still_proves() {
    let c = CancelToken::new();
    for claim in [
        "(x^2 + 1)/(x^2 + 1) = 1",
        "((x^2 + 1)*(x + 3))/(x^2 + 1) = x + 3",
    ] {
        let v = decide(claim, real_ctx(), &c);
        assert!(
            matches!(v, Verdict::Proven { .. }),
            "globally valid identity `{claim}` should prove, got {v:?}"
        );
    }
}

#[test]
fn adv_complex_mode_rejects_all_symbolic_order_claims() {
    let c = CancelToken::new();
    for claim in ["x^2 >= 0", "x^2 + 1 > 0", "x^4 >= 0", "i >= 0"] {
        let v = decide(claim, complex_ctx(), &c);
        assert!(
            matches!(v, Verdict::Unknown { .. }),
            "complex order claim `{claim}` must be Unknown, got {v:?}"
        );
    }
    let real_const = decide("5 > 2", complex_ctx(), &c);
    assert!(
        matches!(real_const, Verdict::Proven { .. }),
        "real constant comparison 5 > 2 should still prove in complex mode, got {real_const:?}"
    );
}

#[test]
fn adv_measure_claims_all_six_comparison_operators() {
    let c = CancelToken::new();
    assert!(matches!(
        decide("measure(fat_cantor(1/3)) = 2/3", real_ctx(), &c),
        Verdict::Proven { .. }
    ));
    assert!(matches!(
        decide("measure(fat_cantor(1/3)) == 2/3", real_ctx(), &c),
        Verdict::Proven { .. }
    ));
    assert!(matches!(
        decide("measure(fat_cantor(1/3)) != 0", real_ctx(), &c),
        Verdict::Proven { .. }
    ));
    assert!(matches!(
        decide("measure([0, 3]) > 2", real_ctx(), &c),
        Verdict::Proven { .. }
    ));
    assert!(matches!(
        decide("measure([0, 3]) <= 3", real_ctx(), &c),
        Verdict::Proven { .. }
    ));
    assert!(matches!(
        decide("measure(cantor) < 1/10", real_ctx(), &c),
        Verdict::Proven { .. }
    ));
    assert!(matches!(
        decide("measure(cantor) > 0", real_ctx(), &c),
        Verdict::Refuted { .. }
    ));
    assert!(matches!(
        decide("measure(R) >= 100", real_ctx(), &c),
        Verdict::Proven { .. }
    ));
}

#[test]
fn adv_eps_delta_negative_delta_and_constant_fn_refuted() {
    let c = CancelToken::new();
    for bad_delta in ["delta = -1", "delta = 0", "delta = -eps"] {
        let steps = vec![format!("eps_delta: 5, x, 0, 5, {bad_delta}")];
        let res = proof_check(&steps, real_ctx(), &c);
        assert!(
            matches!(res.verdict, Verdict::Refuted { .. }),
            "non-positive `{bad_delta}` for constant f(x)=5 must be Refuted, got {:?}",
            res.verdict
        );
    }
}

#[test]
fn adv_eps_delta_fractional_tight_bounds_and_witness() {
    let c = CancelToken::new();
    let ok_steps = vec!["eps_delta: 2*x + 1, x, 3, 7, delta = eps/2".to_owned()];
    let ok_res = proof_check(&ok_steps, real_ctx(), &c);
    assert!(
        matches!(ok_res.verdict, Verdict::Proven { .. }),
        "exact tight delta=eps/2 must prove, got {:?}",
        ok_res.verdict
    );

    let bad_steps = vec!["eps_delta: 2*x + 1, x, 3, 7, delta = (3/5)*eps".to_owned()];
    let bad_res = proof_check(&bad_steps, real_ctx(), &c);
    assert!(
        matches!(bad_res.verdict, Verdict::Refuted { .. }),
        "loose delta=(3/5)*eps for slope 2 must be Refuted, got {:?}",
        bad_res.verdict
    );
}

#[test]
fn adv_proof_check_single_step_routes_to_decide() {
    let c = CancelToken::new();
    let r_pos = proof_check(&["x^2 + 1 > 0".to_owned()], real_ctx(), &c);
    assert!(matches!(r_pos.verdict, Verdict::Proven { .. }));

    let r_false = proof_check(&["x^2 < 0".to_owned()], real_ctx(), &c);
    assert!(matches!(r_false.verdict, Verdict::Refuted { .. }));

    let r_hole = proof_check(&["x/x = 1".to_owned()], real_ctx(), &c);
    assert!(!matches!(r_hole.verdict, Verdict::Proven { .. }));
}

#[test]
fn adv_proof_check_induction_requires_ground_base_and_shifted_step() {
    let c = CancelToken::new();
    // Missing step: must NOT prove.
    let no_step = proof_check(&["base: 1 = 1".to_owned()], real_ctx(), &c);
    assert!(!matches!(no_step.verdict, Verdict::Proven { .. }));

    // Non-ground base (free variable n still present): must NOT prove.
    let free_base = proof_check(
        &[
            "base: n + 0 = n".to_owned(),
            "step: (n + 1) + 0 = n + 1".to_owned(),
        ],
        real_ctx(),
        &c,
    );
    assert!(!matches!(free_base.verdict, Verdict::Proven { .. }));

    // Step without (n + 1) shift: must NOT prove.
    let unshifted = proof_check(
        &["base: 0 = 0".to_owned(), "step: n = n".to_owned()],
        real_ctx(),
        &c,
    );
    assert!(!matches!(unshifted.verdict, Verdict::Proven { .. }));
}

#[test]
fn adv_proof_check_chain_direction_reversal_and_ne_rejected() {
    let c = CancelToken::new();
    let reversed = proof_check(
        &[
            "x^2 + 2".to_owned(),
            ">= x^2 + 1".to_owned(),
            "<= x^2 + 10".to_owned(),
        ],
        real_ctx(),
        &c,
    );
    assert!(
        !matches!(reversed.verdict, Verdict::Proven { .. }),
        "direction reversal >= then <= must not prove as transitive chain, got {:?}",
        reversed.verdict
    );

    let ne_chain = proof_check(
        &["x".to_owned(), "!= x + 1".to_owned(), "!= x".to_owned()],
        real_ctx(),
        &c,
    );
    assert!(
        !matches!(ne_chain.verdict, Verdict::Proven { .. }),
        "non-transitive != chain must not prove, got {:?}",
        ne_chain.verdict
    );
}

#[test]
fn adv_unicode_propositional_tautologies_and_abs_disambiguation() {
    let c = CancelToken::new();
    for claim in ["(p → q) ↔ (¬p ∨ q)", "p ⊕ ¬p", "(p ∧ q) → (p ∨ q)"] {
        let v = decide(claim, real_ctx(), &c);
        assert!(
            matches!(v, Verdict::Proven { .. }),
            "Unicode propositional tautology `{claim}` must prove, got {v:?}"
        );
    }
    let abs_v = decide("|x| >= 0", real_ctx(), &c);
    assert!(
        !matches!(abs_v, Verdict::Refuted { .. }),
        "|x| >= 0 must not be misparsed as propositional OR and refuted, got {abs_v:?}"
    );
}

proptest! {
    #[test]
    fn prop_linear_identity_and_shifted_quadratic_soundness(
        a in 1i64..=12,
        b in -10i64..=10,
        k in 1i64..=20
    ) {
        let c = CancelToken::new();
        let pos_claim = format!("{a}*(x + ({b}))^2 + {k} > 0");
        let v_pos = decide(&pos_claim, real_ctx(), &c);
        prop_assert!(
            matches!(v_pos, Verdict::Proven { .. }),
            "strictly positive quadratic `{pos_claim}` must prove, got {:?}",
            v_pos
        );

        let neg_claim = format!("-{a}*(x + ({b}))^2 - {k} >= 0");
        let v_neg = decide(&neg_claim, real_ctx(), &c);
        prop_assert!(
            matches!(v_neg, Verdict::Refuted { .. }),
            "strictly negative quadratic `{neg_claim}` must refute, got {:?}",
            v_neg
        );
    }
}
