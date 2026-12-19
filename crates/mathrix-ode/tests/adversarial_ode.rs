use mathrix_ir::{Arena, CancelToken, DisplayOptions, EvalContext, SymbolTable, lower, to_display};
use mathrix_ode::{OdeError, Rk45Config, eval_ode_calls, integrate_rk45_system};
use mathrix_syntax::{ParseConfig, parse, print_code};
use proptest::prelude::*;

fn eval_ode_str(src: &str) -> Result<String, OdeError> {
    let parsed = parse(src, &ParseConfig::default());
    assert!(!parsed.ast.has_errors(), "parse error on `{src}`");
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let id = lower(&parsed.ast, &mut arena, &mut syms, &EvalContext::default()).unwrap();
    let cancel = CancelToken::new();
    let out = eval_ode_calls(&mut arena, &mut syms, id, &cancel)?;
    let disp = to_display(&arena, &syms, out, &DisplayOptions::default());
    Ok(print_code(&disp))
}

#[test]
fn adv_singular_first_order_ivp_consistency_and_inconsistency() {
    // x * y' = y has general solution y = C1 * x.
    // y(0) = 0 is satisfied for EVERY C1 -> stays parameterized by C1!
    let ok = eval_ode_str("dsolve(x*diff(y, x) = y, y, x, y(0) = 0)").unwrap();
    assert!(
        ok.contains("C1") && ok.contains('x'),
        "singular IVP y(0)=0 should keep free parameter C1, got `{ok}`"
    );

    // y(0) = 1 contradicts y = C1 * x at x = 0 -> must return Err!
    let bad = eval_ode_str("dsolve(x*diff(y, x) = y, y, x, y(0) = 1)");
    assert!(
        bad.is_err(),
        "inconsistent singular IVP x*y'=y, y(0)=1 must error, got {bad:?}"
    );
}

#[test]
fn adv_second_order_partial_ic_eliminates_one_constant() {
    // y'' + y = 0 => y = C1*cos(x) + C2*sin(x). With only y(0) = 2 => C1 = 2, C2 remains!
    let out = eval_ode_str("dsolve(diff(y, x, 2) + y = 0, y, x, y(0) = 2)").unwrap();
    assert!(
        !out.contains("C1") && out.contains("C2") && out.contains("cos(x)"),
        "partial 2nd-order IC must eliminate C1 and retain C2, got `{out}`"
    );
}

#[test]
fn adv_equilibrium_separable_ivp_returns_constant_solution() {
    // Logistic y' = y*(1 - y) with equilibrium y(0) = 1 => y = 1 identically.
    let out = eval_ode_str("dsolve(diff(y, x) = y*(1 - y), y, x, y(0) = 1)").unwrap();
    assert_eq!(out, "y = 1");

    // Equilibrium y(0) = 0 => y = 0 identically.
    let zero = eval_ode_str("dsolve(diff(y, x) = y*(1 - y), y, x, y(0) = 0)").unwrap();
    assert_eq!(zero, "y = 0");
}

#[test]
fn adv_invalid_ic_counts_and_first_order_derivative_ic_rejected() {
    // 1st-order ODE given 2 ICs must error.
    assert!(eval_ode_str("dsolve(diff(y, x) = y, y, x, y(0) = 1, y(1) = 2)").is_err());
    // 1st-order ODE given derivative IC dy(0) = 1 must error.
    assert!(eval_ode_str("dsolve(diff(y, x) = y, y, x, dy(0) = 1)").is_err());
}

proptest! {
    #[test]
    fn prop_rk45_exponential_growth_and_decay_accurate(
        k in -2.0f64..2.0,
        y0 in 0.5f64..5.0,
    ) {
        let cancel = CancelToken::new();
        let sol = integrate_rk45_system(
            |_t, y, dy| {
                dy[0] = k * y[0];
                Ok(())
            },
            0.0,
            &[y0],
            1.0,
            &Rk45Config::default(),
            &cancel,
        )
        .unwrap();
        let expected = y0 * k.exp();
        let got = sol.steps.last().unwrap().y[0];
        prop_assert!(
            (got - expected).abs() <= 1e-6 * expected.abs().max(1.0),
            "k={k}, y0={y0}: expected {expected}, got {got}"
        );
    }
}
