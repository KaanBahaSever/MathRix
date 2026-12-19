#![forbid(unsafe_code)]

//! Probability, Statistics, Exact Rational Markov Chains & Queues, Convex Analysis, and
//! CFL-Checked 1D/2D PDE Solvers (`GPL-3.0-or-later`, `#![forbid(unsafe_code)]`).

mod convex;
mod descriptive;
mod distributions;
mod eval;
mod markov;
mod pde;

pub use convex::{ConvexVerdict, is_convex};
pub use descriptive::{LinRegResult, corr, cov, linreg, mean, median, quantile, stddev, variance};
pub use distributions::{
    binom_cdf, binom_pmf, chi2_cdf, chi2_test, erf_f64, exp_cdf, exp_pdf, ln_gamma, normal_cdf,
    normal_inv, normal_pdf, poisson_cdf, poisson_pmf, reg_incomplete_beta, reg_lower_gamma,
    student_t_cdf, t_test, z_test,
};
pub use eval::eval_stats_calls;
pub use markov::{
    AbsorbingMarkovResult, QueueMm1Result, QueueMmcResult, markov_absorbing, markov_stationary,
    queue_mm1, queue_mmc,
};
pub use pde::{Pde1DResult, PdeLaplace2DResult, pde_heat_1d, pde_laplace_2d, pde_wave_1d};

use mathrix_ir::Interrupted;
use thiserror::Error;

/// Errors raised by `mathrix-stats`.
#[derive(Debug, Error)]
pub enum StatsError {
    #[error("statistics/PDE domain error: {0}")]
    Domain(String),
    #[error("interrupted: {0}")]
    Interrupted(#[from] Interrupted),
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use mathrix_ir::{Arena, Budget, CancelToken, EvalContext, SymbolTable};
    use mathrix_linalg::Matrix;
    use mathrix_num::Rational;
    use mathrix_rules::RewriteCtx;
    use mathrix_steps::NoopSink;

    use super::*;

    #[test]
    fn descriptive_and_ols_regression() {
        let xs = [1.0, 2.0, 3.0, 4.0];
        let ys = [3.0, 5.0, 7.0, 9.0];
        assert!((mean(&xs).unwrap() - 2.5).abs() < 1e-12);
        assert!((median(&xs).unwrap() - 2.5).abs() < 1e-12);
        assert!((variance(&xs).unwrap() - 5.0 / 3.0).abs() < 1e-12);
        assert!((corr(&xs, &ys).unwrap() - 1.0).abs() < 1e-12);
        let lr = linreg(&xs, &ys).unwrap();
        assert!((lr.slope - 2.0).abs() < 1e-12);
        assert!((lr.intercept - 1.0).abs() < 1e-12);
        assert!((lr.r_squared - 1.0).abs() < 1e-12);
    }

    #[test]
    fn distributions_and_hypothesis_tests() {
        assert!((normal_cdf(0.0, 0.0, 1.0).unwrap() - 0.5).abs() < 1e-12);
        assert!((normal_cdf(1.959_963_984_540_054, 0.0, 1.0).unwrap() - 0.975).abs() < 1e-8);
        assert!((normal_inv(0.975, 0.0, 1.0).unwrap() - 1.959_963_984_540_054).abs() < 1e-8);
        assert!((binom_pmf(2, 4, 0.5).unwrap() - 0.375).abs() < 1e-12);
        assert!((binom_cdf(2, 4, 0.5).unwrap() - 11.0 / 16.0).abs() < 1e-12);
        assert!((poisson_pmf(0, 2.0).unwrap() - (-2.0_f64).exp()).abs() < 1e-12);
        assert!((exp_cdf(1.0, 1.0).unwrap() - (1.0 - (-1.0_f64).exp())).abs() < 1e-12);
        // chi2(df=2) is Exp(1/2): CDF(x, 2) = 1 - exp(-x/2)
        assert!((chi2_cdf(2.0, 2.0).unwrap() - (1.0 - (-1.0_f64).exp())).abs() < 1e-10);
        // Student-t(df=1) is Cauchy: CDF(1, 1) = 3/4
        assert!((student_t_cdf(1.0, 1.0).unwrap() - 0.75).abs() < 1e-10);

        let (z, pz) = z_test(105.0, 100.0, 15.0, 36.0).unwrap();
        assert!((z - 2.0).abs() < 1e-12);
        assert!((pz - 0.045_500_263_9).abs() < 1e-5);

        let (t, df, pt) = t_test(&[10.0, 12.0, 11.0, 13.0, 12.0], 10.0).unwrap();
        assert!((df - 4.0).abs() < 1e-12);
        assert!(t > 3.0 && pt < 0.05);

        let (c2, cdf, pc) = chi2_test(&[16.0, 18.0, 16.0], &[16.0, 16.0, 16.0]).unwrap();
        assert!((c2 - 0.25).abs() < 1e-12 && (cdf - 2.0).abs() < 1e-12 && pc > 0.8);
    }

    #[test]
    fn exact_rational_markov_and_queues() {
        // P = [[1/2, 1/2], [1/4, 3/4]] -> stationary pi = [1/3, 2/3] exact!
        let r = |n, d| Rational::from_i64_pair(n, d).unwrap();
        let p = Matrix::from_vec(2, 2, vec![r(1, 2), r(1, 2), r(1, 4), r(3, 4)]).unwrap();
        let pi = markov_stationary(&p).unwrap();
        assert_eq!(pi, vec![r(1, 3), r(2, 3)]);

        // Absorbing random walk on {0 (abs), 1 (trans), 2 (abs)} with 1 -> 0 (1/2), 1 -> 2 (1/2)
        let pa = Matrix::from_vec(
            3,
            3,
            vec![
                r(1, 1),
                r(0, 1),
                r(0, 1),
                r(1, 2),
                r(0, 1),
                r(1, 2),
                r(0, 1),
                r(0, 1),
                r(1, 1),
            ],
        )
        .unwrap();
        let abs_res = markov_absorbing(&pa).unwrap();
        assert_eq!(abs_res.fundamental_n.get(0, 0), &r(1, 1));
        assert_eq!(abs_res.absorption_b.get(0, 0), &r(1, 2));
        assert_eq!(abs_res.absorption_b.get(0, 1), &r(1, 2));

        // M/M/1: lambda=3, mu=5 -> rho=3/5, L=3/2, Lq=9/10, W=1/2, Wq=3/10
        let mm1 = queue_mm1(&r(3, 1), &r(5, 1)).unwrap();
        assert_eq!(mm1.rho, r(3, 5));
        assert_eq!(mm1.l, r(3, 2));
        assert_eq!(mm1.lq, r(9, 10));
        assert_eq!(mm1.w, r(1, 2));
        assert_eq!(mm1.wq, r(3, 10));

        // M/M/2: lambda=4, mu=3, c=2 -> rho=2/3
        let mm2 = queue_mmc(&r(4, 1), &r(3, 1), 2).unwrap();
        assert_eq!(mm2.rho, r(2, 3));
        assert!(mm2.p0.is_positive() && mm2.p_wait < Rational::one());
    }

    #[test]
    fn convex_analysis_1d_and_nd_with_counterexamples() {
        let mut arena = Arena::default();
        let mut syms = SymbolTable::new();
        let x = syms.intern("x");
        let y = syms.intern("y");
        let xe = arena.sym(x).unwrap();
        let ye = arena.sym(y).unwrap();
        let two = arena.int(2i64).unwrap();
        let three = arena.int(3i64).unwrap();
        let four = arena.int(4i64).unwrap();

        let x4 = arena.pow(xe, four).unwrap();
        let x2 = arena.pow(xe, two).unwrap();
        let y2 = arena.pow(ye, two).unwrap();
        let convex_1d = arena.add(vec![x4, x2]).unwrap();
        let nonconvex_1d = arena.pow(xe, three).unwrap();
        let convex_2d = arena.add(vec![x2, y2]).unwrap();
        let saddle_2d = arena.sub(x2, y2).unwrap();

        let ctx = EvalContext::default();
        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = NoopSink;
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);

        assert!(matches!(
            is_convex(&mut rcx, convex_1d, &[x]).unwrap(),
            ConvexVerdict::Convex { .. }
        ));
        assert!(matches!(
            is_convex(&mut rcx, nonconvex_1d, &[x]).unwrap(),
            ConvexVerdict::NonConvex { .. }
        ));
        assert!(matches!(
            is_convex(&mut rcx, convex_2d, &[x, y]).unwrap(),
            ConvexVerdict::Convex { .. }
        ));
        assert!(matches!(
            is_convex(&mut rcx, saddle_2d, &[x, y]).unwrap(),
            ConvexVerdict::NonConvex { .. }
        ));
    }

    #[test]
    fn pde_solvers_check_cfl_and_match_analytic_solutions() {
        // 1D Heat: u(x,0) = sin(pi*x) on [0,1] decays as exp(-alpha*pi^2*t).
        let heat = pde_heat_1d(0.1, 1.0, 20, 0.005, 20, |x| (PI * x).sin()).unwrap();
        let exact_mid = (-0.1 * PI * PI * 0.1).exp();
        assert!((heat.midpoint_value - exact_mid).abs() < 0.01);

        // Violating CFL r > 0.5 must be rejected!
        assert!(pde_heat_1d(1.0, 1.0, 20, 0.01, 5, |x| (PI * x).sin()).is_err());

        // 1D Wave: u(x,0) = sin(pi*x), c=1 -> u(0.5, 1.0) = -1.0 (half period!)
        let wave = pde_wave_1d(1.0, 1.0, 20, 0.05, 20, |x| (PI * x).sin()).unwrap();
        assert!((wave.midpoint_value + 1.0).abs() < 0.02);
        // Violating CFL C > 1 must be rejected!
        assert!(pde_wave_1d(2.0, 1.0, 20, 0.05, 5, |x| (PI * x).sin()).is_err());

        // 2D Laplace on square with top=100, other 3 sides=0 -> exact center value = 25.0 by symmetry!
        let lap = pde_laplace_2d(10, 10, 100.0, 0.0, 0.0, 0.0, 5000).unwrap();
        assert!((lap.center_value - 25.0).abs() < 1e-6);
    }

    #[test]
    fn adversarial_is_convex_tiny_negative_hessian_and_shifted_cubic() {
        let mut arena = Arena::default();
        let mut syms = SymbolTable::new();
        let x = syms.intern("x");
        let y = syms.intern("y");
        let xe = arena.sym(x).unwrap();
        let ye = arena.sym(y).unwrap();
        let two = arena.int(2i64).unwrap();
        let three = arena.int(3i64).unwrap();
        let x2 = arena.pow(xe, two).unwrap();
        let y2 = arena.pow(ye, two).unwrap();
        let eps = arena
            .rat(Rational::from_i64_pair(-1, 1_000_000_000_000).unwrap())
            .unwrap();
        let tiny_neg_y2 = arena.mul(vec![eps, y2]).unwrap();
        let tiny_neg_x2 = arena.mul(vec![eps, x2]).unwrap();

        // `x^2 - 10^-12 * y^2` MUST be NonConvex (zero epsilon cheat!).
        let almost_psd = arena.add(vec![x2, tiny_neg_y2]).unwrap();
        // `-10^-12 * x^2 - 10^-12 * y^2` MUST be NonConvex!
        let tiny_concave = arena.add(vec![tiny_neg_x2, tiny_neg_y2]).unwrap();
        // `(x + 100)^3` MUST be NonConvex with concrete witness (even though inflection is at -100)!
        let hundred = arena.int(100i64).unwrap();
        let x_plus_100 = arena.add(vec![xe, hundred]).unwrap();
        let shifted_cubic = arena.pow(x_plus_100, three).unwrap();
        // `(x - y)^2` is exact PSD (degenerate eigenvalue 0) -> MUST be Convex!
        let x_minus_y = arena.sub(xe, ye).unwrap();
        let psd_sq = arena.pow(x_minus_y, two).unwrap();

        let ctx = EvalContext::default();
        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = NoopSink;
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);

        assert!(matches!(
            is_convex(&mut rcx, almost_psd, &[x, y]).unwrap(),
            ConvexVerdict::NonConvex { .. }
        ));
        assert!(matches!(
            is_convex(&mut rcx, tiny_concave, &[x, y]).unwrap(),
            ConvexVerdict::NonConvex { .. }
        ));
        assert!(matches!(
            is_convex(&mut rcx, shifted_cubic, &[x]).unwrap(),
            ConvexVerdict::NonConvex { .. }
        ));
        assert!(matches!(
            is_convex(&mut rcx, psd_sq, &[x, y]).unwrap(),
            ConvexVerdict::Convex { .. }
        ));
    }

    #[test]
    fn adversarial_constant_ulp_chi2_large_df_ztest_pde_cfl_and_tiny_pdf() {
        // Constant float `[0.1, 0.1, 0.1]` MUST have exact variance 0.0 and error in corr/linreg/t_test!
        let c = [0.1_f64, 0.1, 0.1];
        assert_eq!(variance(&c).unwrap(), 0.0);
        assert_eq!(stddev(&c).unwrap(), 0.0);
        assert!(corr(&c, &[1.0, 2.0, 3.0]).is_err());
        assert!(linreg(&c, &[1.0, 2.0, 3.0]).is_err());
        assert!(t_test(&c, 0.1).is_err());

        // Large-df chi2_cdf(199998, 200000) MUST be ≈ 0.499 (NOT prematurely truncated at 0.15)!
        let c2 = chi2_cdf(199_998.0, 200_000.0).unwrap();
        assert!(
            (c2 - 0.498_99).abs() < 0.005,
            "expected chi2_cdf(199998, 200000) ≈ 0.499, got {c2}"
        );

        // z_test MUST reject infinite sigma or infinite n!
        assert!(z_test(105.0, 100.0, f64::INFINITY, 36.0).is_err());
        assert!(z_test(105.0, 100.0, 15.0, f64::INFINITY).is_err());

        // PDE NaN/Inf CFL bypass guard: `alpha = 1e300, dt = 1e100` overflows `r = alpha*dt/dx^2` -> MUST error!
        assert!(pde_heat_1d(1e300, 1.0, 10, 1e100, 1, |_| 1.0).is_err());
        assert!(pde_heat_1d(1e-300, 1e-300, 10, 1e-300, 1, |_| 1.0).is_err());
        assert!(pde_wave_1d(1e300, 1.0, 10, 1e100, 1, |_| 1.0).is_err());

        // Small non-zero `normal_pdf(10, 0, 1)` MUST NOT round to exact 0 in CoreIR!
        let mut arena = Arena::default();
        let syms = SymbolTable::new();
        let ten = arena.int(10i64).unwrap();
        let zero = arena.int(0i64).unwrap();
        let one = arena.int(1i64).unwrap();
        let call = arena
            .apply_builtin(mathrix_ir::BuiltinFn::NormalPdf, vec![ten, zero, one])
            .unwrap();
        let ctx = EvalContext::default();
        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = NoopSink;
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        let out = eval_stats_calls(&mut rcx, call).unwrap();
        assert!(
            matches!(rcx.arena.get(out), mathrix_ir::Node::Rational(r) if r.is_positive()),
            "normal_pdf(10, 0, 1) must remain strictly positive, got {:?}",
            rcx.arena.get(out)
        );
    }

    proptest::proptest! {
        #[test]
        fn prop_normal_cdf_inv_roundtrip(p in 1e-6f64..0.999_999, mu in -100.0f64..100.0, sigma in 0.1f64..50.0) {
            let x = normal_inv(p, mu, sigma).unwrap();
            let p2 = normal_cdf(x, mu, sigma).unwrap();
            proptest::prop_assert!((p2 - p).abs() < 1e-7);
        }

        #[test]
        fn prop_constant_dataset_exact_zero_variance(v in -1e6f64..1e6, len in 2usize..=20) {
            let data = vec![v; len];
            proptest::prop_assert_eq!(variance(&data).unwrap().to_bits(), 0.0_f64.to_bits());
            proptest::prop_assert_eq!(stddev(&data).unwrap().to_bits(), 0.0_f64.to_bits());
        }

        #[test]
        fn prop_quadratic_form_convexity_exact(a in -10i64..=10, b in -10i64..=10, c in -10i64..=10) {
            // f(x, y) = a*x^2 + 2*b*x*y + c*y^2  ==>  H = [[2a, 2b], [2b, 2c]]
            // PSD iff a >= 0 && c >= 0 && a*c - b*b >= 0!
            let mut arena = Arena::default();
            let mut syms = SymbolTable::new();
            let xs = syms.intern("x");
            let ys = syms.intern("y");
            let x = arena.sym(xs).unwrap();
            let y = arena.sym(ys).unwrap();
            let two = arena.int(2i64).unwrap();
            let x2 = arena.pow(x, two).unwrap();
            let y2 = arena.pow(y, two).unwrap();
            let a_id = arena.int(a).unwrap();
            let b2_id = arena.int(2 * b).unwrap();
            let c_id = arena.int(c).unwrap();
            let ax2 = arena.mul(vec![a_id, x2]).unwrap();
            let bxy = arena.mul(vec![b2_id, x, y]).unwrap();
            let cy2 = arena.mul(vec![c_id, y2]).unwrap();
            let f = arena.add(vec![ax2, bxy, cy2]).unwrap();

            let ctx = EvalContext::default();
            let budget = Budget::default();
            let cancel = CancelToken::new();
            let mut sink = NoopSink;
            let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
            let verdict = is_convex(&mut rcx, f, &[xs, ys]).unwrap();
            let is_psd = a >= 0 && c >= 0 && (a * c - b * b) >= 0;
            if is_psd {
                proptest::prop_assert!(matches!(verdict, ConvexVerdict::Convex { .. }), "expected Convex for ({a},{b},{c}), got {verdict:?}");
            } else {
                proptest::prop_assert!(matches!(verdict, ConvexVerdict::NonConvex { .. }), "expected NonConvex for ({a},{b},{c}), got {verdict:?}");
            }
        }
    }
}
