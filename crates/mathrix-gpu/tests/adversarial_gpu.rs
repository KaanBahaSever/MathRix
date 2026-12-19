use mathrix_gpu::{
    Complex64, ComputeBackend, DomainColoringConfig, GpuError, complex_to_rgba, df64_gemm_verified,
    render_domain_coloring_rgba,
};

#[test]
fn adv_df64_gemm_reports_exact_mismatch_for_b_and_overflow_dims() {
    let a = [1.0, 2.0, 3.0, 4.0]; // 2x2
    let b_bad = [1.0, 2.0, 3.0]; // expected 2x2 = 4, got 3
    assert_eq!(
        df64_gemm_verified(&a, &b_bad, 2, 2, 2, 1e-10),
        Err(GpuError::DimensionMismatch {
            expected: 4,
            actual: 3
        })
    );

    // Overflowing m * k must return DimensionMismatch instead of wrapping/panicking.
    let overflow = df64_gemm_verified(&[], &[], usize::MAX, 2, 1, 1e-10);
    assert!(matches!(overflow, Err(GpuError::DimensionMismatch { .. })));
}

#[test]
fn adv_df64_gemm_huge_magnitude_and_nan_bypass_to_exact_f64() {
    // Entries >= 1e18 would overflow f32 inside df64 -> must bypass directly to exact f64!
    let a = [1e20_f64, 0.0, 0.0, 1e20_f64];
    let b = [2.0_f64, 3.0, 4.0, 5.0];
    let rep = df64_gemm_verified(&a, &b, 2, 2, 2, 1e-10).unwrap();
    assert_eq!(rep.backend, ComputeBackend::CpuF64Fallback);
    assert!(rep.fallback_triggered);
    assert_eq!(rep.data, vec![2e20, 3e20, 4e20, 5e20]);

    // NaN inputs must bypass cleanly and never silently claim tiny residual.
    let nan_rep = df64_gemm_verified(&[f64::NAN], &[1.0], 1, 1, 1, 1e-10).unwrap();
    assert_eq!(nan_rep.backend, ComputeBackend::CpuF64Fallback);
    assert!(nan_rep.data[0].is_nan());
}

#[test]
fn adv_complex_div_smith_scaling_avoids_1e200_overflow() {
    // (1e200 + 1e200 i) / (1e200 + 1e200 i) == 1 + 0i (naive denominator 2e400 overflows to Inf!)
    let big = Complex64::new(1e200, 1e200);
    let q = big.c_div(big);
    assert!(q.re.is_finite() && q.im.is_finite());
    assert!((q.re - 1.0).abs() < 1e-12 && q.im.abs() < 1e-12);
}

#[test]
fn adv_domain_coloring_nan_is_distinct_from_pole_white() {
    let pole_px = complex_to_rgba(Complex64::new(f64::INFINITY, 0.0), true);
    let nan_px = complex_to_rgba(Complex64::new(f64::NAN, 0.0), true);
    assert_eq!(pole_px, [252, 252, 255, 255]);
    assert_eq!(nan_px, [96, 100, 110, 255]);
    assert_ne!(
        nan_px, pole_px,
        "NaN/undefined pixel must be visually distinct from white pole pixel"
    );
}

#[test]
fn adv_domain_coloring_negative_fractional_power_at_origin_is_pole() {
    // z^(-3/2) evaluated on a symmetric odd 17x17 grid hits z = 0 exactly at center pixel (8, 8) -> pole!
    let cfg = DomainColoringConfig {
        width: 17,
        height: 17,
        re_min: -1.0,
        re_max: 1.0,
        im_min: -1.0,
        im_max: 1.0,
        magnitude_contours: true,
    };
    let img = render_domain_coloring_rgba("z^(-1.5)", &cfg).unwrap();
    let center_idx = (8 * 17 + 8) * 4;
    let center = [
        img.rgba[center_idx],
        img.rgba[center_idx + 1],
        img.rgba[center_idx + 2],
        img.rgba[center_idx + 3],
    ];
    assert_eq!(
        center,
        [252, 252, 255, 255],
        "0^(-1.5) must render as luminous pole white, not black zero"
    );
}
