#![forbid(unsafe_code)]

//! Brutal adversarial edge-case test suite for the symbolic `limit` engine (`mathrix-calculus`):
//! - All 7 indeterminate forms (`0/0`, `∞/∞`, `0·∞`, `∞−∞`, `1^∞`, `0^0`, `∞^0`)
//! - Negative-infinity radical sign trap (`sqrt(x^2+x)-x` at `+inf` vs `sqrt(x^2+x)+x` at `-inf`)
//! - One-sided jumps, essential singularities (`exp(1/x)`, `atan(1/x)`), oscillations (`sin(1/x)`, `x*sin(1/x)`, `sin(x)` at `inf`)
//! - High-order Taylor cancellation (`(sin(x)-x+x^3/6)/x^5 = 1/120`, `(exp(x)-1-x-x^2/2)/x^3 = 1/6`, `(tan(x)-sin(x))/x^3 = 1/2`)
//! - Exponential/logarithmic forms & Degree-mode consistency (`sin(x)/x -> pi/180` vs `1`)

use mathrix_calculus::eval_limit_calls;
use mathrix_ir::{
    AngleMode, Arena, Budget, CancelToken, DisplayOptions, EvalContext, SymbolTable, lower,
    to_display,
};
use mathrix_rules::RewriteCtx;
use mathrix_simplify::{SimplifyGoal, simplify};
use mathrix_steps::NoopSink;
use mathrix_syntax::{ParseConfig, parse, print_code};

fn eval_lim(src: &str, angle: AngleMode) -> String {
    let parsed = parse(src, &ParseConfig::default());
    assert!(
        !parsed.ast.has_errors(),
        "parse failed for `{src}`: {:?}",
        parsed.diagnostics
    );
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext {
        angle,
        ..EvalContext::default()
    };
    let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
    let budget = Budget::default();
    let cancel = CancelToken::new();
    let mut sink = NoopSink;
    let out_id = {
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        let lim = eval_limit_calls(&mut rcx, id).unwrap();
        simplify(&mut rcx, lim, SimplifyGoal::Auto).unwrap()
    };
    print_code(&to_display(
        &arena,
        &syms,
        out_id,
        &DisplayOptions::default(),
    ))
}

#[test]
fn adv_limit_negative_infinity_radical_sign_trap() {
    assert_eq!(
        eval_lim("limit(sqrt(x^2 + x) - x, x, inf)", AngleMode::Radian),
        "1/2"
    );
    // For x -> -inf, sqrt(x^2 + x) = |x|*sqrt(1 + 1/x) = -x * (1 + 1/(2x) + ...) = -x - 1/2 + ...
    // Therefore sqrt(x^2 + x) + x -> -1/2 (NOT +1/2!).
    assert_eq!(
        eval_lim("limit(sqrt(x^2 + x) + x, x, -inf)", AngleMode::Radian),
        "-(1/2)"
    );
}

#[test]
fn adv_limit_one_sided_jumps_and_oscillations() {
    // exp(1/x) at 0+, 0-, and two-sided 0
    assert_eq!(
        eval_lim("limit(exp(1/x), x, 0, \"+\")", AngleMode::Radian),
        "inf"
    );
    assert_eq!(
        eval_lim("limit(exp(1/x), x, 0, \"-\")", AngleMode::Radian),
        "0"
    );
    assert_eq!(
        eval_lim("limit(exp(1/x), x, 0)", AngleMode::Radian),
        "undefined"
    );

    // atan(1/x) at 0+, 0-, and two-sided 0
    assert_eq!(
        eval_lim("limit(atan(1/x), x, 0, \"+\")", AngleMode::Radian),
        "pi/2"
    );
    assert_eq!(
        eval_lim("limit(atan(1/x), x, 0, \"-\")", AngleMode::Radian),
        "-(pi/2)"
    );
    assert_eq!(
        eval_lim("limit(atan(1/x), x, 0)", AngleMode::Radian),
        "undefined"
    );

    // Oscillatory limits & squeeze theorem
    assert_eq!(
        eval_lim("limit(sin(1/x), x, 0)", AngleMode::Radian),
        "undefined"
    );
    assert_eq!(
        eval_lim("limit(x * sin(1/x), x, 0)", AngleMode::Radian),
        "0"
    );
    assert_eq!(
        eval_lim("limit(sin(x), x, inf)", AngleMode::Radian),
        "undefined"
    );
}

#[test]
fn adv_limit_high_order_taylor_cancellations() {
    assert_eq!(
        eval_lim("limit((sin(x) - x + x^3/6) / x^5, x, 0)", AngleMode::Radian),
        "1/120"
    );
    assert_eq!(
        eval_lim(
            "limit((exp(x) - 1 - x - x^2/2) / x^3, x, 0)",
            AngleMode::Radian
        ),
        "1/6"
    );
    assert_eq!(
        eval_lim("limit((tan(x) - sin(x)) / x^3, x, 0)", AngleMode::Radian),
        "1/2"
    );
    assert_eq!(
        eval_lim("limit(1/sin(x) - 1/x, x, 0)", AngleMode::Radian),
        "0"
    );
    assert_eq!(
        eval_lim("limit(1/(x - 1) - 2/(x^2 - 1), x, 1)", AngleMode::Radian),
        "1/2"
    );
}

#[test]
fn adv_limit_exponential_and_logarithmic_indeterminate_forms() {
    let e6 = eval_lim("limit((1 + 3/x)^(2*x), x, inf)", AngleMode::Radian);
    assert!(
        e6 == "exp(6)" || e6 == "e^6",
        "expected exp(6)/e^6, got `{e6}`"
    );

    let em1 = eval_lim("limit((x / (x + 1))^x, x, inf)", AngleMode::Radian);
    assert!(
        em1 == "exp(-1)" || em1 == "1/e" || em1 == "e^(-1)",
        "expected exp(-1)/1/e, got `{em1}`"
    );

    let e1 = eval_lim("limit((1 + x)^(1/x), x, 0)", AngleMode::Radian);
    assert!(e1 == "e" || e1 == "exp(1)", "expected e, got `{e1}`");

    assert_eq!(eval_lim("limit(x^x, x, 0, \"+\")", AngleMode::Radian), "1");
    assert_eq!(eval_lim("limit(x^(1/x), x, inf)", AngleMode::Radian), "1");
    assert_eq!(
        eval_lim("limit(x * ln(x), x, 0, \"+\")", AngleMode::Radian),
        "0"
    );
    assert_eq!(
        eval_lim("limit(x^2 * exp(-x), x, inf)", AngleMode::Radian),
        "0"
    );
}

#[test]
fn adv_limit_degree_vs_radian_consistency() {
    assert_eq!(eval_lim("limit(sin(x)/x, x, 0)", AngleMode::Radian), "1");
    assert_eq!(
        eval_lim("limit(sin(x)/x, x, 0)", AngleMode::Degree),
        "pi/180"
    );
}
