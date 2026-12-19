use mathrix_ir::{Arena, Budget, CancelToken, EvalContext, SymbolTable};
use mathrix_num::Rational;
use mathrix_rules::RewriteCtx;
use mathrix_stats::{
    ConvexVerdict, binom_pmf, chi2_cdf, cov, eval_stats_calls, is_convex, linreg, pde_heat_1d,
    pde_wave_1d, variance, z_test,
};
use mathrix_steps::NoopSink;
use proptest::prelude::*;

#[test]
fn adv_convex_exact_rational_psd_zero_epsilon_trap() {
    // f(x, y) = 1/2 * x^2 + x*y + 1/2 * (1 - 1/10^15) * y^2
    // Hessian = [[1, 1], [1, 1 - 1/10^15]] has det = -1/10^15 < 0 -> strictly NON-CONVEX!
    let mut arena = Arena::default();
    let mut syms = SymbolTable::new();
    let x = syms.intern("x");
    let y = syms.intern("y");
    let ex = arena.sym(x).unwrap();
    let ey = arena.sym(y).unwrap();
    let two = arena.int(2i64).unwrap();
    let half = arena.rat(Rational::from_i64_pair(1, 2).unwrap()).unwrap();
    let near_half = arena
        .rat(Rational::from_i64_pair(999_999_999_999_999, 2_000_000_000_000_000).unwrap())
        .unwrap();
    let x2 = arena.pow(ex, two).unwrap();
    let y2 = arena.pow(ey, two).unwrap();
    let t1 = arena.mul(vec![half, x2]).unwrap();
    let t2 = arena.mul(vec![ex, ey]).unwrap();
    let t3 = arena.mul(vec![near_half, y2]).unwrap();
    let expr = arena.add(vec![t1, t2, t3]).unwrap();

    let cancel = CancelToken::new();
    let eval_ctx = EvalContext::default();
    let budget = Budget::default();
    let mut sink = NoopSink;
    let mut rcx = RewriteCtx::new(&mut arena, &syms, &eval_ctx, &budget, &cancel, &mut sink);
    let verdict = is_convex(&mut rcx, expr, &[x, y]).unwrap();
    assert!(
        matches!(verdict, ConvexVerdict::NonConvex { .. }),
        "nearly-singular negative determinant Hessian must be NonConvex, got {verdict:?}"
    );
}

#[test]
fn adv_convex_odd_degree_shifted_polynomial_witness() {
    let mut arena = Arena::default();
    let mut syms = SymbolTable::new();
    let x = syms.intern("x");
    let ex = arena.sym(x).unwrap();
    let hundred = arena.int(100i64).unwrap();
    let three = arena.int(3i64).unwrap();
    let sum = arena.add(vec![ex, hundred]).unwrap();
    let expr = arena.pow(sum, three).unwrap();

    let cancel = CancelToken::new();
    let eval_ctx = EvalContext::default();
    let budget = Budget::default();
    let mut sink = NoopSink;
    let mut rcx = RewriteCtx::new(&mut arena, &syms, &eval_ctx, &budget, &cancel, &mut sink);
    let verdict = is_convex(&mut rcx, expr, &[x]).unwrap();
    assert!(
        matches!(verdict, ConvexVerdict::NonConvex { .. }),
        "(x + 100)^3 must be NonConvex with concrete witness, got {verdict:?}"
    );
}

#[test]
fn adv_constant_vector_ulp_trap_variance_cov_linreg() {
    let v = [0.1_f64; 5];
    assert_eq!(variance(&v).unwrap(), 0.0);
    assert_eq!(cov(&v, &[1.0, 2.0, 3.0, 4.0, 5.0]).unwrap(), 0.0);
    assert!(linreg(&v, &[1.0, 2.0, 3.0, 4.0, 5.0]).is_err());

    let big = [1e12 + 0.1; 6];
    assert_eq!(variance(&big).unwrap(), 0.0);
}

#[test]
fn adv_chi2_cdf_extreme_dof_200k_converges() {
    let p = chi2_cdf(199_998.0, 200_000.0).unwrap();
    assert!(
        p.is_finite() && (0.49..=0.51).contains(&p),
        "chi2_cdf(199998, 200000) should be near 0.5, got {p}"
    );

    let p_huge = chi2_cdf(2_000_000.0, 2_000_000.0).unwrap();
    assert!(
        p_huge.is_finite() && (0.49..=0.51).contains(&p_huge),
        "Wilson-Hilferty fallback for dof=2e6 should be near 0.5, got {p_huge}"
    );
}

#[test]
fn adv_pde_heat_and_wave_nan_inf_cfl_never_bypass() {
    assert!(pde_heat_1d(f64::NAN, 1.0, 10, 0.001, 5, |x| x).is_err());
    assert!(pde_heat_1d(1.0, 1.0, 10, f64::NAN, 5, |x| x).is_err());
    assert!(pde_heat_1d(f64::INFINITY, 1.0, 10, 0.001, 5, |x| x).is_err());

    assert!(pde_wave_1d(f64::NAN, 1.0, 10, 0.01, 5, |x| x).is_err());
    assert!(pde_wave_1d(1.0, 1.0, 10, f64::INFINITY, 5, |x| x).is_err());
}

#[test]
fn adv_z_test_non_finite_sigma_or_n_rejected() {
    assert!(z_test(10.0, 9.0, f64::NAN, 25.0).is_err());
    assert!(z_test(10.0, 9.0, f64::INFINITY, 25.0).is_err());
    assert!(z_test(10.0, 9.0, 2.0, f64::INFINITY).is_err());
    assert!(z_test(10.0, 9.0, 2.0, f64::NAN).is_err());
}

#[test]
fn adv_tiny_normal_pdf_survives_coreir_eval() {
    let mut arena = Arena::default();
    let syms = SymbolTable::new();
    let ten = arena.int(10i64).unwrap();
    let zero = arena.int(0i64).unwrap();
    let one = arena.int(1i64).unwrap();
    let call = arena
        .apply_builtin(mathrix_ir::BuiltinFn::NormalPdf, vec![ten, zero, one])
        .unwrap();

    let cancel = CancelToken::new();
    let eval_ctx = EvalContext::default();
    let budget = Budget::default();
    let mut sink = NoopSink;
    let mut rcx = RewriteCtx::new(&mut arena, &syms, &eval_ctx, &budget, &cancel, &mut sink);
    let out = eval_stats_calls(&mut rcx, call).unwrap();
    match rcx.arena.get(out) {
        mathrix_ir::Node::Rational(r) => {
            assert!(
                r.is_positive(),
                "normal_pdf(10, 0, 1) must stay strictly positive rational, got {r}"
            );
        }
        other => panic!("expected tiny positive Rational for normal_pdf(10, 0, 1), got {other:?}"),
    }
}

proptest! {
    #[test]
    fn prop_variance_shift_invariance(
        xs in prop::collection::vec(-100.0f64..100.0, 3..=20),
        shift in -500.0f64..500.0,
    ) {
        let v1 = variance(&xs).unwrap();
        let shifted: Vec<f64> = xs.iter().map(|x| x + shift).collect();
        let v2 = variance(&shifted).unwrap();
        prop_assert!((v1 - v2).abs() <= 1e-7 * (1.0 + v1.abs()));
    }

    #[test]
    fn prop_chi2_cdf_monotone_in_x(
        dof in 1u32..=40,
        x1 in 0.1f64..60.0,
        dx in 0.1f64..20.0,
    ) {
        let p1 = chi2_cdf(x1, f64::from(dof)).unwrap();
        let p2 = chi2_cdf(x1 + dx, f64::from(dof)).unwrap();
        prop_assert!((0.0..=1.0).contains(&p1));
        prop_assert!((0.0..=1.0).contains(&p2));
        prop_assert!(p2 + 1e-12 >= p1);
    }

    #[test]
    fn prop_binomial_pmf_sums_to_one(
        n in 1u64..=20,
        p_pct in 5u32..=95,
    ) {
        let p = f64::from(p_pct) / 100.0;
        let sum: f64 = (0..=n).map(|k| binom_pmf(k, n, p).unwrap()).sum();
        prop_assert!((sum - 1.0).abs() < 1e-10, "sum={sum}");
    }
}
