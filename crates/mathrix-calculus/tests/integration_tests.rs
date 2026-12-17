#![forbid(unsafe_code)]

//! Comprehensive Rubi Phase 1 symbolic & definite integration test suite (Sprint 7):
//! - 40+ indefinite, definite, improper (`±inf`), and pole/singularity-trap tests.
//! - Automatic `diff(F(x), x) == f(x)` symbolic + rigorous ball cross-check on EVERY indefinite
//!   integral!
//! - Degree-mode consistency, cooperative cancellation, and EN/TR step localization completeness.

use mathrix_calculus::{
    SPRINT7_INTEGRATE_RULE_IDS, diff, eval_integrate_calls, integrate, used_degree_trig_in_calculus,
};
use mathrix_ir::{
    AngleMode, Arena, Budget, CancelToken, DisplayOptions, DomainMode, EvalContext, SymbolTable,
    lower, to_display,
};
use mathrix_num::{Ball, Precision, Rational};
use mathrix_rules::RewriteCtx;
use mathrix_simplify::{SimplifyGoal, eval_ball, simplify};
use mathrix_steps::{Lang, Localizer, NoopSink, StepLevel, Template, TraceSink};
use mathrix_syntax::{ParseConfig, parse, print_code};
use rustc_hash::FxHashMap;

/// Verifies an indefinite integral `integrate(integrand, x)` by:
/// 1. Computing `F(x) = integrate(integrand, x)` (with non-empty EN/TR step trace),
/// 2. Computing `F'(x) = diff(F(x), x)`,
/// 3. Checking that `F'(x) - f(x) == 0` symbolically OR encloses `0` at every probe point in
///    `probe_xs` with 192-bit rigorous ball arithmetic!
fn assert_indefinite_verified(integrand_src: &str, probe_xs: &[(i64, i64)], domain: DomainMode) {
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext {
        domain,
        ..EvalContext::default()
    };
    let parsed = parse(integrand_src, &ParseConfig::default());
    assert!(
        !parsed.ast.has_errors(),
        "parse failed for `{integrand_src}`: {:?}",
        parsed.diagnostics
    );
    let f_id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
    let x = syms.intern("x");
    let budget = Budget::default();
    let cancel = CancelToken::new();
    let mut sink = TraceSink::new(StepLevel::Student);

    let anti_id = {
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        integrate(&mut rcx, f_id, x)
            .unwrap()
            .unwrap_or_else(|| panic!("expected antiderivative for `{integrand_src}`"))
    };
    assert!(
        !sink.steps.is_empty(),
        "expected step trace for `{integrand_src}`"
    );

    // Differentiate `F(x)` back and verify `F'(x) == f(x)`!
    let deriv_id = {
        let mut noop = NoopSink;
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut noop);
        diff(&mut rcx, anti_id, x).unwrap()
    };
    let diff_id = {
        let raw = arena.sub(deriv_id, f_id).unwrap();
        let mut noop = NoopSink;
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut noop);
        simplify(&mut rcx, raw, SimplifyGoal::Auto).unwrap()
    };

    let diff_code = print_code(&to_display(
        &arena,
        &syms,
        diff_id,
        &DisplayOptions::default(),
    ));
    if diff_code == "0" {
        return;
    }

    // Rigorous 192-bit ball verification across probe points (also substituting `a = 3` if present).
    let prec = Precision::clamped(192);
    let a_sym = syms.intern("a");
    let b_sym = syms.intern("b");
    let tol = Ball::from_rational(&Rational::from_i64_pair(1, 10_000_000_000).unwrap(), prec);
    for &(pn, pd) in probe_xs {
        let mut env = FxHashMap::default();
        env.insert(
            x,
            Ball::from_rational(&Rational::from_i64_pair(pn, pd).unwrap(), prec),
        );
        env.insert(a_sym, Ball::from_i64(3));
        env.insert(b_sym, Ball::from_i64(2));
        let vf = eval_ball(&arena, f_id, &env, prec)
            .unwrap_or_else(|| panic!("f eval failed for `{integrand_src}` at {pn}/{pd}"));
        let vd = eval_ball(&arena, deriv_id, &env, prec).unwrap_or_else(|| {
            let anti_code = print_code(&to_display(
                &arena,
                &syms,
                anti_id,
                &DisplayOptions::default(),
            ));
            panic!("F' eval failed for `{integrand_src}` (F = `{anti_code}`) at {pn}/{pd}")
        });
        let err = vd.sub(&vf, prec).abs();
        assert!(
            tol.sub(&err, prec).is_strictly_positive(),
            "derivative mismatch for `{integrand_src}` at {pn}/{pd}: F'={vd:?}, f={vf:?}"
        );
    }
}

fn eval_int_str(src: &str, angle: AngleMode) -> String {
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext {
        angle,
        ..EvalContext::default()
    };
    let parsed = parse(src, &ParseConfig::default());
    assert!(
        !parsed.ast.has_errors(),
        "parse failed for `{src}`: {:?}",
        parsed.diagnostics
    );
    let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
    let budget = Budget::default();
    let cancel = CancelToken::new();
    let mut sink = TraceSink::new(StepLevel::Student);
    let out_id = {
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        eval_integrate_calls(&mut rcx, id).unwrap()
    };
    print_code(&to_display(
        &arena,
        &syms,
        out_id,
        &DisplayOptions::default(),
    ))
}

#[test]
fn indefinite_linearity_power_and_elementary_verified_by_diff() {
    let std_probes = &[(1, 2), (3, 2), (5, 4)];
    let pos_probes = &[(1, 2), (3, 2), (5, 2)];
    let unit_probes = &[(1, 5), (-1, 3), (2, 5)];

    let cases: &[(&str, &[(i64, i64)])] = &[
        ("7", std_probes),
        ("x", std_probes),
        ("x^4", std_probes),
        ("3*x^2 - 5*x + 2", std_probes),
        ("x^(-3)", pos_probes),
        ("sqrt(x)", pos_probes),
        ("1/x", pos_probes),
        ("1/(2*x + 1)", pos_probes),
        ("(3*x - 1)^4", std_probes),
        ("exp(x)", std_probes),
        ("exp(3*x - 2)", std_probes),
        ("2^x", std_probes),
        ("sin(x)", std_probes),
        ("cos(x)", std_probes),
        ("sin(3*x + 1)", std_probes),
        ("cos(2*x - 1)", std_probes),
        ("tan(x)", &[(1, 4), (1, 2)]),
        ("cot(x)", &[(1, 4), (1, 2)]),
        ("1/cos(x)^2", &[(1, 4), (1, 2)]),
        ("1/sin(x)^2", &[(1, 4), (1, 2)]),
        ("sinh(x)", std_probes),
        ("cosh(x)", std_probes),
        ("tanh(x)", std_probes),
        ("1/(1 + x^2)", std_probes),
        ("1/(a^2 + x^2)", std_probes),
        ("1/sqrt(1 - x^2)", unit_probes),
        ("1/sqrt(a^2 - x^2)", unit_probes),
        ("sin(x)^2", std_probes),
        ("cos(x)^2", std_probes),
    ];

    for &(expr, probes) in cases {
        assert_indefinite_verified(expr, probes, DomainMode::Real);
    }

    // Complex mode `1/x -> ln(x)` without `abs`.
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext {
        domain: DomainMode::Complex,
        ..EvalContext::default()
    };
    let id = lower(
        &parse("1/x", &ParseConfig::default()).ast,
        &mut arena,
        &mut syms,
        &ctx,
    )
    .unwrap();
    let x = syms.intern("x");
    let budget = Budget::default();
    let cancel = CancelToken::new();
    let mut sink = NoopSink;
    let out = {
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        integrate(&mut rcx, id, x).unwrap().unwrap()
    };
    assert_eq!(
        print_code(&to_display(&arena, &syms, out, &DisplayOptions::default())),
        "ln(x)"
    );
}

#[test]
fn indefinite_usub_ibp_cyclic_and_partial_fractions_verified_by_diff() {
    let std_probes = &[(1, 2), (3, 2), (5, 4)];
    let pos_probes = &[(3, 2), (5, 2), (7, 2)];

    let cases: &[(&str, &[(i64, i64)])] = &[
        // Smart u-substitution
        ("x * exp(x^2)", std_probes),
        ("2*x / (x^2 + 1)", std_probes),
        ("cos(x) * sin(x)^3", std_probes),
        ("ln(x) / x", pos_probes),
        ("x / sqrt(1 - x^2)", &[(1, 4), (1, 2)]),
        // LIATE & cyclic integration by parts
        ("x * exp(x)", std_probes),
        ("x * sin(x)", std_probes),
        ("x^2 * cos(x)", std_probes),
        ("ln(x)", pos_probes),
        ("x * ln(x)", pos_probes),
        ("atan(x)", std_probes),
        ("asin(x)", &[(1, 4), (1, 2)]),
        ("exp(x) * sin(x)", std_probes),
        ("exp(2*x) * cos(3*x)", std_probes),
        // Partial fractions & rational functions
        ("1/(x^2 - 1)", pos_probes),
        ("1/(x*(x + 1))", pos_probes),
        ("(2*x + 3)/(x^2 + 3*x + 2)", pos_probes),
        ("1/(x^2 + 2*x + 1)", pos_probes),
        ("(x + 1)/(x^2 + 2*x + 5)", std_probes),
        ("x^2 / (x + 1)", pos_probes),
    ];

    for &(expr, probes) in cases {
        assert_indefinite_verified(expr, probes, DomainMode::Real);
    }
}

#[test]
fn definite_improper_and_mandatory_pole_traps() {
    // Clean finite definite integrals
    assert_eq!(
        eval_int_str("integrate(x^2, x, 0, 3)", AngleMode::Radian),
        "9"
    );
    assert_eq!(
        eval_int_str("int(sin(x), x, 0, pi)", AngleMode::Radian),
        "2"
    );
    assert_eq!(
        eval_int_str("integrate(cos(x), x, 0, pi/2)", AngleMode::Radian),
        "1"
    );
    assert_eq!(
        eval_int_str("integrate(1/(1 + x^2), x, 0, 1)", AngleMode::Radian),
        "pi/4"
    );
    assert_eq!(
        eval_int_str("integrate(1/x, x, 1, e)", AngleMode::Radian),
        "1"
    );
    assert_eq!(
        eval_int_str("integrate(x*exp(x), x, 0, 1)", AngleMode::Radian),
        "1"
    );
    assert_eq!(
        eval_int_str("integrate(1/sqrt(x), x, 0, 1)", AngleMode::Radian),
        "2"
    );
    assert_eq!(
        eval_int_str("integrate(x^3, x, 2, 2)", AngleMode::Radian),
        "0"
    );
    assert_eq!(
        eval_int_str("integrate(x^2, x, 3, 0)", AngleMode::Radian),
        "-9"
    );

    // Improper integrals via Sprint 6 `limit(...)` engine
    assert_eq!(
        eval_int_str("integrate(exp(-x), x, 0, inf)", AngleMode::Radian),
        "1"
    );
    assert_eq!(
        eval_int_str("integrate(1/(1 + x^2), x, 0, inf)", AngleMode::Radian),
        "pi/2"
    );
    assert_eq!(
        eval_int_str("integrate(1/(1 + x^2), x, -inf, inf)", AngleMode::Radian),
        "pi"
    );
    assert_eq!(
        eval_int_str("integrate(1/x^2, x, 1, inf)", AngleMode::Radian),
        "1"
    );

    // MANDATORY POLE & SINGULARITY TRAPS: NEVER return a fake finite value!
    assert_eq!(
        eval_int_str("integrate(1/x^2, x, -1, 1)", AngleMode::Radian),
        "inf"
    );
    assert_eq!(
        eval_int_str("integrate(1/x, x, -1, 1)", AngleMode::Radian),
        "undefined"
    );
    assert_eq!(
        eval_int_str("integrate(1/x, x, 0, 1)", AngleMode::Radian),
        "inf"
    );
    assert_eq!(
        eval_int_str("integrate(1/(x - 1), x, 0, 2)", AngleMode::Radian),
        "undefined"
    );
    assert_eq!(
        eval_int_str("integrate(tan(x), x, 0, pi)", AngleMode::Radian),
        "undefined"
    );
}

#[test]
fn degree_mode_cancellation_and_en_tr_localization_completeness() {
    // 1. Degree mode scales `sin(x)` by `pi/180`, so `integrate(sin(x), x)` produces `-180/pi * cos(pi*x/180)`
    //    and `used_degree_trig_in_calculus` flags it cleanly!
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let deg_ctx = EvalContext {
        angle: AngleMode::Degree,
        ..EvalContext::default()
    };
    let parsed = parse("integrate(sin(x), x)", &ParseConfig::default());
    let lowered = lower(&parsed.ast, &mut arena, &mut syms, &deg_ctx).unwrap();
    assert!(used_degree_trig_in_calculus(&arena, lowered));
    let deg_def = eval_int_str("integrate(sin(x), x, 0, 180)", AngleMode::Degree);
    assert_eq!(deg_def, "360/pi");

    // 2. Cooperative cancellation honored immediately.
    let cancel = CancelToken::new();
    cancel.cancel();
    let budget = Budget::default();
    let mut sink = NoopSink;
    let mut rcx = RewriteCtx::new(&mut arena, &syms, &deg_ctx, &budget, &cancel, &mut sink);
    assert!(eval_integrate_calls(&mut rcx, lowered).is_err());

    // 3. All SPRINT7_INTEGRATE_RULE_IDS exist and differ cleanly in EN & TR locales.
    let loc_en = Localizer::load(Lang::En);
    let loc_tr = Localizer::load(Lang::Tr);
    for &rule in SPRINT7_INTEGRATE_RULE_IDS {
        let tpl = Template::simple(rule.0);
        let en = loc_en.render(&tpl, &|_| String::new());
        let tr = loc_tr.render(&tpl, &|_| String::new());
        assert!(!en.is_empty() && en != rule.0, "missing EN key {}", rule.0);
        assert!(!tr.is_empty() && tr != rule.0, "missing TR key {}", rule.0);
        assert_ne!(en, tr, "EN and TR identical for {}", rule.0);
    }
}
