#![forbid(unsafe_code)]

//! Differential geometry, analytic geometry, and complex residue engines for MathRix
//! (`GPL-3.0-or-later`).
//!
//! - [`compute_frenet`] (`frenet([x(t), y(t), z(t)], t)`): exact symbolic `(T, N, B)` triad,
//!   curvature `κ(t)`, and torsion `τ(t)`.
//! - [`compute_surface_curvature`] (`surface_curvature([x(u,v), y(u,v), z(u,v)], u, v)`): First
//!   Fundamental Form `(E, F, G)`, Second Fundamental Form `(L, M, N)`, Gaussian curvature `K`,
//!   and Mean curvature `H`.
//! - [`conic_classify`] (`conic_classify(A, B, C, D, E, F)`): exact rational classification
//!   (circle, ellipse, parabola, hyperbola, degenerate) + center & eccentricity.
//! - [`apply_isometry_2d`] (`isometry_2d(kind, params, [x, y])`): exact 2D translations,
//!   rotations, and reflections.
//! - [`compute_residue`] (`residue(expr, z, z0)`): exact complex pole residue calculation.

pub mod diff_geom;

pub use diff_geom::{
    ConicClassification, FrenetResult, SurfaceCurvatureResult, apply_isometry_2d, compute_frenet,
    compute_residue, compute_surface_curvature, conic_classify, eval_scene_calls,
};
use thiserror::Error;

/// Errors returned by `mathrix-scenes` geometry & complex-analysis computations.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum SceneError {
    /// Invalid geometry or mathematical domain error.
    #[error("scene geometry error: {0}")]
    Domain(String),
    /// Cooperative cancellation requested.
    #[error("scene computation cancelled")]
    Cancelled,
}

#[cfg(test)]
mod tests {
    use mathrix_ir::{
        Arena, Budget, CancelToken, DisplayOptions, EvalContext, SymbolTable, lower, to_display,
    };
    use mathrix_num::Rational;
    use mathrix_rules::RewriteCtx;
    use mathrix_steps::NoopSink;
    use mathrix_syntax::{ParseConfig, parse, print_code};

    use super::*;

    fn eval_str(src: &str) -> String {
        let parsed = parse(src, &ParseConfig::default());
        assert!(!parsed.ast.has_errors(), "parse error on `{src}`");
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let eval_ctx = EvalContext::default();
        let id = lower(&parsed.ast, &mut arena, &mut syms, &eval_ctx).unwrap();
        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = NoopSink;
        let mut rctx = RewriteCtx::new(&mut arena, &syms, &eval_ctx, &budget, &cancel, &mut sink);
        let out = eval_scene_calls(&mut rctx, id).expect("scene eval failed");
        let disp = to_display(&arena, &syms, out, &DisplayOptions::default());
        print_code(&disp)
    }

    #[test]
    fn helix_frenet_has_exact_curvature_and_torsion_half() {
        let out = eval_str("frenet([cos(t), sin(t), t], t)");
        // Curvature kappa = 1/2, Torsion tau = 1/2
        assert!(
            out.starts_with("list(1/2, 1/2,"),
            "expected helix kappa=1/2, tau=1/2, got: {out}"
        );
    }

    #[test]
    fn saddle_surface_curvature_has_negative_gaussian_curvature() {
        // Hyperbolic paraboloid [u, v, u*v]: K = -1/(1 + u^2 + v^2)^2
        let out = eval_str("surface_curvature([u, v, u*v], u, v)");
        assert!(
            out.starts_with("list(-(") && out.contains("u^2 + v^2 + 1"),
            "unexpected saddle surface curvature: {out}"
        );
    }

    #[test]
    fn conic_classification_identifies_all_four_types_exactly() {
        let r = |n: i64| Rational::from_i64_pair(n, 1).unwrap();
        assert_eq!(
            conic_classify(&r(1), &r(0), &r(1), &r(0), &r(0), &r(-4)).kind,
            "circle"
        );
        assert_eq!(
            conic_classify(&r(4), &r(0), &r(9), &r(0), &r(0), &r(-36)).kind,
            "ellipse"
        );
        assert_eq!(
            conic_classify(&r(1), &r(0), &r(0), &r(0), &r(-1), &r(0)).kind,
            "parabola"
        );
        assert_eq!(
            conic_classify(&r(1), &r(0), &r(-1), &r(0), &r(0), &r(-1)).kind,
            "hyperbola"
        );
    }

    #[test]
    fn isometry_2d_rotates_and_translates_exactly() {
        let rot = eval_str("isometry_2d(\"rotate\", [pi/2], [1, 0])");
        assert_eq!(rot, "[0, 1]");
        let tr = eval_str("isometry_2d(\"translate\", [3, -2], [1, 4])");
        assert_eq!(tr, "[4, 2]");
    }

    #[test]
    fn complex_residues_handle_simple_and_higher_order_poles() {
        assert_eq!(eval_str("residue(1/(z - 2), z, 2)"), "1");
        assert_eq!(eval_str("residue(1/(z^2 + 1), z, i)"), "-(i/2)");
        assert_eq!(eval_str("residue(sin(z)/z^4, z, 0)"), "-(1/6)");
        assert_eq!(eval_str("residue(exp(z)/z^3, z, 0)"), "1/2");
    }
}
