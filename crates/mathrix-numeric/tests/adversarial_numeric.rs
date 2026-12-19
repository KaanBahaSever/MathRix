use mathrix_ir::CancelToken;
use mathrix_num::Rational;
use mathrix_numeric::{
    ConstraintSense, LpStatus, NumericError, amortize, ilp_solve, interp_lagrange, irr,
    lp_solve_general, quad_gauss, root_bisect, root_newton, root_secant,
};
use proptest::prelude::*;

fn q(n: i64, d: i64) -> Rational {
    Rational::from_i64_pair(n, d).unwrap()
}

#[test]
fn adv_newton_and_secant_divergent_polynomial_never_claim_convergence() {
    let res_n0 = root_newton(|x| x * x + 1.0, |x| 2.0 * x, 1.0, 1e-10, 40);
    assert!(
        matches!(res_n0, Err(NumericError::Diverged(_)))
            || matches!(res_n0, Ok(ref r) if !r.converged),
        "x^2 + 1 has no real root, got {res_n0:?}"
    );

    let res_n1 = root_newton(|x| x * x + 1.0, |x| 2.0 * x, 0.7, 1e-10, 40);
    assert!(
        matches!(res_n1, Err(NumericError::Diverged(_)))
            || matches!(res_n1, Ok(ref r) if !r.converged),
        "x^2 + 1 starting at 0.7 must never converge, got {res_n1:?}"
    );

    let res_s = root_secant(|x| x * x + 1.0, 0.5, 1.5, 1e-10, 40);
    assert!(
        matches!(res_s, Err(NumericError::Diverged(_)))
            || matches!(res_s, Ok(ref r) if !r.converged),
        "secant on x^2 + 1 must never converge, got {res_s:?}"
    );
}

#[test]
fn adv_secant_exact_initial_endpoint_does_not_divide_by_zero() {
    let r0 = root_secant(|x| x * x - 4.0, 2.0, 3.0, 1e-12, 20).unwrap();
    assert!(r0.converged && (r0.root - 2.0).abs() < 1e-12);

    let r1 = root_secant(|x| x * x - 4.0, 3.0, 2.0, 1e-12, 20).unwrap();
    assert!(r1.converged && (r1.root - 2.0).abs() < 1e-12);
}

#[test]
fn adv_ilp_empty_integer_strip_infeasible() {
    let cancel = CancelToken::new();
    // 2x - 2y = 1 (encoded as 2x - 2y <= 1 and -2x + 2y <= -1) has NO integer solutions!
    let c = vec![q(1, 1), q(1, 1)];
    let a = vec![vec![q(2, 1), q(-2, 1)], vec![q(-2, 1), q(2, 1)]];
    let b = vec![q(1, 1), q(-1, 1)];
    let sol = ilp_solve(&c, &a, &b, &cancel).unwrap();
    assert_eq!(sol.status, LpStatus::Infeasible);
}

#[test]
fn adv_ilp_unbounded_feasible_vs_infeasible_cone() {
    let cancel = CancelToken::new();
    // x - y <= 0, x, y >= 0, max x + y -> genuinely unbounded with integer feasible point (0, 0)!
    let c = vec![q(1, 1), q(1, 1)];
    let a = vec![vec![q(1, 1), q(-1, 1)]];
    let b = vec![q(0, 1)];
    let sol = ilp_solve(&c, &a, &b, &cancel).unwrap();
    assert_eq!(sol.status, LpStatus::Unbounded);

    // 3x - 3y = 1 -> LP relaxation is unbounded along (1, 1) ray, but integer hull is EMPTY!
    let a_empty = vec![vec![q(3, 1), q(-3, 1)], vec![q(-3, 1), q(3, 1)]];
    let b_empty = vec![q(1, 1), q(-1, 1)];
    let sol_empty = ilp_solve(&c, &a_empty, &b_empty, &cancel).unwrap();
    assert_eq!(sol_empty.status, LpStatus::Infeasible);
}

#[test]
fn adv_lp_general_eq_constraint_strong_duality_exact() {
    // maximize x1 + 2*x2 s.t. x1 + x2 = 4, x1 <= 3, x >= 0.
    // Optimal x* = (0, 4), z* = 8, dual y_eq = 2, y_le = 0 -> b^T y = 4*2 + 3*0 = 8!
    let c = vec![q(1, 1), q(2, 1)];
    let a = vec![vec![q(1, 1), q(1, 1)], vec![q(1, 1), q(0, 1)]];
    let senses = vec![ConstraintSense::Eq, ConstraintSense::Le];
    let b = vec![q(4, 1), q(3, 1)];
    let sol = lp_solve_general(&c, &a, &senses, &b).unwrap();
    assert_eq!(sol.status, LpStatus::Optimal);
    let z = sol.objective.unwrap();
    assert_eq!(z, q(8, 1));
    let dual_obj = b
        .iter()
        .zip(sol.dual.iter())
        .fold(Rational::zero(), |acc, (bi, yi)| {
            acc + bi.clone() * yi.clone()
        });
    assert_eq!(dual_obj, z, "strong duality must hold for Eq rows");
}

#[test]
fn adv_amortize_extreme_periods_and_rejection() {
    let ok = amortize(100_000.0, 0.05, 1200).unwrap();
    assert!(ok.periodic_payment.is_finite() && ok.periodic_payment > 0.0);
    assert!(ok.total_paid.is_finite() && ok.total_interest.is_finite());

    assert!(amortize(1000.0, 0.05, 0).is_err());
    assert!(amortize(-1000.0, 0.05, 12).is_err());
    assert!(amortize(1000.0, -0.01, 12).is_err());
}

#[test]
fn adv_irr_high_return_and_negative_return_brackets() {
    // -100 + 10000 / (1 + r) = 0 => r = 99.0
    let high = irr(&[-100.0, 10_000.0]).unwrap();
    assert!((high - 99.0).abs() < 1e-6, "got {high}");

    // -100 + 10 / (1 + r) = 0 => r = -0.9
    let neg = irr(&[-100.0, 10.0]).unwrap();
    assert!((neg - (-0.9)).abs() < 1e-6, "got {neg}");
}

#[test]
fn adv_quad_gauss_invalid_order_rejected_and_exact_poly() {
    assert!(matches!(
        quad_gauss(|x| x, 0.0, 1.0, 0),
        Err(NumericError::Domain(_))
    ));
    assert!(matches!(
        quad_gauss(|x| x, 0.0, 1.0, 7),
        Err(NumericError::Domain(_))
    ));
    // 5-point Gauss-Legendre is exact up to degree 9: int_0^1 x^9 dx = 1/10.
    let res = quad_gauss(|x| x.powi(9), 0.0, 1.0, 5).unwrap();
    assert!((res.value - 0.1).abs() < 1e-13);
}

proptest! {
    #[test]
    fn prop_bisection_root_residual_small(shift in -50.0f64..50.0) {
        let f = |x: f64| (x - shift).powi(3) + (x - shift);
        let res = root_bisect(f, shift - 2.5, shift + 3.5, 1e-10, 100).unwrap();
        prop_assert!(res.converged);
        prop_assert!((res.root - shift).abs() < 1e-9);
        prop_assert!(f(res.root).abs() < 1e-8);
    }

    #[test]
    fn prop_lagrange_interpolation_passes_through_all_nodes(
        y0 in -10i64..=10,
        y1 in -10i64..=10,
        y2 in -10i64..=10,
        y3 in -10i64..=10,
    ) {
        let xs = [q(-2, 1), q(0, 1), q(1, 1), q(3, 1)];
        let ys = [q(y0, 1), q(y1, 1), q(y2, 1), q(y3, 1)];
        let coeffs = interp_lagrange(&xs, &ys).unwrap();
        for (xi, yi) in xs.iter().zip(ys.iter()) {
            // Horner evaluation in exact Q.
            let mut val = Rational::zero();
            for c in coeffs.iter().rev() {
                val = val * xi.clone() + c.clone();
            }
            prop_assert_eq!(val, yi.clone());
        }
    }
}
