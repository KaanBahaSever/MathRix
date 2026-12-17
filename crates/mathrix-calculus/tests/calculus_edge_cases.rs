#![forbid(unsafe_code)]

//! Comprehensive mathematical edge-case golden test suite for `mathrix-calculus`:
//! - Active higher-order differentiation, deep compositions, degree-mode chain factors,
//!   polar tangent slopes (all ball central-difference cross-checked), and EN/TR step localization.
//! - Documented `v0.2` symbolic limit contract suite (`#[ignore = "v0.2: symbolic limit solver"]`)
//!   covering all 7 indeterminate forms, one-sided limits, and oscillatory/non-existent limits.

use mathrix_calculus::{
    LimitDir, SPRINT6_LIMIT_RULE_IDS, diff, diff_nth, eval_limit_calls, limit, polar_slope,
    used_degree_trig_in_calculus,
};
use mathrix_ir::{
    AngleMode, Arena, Budget, CancelToken, DisplayOptions, EvalContext, ExprId, SymbolTable, lower,
    to_display,
};
use mathrix_num::{Ball, Precision, Rational};
use mathrix_rules::RewriteCtx;
use mathrix_simplify::{SimplifyGoal, eval_ball, simplify};
use mathrix_steps::{Lang, Localizer, NoopSink, StepLevel, Template, TraceSink};
use mathrix_syntax::{ParseConfig, parse, print_code};
use rustc_hash::FxHashMap;

fn diff_with_steps(
    src: &str,
    var_name: &str,
    angle: AngleMode,
) -> (Arena, SymbolTable, ExprId, ExprId, TraceSink, String) {
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext {
        angle,
        ..EvalContext::default()
    };
    let parsed = parse(src, &ParseConfig::default());
    assert!(
        !parsed.ast.has_errors(),
        "parse error on `{src}`: {:?}",
        parsed.diagnostics
    );
    let input_id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
    let var = syms.intern(var_name);
    let budget = Budget::default();
    let cancel = CancelToken::new();
    let mut sink = TraceSink::new(StepLevel::Student);
    let out_id = {
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        diff(&mut rcx, input_id, var).unwrap()
    };
    let code = print_code(&to_display(
        &arena,
        &syms,
        out_id,
        &DisplayOptions::default(),
    ));
    (arena, syms, input_id, out_id, sink, code)
}

/// Cross-checks symbolic `df_id` against central difference `(f(x0 + h) - f(x0 - h)) / (2*h)`
/// using rigorous arbitrary-precision `Ball` arithmetic.
fn assert_matches_central_diff(
    arena: &Arena,
    syms: &SymbolTable,
    f_id: ExprId,
    df_id: ExprId,
    var_name: &str,
    x0: &Rational,
    label: &str,
) {
    let prec = Precision::clamped(192);
    let var = syms.get(var_name).expect("variable must exist");
    let h = Rational::from_i64_pair(1, 1_000_000).unwrap();
    let two_h = Rational::from_i64_pair(1, 500_000).unwrap();

    let x_plus = x0.clone() + h.clone();
    let x_minus = x0.clone() - h;

    let mut env_p = FxHashMap::default();
    env_p.insert(var, Ball::from_rational(&x_plus, prec));
    let mut env_m = FxHashMap::default();
    env_m.insert(var, Ball::from_rational(&x_minus, prec));
    let mut env_0 = FxHashMap::default();
    env_0.insert(var, Ball::from_rational(x0, prec));

    let fp = eval_ball(arena, f_id, &env_p, prec)
        .unwrap_or_else(|| panic!("f(x+h) failed for `{label}` at x0={x0}"));
    let fm = eval_ball(arena, f_id, &env_m, prec)
        .unwrap_or_else(|| panic!("f(x-h) failed for `{label}` at x0={x0}"));
    let num_deriv = fp
        .sub(&fm, prec)
        .div(&Ball::from_rational(&two_h, prec), prec)
        .expect("2h is nonzero");

    let sym_deriv = eval_ball(arena, df_id, &env_0, prec)
        .unwrap_or_else(|| panic!("f'(x0) failed for `{label}` at x0={x0}"));
    let err = sym_deriv.sub(&num_deriv, prec).abs();
    let tol = Ball::from_rational(&Rational::from_i64_pair(1, 10_000).unwrap(), prec);
    assert!(
        tol.sub(&err, prec).is_strictly_positive(),
        "derivative mismatch for `{label}` at x0={x0}: sym={sym_deriv:?}, num={num_deriv:?}"
    );
}

// ============================================================================
// 1. Higher-Order `diff_nth` for n = 0, 1, 2, 3, 4, 5
// ============================================================================

#[test]
fn higher_order_diff_nth_orders_0_through_5() {
    let check_nth = |src: &str, order: u32, expected: &str| {
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext::default();
        let id = lower(
            &parse(src, &ParseConfig::default()).ast,
            &mut arena,
            &mut syms,
            &ctx,
        )
        .unwrap();
        let exp_id = lower(
            &parse(expected, &ParseConfig::default()).ast,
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
            let d = diff_nth(&mut rcx, id, x, order).unwrap();
            let diff_node = rcx.arena.sub(d, exp_id).unwrap();
            simplify(&mut rcx, diff_node, SimplifyGoal::Expand).unwrap()
        };
        let residual = print_code(&to_display(&arena, &syms, out, &DisplayOptions::default()));
        assert_eq!(
            residual, "0",
            "d^{order}/dx^{order}({src}) expected `{expected}`, residual `{residual}`"
        );
    };

    // Polynomial: x^4 - 3*x^3 + 2*x - 5
    let poly = "x^4 - 3*x^3 + 2*x - 5";
    check_nth(poly, 0, "x^4 - 3*x^3 + 2*x - 5");
    check_nth(poly, 1, "4*x^3 - 9*x^2 + 2");
    check_nth(poly, 2, "12*x^2 - 18*x");
    check_nth(poly, 3, "24*x - 18");
    check_nth(poly, 4, "24");
    check_nth(poly, 5, "0");

    // Trigonometric cycle: sin(x)
    check_nth("sin(x)", 0, "sin(x)");
    check_nth("sin(x)", 1, "cos(x)");
    check_nth("sin(x)", 2, "-sin(x)");
    check_nth("sin(x)", 3, "-cos(x)");
    check_nth("sin(x)", 4, "sin(x)");
    check_nth("sin(x)", 5, "cos(x)");

    // Exponential scaling: exp(2*x)
    check_nth("exp(2*x)", 0, "exp(2*x)");
    check_nth("exp(2*x)", 1, "2*exp(2*x)");
    check_nth("exp(2*x)", 2, "4*exp(2*x)");
    check_nth("exp(2*x)", 3, "8*exp(2*x)");
    check_nth("exp(2*x)", 4, "16*exp(2*x)");
    check_nth("exp(2*x)", 5, "32*exp(2*x)");
}

// ============================================================================
// 2. Deep Compositions (All Ball Central-Difference Cross-Checked!)
// ============================================================================

#[test]
fn deep_composition_derivatives_ball_verified() {
    let cases: &[(&str, &[(i64, i64)])] = &[
        ("x^x", &[(3, 2), (2, 1)]),
        ("x^(x^2)", &[(3, 2), (5, 4)]),
        ("2^x", &[(3, 2), (-1, 2)]),
        ("3^(2*x + 1)", &[(1, 2), (-1, 4)]),
        ("ln(x^2 + 1)", &[(7, 5), (-3, 2)]),
        ("log(x)", &[(3, 1), (5, 2)]),
        ("log(x^2 + 1)", &[(2, 1), (-3, 2)]),
        ("tan(x)", &[(1, 2), (-2, 5)]),
        ("sin(cos(x))", &[(7, 10), (3, 2)]),
        ("exp(sin(x))", &[(3, 5), (-1, 2)]),
        ("sqrt(1 - x^2)", &[(3, 5), (-1, 2)]),
        ("1/sqrt(x)", &[(4, 1), (9, 4)]),
        ("(x^2 + 1)/(x^2 - 1)", &[(2, 1), (3, 2)]),
        ("x*ln(x) - x", &[(3, 2), (5, 2)]),
        ("sin(x)^2 + cos(x)^2", &[(7, 10), (2, 1)]),
    ];

    for &(src, pts) in cases {
        let (arena, syms, f_id, df_id, sink, code) = diff_with_steps(src, "x", AngleMode::Radian);
        assert!(!sink.steps.is_empty(), "expected steps for `{src}`");
        for &(xn, xd) in pts {
            let x0 = Rational::from_i64_pair(xn, xd).unwrap();
            assert_matches_central_diff(&arena, &syms, f_id, df_id, "x", &x0, src);
        }

        // Exact symbolic checks for key identities.
        if src == "log(x)" {
            assert!(
                code.contains("ln(10)") && code != "1/x",
                "base-10 diff(log(x), x) must include ln(10), got `{code}`"
            );
        }
        if src == "x*ln(x) - x" {
            assert_eq!(code, "ln(x)", "d/dx(x*ln(x) - x) must simplify to ln(x)");
        }
        if src == "sin(x)^2 + cos(x)^2" {
            assert_eq!(
                code, "0",
                "d/dx(sin(x)^2 + cos(x)^2) must simplify identically to 0"
            );
        }
    }
}

// ============================================================================
// 3. Degree-Mode Calculus (TI-Nspire π/180 Chain Factor & Constant Guard)
// ============================================================================

#[test]
fn degree_mode_calculus_trig_and_constant_angle_guard() {
    for src in ["sin(x)", "cos(2*x)", "tan(x)"] {
        let (arena, syms, f_id, df_id, _, code) = diff_with_steps(src, "x", AngleMode::Degree);
        assert!(
            used_degree_trig_in_calculus(&arena, f_id),
            "expected used_degree_trig_in_calculus == true for `{src}` in Degree mode"
        );
        assert!(
            code.contains("pi") && (code.contains("180") || code.contains("90")),
            "expected degree chain factor in `{src}` derivative, got `{code}`"
        );
        for deg in [30_i64, 45, 60] {
            let x0 = Rational::from(deg);
            assert_matches_central_diff(&arena, &syms, f_id, df_id, "x", &x0, src);
        }
    }

    // Constant degree angle `sin(30°)` has derivative 0 and must NOT trigger degree calculus hint.
    for angle in [AngleMode::Radian, AngleMode::Degree] {
        let (arena, _, f_id, _, _, code) = diff_with_steps("sin(30°)", "x", angle);
        assert_eq!(code, "0", "diff(sin(30°), x) must be 0 in {angle:?}");
        assert!(
            !used_degree_trig_in_calculus(&arena, f_id),
            "constant sin(30°) must not trigger degree calculus hint"
        );
    }
}

// ============================================================================
// 4. Polar Curves (`polar_slope`) Verified Against Finite-Difference (dy/dθ)/(dx/dθ)
// ============================================================================

#[test]
fn polar_slope_circle_cardioid_rose_and_spiral_verified() {
    let prec = Precision::clamped(192);
    let h = Ball::from_rational(&Rational::from_i64_pair(1, 1_000_000).unwrap(), prec);

    let check_polar_curve = |r_src: &str, thetas: &[Ball]| {
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext::default();
        let parsed = parse(r_src, &ParseConfig::default());
        assert!(!parsed.ast.has_errors());
        let r_id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
        let theta = syms.intern("theta");
        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = TraceSink::new(StepLevel::Student);
        let slope_id = {
            let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
            polar_slope(&mut rcx, r_id, theta).unwrap()
        };
        assert!(
            !sink.steps.is_empty(),
            "expected polar_slope step trace for `{r_src}`"
        );

        for t0 in thetas {
            let tp = t0.add(&h, prec);
            let tm = t0.sub(&h, prec);

            let mut env_p = FxHashMap::default();
            env_p.insert(theta, tp.clone());
            let mut env_m = FxHashMap::default();
            env_m.insert(theta, tm.clone());
            let mut env_0 = FxHashMap::default();
            env_0.insert(theta, t0.clone());

            let rp = eval_ball(&arena, r_id, &env_p, prec).unwrap();
            let rm = eval_ball(&arena, r_id, &env_m, prec).unwrap();

            let (sin_p, cos_p) = tp.sin_cos(prec);
            let (sin_m, cos_m) = tm.sin_cos(prec);
            let dy = rp.mul(&sin_p, prec).sub(&rm.mul(&sin_m, prec), prec);
            let dx = rp.mul(&cos_p, prec).sub(&rm.mul(&cos_m, prec), prec);
            let fd_slope = dy.div(&dx, prec).expect("dx/dtheta nonzero");

            let sym_slope = eval_ball(&arena, slope_id, &env_0, prec)
                .unwrap_or_else(|| panic!("polar_slope eval failed for `{r_src}`"));
            let err = sym_slope.sub(&fd_slope, prec).abs();
            let tol = Ball::from_rational(&Rational::from_i64_pair(1, 10_000).unwrap(), prec);
            assert!(
                tol.sub(&err, prec).is_strictly_positive(),
                "polar slope mismatch for `r = {r_src}`: sym={sym_slope:?}, fd={fd_slope:?}"
            );
        }

        (arena, syms, theta, slope_id)
    };

    let pi = Ball::pi(prec);
    let pi_over_6 = pi.div(&Ball::from_i64(6), prec).unwrap();
    let pi_over_4 = pi.div(&Ball::from_i64(4), prec).unwrap();
    let pi_over_3 = pi.div(&Ball::from_i64(3), prec).unwrap();
    let pi_over_2 = pi.div(&Ball::from_i64(2), prec).unwrap();

    // 1. Circle `r = 5`: exact slopes `-1` at `π/4` and `-√3` at `π/6`.
    let (a_c, _, th_c, slope_c) = check_polar_curve("5", &[pi_over_4.clone(), pi_over_6.clone()]);
    let mut env_45 = FxHashMap::default();
    env_45.insert(th_c, pi_over_4.clone());
    let s45 = eval_ball(&a_c, slope_c, &env_45, prec).unwrap();
    assert!(
        s45.add(&Ball::one(), prec).contains_zero(),
        "circle r=5 slope at pi/4 must be -1, got {s45:?}"
    );
    let mut env_30 = FxHashMap::default();
    env_30.insert(th_c, pi_over_6.clone());
    let s30 = eval_ball(&a_c, slope_c, &env_30, prec).unwrap();
    let neg_sqrt3 = Ball::from_i64(3).sqrt(prec).unwrap().neg();
    assert!(
        s30.sub(&neg_sqrt3, prec).contains_zero(),
        "circle r=5 slope at pi/6 must be -sqrt(3), got {s30:?}"
    );

    // 2. Cardioid `r = 1 + cos(theta)`.
    check_polar_curve("1 + cos(theta)", &[pi_over_4.clone(), pi_over_2.clone()]);

    // 3. Rose `r = cos(2*theta)`.
    check_polar_curve("cos(2*theta)", &[pi_over_6.clone(), pi_over_3.clone()]);

    // 4. Archimedes spiral `r = theta`.
    check_polar_curve("theta", &[pi_over_4, pi_over_3, pi_over_2]);
}

// ============================================================================
// 5. EN & TR Step Localization Completeness Across ALL Triggered Calculus Rules
// ============================================================================

#[test]
fn all_triggered_calculus_steps_have_clean_en_and_tr_localizations() {
    let loc_en = Localizer::load(Lang::En);
    let loc_tr = Localizer::load(Lang::Tr);

    // Covers const, var, sum, const_mul, product, quotient, power, gen_power, chain, trig, exp_ln, abs.
    let probe_exprs = [
        "5 + x + 3*x^2",
        "x^2 * sin(x)",
        "(x^2 + 1) / (x - 1)",
        "x^x",
        "exp(sin(x)) + ln(x^2 + 1) + log(x)",
        "abs(2*x - 1) + tan(x)",
    ];

    let mut total_steps = 0usize;
    for src in probe_exprs {
        let (arena, syms, _, _, sink, _) = diff_with_steps(src, "x", AngleMode::Radian);
        let fmt_expr =
            |id: ExprId| print_code(&to_display(&arena, &syms, id, &DisplayOptions::default()));
        let dtos_en = sink.to_dtos(&loc_en, &fmt_expr);
        let dtos_tr = sink.to_dtos(&loc_tr, &fmt_expr);
        assert_eq!(dtos_en.len(), dtos_tr.len());
        assert!(!dtos_en.is_empty());
        total_steps += dtos_en.len();

        for (en, tr) in dtos_en.iter().zip(dtos_tr.iter()) {
            assert!(!en.why.is_empty(), "empty EN prose for rule `{}`", en.rule);
            assert!(!tr.why.is_empty(), "empty TR prose for rule `{}`", tr.rule);
            assert!(
                !en.why.contains('{') && !en.why.contains('}'),
                "unresolved EN placeholder in `{}`: {}",
                en.rule,
                en.why
            );
            assert!(
                !tr.why.contains('{') && !tr.why.contains('}'),
                "unresolved TR placeholder in `{}`: {}",
                tr.rule,
                tr.why
            );
            assert_ne!(
                en.why, tr.why,
                "EN and TR prose unexpectedly identical for `{}`",
                en.rule
            );
        }
    }
    assert!(total_steps >= 15);
}

// ============================================================================
// 6. v0.2 Symbolic Limit Contract Suite (All 7 Indeterminate Forms) + Edge Cases
// ============================================================================

fn eval_limit_src(src: &str) -> (String, Vec<String>, Vec<String>) {
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext::default();
    let parsed = parse(src, &ParseConfig::default());
    assert!(
        !parsed.ast.has_errors(),
        "failed to parse `{src}`: {:?}",
        parsed.diagnostics
    );
    let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
    let budget = Budget::default();
    let cancel = CancelToken::new();
    let mut sink = TraceSink::new(StepLevel::Student);
    let out_id = {
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        eval_limit_calls(&mut rcx, id).unwrap()
    };
    let code = print_code(&to_display(
        &arena,
        &syms,
        out_id,
        &DisplayOptions::default(),
    ));
    let fmt_expr =
        |e: ExprId| print_code(&to_display(&arena, &syms, e, &DisplayOptions::default()));
    let loc_en = Localizer::load(Lang::En);
    let loc_tr = Localizer::load(Lang::Tr);
    let steps_en: Vec<String> = sink
        .to_dtos(&loc_en, &fmt_expr)
        .into_iter()
        .map(|s| s.why)
        .collect();
    let steps_tr: Vec<String> = sink
        .to_dtos(&loc_tr, &fmt_expr)
        .into_iter()
        .map(|s| s.why)
        .collect();
    (code, steps_en, steps_tr)
}

fn assert_limit(src: &str, expected: &str) {
    let (got, steps_en, steps_tr) = eval_limit_src(src);
    assert_eq!(got, expected, "unexpected limit for `{src}`");
    assert_eq!(steps_en.len(), steps_tr.len());
    for (en, tr) in steps_en.iter().zip(steps_tr.iter()) {
        assert!(!en.is_empty(), "empty EN step for `{src}`");
        assert!(!tr.is_empty(), "empty TR step for `{src}`");
        assert_ne!(en, tr, "EN and TR step identical for `{src}`");
    }
}

/// Contract specification for the `v0.2` symbolic limit solver (`limit(expr, var, point)`):
/// Indeterminate form `0/0`.
#[test]
fn v02_limit_contract_zero_over_zero() {
    assert_limit("limit(sin(x)/x, x, 0)", "1");
    assert_limit("limit((1 - cos(x))/x^2, x, 0)", "1/2");
    assert_limit("limit((tan(x) - sin(x))/x^3, x, 0)", "1/2");
    assert_limit("limit((sqrt(x + 1) - 1)/x, x, 0)", "1/2");
}

/// Contract specification for `v0.2` symbolic limit solver:
/// Indeterminate form `∞/∞`.
#[test]
fn v02_limit_contract_inf_over_inf() {
    assert_limit("limit((3*x^2 + 1)/(2*x^2 - 5), x, inf)", "3/2");
    assert_limit("limit(ln(x)/x, x, inf)", "0");
    assert_limit("limit(exp(x)/x^10, x, inf)", "inf");
}

/// Contract specification for `v0.2` symbolic limit solver:
/// Indeterminate forms `0·∞` and `∞ − ∞`.
#[test]
fn v02_limit_contract_zero_times_inf_and_inf_minus_inf() {
    assert_limit(r#"limit(x * ln(x), x, 0, "+")"#, "0");
    assert_limit("limit(sqrt(x^2 + x) - x, x, inf)", "1/2");
}

/// Contract specification for `v0.2` symbolic limit solver:
/// Exponential indeterminate forms `1^∞`, `0^0`, and `∞^0`.
#[test]
fn v02_limit_contract_exponential_indeterminate_forms() {
    assert_limit("limit((1 + 1/x)^x, x, inf)", "e");
    assert_limit("limit((1 + a/x)^x, x, inf)", "exp(a)");
    assert_limit(r#"limit(x^x, x, 0, "+")"#, "1");
    assert_limit("limit(x^(1/x), x, inf)", "1");
}

/// Contract specification for `v0.2` symbolic limit solver:
/// One-sided poles, jump discontinuities, and oscillatory non-existent limits (`DNE`).
#[test]
fn v02_limit_contract_one_sided_jump_and_oscillatory_dne() {
    assert_limit(r#"limit(1/x, x, 0, "+")"#, "inf");
    assert_limit(r#"limit(1/x, x, 0, "-")"#, "-inf");
    assert_limit("limit(1/x, x, 0)", "undefined");
    assert_limit("limit(abs(x)/x, x, 0)", "undefined");
    assert_limit("limit(sin(1/x), x, 0)", "undefined");
}

// ============================================================================
// 7. Comprehensive Symbolic Limit Edge-Case Suite (>= 40 distinct cases)
// ============================================================================

#[test]
fn limit_direct_and_polynomial_removable_discontinuities() {
    assert_limit("limit(5, x, 3)", "5");
    assert_limit("limit(x^2 + 3*x - 2, x, 2)", "8");
    assert_limit("limit(cos(x), x, 0)", "1");
    assert_limit("limit(exp(x), x, 0)", "1");
    assert_limit("limit((x^2 - 4)/(x - 2), x, 2)", "4");
    assert_limit("limit((x^3 - 1)/(x - 1), x, 1)", "3");
    assert_limit("limit((x^2 - 9)/(x + 3), x, -3)", "-6");
    assert_limit("limit((x^2 - 5*x + 6)/(x - 2), x, 2)", "-1");
}

#[test]
fn limit_trigonometric_and_taylor_zero_over_zero_suite() {
    assert_limit("limit(sin(3*x)/x, x, 0)", "3");
    assert_limit("limit(sin(5*x)/sin(2*x), x, 0)", "5/2");
    assert_limit("limit(tan(x)/x, x, 0)", "1");
    assert_limit("limit((sin(x) - x)/x^3, x, 0)", "-(1/6)");
    assert_limit("limit((exp(x) - 1)/x, x, 0)", "1");
    assert_limit("limit((exp(x) - 1 - x)/x^2, x, 0)", "1/2");
    assert_limit("limit(ln(1 + x)/x, x, 0)", "1");
    assert_limit("limit((ln(1 + x) - x)/x^2, x, 0)", "-(1/2)");
    assert_limit("limit((cos(x) - 1 + x^2/2)/x^4, x, 0)", "1/24");
    assert_limit("limit(sin(x - pi)/(x - pi), x, pi)", "1");
}

#[test]
fn limit_radicals_and_inf_minus_inf_suite() {
    assert_limit("limit((sqrt(x + 4) - 2)/x, x, 0)", "1/4");
    assert_limit("limit((sqrt(4 + x) - sqrt(4 - x))/x, x, 0)", "1/2");
    assert_limit("limit(sqrt(x^2 + 3*x) - x, x, inf)", "3/2");
    assert_limit("limit(sqrt(x^2 + a*x) - x, x, inf)", "a/2");
    assert_limit("limit(sqrt(x^2 + x) + x, x, -inf)", "-(1/2)");
    assert_limit("limit(1/x - 1/sin(x), x, 0)", "0");
}

#[test]
fn limit_infinity_rational_exponential_and_logarithmic_suite() {
    assert_limit("limit(1/x, x, inf)", "0");
    assert_limit("limit(1/x, x, -inf)", "0");
    assert_limit("limit((5*x^3 - x)/(2*x^3 + 7), x, inf)", "5/2");
    assert_limit("limit((5*x^3 - x)/(2*x^3 + 7), x, -inf)", "5/2");
    assert_limit("limit((x^2 + 1)/(x^3 - 1), x, inf)", "0");
    assert_limit("limit((x^3 + 1)/(x^2 + 1), x, inf)", "inf");
    assert_limit("limit((x^3 + 1)/(x^2 + 1), x, -inf)", "-inf");
    assert_limit("limit(exp(x), x, inf)", "inf");
    assert_limit("limit(exp(x), x, -inf)", "0");
    assert_limit("limit(exp(-x), x, inf)", "0");
    assert_limit("limit(x^5 / exp(x), x, inf)", "0");
    assert_limit("limit(ln(x)^3 / x, x, inf)", "0");
    assert_limit("limit(x / ln(x), x, inf)", "inf");
}

#[test]
fn limit_exponential_forms_and_one_sided_directions() {
    assert_limit("limit((1 + 1/x)^(2*x), x, inf)", "exp(2)");
    assert_limit("limit((1 + a/x)^(b*x), x, inf)", "exp(a*b)");
    assert_limit("limit((1 + x)^(1/x), x, 0)", "e");
    assert_limit("limit((1 + 3*x)^(1/x), x, 0)", "exp(3)");
    assert_limit("limit(x^2 * ln(x), x, 0, +)", "0");
    assert_limit("limit(1/x, x, 0, +)", "inf");
    assert_limit("limit(1/x, x, 0, -)", "-inf");
    assert_limit("limit(1/x^2, x, 0)", "inf");
    assert_limit("limit(-1/x^2, x, 0)", "-inf");
    assert_limit("limit(abs(x)/x, x, 0, +)", "1");
    assert_limit("limit(abs(x)/x, x, 0, -)", "-1");
    assert_limit("limit(abs(x - 2)/(x - 2), x, 2, -)", "-1");
    assert_limit("limit(abs(x - 2)/(x - 2), x, 2, +)", "1");
    assert_limit("limit(abs(x - 2)/(x - 2), x, 2)", "undefined");
    assert_limit("limit(ln(x), x, 0, +)", "-inf");
    assert_limit("limit(ln(x), x, 0, -)", "undefined");
    assert_limit("limit(sqrt(x), x, 0, +)", "0");
    assert_limit("limit(sqrt(x), x, 0, -)", "undefined");
    assert_limit("limit(tan(x), x, pi/2, -)", "inf");
    assert_limit("limit(tan(x), x, pi/2, +)", "-inf");
    assert_limit("limit(tan(x), x, pi/2)", "undefined");
    assert_limit("limit(cos(x), x, inf)", "undefined");
    assert_limit("limit(x * sin(1/x), x, 0)", "0");
}

#[test]
fn limit_direct_api_and_cancellation_and_localization_completeness() {
    // 1. Direct Rust API check + cancellation check.
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext::default();
    let parsed = parse("sin(x)/x", &ParseConfig::default());
    let expr = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
    let x = syms.intern("x");
    let zero = arena.int(0i64).unwrap();
    let budget = Budget::default();
    let cancel = CancelToken::new();
    cancel.cancel();
    let mut sink = TraceSink::new(StepLevel::Student);
    let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
    assert!(limit(&mut rcx, expr, x, zero, LimitDir::Both).is_err());

    // 2. Every SPRINT6_LIMIT_RULE_IDS entry exists in both locales/en.toml and locales/tr.toml.
    let loc_en = Localizer::load(Lang::En);
    let loc_tr = Localizer::load(Lang::Tr);
    for &rule in SPRINT6_LIMIT_RULE_IDS {
        let tpl = Template::simple(rule.0);
        let en = loc_en.render(&tpl, &|_| String::new());
        let tr = loc_tr.render(&tpl, &|_| String::new());
        assert!(!en.is_empty() && en != rule.0, "missing EN key {}", rule.0);
        assert!(!tr.is_empty() && tr != rule.0, "missing TR key {}", rule.0);
        assert_ne!(en, tr, "EN and TR identical for {}", rule.0);
    }
}
