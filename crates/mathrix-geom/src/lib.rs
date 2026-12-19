#![forbid(unsafe_code)]

//! Reusable pure-Rust 2D/3D geometric constraint solver and exact triangle solver (`MIT OR Apache-2.0`).
//!
//! Designed as MathRix's **14th permissive infrastructure crate** with zero GPL dependencies:
//! - [`ConstraintSystem`] solves 2D/3D distance, angle, perpendicularity, parallelism, collinearity,
//!   point-on-circle, circle-line tangency, and circle-circle tangency systems via analytic-Jacobian
//!   Levenberg–Marquardt (`||r||_2 < 1e-10`).
//! - [`solve_triangle`] handles `SSS`, `SAS`, `ASA`, `AAS`, and the ambiguous two-solution `SSA`
//!   case with area, perimeter, inradius, and circumradius.

mod constraints;
mod eval;
mod triangle;

pub use constraints::{Constraint, ConstraintSystem, LmOptions, LmSolution, Point2, Point3};
pub use eval::eval_geom_calls;
pub use triangle::{TriangleKind, TriangleSolution, solve_triangle};

use mathrix_ir::Interrupted;
use thiserror::Error;

/// Errors raised by `mathrix-geom`.
#[derive(Debug, Error)]
pub enum GeomError {
    #[error("invalid geometric constraint: {0}")]
    InvalidConstraint(String),
    #[error("invalid triangle: {0}")]
    InvalidTriangle(String),
    #[error("interrupted: {0}")]
    Interrupted(#[from] Interrupted),
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;

    #[test]
    fn triangle_sss_sas_asa_aas_and_ambiguous_ssa() {
        // 3-4-5 right triangle
        let sss = solve_triangle(TriangleKind::Sss, 3.0, 4.0, 5.0, false).unwrap();
        assert_eq!(sss.len(), 1);
        assert!((sss[0].area - 6.0).abs() < 1e-12);
        assert!((sss[0].perimeter - 12.0).abs() < 1e-12);
        assert!((sss[0].inradius - 1.0).abs() < 1e-12);
        assert!((sss[0].circumradius - 2.5).abs() < 1e-12);
        assert!((sss[0].angle_c - PI / 2.0).abs() < 1e-12);

        // SAS: a=3, C=pi/2, b=4 -> c=5
        let sas = solve_triangle(TriangleKind::Sas, 3.0, PI / 2.0, 4.0, false).unwrap();
        assert!((sas[0].c - 5.0).abs() < 1e-12);

        // ASA: A=60°, c=10, B=60° -> equilateral side 10
        let asa = solve_triangle(TriangleKind::Asa, 60.0, 10.0, 60.0, true).unwrap();
        assert!((asa[0].a - 10.0).abs() < 1e-12);
        assert!((asa[0].b - 10.0).abs() < 1e-12);

        // AAS: A=30°, B=60°, a=5 -> b=5*sqrt(3), c=10
        let aas = solve_triangle(TriangleKind::Aas, 30.0, 60.0, 5.0, true).unwrap();
        assert!((aas[0].c - 10.0).abs() < 1e-12);

        // SSA ambiguous 2-solution case: a=7, b=10, A=30° (b*sin(30°) = 5 < 7 < 10)
        let ssa2 = solve_triangle(TriangleKind::Ssa, 7.0, 10.0, 30.0, true).unwrap();
        assert_eq!(ssa2.len(), 2, "expected 2 distinct SSA triangles");
        assert!((ssa2[0].angle_b + ssa2[1].angle_b - PI).abs() < 1e-12);
        assert!((ssa2[0].c - ssa2[1].c).abs() > 1.0);

        // SSA impossible case: a=3, b=10, A=30° (3 < 5)
        assert!(solve_triangle(TriangleKind::Ssa, 3.0, 10.0, 30.0, true).is_err());

        // Invalid triangle inequality
        assert!(solve_triangle(TriangleKind::Sss, 1.0, 2.0, 10.0, false).is_err());
    }

    #[test]
    fn lm_solves_triangle_rectangle_and_tangent_circle_below_1e_10() {
        // 1. 3-4-5 triangle via distance constraints
        let mut sys = ConstraintSystem::new_2d(&[
            Point2::new(0.0, 0.0),
            Point2::new(3.0, 0.0),
            Point2::new(0.5, 3.2),
        ]);
        sys.add_constraint(Constraint::Fixed2 {
            p: 0,
            x: 0.0,
            y: 0.0,
        })
        .unwrap();
        sys.add_constraint(Constraint::Fixed2 {
            p: 1,
            x: 3.0,
            y: 0.0,
        })
        .unwrap();
        sys.add_constraint(Constraint::Distance2 {
            a: 0,
            b: 2,
            dist: 4.0,
        })
        .unwrap();
        sys.add_constraint(Constraint::Distance2 {
            a: 1,
            b: 2,
            dist: 5.0,
        })
        .unwrap();

        let sol = sys.solve_lm(LmOptions::default()).unwrap();
        assert!(sol.converged);
        assert!(sol.residual_norm < 1e-10);
        let pts = sol.points2();
        assert!((pts[2].x - 0.0).abs() < 1e-10);
        assert!((pts[2].y - 4.0).abs() < 1e-10);

        // 2. Circle tangent to line y=0 and external-tangent to unit circle at (0, 1)
        // Center c2 starts near (2.2, 1.2) with radius 1 -> exact center is (2, 1)!
        let mut tang = ConstraintSystem::new_2d(&[
            Point2::new(0.0, 0.0),
            Point2::new(5.0, 0.0),
            Point2::new(0.0, 1.0),
            Point2::new(2.3, 1.4),
        ]);
        tang.add_constraint(Constraint::Fixed2 {
            p: 0,
            x: 0.0,
            y: 0.0,
        })
        .unwrap();
        tang.add_constraint(Constraint::Fixed2 {
            p: 1,
            x: 5.0,
            y: 0.0,
        })
        .unwrap();
        tang.add_constraint(Constraint::Fixed2 {
            p: 2,
            x: 0.0,
            y: 1.0,
        })
        .unwrap();
        tang.add_constraint(Constraint::CircleTangentLine2 {
            center: 3,
            radius: 1.0,
            a: 0,
            b: 1,
        })
        .unwrap();
        tang.add_constraint(Constraint::CircleTangentCircle2 {
            c1: 2,
            r1: 1.0,
            c2: 3,
            r2: 1.0,
            external: true,
        })
        .unwrap();
        let tsol = tang.solve_lm(LmOptions::default()).unwrap();
        assert!(tsol.converged);
        assert!(tsol.residual_norm < 1e-10);
        let tpts = tsol.points2();
        assert!((tpts[3].x - 2.0).abs() < 1e-10);
        assert!((tpts[3].y - 1.0).abs() < 1e-10);
    }

    #[test]
    fn lm_solves_3d_regular_tetrahedron_and_matches_finite_difference_jacobian() {
        let mut sys = ConstraintSystem::new_3d(&[
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.5, 0.866_025_403_784_438_6, 0.0),
            Point3::new(0.4, 0.3, 0.7),
        ]);
        sys.add_constraint(Constraint::Fixed3 {
            p: 0,
            x: 0.0,
            y: 0.0,
            z: 0.0,
        })
        .unwrap();
        sys.add_constraint(Constraint::Fixed3 {
            p: 1,
            x: 1.0,
            y: 0.0,
            z: 0.0,
        })
        .unwrap();
        sys.add_constraint(Constraint::Fixed3 {
            p: 2,
            x: 0.5,
            y: 3.0_f64.sqrt() / 2.0,
            z: 0.0,
        })
        .unwrap();
        for base in 0..3 {
            sys.add_constraint(Constraint::Distance3 {
                a: base,
                b: 3,
                dist: 1.0,
            })
            .unwrap();
        }
        let sol = sys.solve_lm(LmOptions::default()).unwrap();
        assert!(sol.converged);
        assert!(sol.residual_norm < 1e-10);
        let p3 = sol.points3()[3];
        let expected_z = (2.0_f64 / 3.0_f64).sqrt();
        assert!((p3.z - expected_z).abs() < 1e-10);

        // Verify analytic Jacobian against central finite differences on 2D Angle + Parallel + Perp + CircleTangentLine.
        let mut jsys = ConstraintSystem::new_2d(&[
            Point2::new(0.2, 0.1),
            Point2::new(1.3, 0.4),
            Point2::new(0.7, 1.8),
            Point2::new(2.1, 1.2),
        ]);
        jsys.add_constraint(Constraint::Angle2 {
            a: 0,
            b: 1,
            c: 2,
            rad: 1.1,
        })
        .unwrap();
        jsys.add_constraint(Constraint::Perpendicular2 {
            a: 0,
            b: 1,
            c: 2,
            d: 3,
        })
        .unwrap();
        jsys.add_constraint(Constraint::Parallel2 {
            a: 0,
            b: 2,
            c: 1,
            d: 3,
        })
        .unwrap();
        jsys.add_constraint(Constraint::CircleTangentLine2 {
            center: 2,
            radius: 0.8,
            a: 0,
            b: 1,
        })
        .unwrap();
        let x0 = vec![0.2, 0.1, 1.3, 0.4, 0.7, 1.8, 2.1, 1.2];
        let (r0, j_analytic) = jsys.eval_residuals_and_jacobian(&x0);
        let eps = 1e-6;
        for col in 0..x0.len() {
            let mut xp = x0.clone();
            let mut xm = x0.clone();
            xp[col] += eps;
            xm[col] -= eps;
            let (rp, _) = jsys.eval_residuals_and_jacobian(&xp);
            let (rm, _) = jsys.eval_residuals_and_jacobian(&xm);
            for row in 0..r0.len() {
                let fd = (rp[row] - rm[row]) / (2.0 * eps);
                let an = j_analytic[row * x0.len() + col];
                assert!(
                    (fd - an).abs() < 1e-6,
                    "Jacobian mismatch at ({row}, {col}): analytic={an}, fd={fd}"
                );
            }
        }
    }

    #[test]
    fn adversarial_angle2_coincident_extreme_triangles_and_coincident_lm_start() {
        // 1. Coincident points with `Angle2(rad = pi/2)` MUST NOT produce 0 residual!
        let mut deg_sys = ConstraintSystem::new_2d(&[
            Point2::new(0.0, 0.0),
            Point2::new(0.0, 0.0),
            Point2::new(0.0, 0.0),
        ]);
        deg_sys
            .add_constraint(Constraint::Angle2 {
                a: 0,
                b: 1,
                c: 2,
                rad: PI / 2.0,
            })
            .unwrap();
        let (r_deg, _) = deg_sys.eval_residuals_and_jacobian(&[0.0; 6]);
        assert!(
            r_deg[0].abs() >= 1.0,
            "coincident Angle2(pi/2) must return non-zero penalty residual, got {}",
            r_deg[0]
        );

        // 2. Micro-scale (`1e-8`) AND astronomical-scale (`1e100`) triangles MUST succeed with exact ratios!
        let tiny = solve_triangle(TriangleKind::Sss, 1e-8, 1e-8, 1e-8, false).unwrap();
        assert!((tiny[0].angle_a - PI / 3.0).abs() < 1e-12);
        assert!(tiny[0].area > 0.0 && tiny[0].area.is_finite());
        assert!((tiny[0].inradius / 1e-8 - (3.0_f64.sqrt() / 6.0)).abs() < 1e-10);

        let huge = solve_triangle(TriangleKind::Sss, 1e100, 1e100, 1e100, false).unwrap();
        assert!((huge[0].angle_a - PI / 3.0).abs() < 1e-12);
        assert!(huge[0].area.is_finite() && huge[0].circumradius.is_finite());

        // Overflow beyond f64 area (`1e200`) MUST cleanly return Err (never NaN/Inf silently turned to 0)!
        assert!(solve_triangle(TriangleKind::Sss, 1e200, 1e200, 1e200, false).is_err());

        // 3. Coincident LM start `[[0,0],[0,0]]` with `fixed(0,0,0)` + `dist(0,1,5)` MUST converge!
        let mut coinc = ConstraintSystem::new_2d(&[Point2::new(0.0, 0.0), Point2::new(0.0, 0.0)]);
        coinc
            .add_constraint(Constraint::Fixed2 {
                p: 0,
                x: 0.0,
                y: 0.0,
            })
            .unwrap();
        coinc
            .add_constraint(Constraint::Distance2 {
                a: 0,
                b: 1,
                dist: 5.0,
            })
            .unwrap();
        let sol = coinc.solve_lm(LmOptions::default()).unwrap();
        assert!(sol.converged && sol.residual_norm < 1e-10);
        let pts = sol.points2();
        let d = (pts[1].x - pts[0].x).hypot(pts[1].y - pts[0].y);
        assert!((d - 5.0).abs() < 1e-10);
    }

    proptest::proptest! {
        #[test]
        fn prop_equilateral_triangle_scale_invariance(exp in -80i32..=80) {
            let side = 10.0_f64.powi(exp);
            let sols = solve_triangle(TriangleKind::Sss, side, side, side, false).unwrap();
            let t = sols[0];
            proptest::prop_assert!((t.angle_a - PI / 3.0).abs() < 1e-10);
            proptest::prop_assert!((t.angle_b - PI / 3.0).abs() < 1e-10);
            proptest::prop_assert!((t.angle_c - PI / 3.0).abs() < 1e-10);
            proptest::prop_assert!((t.perimeter / side - 3.0).abs() < 1e-10);
            proptest::prop_assert!(t.area.is_finite() && t.inradius.is_finite() && t.circumradius.is_finite());
        }
    }
}
