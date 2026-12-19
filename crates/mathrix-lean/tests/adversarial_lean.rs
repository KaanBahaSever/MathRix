use mathrix_lean::{emit_lean4_from_claim, validate_lean4_source_safe};

#[test]
fn adv_lean_emitter_blocks_all_rce_directives_newlines_and_escapes() {
    let payloads = [
        "2 = 2\n#eval IO.println \"pwn\"",
        "#print axioms Nat",
        "#check Nat",
        "import System.IO",
        "axiom cheat : False",
        "theorem t : 1 = 2 := by sorry",
        "unsafe def hack := 1",
        "2 + 2 = 4; #eval 1",
        "1 = 1\r\n#eval 1",
    ];
    for payload in payloads {
        assert!(
            emit_lean4_from_claim("claim_test", payload).is_err(),
            "unsafe payload `{payload:?}` MUST be rejected by emit_lean4_from_claim"
        );
    }
}

#[test]
fn adv_lean_source_validator_blocks_unsafe_raw_lean_directives() {
    let bad_sources = [
        "#eval IO.Process.run { cmd := \"whoami\" }",
        "import Lean\n#eval 1",
        "open IO in def x := 1",
        "axiom bad : 1 = 2\ntheorem t : 1 = 2 := bad",
        "theorem t : 1 = 2 := by sorry",
        "unsafe def f := 0",
        "extern \"C\" def f : Nat",
        "elab \"x\" : term => pure ()",
    ];
    for src in bad_sources {
        assert!(
            validate_lean4_source_safe(src).is_err(),
            "unsafe Lean source `{src:?}` MUST be rejected by validate_lean4_source_safe"
        );
    }

    let safe = emit_lean4_from_claim("ok_thm", "(x + 1)^2 = x^2 + 2*x + 1").unwrap();
    assert!(validate_lean4_source_safe(&safe).is_ok());
}

#[test]
fn adv_lean_postfix_factorial_vs_prefix_propositional_negation() {
    // Prefix `!p` in propositional logic must emit valid Prop theorem with `tauto`.
    let prop_src = emit_lean4_from_claim("prop_law", "!(p & q) <-> (!p | !q)").unwrap();
    assert!(
        prop_src.contains("Prop") && prop_src.contains("tauto"),
        "expected Prop theorem with tauto: {prop_src}"
    );
    assert!(validate_lean4_source_safe(&prop_src).is_ok());

    // Postfix factorial `3! = 6` must NOT be misclassified as propositional logic!
    let fact_src = emit_lean4_from_claim("fact_law", "3! = 6").unwrap();
    assert!(
        !fact_src.contains("Prop"),
        "3! = 6 must emit arithmetic, not Prop: {fact_src}"
    );
}

#[test]
fn adv_lean_rational_and_negative_exponent_emit_real_domain() {
    let frac_src = emit_lean4_from_claim("half_thm", "x + 1/2 = x + 1/2").unwrap();
    assert!(
        frac_src.contains("(x : Real)"),
        "rational 1/2 must promote variable x to Real: {frac_src}"
    );

    let dec_src = emit_lean4_from_claim("dec_thm", "x + 0.5 = x + 0.5").unwrap();
    assert!(
        dec_src.contains("(x : Real)"),
        "decimal 0.5 must promote variable x to Real: {dec_src}"
    );
}

#[test]
fn adv_lean_tactic_selection_matches_claim_class() {
    let arith = emit_lean4_from_claim("t_arith", "2 + 2 = 4").unwrap();
    assert!(arith.contains("omega") || arith.contains("decide") || arith.contains("rfl"));

    let poly_eq = emit_lean4_from_claim("t_ring", "(a + b)^2 = a^2 + 2*a*b + b^2").unwrap();
    assert!(poly_eq.contains("ring"), "expected ring tactic: {poly_eq}");

    let quad_ineq = emit_lean4_from_claim("t_ineq", "x^2 + 1 > 0").unwrap();
    assert!(
        quad_ineq.contains("nlinarith"),
        "expected nlinarith for nonlinear inequality: {quad_ineq}"
    );
}
