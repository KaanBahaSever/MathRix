#![forbid(unsafe_code)]

//! Comprehensive mathematical edge-case golden test suite for `mathrix-simplify`
//! (precedence, indeterminate/undefined propagation, Real vs. Complex domains,
//! radicals/denesting/rationalization, all-quadrant trig, logs/exponentials,
//! algebraic expansion, and budget/size guards).

use mathrix_ir::{
    AngleMode, Arena, Budget, CancelToken, DisplayOptions, DomainMode, EvalContext, ExprId,
    SymbolTable, lower, to_display,
};
use mathrix_num::{Ball, Precision, Rational};
use mathrix_rules::RewriteCtx;
use mathrix_simplify::{
    SimplifyGoal, detect_huge_power, eval_ball, eval_guaranteed_decimal, simplify,
};
use mathrix_steps::NoopSink;
use mathrix_syntax::{DecimalMark, ParseConfig, parse, print_code};
use rustc_hash::FxHashMap;

fn eval_expr(
    src: &str,
    goal: SimplifyGoal,
    angle: AngleMode,
    domain: DomainMode,
    cfg: ParseConfig,
) -> (Arena, SymbolTable, ExprId, ExprId, String) {
    let parsed = parse(src, &cfg);
    assert!(
        !parsed.ast.has_errors(),
        "parse error on `{src}` (cfg={cfg:?}): {:?}",
        parsed.diagnostics
    );
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext {
        angle,
        domain,
        ..EvalContext::default()
    };
    let raw = lower(&parsed.ast, &mut arena, &mut syms, &ctx)
        .unwrap_or_else(|e| panic!("lower failed on `{src}`: {e}"));
    let budget = Budget::default();
    let cancel = CancelToken::new();
    let mut sink = NoopSink;
    let simplified = {
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        simplify(&mut rcx, raw, goal).unwrap_or_else(|e| panic!("simplify failed on `{src}`: {e}"))
    };
    let code = print_code(&to_display(
        &arena,
        &syms,
        simplified,
        &DisplayOptions::default(),
    ));
    (arena, syms, raw, simplified, code)
}

fn code_real(src: &str, goal: SimplifyGoal, angle: AngleMode) -> String {
    eval_expr(src, goal, angle, DomainMode::Real, ParseConfig::default()).4
}

fn code_complex(src: &str, goal: SimplifyGoal, angle: AngleMode) -> String {
    eval_expr(
        src,
        goal,
        angle,
        DomainMode::Complex,
        ParseConfig::default(),
    )
    .4
}

/// Checks symbolic equivalence by verifying `simplify(Expand, lhs - rhs) == 0`.
fn assert_equiv_expand(lhs: &str, rhs: &str, angle: AngleMode, domain: DomainMode) {
    let diff = format!("({lhs}) - ({rhs})");
    let (_, _, _, _, out) = eval_expr(
        &diff,
        SimplifyGoal::Expand,
        angle,
        domain,
        ParseConfig::default(),
    );
    assert_eq!(
        out, "0",
        "expected `{lhs}` == `{rhs}` ({angle:?}, {domain:?}), residual: `{out}`"
    );
}

/// Checks constant numerical equivalence via high-precision overlapping balls.
fn assert_const_ball_eq(lhs: &str, rhs: &str, angle: AngleMode) {
    let prec = Precision::clamped(192);
    let (a1, _, _, id1, c1) = eval_expr(
        lhs,
        SimplifyGoal::Auto,
        angle,
        DomainMode::Real,
        ParseConfig::default(),
    );
    let (a2, _, _, id2, c2) = eval_expr(
        rhs,
        SimplifyGoal::Auto,
        angle,
        DomainMode::Real,
        ParseConfig::default(),
    );
    let empty = FxHashMap::default();
    let b1 = eval_ball(&a1, id1, &empty, prec)
        .unwrap_or_else(|| panic!("eval_ball failed for `{lhs}` -> `{c1}`"));
    let b2 = eval_ball(&a2, id2, &empty, prec)
        .unwrap_or_else(|| panic!("eval_ball failed for `{rhs}` -> `{c2}`"));
    assert!(
        b1.overlaps(&b2),
        "ball mismatch for `{lhs}` (`{c1}` = {b1:?}) vs `{rhs}` (`{c2}` = {b2:?})"
    );
}

// ============================================================================
// 1. Precedence & Associativity (including Unicode superscripts & Comma mode)
// ============================================================================

#[test]
fn precedence_associativity_unicode_and_comma_mode() {
    let cases = [
        ("-x^2", "-x^2"),
        ("(-x)^2", "x^2"),
        ("-2^4", "-16"),
        ("(-2)^4", "16"),
        ("2^3^2", "512"),
        ("1/2/4", "1/8"),
        ("1/2*4", "2"),
        ("2^-3", "1/8"),
        ("(-2)^-3", "-(1/8)"),
        ("10 - 3 - 2", "5"),
        ("--x", "x"),
        ("x²", "x^2"),
        ("-x²", "-x^2"),
        ("x⁻³", "1/x^3"),
        ("-2⁴", "-16"),
    ];
    for (src, expected) in cases {
        assert_eq!(
            code_real(src, SimplifyGoal::Auto, AngleMode::Radian),
            expected,
            "precedence mismatch for `{src}`"
        );
    }

    // Verify `-x^2` and `(-x)^2` evaluate to opposite signs at x = 3.
    let prec = Precision::clamped(128);
    let (a_neg, s_neg, _, id_neg, _) = eval_expr(
        "-x^2",
        SimplifyGoal::Auto,
        AngleMode::Radian,
        DomainMode::Real,
        ParseConfig::default(),
    );
    let (a_pos, s_pos, _, id_pos, _) = eval_expr(
        "(-x)^2",
        SimplifyGoal::Auto,
        AngleMode::Radian,
        DomainMode::Real,
        ParseConfig::default(),
    );
    let mut env_neg = FxHashMap::default();
    env_neg.insert(s_neg.get("x").unwrap(), Ball::from_i64(3));
    let mut env_pos = FxHashMap::default();
    env_pos.insert(s_pos.get("x").unwrap(), Ball::from_i64(3));
    assert!(
        eval_ball(&a_neg, id_neg, &env_neg, prec)
            .unwrap()
            .contains_rational(&Rational::from(-9i64))
    );
    assert!(
        eval_ball(&a_pos, id_pos, &env_pos, prec)
            .unwrap()
            .contains_rational(&Rational::from(9i64))
    );

    // Comma decimal mode (`DecimalMark::Comma`) with `;` argument separator.
    let comma = ParseConfig {
        decimal: DecimalMark::Comma,
    };
    assert_eq!(
        eval_expr(
            "1,5 + 2,5",
            SimplifyGoal::Auto,
            AngleMode::Radian,
            DomainMode::Real,
            comma
        )
        .4,
        "4"
    );
    assert_eq!(
        eval_expr(
            "max(1,5; 2,5)",
            SimplifyGoal::Auto,
            AngleMode::Radian,
            DomainMode::Real,
            comma
        )
        .4,
        "max(3/2, 5/2)"
    );
}

// ============================================================================
// 2. Indeterminate Forms & Undefined Propagation
// ============================================================================

#[test]
fn indeterminate_forms_and_undefined_propagation() {
    let cases = [
        "0/0",
        "1/0",
        "-1/0",
        "0^0",
        "0^(-3)",
        "0*inf",
        "0*(-inf)",
        "inf - inf",
        "(-inf) + inf",
        "inf / inf",
        "inf / (-inf)",
        "1^inf",
        "1^(-inf)",
        "inf^0",
        "(-inf)^0",
        "0 * (1/0)",
        "x + (1/0)",
        "sin(1/0)",
        "cos(1/0)",
        "tan(1/0)",
        "ln(1/0)",
        "log(1/0)",
        "exp(1/0)",
        "abs(1/0)",
        "sqrt(1/0)",
    ];
    for src in cases {
        assert_eq!(
            code_real(src, SimplifyGoal::Auto, AngleMode::Radian),
            "undefined",
            "expected `undefined` for `{src}`"
        );
    }
}

// ============================================================================
// 3. Real vs. Complex Domain & Powers
// ============================================================================

#[test]
fn real_vs_complex_domain_powers_and_abs() {
    // Exact nonnegative roots.
    assert_eq!(
        code_real("sqrt(0)", SimplifyGoal::Auto, AngleMode::Radian),
        "0"
    );
    assert_eq!(
        code_real("sqrt(1)", SimplifyGoal::Auto, AngleMode::Radian),
        "1"
    );
    assert_eq!(
        code_real("sqrt(4)", SimplifyGoal::Auto, AngleMode::Radian),
        "2"
    );

    // Even root of negative: Undefined in Real, preserved in Complex.
    assert_eq!(
        code_real("sqrt(-4)", SimplifyGoal::Auto, AngleMode::Radian),
        "undefined"
    );
    let c_sqrt_neg4 = code_complex("sqrt(-4)", SimplifyGoal::Auto, AngleMode::Radian);
    assert_ne!(c_sqrt_neg4, "undefined");
    assert_ne!(c_sqrt_neg4, "2");
    assert_eq!(
        code_real("(-4)^(3/2)", SimplifyGoal::Auto, AngleMode::Radian),
        "undefined"
    );
    assert_ne!(
        code_complex("(-4)^(3/2)", SimplifyGoal::Auto, AngleMode::Radian),
        "undefined"
    );

    // Odd-denominator rational powers of negative integers in Real vs Complex.
    assert_eq!(
        code_real("cbrt(-8)", SimplifyGoal::Auto, AngleMode::Radian),
        "-2"
    );
    assert_eq!(
        code_real("(-8)^(1/3)", SimplifyGoal::Auto, AngleMode::Radian),
        "-2"
    );
    assert_ne!(
        code_complex("(-8)^(1/3)", SimplifyGoal::Auto, AngleMode::Radian),
        "-2"
    );
    assert_eq!(
        code_real("(-27)^(2/3)", SimplifyGoal::Auto, AngleMode::Radian),
        "9"
    );
    assert_ne!(
        code_complex("(-27)^(2/3)", SimplifyGoal::Auto, AngleMode::Radian),
        "9"
    );
    assert_eq!(
        code_real("(-8)^(-1/3)", SimplifyGoal::Auto, AngleMode::Radian),
        "-(1/2)"
    );
    assert_eq!(
        code_real("(-27)^(-2/3)", SimplifyGoal::Auto, AngleMode::Radian),
        "1/9"
    );
    assert_eq!(
        code_real("8^(2/3)", SimplifyGoal::Auto, AngleMode::Radian),
        "4"
    );
    assert_eq!(
        code_real("4^(3/2)", SimplifyGoal::Auto, AngleMode::Radian),
        "8"
    );
    assert_eq!(
        code_real("(4/9)^(3/2)", SimplifyGoal::Auto, AngleMode::Radian),
        "8/27"
    );
    assert_eq!(
        code_real("(-8/27)^(2/3)", SimplifyGoal::Auto, AngleMode::Radian),
        "4/9"
    );
    assert_eq!(
        code_real("nthroot(3, -27)", SimplifyGoal::Auto, AngleMode::Radian),
        "-3"
    );
    assert_eq!(
        code_real("nthroot(4, 16)", SimplifyGoal::Auto, AngleMode::Radian),
        "2"
    );
    assert_eq!(
        code_real("nthroot(4, -16)", SimplifyGoal::Auto, AngleMode::Radian),
        "undefined"
    );
    assert_eq!(code_real("0!", SimplifyGoal::Auto, AngleMode::Radian), "1");
    assert_eq!(
        code_real("5!", SimplifyGoal::Auto, AngleMode::Radian),
        "120"
    );
    assert_eq!(
        code_real("(1/0)!", SimplifyGoal::Auto, AngleMode::Radian),
        "undefined"
    );

    // `sqrt(x^2) = |x|` in Real, NEVER `x` and NEVER `abs(x)` in Complex.
    assert_eq!(
        code_real("sqrt(x^2)", SimplifyGoal::Auto, AngleMode::Radian),
        "abs(x)"
    );
    let c_sqrt_x2 = code_complex("sqrt(x^2)", SimplifyGoal::Auto, AngleMode::Radian);
    assert_ne!(c_sqrt_x2, "abs(x)");
    assert_ne!(c_sqrt_x2, "x");

    // `(sqrt(x))^2` MUST NOT drop `x >= 0` in Real mode.
    assert_ne!(
        code_real("(sqrt(x))^2", SimplifyGoal::Auto, AngleMode::Radian),
        "x"
    );
    assert_eq!(
        code_real("sqrt((-5)^2)", SimplifyGoal::Auto, AngleMode::Radian),
        "5"
    );

    // Absolute value identities (valid in both Real and Complex).
    assert_eq!(
        code_real("abs(-7)", SimplifyGoal::Auto, AngleMode::Radian),
        "7"
    );
    assert_eq!(
        code_real("abs(0)", SimplifyGoal::Auto, AngleMode::Radian),
        "0"
    );
    assert_eq!(
        code_real("abs(-x)", SimplifyGoal::Auto, AngleMode::Radian),
        "abs(x)"
    );
    assert_eq!(
        code_complex("abs(-x)", SimplifyGoal::Auto, AngleMode::Radian),
        "abs(x)"
    );
    assert_eq!(
        code_real("abs(abs(x))", SimplifyGoal::Auto, AngleMode::Radian),
        "abs(x)"
    );
}

// ============================================================================
// 4. Radicals — Extraction, Denesting, Conjugate Rationalization
// ============================================================================

#[test]
fn radicals_extraction_denesting_and_conjugate_rationalization() {
    // Perfect-square extraction (including large prime squared factors > 10_000!).
    assert_eq!(
        code_real("sqrt(72)", SimplifyGoal::Auto, AngleMode::Radian),
        "6*sqrt(2)"
    );
    assert_eq!(
        code_real("sqrt(2*10007^2)", SimplifyGoal::Auto, AngleMode::Radian),
        "10007*sqrt(2)"
    );
    assert_eq!(
        code_real("sqrt(6*10007^2)", SimplifyGoal::Auto, AngleMode::Radian),
        "10007*sqrt(6)"
    );
    assert_eq!(
        code_real(
            "sqrt(12) + sqrt(27) - sqrt(48)",
            SimplifyGoal::Auto,
            AngleMode::Radian
        ),
        "sqrt(3)"
    );
    assert_eq!(
        code_real("sqrt(2) * sqrt(3)", SimplifyGoal::Auto, AngleMode::Radian),
        "sqrt(6)"
    );
    assert_eq!(
        code_real("sqrt(6) * sqrt(2)", SimplifyGoal::Auto, AngleMode::Radian),
        "2*sqrt(3)"
    );

    // Nested square-root denesting (verifying positive sign on `-` cases!).
    let denest_cases = [
        ("sqrt(3 + 2*sqrt(2))", "1 + sqrt(2)"),
        ("sqrt(3 - 2*sqrt(2))", "sqrt(2) - 1"),
        ("sqrt(5 + 2*sqrt(6))", "sqrt(2) + sqrt(3)"),
        ("sqrt(5 - 2*sqrt(6))", "sqrt(3) - sqrt(2)"),
        ("sqrt(7 + 4*sqrt(3))", "2 + sqrt(3)"),
        ("sqrt(9 - 4*sqrt(5))", "sqrt(5) - 2"),
    ];
    let prec = Precision::clamped(192);
    let empty = FxHashMap::default();
    for (src, expected) in denest_cases {
        assert_equiv_expand(src, expected, AngleMode::Radian, DomainMode::Real);
        let (arena, _, _, id, code) = eval_expr(
            src,
            SimplifyGoal::Radicals,
            AngleMode::Radian,
            DomainMode::Real,
            ParseConfig::default(),
        );
        // Must actually denest (no nested `sqrt(...sqrt...)` remaining).
        assert!(
            !code.contains("sqrt(3 ")
                && !code.contains("sqrt(5 ")
                && !code.contains("sqrt(7 ")
                && !code.contains("sqrt(9 ")
                && !code.contains("2*sqrt")
                && !code.contains("4*sqrt"),
            "expected denested form for `{src}`, got `{code}`"
        );
        // Value must be strictly positive and match the expected expression.
        let val = eval_ball(&arena, id, &empty, prec).unwrap();
        assert!(
            val.is_strictly_positive(),
            "denested `{src}` -> `{code}` must be positive, got {val:?}"
        );
        assert_const_ball_eq(src, expected, AngleMode::Radian);
    }

    // Single and conjugate rationalization.
    assert_eq!(
        code_real("1/sqrt(2)", SimplifyGoal::Radicals, AngleMode::Radian),
        "sqrt(2)/2"
    );
    assert_eq!(
        code_real("1/(sqrt(2) - 1)", SimplifyGoal::Radicals, AngleMode::Radian),
        "1 + sqrt(2)"
    );
    assert_equiv_expand(
        "1/(sqrt(5) + sqrt(3))",
        "(sqrt(5) - sqrt(3))/2",
        AngleMode::Radian,
        DomainMode::Real,
    );
    assert_const_ball_eq(
        "1/(sqrt(5) + sqrt(3))",
        "(sqrt(5) - sqrt(3))/2",
        AngleMode::Radian,
    );

    // `(sqrt(3) + sqrt(2)) / (sqrt(3) - sqrt(2)) = 5 + 2*sqrt(6)`.
    assert_eq!(
        code_real(
            "(sqrt(3) + sqrt(2)) / (sqrt(3) - sqrt(2))",
            SimplifyGoal::Expand,
            AngleMode::Radian
        ),
        "5 + 2*sqrt(6)"
    );
    assert_const_ball_eq(
        "(sqrt(3) + sqrt(2)) / (sqrt(3) - sqrt(2))",
        "5 + 2*sqrt(6)",
        AngleMode::Radian,
    );
}

// ============================================================================
// 5. Trigonometry Across ALL Quadrants & Angles (Rad & Deg)
// ============================================================================

#[test]
fn trigonometry_all_quadrants_special_angles_rad_and_deg() {
    // Table: (deg, rad_expr, expected_sin, expected_cos, expected_tan_opt)
    let table: &[(i64, &str, &str, &str, Option<&str>)] = &[
        (0, "0", "0", "1", Some("0")),
        (30, "pi/6", "1/2", "sqrt(3)/2", Some("sqrt(3)/3")),
        (45, "pi/4", "sqrt(2)/2", "sqrt(2)/2", Some("1")),
        (60, "pi/3", "sqrt(3)/2", "1/2", Some("sqrt(3)")),
        (90, "pi/2", "1", "0", None),
        (120, "2*pi/3", "sqrt(3)/2", "-(1/2)", Some("-sqrt(3)")),
        (135, "3*pi/4", "sqrt(2)/2", "-(sqrt(2)/2)", Some("-1")),
        (150, "5*pi/6", "1/2", "-(sqrt(3)/2)", Some("-(sqrt(3)/3)")),
        (180, "pi", "0", "-1", Some("0")),
        (210, "7*pi/6", "-(1/2)", "-(sqrt(3)/2)", Some("sqrt(3)/3")),
        (225, "5*pi/4", "-(sqrt(2)/2)", "-(sqrt(2)/2)", Some("1")),
        (240, "4*pi/3", "-(sqrt(3)/2)", "-(1/2)", Some("sqrt(3)")),
        (270, "3*pi/2", "-1", "0", None),
        (300, "5*pi/3", "-(sqrt(3)/2)", "1/2", Some("-sqrt(3)")),
        (315, "7*pi/4", "-(sqrt(2)/2)", "sqrt(2)/2", Some("-1")),
        (330, "11*pi/6", "-(1/2)", "sqrt(3)/2", Some("-(sqrt(3)/3)")),
        (360, "2*pi", "0", "1", Some("0")),
        (-30, "-pi/6", "-(1/2)", "sqrt(3)/2", Some("-(sqrt(3)/3)")),
        (-45, "-pi/4", "-(sqrt(2)/2)", "sqrt(2)/2", Some("-1")),
        (-60, "-pi/3", "-(sqrt(3)/2)", "1/2", Some("-sqrt(3)")),
        (-90, "-pi/2", "-1", "0", None),
        (420, "7*pi/3", "sqrt(3)/2", "1/2", Some("sqrt(3)")),
        (750, "25*pi/6", "1/2", "sqrt(3)/2", Some("sqrt(3)/3")),
        (390, "13*pi/6", "1/2", "sqrt(3)/2", Some("sqrt(3)/3")),
    ];

    let prec = Precision::clamped(160);
    let empty = FxHashMap::default();

    for &(deg, rad, exp_sin, exp_cos, exp_tan) in table {
        let deg_suffix = format!("{deg}°");
        let deg_bare = format!("{deg}");

        for (fn_name, expected_opt) in [
            ("sin", Some(exp_sin)),
            ("cos", Some(exp_cos)),
            ("tan", exp_tan),
        ] {
            let expected = expected_opt.unwrap_or("undefined");

            // 1) Explicit degree symbol in Radian mode.
            let expr_deg_rad = format!("{fn_name}({deg_suffix})");
            assert_eq!(
                code_real(&expr_deg_rad, SimplifyGoal::Auto, AngleMode::Radian),
                expected,
                "failed {expr_deg_rad} in Radian mode"
            );

            // 2) Explicit degree symbol in Degree mode (must NOT double-scale!).
            assert_eq!(
                code_real(&expr_deg_rad, SimplifyGoal::Auto, AngleMode::Degree),
                expected,
                "failed {expr_deg_rad} in Degree mode"
            );

            // 3) Bare number in Degree mode.
            let expr_bare_deg = format!("{fn_name}({deg_bare})");
            assert_eq!(
                code_real(&expr_bare_deg, SimplifyGoal::Auto, AngleMode::Degree),
                expected,
                "failed {expr_bare_deg} in Degree mode"
            );

            // 4) Exact radian form in Radian mode + ball cross-check against raw input!
            let expr_rad = format!("{fn_name}({rad})");
            let (arena, _, raw_id, simp_id, got_rad) = eval_expr(
                &expr_rad,
                SimplifyGoal::Auto,
                AngleMode::Radian,
                DomainMode::Real,
                ParseConfig::default(),
            );
            assert_eq!(got_rad, expected, "failed {expr_rad} in Radian mode");

            if expected_opt.is_some() {
                let raw_ball = eval_ball(&arena, raw_id, &empty, prec)
                    .unwrap_or_else(|| panic!("raw eval_ball failed on `{expr_rad}`"));
                let simp_ball = eval_ball(&arena, simp_id, &empty, prec)
                    .unwrap_or_else(|| panic!("simp eval_ball failed on `{expr_rad}`"));
                assert!(
                    raw_ball.overlaps(&simp_ball),
                    "trig ball mismatch on `{expr_rad}`: raw={raw_ball:?}, simp={simp_ball:?}"
                );
            }
        }
    }

    // Angle addition & parity/periodicity identities.
    assert_eq!(
        code_real("sin(30° + 60°)", SimplifyGoal::Auto, AngleMode::Radian),
        "1"
    );
    assert_eq!(
        code_real("sin(30° + 60°)", SimplifyGoal::Auto, AngleMode::Degree),
        "1"
    );
    assert_eq!(
        code_real("cos(45° + 45°)", SimplifyGoal::Auto, AngleMode::Radian),
        "0"
    );
    assert_eq!(
        code_real("cos(45° + 45°)", SimplifyGoal::Auto, AngleMode::Degree),
        "0"
    );
    assert_eq!(
        code_real("cos(45 + 45)", SimplifyGoal::Auto, AngleMode::Degree),
        "0"
    );
    assert_eq!(
        code_real("sin(30° + 360°)", SimplifyGoal::Auto, AngleMode::Radian),
        "1/2"
    );

    // 15° / 75° (π/12, 5π/12) special-angle table verification against rigorous Ball arithmetic.
    for (deg_expr, rad_expr) in [
        ("sin(15°)", "sin(pi/12)"),
        ("cos(15°)", "cos(pi/12)"),
        ("tan(15°)", "tan(pi/12)"),
        ("sin(75°)", "sin(5*pi/12)"),
        ("cos(75°)", "cos(5*pi/12)"),
        ("tan(75°)", "tan(5*pi/12)"),
    ] {
        assert_eq!(
            code_real(deg_expr, SimplifyGoal::Auto, AngleMode::Radian),
            code_real(rad_expr, SimplifyGoal::Auto, AngleMode::Radian)
        );
        assert_const_ball_eq(deg_expr, rad_expr, AngleMode::Radian);
    }
    assert_eq!(
        code_real("tan(15°)", SimplifyGoal::Auto, AngleMode::Radian),
        "2 - sqrt(3)"
    );
    assert_eq!(
        code_real("tan(75°)", SimplifyGoal::Auto, AngleMode::Radian),
        "2 + sqrt(3)"
    );
}

// ============================================================================
// 6. Logs & Exponentials
// ============================================================================

#[test]
fn logs_and_exponentials_exact_and_real_domain_guards() {
    let exact_cases = [
        ("ln(1)", "0"),
        ("ln(e)", "1"),
        ("ln(e^5)", "5"),
        ("ln(e^-3)", "-3"),
        ("ln(exp(5))", "5"),
        ("log(1)", "0"),
        ("log(10)", "1"),
        ("log(1000)", "3"),
        ("log(1/100)", "-2"),
        ("log(0.01)", "-2"),
        ("log(2, 1024)", "10"),
        ("log(3, 1/81)", "-4"),
        ("exp(0)", "1"),
    ];
    for (src, expected) in exact_cases {
        assert_eq!(
            code_real(src, SimplifyGoal::Auto, AngleMode::Radian),
            expected,
            "log/exp mismatch for `{src}`"
        );
    }

    for undef in [
        "ln(0)",
        "ln(-5)",
        "log(0)",
        "log(-10)",
        "log(1, 5)",
        "log(-2, 8)",
        "log(2, 0)",
        "log(2, -8)",
    ] {
        assert_eq!(
            code_real(undef, SimplifyGoal::Auto, AngleMode::Radian),
            "undefined",
            "expected `undefined` in Real domain for `{undef}`"
        );
    }
}

// ============================================================================
// 7. Algebraic Expansion, Identities & Budget / Size Safety
// ============================================================================

#[test]
fn algebraic_expansion_identities_and_budget_size_safety() {
    // `(x + y)^4` exact symbolic identity.
    assert_equiv_expand(
        "(x + y)^4",
        "x^4 + 4*x^3*y + 6*x^2*y^2 + 4*x*y^3 + y^4",
        AngleMode::Radian,
        DomainMode::Real,
    );

    // Difference of cubes: `(a - b) * (a^2 + a*b + b^2) = a^3 - b^3`.
    assert_equiv_expand(
        "(a - b) * (a^2 + a*b + b^2)",
        "a^3 - b^3",
        AngleMode::Radian,
        DomainMode::Real,
    );

    // `(x + 1)^3 - (x - 1)^3 = 6*x^2 + 2`.
    assert_eq!(
        code_real(
            "(x + 1)^3 - (x - 1)^3",
            SimplifyGoal::Expand,
            AngleMode::Radian
        ),
        "6*x^2 + 2"
    );

    // `((x + 1)^2 - x^2 - 2*x - 1) = 0`.
    assert_eq!(
        code_real(
            "(x + 1)^2 - x^2 - 2*x - 1",
            SimplifyGoal::Expand,
            AngleMode::Radian
        ),
        "0"
    );

    // Huge binomial `(x + 1)^500` respects expansion cap cleanly without OOM or hang.
    let huge_binom = code_real("(x + 1)^500", SimplifyGoal::Expand, AngleMode::Radian);
    assert_eq!(huge_binom, "(x + 1)^500");

    // Instant size estimates for `2^(2^30)` and `2^(-(2^30))` without materializing.
    let (a_pos, _, _, id_pos, _) = eval_expr(
        "2^(2^30)",
        SimplifyGoal::Auto,
        AngleMode::Radian,
        DomainMode::Real,
        ParseConfig::default(),
    );
    let est_pos = detect_huge_power(&a_pos, id_pos).expect("2^(2^30) size estimate");
    assert_eq!(est_pos.digits, 323_228_497);
    assert!(!est_pos.is_reciprocal);
    assert!(
        est_pos.leading.starts_with("4.197157"),
        "got {}",
        est_pos.leading
    );

    let (a_neg, _, _, id_neg, _) = eval_expr(
        "2^(-(2^30))",
        SimplifyGoal::Auto,
        AngleMode::Radian,
        DomainMode::Real,
        ParseConfig::default(),
    );
    let est_neg = detect_huge_power(&a_neg, id_neg).expect("2^(-(2^30)) size estimate");
    assert_eq!(est_neg.digits, 323_228_497);
    assert!(est_neg.is_reciprocal);
    assert!(
        est_neg.leading.starts_with("4.197157"),
        "got {}",
        est_neg.leading
    );

    // Verify 40-digit guaranteed decimal accuracy on irrational combination.
    let (a_irr, _, _, id_irr, _) = eval_expr(
        "sqrt(2) + sqrt(3)",
        SimplifyGoal::Auto,
        AngleMode::Radian,
        DomainMode::Real,
        ParseConfig::default(),
    );
    let (dec40, _err) = eval_guaranteed_decimal(&a_irr, id_irr, 40).expect("40-digit decimal");
    assert_eq!(dec40, "3.146264369941972342329135065715570445512");
}
