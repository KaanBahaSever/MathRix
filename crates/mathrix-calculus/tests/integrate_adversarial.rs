#![forbid(unsafe_code)]

//! Brutal adversarial edge-case test suite for Rubi Phase 1 integration & new inverse-trig/hyperbolic
//! functions (`mathrix-calculus`, `mathrix-num::Ball`, `mathrix-simplify`):
//! - Mandatory interior pole / discontinuity / improper-integral traps (NEVER fabricate finite values!)
//! - 30+ indefinite integrals cross-checked via automatic `diff(F(x), x) == f(x)`
//! - `Ball` & real-domain edge cases (`asin(2)`, `acos(-2)`, `cot(0)`, `cot(pi)`, `tanh(1000)`, `sinh(0)`, `cosh(0)`)

use mathrix_calculus::{diff, eval_integrate_calls, integrate};
use mathrix_ir::{
    AngleMode, Arena, Budget, CancelToken, DisplayOptions, DomainMode, EvalContext, SymbolTable,
    lower, to_display,
};
use mathrix_num::{Ball, Precision, Rational};
use mathrix_rules::RewriteCtx;
use mathrix_simplify::{SimplifyGoal, eval_ball, eval_ball_in_domain, simplify};
use mathrix_steps::NoopSink;
use mathrix_syntax::{ParseConfig, parse, print_code};
use rustc_hash::FxHashMap;

fn eval_int(src: &str) -> String {
    let parsed = parse(src, &ParseConfig::default());
    assert!(
        !parsed.ast.has_errors(),
        "parse failed for `{src}`: {:?}",
        parsed.diagnostics
    );
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext::default();
    let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
    let budget = Budget::default();
    let cancel = CancelToken::new();
    let mut sink = NoopSink;
    let out_id = {
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        let res = eval_integrate_calls(&mut rcx, id).unwrap();
        simplify(&mut rcx, res, SimplifyGoal::Auto).unwrap()
    };
    print_code(&to_display(
        &arena,
        &syms,
        out_id,
        &DisplayOptions::default(),
    ))
}

fn eval_simp(src: &str, domain: DomainMode) -> String {
    let parsed = parse(src, &ParseConfig::default());
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext {
        domain,
        ..EvalContext::default()
    };
    let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
    let budget = Budget::default();
    let cancel = CancelToken::new();
    let mut sink = NoopSink;
    let out = {
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        simplify(&mut rcx, id, SimplifyGoal::Auto).unwrap()
    };
    print_code(&to_display(&arena, &syms, out, &DisplayOptions::default()))
}

fn verify_indefinite(integrand: &str, probes: &[(i64, i64)]) {
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext {
        angle: AngleMode::Radian,
        domain: DomainMode::Real,
        ..EvalContext::default()
    };
    let parsed = parse(integrand, &ParseConfig::default());
    assert!(!parsed.ast.has_errors(), "parse error on `{integrand}`");
    let f_id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
    let x = syms.intern("x");
    let budget = Budget::default();
    let cancel = CancelToken::new();
    let mut sink = NoopSink;

    let anti = {
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        integrate(&mut rcx, f_id, x)
            .unwrap()
            .unwrap_or_else(|| panic!("expected antiderivative for `{integrand}`"))
    };
    let deriv = {
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        diff(&mut rcx, anti, x).unwrap()
    };
    let delta = {
        let raw = arena.sub(deriv, f_id).unwrap();
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        simplify(&mut rcx, raw, SimplifyGoal::Auto).unwrap()
    };
    if print_code(&to_display(
        &arena,
        &syms,
        delta,
        &DisplayOptions::default(),
    )) == "0"
    {
        return;
    }
    let prec = Precision::clamped(192);
    let tol = Ball::from_rational(&Rational::from_i64_pair(1, 10_000_000_000).unwrap(), prec);
    let a = syms.intern("a");
    let b = syms.intern("b");
    for &(pn, pd) in probes {
        let mut env = FxHashMap::default();
        env.insert(
            x,
            Ball::from_rational(&Rational::from_i64_pair(pn, pd).unwrap(), prec),
        );
        env.insert(a, Ball::from_i64(2));
        env.insert(b, Ball::from_i64(3));
        let vf = eval_ball(&arena, f_id, &env, prec).unwrap();
        let vd = eval_ball(&arena, deriv, &env, prec).unwrap_or_else(|| {
            let fc = print_code(&to_display(&arena, &syms, anti, &DisplayOptions::default()));
            panic!("F' ball eval failed for `{integrand}` (F=`{fc}`) at {pn}/{pd}")
        });
        let err = vd.sub(&vf, prec).abs();
        assert!(
            tol.sub(&err, prec).is_strictly_positive(),
            "derivative mismatch for `{integrand}` at {pn}/{pd}: F'={vd:?}, f={vf:?}"
        );
    }
}

#[test]
fn adv_definite_pole_discontinuity_and_improper_traps() {
    // Divergent interior poles — NEVER fabricate finite numbers!
    assert_eq!(eval_int("integrate(1/x^2, x, -1, 1)"), "inf");
    assert_eq!(eval_int("integrate(1/x, x, -1, 1)"), "undefined");
    assert_eq!(eval_int("integrate(1/(x - 2)^2, x, 0, 4)"), "inf");
    assert_eq!(eval_int("integrate(1/(x^2 - 1), x, 0, 2)"), "undefined");
    assert_eq!(eval_int("integrate(tan(x), x, 0, pi)"), "undefined");

    // Convergent endpoint singularities
    assert_eq!(eval_int("integrate(1/sqrt(x), x, 0, 1)"), "2");
    assert_eq!(eval_int("integrate(ln(x), x, 0, 1)"), "-1");

    // Reversed & equal bounds
    assert_eq!(eval_int("integrate(x^2, x, 2, 0)"), "-(8/3)");
    assert_eq!(eval_int("integrate(sin(x), x, 3, 3)"), "0");

    // Infinite limits
    assert_eq!(eval_int("integrate(exp(-2*x), x, 0, inf)"), "1/2");
    assert_eq!(eval_int("integrate(1/x^2, x, 1, inf)"), "1");
    assert_eq!(eval_int("integrate(1/x, x, 1, inf)"), "inf");
    assert_eq!(eval_int("integrate(1/(1 + x^2), x, -inf, inf)"), "pi");
}

#[test]
fn adv_indefinite_30_plus_verified_by_symbolic_and_ball_diff() {
    let std_p = &[(1, 3), (4, 5), (7, 4)];
    let pos_p = &[(2, 3), (5, 3), (9, 4)];
    let unit_p = &[(1, 5), (-2, 5), (3, 7)];

    let cases: &[(&str, &[(i64, i64)])] = &[
        ("x^5 - 4*x^3 + 2*x - 7", std_p),
        ("1/(5*x - 2)", pos_p),
        ("sqrt(2*x + 1)", pos_p),
        ("1/sqrt(3*x + 2)", pos_p),
        ("exp(4*x - 1)", std_p),
        ("3^(2*x + 1)", std_p),
        ("sin(5*x - 2)", std_p),
        ("cos(4*x + 3)", std_p),
        ("tan(2*x)", &[(1, 5), (2, 5)]),
        ("cot(2*x)", &[(1, 5), (2, 5)]),
        ("1/cos(3*x)^2", &[(1, 7), (2, 7)]),
        ("1/sin(3*x)^2", &[(1, 7), (2, 7)]),
        ("sinh(3*x + 1)", std_p),
        ("cosh(2*x - 1)", std_p),
        ("tanh(2*x)", std_p),
        ("sin(x)^2", std_p),
        ("cos(x)^2", std_p),
        ("ln(3*x + 2)", pos_p),
        ("atan(2*x)", std_p),
        ("asin(x)", unit_p),
        ("acos(x)", unit_p),
        ("x * exp(-x^2)", std_p),
        ("sin(x) * cos(x)^4", std_p),
        ("x / (x^2 + 4)", std_p),
        ("x / sqrt(4 - x^2)", unit_p),
        ("exp(a*x) * sin(b*x)", std_p),
        ("exp(a*x) * cos(b*x)", std_p),
        ("x^2 * exp(x)", std_p),
        ("x^2 * sin(x)", std_p),
        ("x^3 * ln(x)", pos_p),
        ("1/(x^2 - 4)", &[(5, 2), (7, 2)]),
        ("(3*x + 5)/(x^2 + 4*x + 13)", std_p),
        ("x^3 / (x^2 + 1)", std_p),
    ];

    for &(expr, probes) in cases {
        verify_indefinite(expr, probes);
    }
}

#[test]
fn adv_ball_and_domain_guards_for_new_functions() {
    let prec = Precision::clamped(128);
    // Out-of-domain real `asin(2)` and `acos(-2)` must return None / `undefined`, never NaN/panic!
    assert!(Ball::from_i64(2).asin(prec).is_none());
    assert!(Ball::from_i64(-2).acos(prec).is_none());
    assert_eq!(eval_simp("asin(2)", DomainMode::Real), "undefined");
    assert_eq!(eval_simp("acos(-2)", DomainMode::Real), "undefined");

    // `cot(0)` and `cot(pi)` must be `undefined`!
    assert_eq!(eval_simp("cot(0)", DomainMode::Real), "undefined");
    assert_eq!(eval_simp("cot(pi)", DomainMode::Real), "undefined");
    assert!(Ball::from_i64(0).cot(prec).is_none());

    // `tanh(1000)` must NOT overflow `exp(2000)` or return NaN — must enclose ~1 cleanly!
    let t1000 = Ball::from_i64(1000)
        .tanh(prec)
        .expect("tanh(1000) must succeed without overflow");
    assert!(t1000.is_finite(), "tanh(1000) must stay finite: {t1000:?}");
    let diff = t1000.sub(&Ball::from_i64(1), prec).abs();
    assert!(
        Ball::from_rational(&Rational::from_i64_pair(1, 1_000_000_000).unwrap(), prec)
            .sub(&diff, prec)
            .is_strictly_positive(),
        "tanh(1000) should be ~1, got {t1000:?}"
    );
    let tm1000 = Ball::from_i64(-1000)
        .tanh(prec)
        .expect("tanh(-1000) must succeed without overflow");
    assert!(tm1000.is_finite(), "tanh(-1000) must stay finite");
    let diff_neg = tm1000.sub(&Ball::from_i64(-1), prec).abs();
    assert!(
        Ball::from_rational(&Rational::from_i64_pair(1, 1_000_000_000).unwrap(), prec)
            .sub(&diff_neg, prec)
            .is_strictly_positive(),
        "tanh(-1000) should be ~-1, got {tm1000:?}"
    );

    // Exact hyperbolic identities
    assert_eq!(eval_simp("sinh(0)", DomainMode::Real), "0");
    assert_eq!(eval_simp("cosh(0)", DomainMode::Real), "1");
    assert_eq!(eval_simp("tanh(0)", DomainMode::Real), "0");

    // Verify `eval_ball_in_domain` returns None for `asin(2)` in Real mode
    let parsed = parse("asin(2)", &ParseConfig::default());
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let id = lower(&parsed.ast, &mut arena, &mut syms, &EvalContext::default()).unwrap();
    let empty = FxHashMap::default();
    assert!(eval_ball_in_domain(&arena, id, &empty, prec, DomainMode::Real).is_none());
}

#[test]
fn sprint9_natural_shorthands_and_integral_cosx_regressions() {
    // Indefinite integral of `cos(x)` and all natural shorthands MUST return `sin(x)` in Radian mode!
    for src in [
        "integrate(cos(x), x)",
        "integrate(cosx, x)",
        "integrate(cos x, x)",
        "integral cosx",
        "integral cos(x)",
        "integral cosx dx",
        "int cosx",
        "int cos x dx",
    ] {
        assert_eq!(
            eval_int(src),
            "sin(x)",
            "expected exact `sin(x)` for `{src}`"
        );
    }

    // Joined & spaced trig/log/exp/sqrt shorthands + prefix integrals
    assert_eq!(eval_simp("cosx", DomainMode::Real), "cos(x)");
    assert_eq!(eval_simp("sinx", DomainMode::Real), "sin(x)");
    assert_eq!(eval_simp("cos2x", DomainMode::Real), "cos(2*x)");
    assert_eq!(eval_simp("sin3x", DomainMode::Real), "sin(3*x)");
    assert_eq!(eval_simp("cos x", DomainMode::Real), "cos(x)");
    assert_eq!(eval_simp("sin 2x", DomainMode::Real), "sin(2*x)");
    assert_eq!(eval_simp("lnx", DomainMode::Real), "ln(x)");
    assert_eq!(eval_simp("ln x", DomainMode::Real), "ln(x)");
    assert_eq!(eval_simp("sqrt x", DomainMode::Real), "sqrt(x)");
    assert_eq!(eval_simp("expx", DomainMode::Real), "exp(x)");
    assert_eq!(eval_simp("sinhx", DomainMode::Real), "sinh(x)");
    assert_eq!(eval_simp("coshx", DomainMode::Real), "cosh(x)");
    assert_eq!(eval_simp("tanhx", DomainMode::Real), "tanh(x)");
    assert_eq!(eval_simp("secx", DomainMode::Real), "1/cos(x)");
    assert_eq!(eval_simp("cscx", DomainMode::Real), "1/sin(x)");
    assert_eq!(eval_int("integral x^2"), "x^3/3");
    assert_eq!(eval_int("int sinx"), "-cos(x)");
    assert_eq!(eval_int("integral cos2x"), "sin(2*x)/2");

    // Degree mode integral of `cosx` uses exact `pi/180` chain-rule scaling (`180/pi * sin(pi*x/180)`)
    let parsed = parse("integral cosx", &ParseConfig::default());
    assert!(!parsed.ast.has_errors());
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let deg_ctx = EvalContext {
        angle: AngleMode::Degree,
        ..EvalContext::default()
    };
    let id = lower(&parsed.ast, &mut arena, &mut syms, &deg_ctx).unwrap();
    let budget = Budget::default();
    let cancel = CancelToken::new();
    let mut sink = NoopSink;
    let out = {
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &deg_ctx, &budget, &cancel, &mut sink);
        let res = eval_integrate_calls(&mut rcx, id).unwrap();
        simplify(&mut rcx, res, SimplifyGoal::Auto).unwrap()
    };
    let deg_out = print_code(&to_display(&arena, &syms, out, &DisplayOptions::default()));
    assert!(
        deg_out.contains("sin(") && deg_out.contains("180"),
        "expected degree-scaled sin antiderivative, got `{deg_out}`"
    );
}
