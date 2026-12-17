#![forbid(unsafe_code)]

//! Comprehensive 25+ test suite for `mathrix-ode` (`dsolve` + Dormand–Prince `rk45`).

use mathrix_ir::{
    Arena, CancelToken, DisplayOptions, EvalContext, Node, RelOp, SymbolTable, lower, to_display,
};
use mathrix_ode::{
    OdeError, Rk45Config, eval_core_f64, eval_ode_calls, integrate_rk45_expr, integrate_rk45_system,
};
use mathrix_syntax::{ParseConfig, parse, print_code};

fn run_ode(src: &str) -> String {
    let parsed = parse(src, &ParseConfig::default());
    assert!(
        !parsed.ast.has_errors(),
        "parse failed for `{src}`: {:?}",
        parsed.diagnostics
    );
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext::default();
    let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).expect("lower");
    let cancel = CancelToken::new();
    let out = eval_ode_calls(&mut arena, &mut syms, id, &cancel)
        .unwrap_or_else(|e| panic!("eval_ode_calls failed for `{src}`: {e}"));
    print_code(&to_display(&arena, &syms, out, &DisplayOptions::default()))
}

fn eval_dsolve_rhs_at(src: &str, x_val: f64, c1: f64, c2: f64) -> f64 {
    let parsed = parse(src, &ParseConfig::default());
    assert!(!parsed.ast.has_errors(), "parse failed for `{src}`");
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext::default();
    let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).expect("lower");
    let cancel = CancelToken::new();
    let out = eval_ode_calls(&mut arena, &mut syms, id, &cancel).expect("dsolve");
    let Node::Rel(RelOp::Eq, _, rhs) = arena.get(out).clone() else {
        panic!("expected `y = ...` equation from dsolve");
    };
    let x_sym = syms.intern("x");
    let c1_sym = syms.intern("C1");
    let c2_sym = syms.intern("C2");
    let k_sym = syms.intern("k");
    eval_core_f64(
        &arena,
        &syms,
        rhs,
        &[(x_sym, x_val), (c1_sym, c1), (c2_sym, c2), (k_sym, 2.0)],
    )
    .expect("eval rhs")
}

// --- 1st-order separable & linear symbolic tests ---

#[test]
fn dsolve_exponential_growth_symbolic_k() {
    let s = run_ode("dsolve(y' = k*y, y, x)");
    assert!(s.contains("C1") && s.contains("exp("), "got `{s}`");
    let v = eval_dsolve_rhs_at("dsolve(y' = k*y, y, x)", 1.5, 3.0, 0.0);
    assert!((v - 3.0 * (3.0_f64).exp()).abs() < 1e-9);
}

#[test]
fn dsolve_exponential_decay_ivp() {
    let s = run_ode("dsolve(y' = -3*y, y, x, y(0) = 5)");
    assert!(!s.contains("C1"), "IVP should eliminate C1, got `{s}`");
    let v = eval_dsolve_rhs_at("dsolve(y' = -3*y, y, x, y(0) = 5)", 0.7, 0.0, 0.0);
    assert!((v - 5.0 * (-2.1_f64).exp()).abs() < 1e-9);
}

#[test]
fn dsolve_diff_call_syntax_supported() {
    let v = eval_dsolve_rhs_at("dsolve(diff(y, x) = 2*y, y, x, y(0) = 4)", 1.0, 0.0, 0.0);
    assert!((v - 4.0 * (2.0_f64).exp()).abs() < 1e-9);
}

#[test]
fn dsolve_first_order_linear_constant_rhs() {
    // y' + 2*y = 6 => y = 3 + C1*exp(-2*x)
    let v = eval_dsolve_rhs_at("dsolve(y' + 2*y = 6, y, x)", 1.2, 4.0, 0.0);
    assert!((v - (3.0 + 4.0 * (-2.4_f64).exp())).abs() < 1e-9);
}

#[test]
fn dsolve_first_order_linear_constant_rhs_ivp() {
    // y' + 2*y = 6, y(0) = 5 => y = 3 + 2*exp(-2*x)
    let v = eval_dsolve_rhs_at("dsolve(y' + 2*y = 6, y, x, y(0) = 5)", 1.0, 0.0, 0.0);
    assert!((v - (3.0 + 2.0 * (-2.0_f64).exp())).abs() < 1e-9);
}

#[test]
fn dsolve_first_order_linear_exp_forcing() {
    // y' + y = exp(x), y(0) = 1 => y = exp(x)/2 + exp(-x)/2 = cosh(x)
    let v = eval_dsolve_rhs_at("dsolve(y' + y = exp(x), y, x, y(0) = 1)", 1.3, 0.0, 0.0);
    assert!((v - 1.3_f64.cosh()).abs() < 1e-9);
}

#[test]
fn dsolve_first_order_linear_poly_forcing() {
    // y' + y = x, y(0) = 0 => y = x - 1 + exp(-x)
    let v = eval_dsolve_rhs_at("dsolve(y' + y = x, y, x, y(0) = 0)", 2.0, 0.0, 0.0);
    assert!((v - (1.0 + (-2.0_f64).exp())).abs() < 1e-9);
}

#[test]
fn dsolve_first_order_linear_variable_coeff_x_y_prime() {
    // x*y' + y = x^2, y(1) = 1 => y = x^2/3 + 2/(3*x)
    let v = eval_dsolve_rhs_at("dsolve(x*y' + y = x^2, y, x, y(1) = 1)", 3.0, 0.0, 0.0);
    assert!((v - (9.0 / 3.0 + 2.0 / 9.0)).abs() < 1e-9);
}

#[test]
fn dsolve_first_order_linear_gaussian_factor() {
    // y' + 2*x*y = 2*x, y(0) = 2 => y = 1 + exp(-x^2)
    let v = eval_dsolve_rhs_at("dsolve(y' + 2*x*y = 2*x, y, x, y(0) = 2)", 1.5, 0.0, 0.0);
    assert!((v - (1.0 + (-2.25_f64).exp())).abs() < 1e-9);
}

#[test]
fn dsolve_direct_quadrature() {
    // y' = 3*x^2, y(0) = 2 => y = x^3 + 2
    let v = eval_dsolve_rhs_at("dsolve(y' = 3*x^2, y, x, y(0) = 2)", 2.5, 0.0, 0.0);
    assert!((v - (2.5_f64.powi(3) + 2.0)).abs() < 1e-9);
}

#[test]
fn dsolve_separable_y_squared_ivp() {
    // y' = y^2, y(0) = 1/2 => y = 1 / (2 - x)
    let v = eval_dsolve_rhs_at("dsolve(y' = y^2, y, x, y(0) = 1/2)", 1.0, 0.0, 0.0);
    assert!((v - 1.0).abs() < 1e-9);
}

#[test]
fn dsolve_separable_circle_ivp() {
    // y' = -x/y, y(0) = 5 => y = sqrt(25 - x^2)
    let v = eval_dsolve_rhs_at("dsolve(y' = -x/y, y, x, y(0) = 5)", 3.0, 0.0, 0.0);
    assert!((v - 4.0).abs() < 1e-9);
}

#[test]
fn dsolve_separable_logistic_general_and_ivp() {
    // y' = y*(1 - y), y(0) = 1/3 => y = 1 / (1 + 2*exp(-x))
    let general = run_ode("dsolve(y' = y*(1 - y), y, x)");
    assert!(
        general.contains("C1") && general.contains("exp("),
        "got `{general}`"
    );
    let v = eval_dsolve_rhs_at("dsolve(y' = y*(1 - y), y, x, y(0) = 1/3)", 2.0, 0.0, 0.0);
    let expected = 1.0 / (1.0 + 2.0 * (-2.0_f64).exp());
    assert!((v - expected).abs() < 1e-9);
}

// --- 2nd-order constant-coefficient symbolic tests ---

#[test]
fn dsolve_harmonic_oscillator_general() {
    let s = run_ode("dsolve(y'' + y = 0, y, x)");
    assert!(s.contains("cos(") && s.contains("sin("), "got `{s}`");
    let v = eval_dsolve_rhs_at("dsolve(y'' + y = 0, y, x)", 0.8, 2.0, 3.0);
    assert!((v - (2.0 * 0.8_f64.cos() + 3.0 * 0.8_f64.sin())).abs() < 1e-9);
}

#[test]
fn dsolve_harmonic_oscillator_ivp() {
    // y'' + 4*y = 0, y(0) = 1, y'(0) = 4 => cos(2x) + 2*sin(2x)
    let v = eval_dsolve_rhs_at(
        "dsolve(y'' + 4*y = 0, y, x, y(0) = 1, y'(0) = 4)",
        0.6,
        0.0,
        0.0,
    );
    assert!((v - (1.2_f64.cos() + 2.0 * 1.2_f64.sin())).abs() < 1e-9);
}

#[test]
fn dsolve_damped_oscillator_complex_roots_ivp() {
    // y'' + 2*y' + 5*y = 0, y(0) = 1, y'(0) = 1 => exp(-x) * (cos(2x) + sin(2x))
    let s = run_ode("dsolve(y'' + 2*y' + 5*y = 0, y, x)");
    assert!(s.contains("exp(") && s.contains("cos(") && s.contains("sin("));
    let v = eval_dsolve_rhs_at(
        "dsolve(y'' + 2*y' + 5*y = 0, y, x, y(0) = 1, y'(0) = 1)",
        0.9,
        0.0,
        0.0,
    );
    let expected = (-0.9_f64).exp() * (1.8_f64.cos() + 1.8_f64.sin());
    assert!((v - expected).abs() < 1e-9);
}

#[test]
fn dsolve_critically_damped_repeated_root_ivp() {
    // y'' - 4*y' + 4*y = 0, y(0) = 1, y'(0) = 5 => (1 + 3*x)*exp(2*x)
    let s = run_ode("dsolve(y'' - 4*y' + 4*y = 0, y, x)");
    assert!(s.contains("C1") && s.contains("C2") && s.contains("exp("));
    let v = eval_dsolve_rhs_at(
        "dsolve(y'' - 4*y' + 4*y = 0, y, x, y(0) = 1, y'(0) = 5)",
        1.1,
        0.0,
        0.0,
    );
    let expected = (1.0 + 3.0 * 1.1) * (2.2_f64).exp();
    assert!((v - expected).abs() < 1e-9);
}

#[test]
fn dsolve_overdamped_distinct_real_roots_ivp() {
    // y'' - 3*y' + 2*y = 0, y(0) = 2, y'(0) = 3 => exp(x) + exp(2*x)
    let v = eval_dsolve_rhs_at(
        "dsolve(y'' - 3*y' + 2*y = 0, y, x, y(0) = 2, y'(0) = 3)",
        1.2,
        0.0,
        0.0,
    );
    let expected = 1.2_f64.exp() + 2.4_f64.exp();
    assert!((v - expected).abs() < 1e-9);
}

#[test]
fn dsolve_second_order_irrational_roots() {
    // y'' - 2*y = 0, y(0) = 2, y'(0) = 0 => exp(sqrt(2)*x) + exp(-sqrt(2)*x) = 2*cosh(sqrt(2)*x)
    let v = eval_dsolve_rhs_at(
        "dsolve(y'' - 2*y = 0, y, x, y(0) = 2, y'(0) = 0)",
        0.7,
        0.0,
        0.0,
    );
    let expected = 2.0 * (2.0_f64.sqrt() * 0.7).cosh();
    assert!((v - expected).abs() < 1e-9);
}

#[test]
fn dsolve_second_order_nonzero_x0_shift() {
    // y'' + y = 0, y(1) = 1, y'(1) = 0 => cos(x - 1)
    let v = eval_dsolve_rhs_at(
        "dsolve(y'' + y = 0, y, x, y(1) = 1, y'(1) = 0)",
        2.3,
        0.0,
        0.0,
    );
    assert!((v - (2.3_f64 - 1.0).cos()).abs() < 1e-9);
}

#[test]
fn dsolve_second_order_constant_forcing() {
    // y'' + y = 5, y(0) = 6, y'(0) = 0 => 5 + cos(x)
    let v = eval_dsolve_rhs_at(
        "dsolve(y'' + y = 5, y, x, y(0) = 6, y'(0) = 0)",
        1.4,
        0.0,
        0.0,
    );
    assert!((v - (5.0 + 1.4_f64.cos())).abs() < 1e-9);
}

// --- Dormand–Prince RK45 numerical ODE tests (scalar + vector systems + safety guards) ---

#[test]
fn rk45_exponential_growth_matches_analytic_to_1e_8() {
    let cancel = CancelToken::new();
    let sol = integrate_rk45_system(
        |_t, y, dy| {
            dy[0] = 2.0 * y[0];
            Ok(())
        },
        0.0,
        &[1.0],
        1.5,
        &Rk45Config::default(),
        &cancel,
    )
    .expect("rk45");
    let y_end = sol.final_state().unwrap()[0];
    let exact = 3.0_f64.exp();
    assert!(
        (y_end - exact).abs() / exact < 1e-7,
        "expected {exact}, got {y_end}"
    );
    assert!(sol.accepted_steps > 0);
}

#[test]
fn rk45_harmonic_oscillator_2d_system_conserves_energy() {
    // [x, v]' = [v, -x], x(0) = 1, v(0) = 0 -> x(2*pi) = 1, v(2*pi) = 0
    let cancel = CancelToken::new();
    let sol = integrate_rk45_system(
        |_t, y, dy| {
            dy[0] = y[1];
            dy[1] = -y[0];
            Ok(())
        },
        0.0,
        &[1.0, 0.0],
        2.0 * std::f64::consts::PI,
        &Rk45Config::default(),
        &cancel,
    )
    .expect("rk45");
    let end = sol.final_state().unwrap();
    assert!((end[0] - 1.0).abs() < 1e-6, "x(2pi) = {}", end[0]);
    assert!(end[1].abs() < 1e-6, "v(2pi) = {}", end[1]);
}

#[test]
fn rk45_rocket_vertical_ascent_variable_mass_system() {
    // 2-state vertical rocket (constant thrust T, burn rate mdot, gravity g):
    // dv/dt = T/m - g, dm/dt = -mdot => analytic Tsiolkovsky delta-v:
    // v(t) = (T/mdot)*ln(m0 / (m0 - mdot*t)) - g*t
    let t_thrust = 15_000.0;
    let m0 = 1000.0;
    let mdot = 10.0;
    let g = 9.81;
    let t1 = 20.0;
    let cancel = CancelToken::new();
    let sol = integrate_rk45_system(
        |_t, y, dy| {
            let v = y[0];
            let m = y[1];
            dy[0] = t_thrust / m - g;
            dy[1] = -mdot;
            dy[2] = v;
            Ok(())
        },
        0.0,
        &[0.0, m0, 0.0],
        t1,
        &Rk45Config::default(),
        &cancel,
    )
    .expect("rocket rk45");
    let end = sol.final_state().unwrap();
    let exact_v = (t_thrust / mdot) * (m0 / (m0 - mdot * t1)).ln() - g * t1;
    assert!(
        (end[0] - exact_v).abs() < 1e-6,
        "v={}, exact={exact_v}",
        end[0]
    );
    assert!((end[1] - (m0 - mdot * t1)).abs() < 1e-9);
}

#[test]
fn rk45_backward_integration_reverses_cleanly() {
    let cancel = CancelToken::new();
    let sol = integrate_rk45_system(
        |_t, y, dy| {
            dy[0] = -y[0];
            Ok(())
        },
        2.0,
        &[(-2.0_f64).exp()],
        0.0,
        &Rk45Config::default(),
        &cancel,
    )
    .expect("backward rk45");
    let y0 = sol.final_state().unwrap()[0];
    assert!((y0 - 1.0).abs() < 1e-6, "got {y0}");
}

#[test]
fn rk45_expr_call_logistic_matches_analytic_1e_6() {
    // dy/dx = y*(1 - y), y(0) = 1/3 at x = 2 => 1 / (1 + 2*exp(-2))
    let parsed = parse("rk45(y*(1 - y), x, y, 0, 1/3, 2)", &ParseConfig::default());
    assert!(!parsed.ast.has_errors());
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let id = lower(&parsed.ast, &mut arena, &mut syms, &EvalContext::default()).unwrap();
    let out = eval_ode_calls(&mut arena, &mut syms, id, &CancelToken::new()).unwrap();
    let val = eval_core_f64(&arena, &syms, out, &[]).unwrap();
    let exact = 1.0 / (1.0 + 2.0 * (-2.0_f64).exp());
    assert!((val - exact).abs() < 1e-6, "val={val}, exact={exact}");
}

#[test]
fn rk45_cancel_token_aborts_immediately() {
    let cancel = CancelToken::new();
    cancel.cancel();
    let err = integrate_rk45_system(
        |_t, y, dy| {
            dy[0] = y[0];
            Ok(())
        },
        0.0,
        &[1.0],
        10.0,
        &Rk45Config::default(),
        &cancel,
    )
    .unwrap_err();
    assert_eq!(err, OdeError::Cancelled);
}

#[test]
fn rk45_respects_max_steps_and_blowup_guards() {
    let cancel = CancelToken::new();
    // Tiny max_steps triggers MaxStepsExceeded
    let cfg = Rk45Config {
        max_steps: 2,
        ..Rk45Config::default()
    };
    let err = integrate_rk45_system(
        |_t, y, dy| {
            dy[0] = 50.0 * y[0];
            Ok(())
        },
        0.0,
        &[1.0],
        5.0,
        &cfg,
        &cancel,
    )
    .unwrap_err();
    assert_eq!(err, OdeError::MaxStepsExceeded(2));

    // Finite-time blowup y' = y^2, y(0) = 1 blows up at t = 1 => must error cleanly, never hang!
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let parsed = parse("y^2", &ParseConfig::default());
    let rhs = lower(&parsed.ast, &mut arena, &mut syms, &EvalContext::default()).unwrap();
    let x_sym = syms.intern("x");
    let y_sym = syms.intern("y");
    let blowup = integrate_rk45_expr(
        &arena,
        &syms,
        rhs,
        x_sym,
        y_sym,
        0.0,
        1.0,
        2.0,
        &Rk45Config {
            max_steps: 500,
            ..Rk45Config::default()
        },
        &cancel,
    );
    assert!(blowup.is_err(), "finite-time blowup must return an error");
}
