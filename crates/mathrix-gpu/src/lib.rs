#![forbid(unsafe_code)]

//! Reusable `MIT OR Apache-2.0` GPU/CPU compute acceleration crate for MathRix (`ADR-0002`).
//!
//! Provides deterministic numerical & visual compute kernels with zero-panic headless fallback:
//! - [`df64_gemm_verified`]: Emulated ~48-bit-mantissa double-float (`df64`) GEMM over `wgpu`
//!   WGSL compute shaders (or deterministic CPU fallback) protected by seeded **Freivalds**
//!   verification and automatic exact `f64` fallback + startup [`df64_self_test`].
//! - [`render_domain_coloring_rgba`]: High-speed HSV phase & logarithmic modulus-contour 2D
//!   complex domain coloring rasterizer.
//! - [`monte_carlo_integrate`]: Deterministic `Xoshiro256++` 1D / N-D Monte Carlo integrator with
//!   Welford standard-error estimation.

pub mod df64;
pub mod domain;
pub mod monte_carlo;
#[cfg(feature = "wgpu-compute")]
mod wgpu_backend;

pub use df64::{
    Df64, GemmReport, cpu_df64_gemm, cpu_f64_gemm, df64_gemm_verified, df64_self_test,
    freivalds_max_residual,
};
pub use domain::{
    Complex64, DomainColoringConfig, DomainColoringImage, complex_to_rgba,
    render_domain_coloring_rgba,
};
pub use monte_carlo::{MonteCarloResult, Xoshiro256PlusPlus, monte_carlo_integrate};
use thiserror::Error;

/// Execution backend that produced a compute result.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ComputeBackend {
    /// Hardware/driver `wgpu` WGSL compute shader.
    WgpuCompute,
    /// Deterministic portable CPU compute path (bit-identical fallback when no GPU is used).
    CpuDeterministic,
    /// High-precision IEEE-754 `f64` fallback triggered after Freivalds detected drift.
    CpuF64Fallback,
}

/// Errors returned by `mathrix-gpu` compute kernels.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum GpuError {
    /// Matrix buffer sizes did not match `m * k` / `k * n`.
    #[error("matrix dimension mismatch (expected {expected} elements, got {actual})")]
    DimensionMismatch { expected: usize, actual: usize },
    /// Invalid or non-finite integration bounds.
    #[error("invalid bounds: {0}")]
    InvalidBounds(String),
    /// Expression could not be parsed or evaluated cleanly.
    #[error("invalid expression: {0}")]
    InvalidExpression(String),
    /// Startup self-test detected numerical inconsistency.
    #[error("df64 self-test failed: {0}")]
    SelfTestFailed(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn df64_self_test_and_freivalds_fallback_work_cleanly() {
        df64_self_test().expect("df64 startup self-test must pass");

        // Tighter-than-df64 tolerance (1e-16) on irrational inputs forces Freivalds fallback to f64.
        let a = [1.0 / 3.0, 1.0 / 7.0, 1.0 / 11.0, 1.0 / 13.0];
        let b = [1.0 / 17.0, 1.0 / 19.0, 1.0 / 23.0, 1.0 / 29.0];
        let rep = df64_gemm_verified(&a, &b, 2, 2, 2, 1e-16).expect("verified gemm");
        assert!(
            rep.fallback_triggered || rep.freivalds_residual <= 1e-16,
            "Freivalds must either verify within tolerance or trigger exact f64 fallback"
        );
        let ref_c = cpu_f64_gemm(&a, &b, 2, 2, 2);
        for (got, exp) in rep.data.iter().zip(ref_c.iter()) {
            assert!((got - exp).abs() < 1e-14);
        }
    }

    #[test]
    fn domain_coloring_renders_zeros_poles_and_essential_singularities() {
        let cfg = DomainColoringConfig {
            width: 64,
            height: 64,
            re_min: -2.0,
            re_max: 2.0,
            im_min: -2.0,
            im_max: 2.0,
            magnitude_contours: true,
        };
        for expr in ["z", "1/z", "(z^2 - 1)/(z^2 + 1)", "sin(z)", "exp(1/z)"] {
            let img = render_domain_coloring_rgba(expr, &cfg)
                .unwrap_or_else(|e| panic!("domain coloring `{expr}` failed: {e}"));
            assert_eq!(img.rgba.len(), (cfg.width * cfg.height * 4) as usize);
            // Must produce non-uniform color diversity across the complex plane.
            let first = &img.rgba[0..4];
            assert!(
                img.rgba.chunks_exact(4).any(|px| px != first),
                "domain coloring for `{expr}` must not be flat"
            );
        }
    }

    #[test]
    fn monte_carlo_integrator_is_deterministic_and_accurate() {
        // ∫_0^1 x^2 dx = 1/3
        let r1 = monte_carlo_integrate(&[(0.0, 1.0)], 50_000, 12345, |p| p[0] * p[0])
            .expect("1D Monte Carlo");
        let r2 = monte_carlo_integrate(&[(0.0, 1.0)], 50_000, 12345, |p| p[0] * p[0])
            .expect("1D Monte Carlo repeat");
        assert_eq!(r1.estimate, r2.estimate, "same seed must be bit-identical");
        assert!(
            (r1.estimate - 1.0 / 3.0).abs() < 0.01,
            "estimate {} too far from 1/3",
            r1.estimate
        );

        // 2D unit disk area inside [-1, 1]^2 = pi
        let disk = monte_carlo_integrate(&[(-1.0, 1.0), (-1.0, 1.0)], 60_000, 99, |p| {
            if p[0] * p[0] + p[1] * p[1] <= 1.0 {
                1.0
            } else {
                0.0
            }
        })
        .expect("2D Monte Carlo");
        assert!(
            (disk.estimate - std::f64::consts::PI).abs() < 0.05,
            "disk area {} too far from pi",
            disk.estimate
        );
    }

    #[test]
    fn adversarial_gpu_gemm_overflow_nan_mismatch_and_complex_smith_div() {
        // 1. Dimension mismatch on B MUST report B's expected/actual sizes (not A's!).
        let err = df64_gemm_verified(&[1.0, 2.0], &[1.0], 1, 2, 2, 1e-9).unwrap_err();
        assert_eq!(
            err,
            GpuError::DimensionMismatch {
                expected: 4,
                actual: 1
            }
        );

        // 2. Large-magnitude values (`1e25`, beyond f32 Dekker split range) MUST fall back to exact f64!
        let big = df64_gemm_verified(
            &[1e25, 0.0, 0.0, 1e25],
            &[2.0, 0.0, 0.0, 3.0],
            2,
            2,
            2,
            1e-9,
        )
        .unwrap();
        assert!(big.fallback_triggered);
        assert_eq!(big.backend, ComputeBackend::CpuF64Fallback);
        assert!((big.data[0] - 2e25).abs() / 2e25 < 1e-12);
        assert!((big.data[3] - 3e25).abs() / 3e25 < 1e-12);

        // 3. NaN input MUST NOT silently pass Freivalds!
        let nan_rep = df64_gemm_verified(&[f64::NAN], &[1.0], 1, 1, 1, 1e-9).unwrap();
        assert!(nan_rep.fallback_triggered);
        assert!(nan_rep.freivalds_residual.is_infinite());

        // 4. Smith's overflow-safe complex division: `(1e200 + 1e200i) / (1e200 + 1e200i) == 1 + 0i`!
        let z = Complex64::new(1e200, 1e200);
        let q = z.c_div(z);
        assert!(q.is_finite() && (q.re - 1.0).abs() < 1e-12 && q.im.abs() < 1e-12);

        // 5. `0^(-1.5)` MUST be infinite (pole), NOT `0`, and NaN renders distinct gray from white pole!
        let pole = Complex64::new(0.0, 0.0).pow(Complex64::new(-1.5, 0.0));
        assert!(!pole.is_finite() && !pole.re.is_nan());
        let pole_px = complex_to_rgba(pole, true);
        let nan_px = complex_to_rgba(Complex64::new(f64::NAN, 0.0), true);
        assert_ne!(pole_px, nan_px);
    }
}
