#![forbid(unsafe_code)]

//! Comprehensive 35+ test suite for `mathrix-linalg` covering exact rational linear algebra,
//! numerical decompositions (`LU`, `QR`, `SVD`, `eig`), CoreIR evaluation, edge cases, and
//! mathematical invariants (`A * inv(A) = I`, `P A = L U`, `Q^T Q = I`, `U Σ V^T = A`, `A v = 0`).

use mathrix_ir::{
    Arena, CancelToken, DisplayOptions, DomainMode, EvalContext, SymbolTable, lower, to_display,
};
use mathrix_linalg::{
    LinalgError, Matrix, cross_exact, det_exact, dot_exact, eig_numeric, eval_linalg_calls,
    inv_exact, lu_numeric, matsolve_exact, norm_sq_exact, nullspace_exact, pow_exact, qr_numeric,
    rank_exact, rref_exact, svd_numeric, trace_exact,
};
use mathrix_num::Rational;
use mathrix_syntax::{ParseConfig, parse, print_code};

fn rat(n: i64, d: i64) -> Rational {
    Rational::from_i64_pair(n, d).unwrap()
}

fn mat_rat(rows: usize, cols: usize, vals: &[i64]) -> Matrix<Rational> {
    let data = vals.iter().map(|&v| Rational::from(v)).collect();
    Matrix::from_vec(rows, cols, data).unwrap()
}

fn mat_f64(rows: usize, cols: usize, vals: &[f64]) -> Matrix<f64> {
    Matrix::from_vec(rows, cols, vals.to_vec()).unwrap()
}

fn hilbert_rat(n: usize) -> Matrix<Rational> {
    let mut data = Vec::with_capacity(n * n);
    for i in 0..n {
        for j in 0..n {
            data.push(rat(1, (i + j + 1) as i64));
        }
    }
    Matrix::from_vec(n, n, data).unwrap()
}

fn eval_ir(src: &str, domain: DomainMode) -> Result<String, LinalgError> {
    let parsed = parse(src, &ParseConfig::default());
    assert!(
        !parsed.ast.has_errors(),
        "parse failed for `{src}`: {:?}",
        parsed.diagnostics
    );
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext {
        domain,
        ..EvalContext::default()
    };
    let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
    let cancel = CancelToken::new();
    let out = eval_linalg_calls(&mut arena, &syms, id, domain, &cancel)?;
    Ok(print_code(&to_display(
        &arena,
        &syms,
        out,
        &DisplayOptions::default(),
    )))
}

fn assert_mat_approx_eq(a: &Matrix<f64>, b: &Matrix<f64>, tol: f64) {
    assert_eq!(a.rows(), b.rows());
    assert_eq!(a.cols(), b.cols());
    for r in 0..a.rows() {
        for c in 0..a.cols() {
            let diff = (*a.get(r, c) - *b.get(r, c)).abs();
            assert!(
                diff < tol,
                "mismatch at ({r},{c}): {} vs {} (diff {diff})",
                a.get(r, c),
                b.get(r, c)
            );
        }
    }
}

#[test]
fn t01_exact_add_sub_scale() {
    let a = mat_rat(2, 2, &[1, 2, 3, 4]);
    let b = mat_rat(2, 2, &[5, 6, 7, 8]);
    assert_eq!(a.add_exact(&b).unwrap(), mat_rat(2, 2, &[6, 8, 10, 12]));
    assert_eq!(b.sub_exact(&a).unwrap(), mat_rat(2, 2, &[4, 4, 4, 4]));
    assert_eq!(
        a.scale_exact(&Rational::from(3i64)),
        mat_rat(2, 2, &[3, 6, 9, 12])
    );
}

#[test]
fn t02_exact_mul_noncommutative() {
    let a = mat_rat(2, 2, &[1, 2, 3, 4]);
    let b = mat_rat(2, 2, &[0, 1, 1, 0]);
    let ab = a.mul_exact(&b).unwrap();
    let ba = b.mul_exact(&a).unwrap();
    assert_eq!(ab, mat_rat(2, 2, &[2, 1, 4, 3]));
    assert_eq!(ba, mat_rat(2, 2, &[3, 4, 1, 2]));
    assert_ne!(ab, ba);
}

#[test]
fn t03_dimension_mismatch_errors() {
    let a = mat_rat(2, 3, &[1, 2, 3, 4, 5, 6]);
    let b = mat_rat(2, 2, &[1, 2, 3, 4]);
    assert!(matches!(
        a.add_exact(&b),
        Err(LinalgError::DimensionMismatch(_))
    ));
    assert!(matches!(
        a.sub_exact(&b),
        Err(LinalgError::DimensionMismatch(_))
    ));
    assert!(matches!(
        a.mul_exact(&b),
        Err(LinalgError::DimensionMismatch(_))
    ));
}

#[test]
fn t04_transpose_rectangular() {
    let a = mat_rat(2, 3, &[1, 2, 3, 4, 5, 6]);
    assert_eq!(a.transpose(), mat_rat(3, 2, &[1, 4, 2, 5, 3, 6]));
    assert_eq!(a.transpose().transpose(), a);
}

#[test]
fn t05_trace_exact_and_nonsquare_err() {
    let a = mat_rat(3, 3, &[2, 1, 0, 5, -3, 4, 9, 8, 7]);
    assert_eq!(trace_exact(&a).unwrap(), Rational::from(6i64));
    let rect = mat_rat(2, 3, &[1, 2, 3, 4, 5, 6]);
    assert!(matches!(
        trace_exact(&rect),
        Err(LinalgError::NotSquare { .. })
    ));
}

#[test]
fn t06_det_2x2_and_3x3_exact() {
    assert_eq!(
        det_exact(&mat_rat(2, 2, &[1, 2, 3, 4])).unwrap(),
        Rational::from(-2i64)
    );
    assert_eq!(
        det_exact(&mat_rat(3, 3, &[6, 1, 1, 4, -2, 5, 2, 8, 7])).unwrap(),
        Rational::from(-306i64)
    );
}

#[test]
fn t07_det_4x4_hilbert_exact_zero_rounding_error() {
    // Classic ill-conditioned 4×4 Hilbert matrix: det(H_4) = 1 / 6,048,000 exact!
    let h4 = hilbert_rat(4);
    assert_eq!(det_exact(&h4).unwrap(), rat(1, 6_048_000));
}

#[test]
fn t08_det_5x5_hilbert_exact() {
    // det(H_5) = 1 / 266,716,800,000 exact!
    let h5 = hilbert_rat(5);
    assert_eq!(det_exact(&h5).unwrap(), rat(1, 266_716_800_000));
}

#[test]
fn t09_det_singular_matrix_is_zero() {
    let s = mat_rat(3, 3, &[1, 2, 3, 4, 5, 6, 7, 8, 9]);
    assert_eq!(det_exact(&s).unwrap(), Rational::zero());
}

#[test]
fn t10_det_nonsquare_errors() {
    let rect = mat_rat(2, 3, &[1, 2, 3, 4, 5, 6]);
    assert!(matches!(
        det_exact(&rect),
        Err(LinalgError::NotSquare { .. })
    ));
}

#[test]
fn t11_inv_times_a_equals_identity_exact() {
    let a = mat_rat(3, 3, &[2, -1, 0, -1, 2, -1, 0, -1, 2]);
    let a_inv = inv_exact(&a).unwrap();
    let eye = Matrix::identity_exact(3).unwrap();
    assert_eq!(a.mul_exact(&a_inv).unwrap(), eye);
    assert_eq!(a_inv.mul_exact(&a).unwrap(), eye);
}

#[test]
fn t12_inv_4x4_hilbert_exact() {
    let h4 = hilbert_rat(4);
    let h4_inv = inv_exact(&h4).unwrap();
    assert_eq!(
        h4.mul_exact(&h4_inv).unwrap(),
        Matrix::identity_exact(4).unwrap()
    );
}

#[test]
fn t13_inv_singular_returns_error_and_ir_undefined() {
    let s = mat_rat(2, 2, &[1, 2, 2, 4]);
    assert!(matches!(inv_exact(&s), Err(LinalgError::SingularMatrix)));
    assert_eq!(
        eval_ir("inv([[1, 2], [2, 4]])", DomainMode::Real).unwrap(),
        "undefined"
    );
}

#[test]
fn t14_pow_positive_zero_and_negative() {
    let a = mat_rat(2, 2, &[1, 1, 1, 0]); // Fibonacci matrix!
    assert_eq!(
        pow_exact(&a, 0).unwrap(),
        Matrix::identity_exact(2).unwrap()
    );
    assert_eq!(pow_exact(&a, 6).unwrap(), mat_rat(2, 2, &[13, 8, 8, 5]));
    let a_neg1 = pow_exact(&a, -1).unwrap();
    assert_eq!(
        a.mul_exact(&a_neg1).unwrap(),
        Matrix::identity_exact(2).unwrap()
    );
    let a_neg2 = pow_exact(&a, -2).unwrap();
    assert_eq!(
        pow_exact(&a, 2).unwrap().mul_exact(&a_neg2).unwrap(),
        Matrix::identity_exact(2).unwrap()
    );
}

#[test]
fn t15_rref_and_rank_exact() {
    let a = mat_rat(3, 4, &[1, 2, -1, -4, 2, 3, -1, -11, -2, 0, -3, 22]);
    let (r, pivots) = rref_exact(&a);
    assert_eq!(pivots, vec![0, 1, 2]);
    assert_eq!(rank_exact(&a), 3);
    assert_eq!(r, mat_rat(3, 4, &[1, 0, 0, -8, 0, 1, 0, 1, 0, 0, 1, -2]));
}

#[test]
fn t16_rank_deficient_rref() {
    let a = mat_rat(3, 3, &[1, 2, 3, 4, 5, 6, 7, 8, 9]);
    assert_eq!(rank_exact(&a), 2);
}

#[test]
fn t17_nullspace_satisfies_av_equals_zero() {
    let a = mat_rat(2, 4, &[1, 2, 0, 3, 0, 0, 1, 4]);
    let basis = nullspace_exact(&a);
    assert_eq!(basis.len(), 2);
    for v in &basis {
        let col = Matrix::from_vec(4, 1, v.clone()).unwrap();
        let prod = a.mul_exact(&col).unwrap();
        assert!(prod.as_slice().iter().all(Rational::is_zero));
    }
}

#[test]
fn t18_full_rank_nullspace_is_empty() {
    let a = mat_rat(2, 2, &[1, 0, 0, 1]);
    assert!(nullspace_exact(&a).is_empty());
}

#[test]
fn t19_matsolve_exact_column_and_row_rhs() {
    let a = mat_rat(2, 2, &[2, 1, 1, 3]);
    let b_col = mat_rat(2, 1, &[5, 5]);
    assert_eq!(matsolve_exact(&a, &b_col).unwrap(), mat_rat(2, 1, &[2, 1]));
    let b_row = mat_rat(1, 2, &[5, 5]);
    assert_eq!(matsolve_exact(&a, &b_row).unwrap(), mat_rat(1, 2, &[2, 1]));
}

#[test]
fn t20_matsolve_singular_returns_error() {
    let a = mat_rat(2, 2, &[1, 2, 2, 4]);
    let b = mat_rat(2, 1, &[3, 7]);
    assert!(matches!(
        matsolve_exact(&a, &b),
        Err(LinalgError::SingularMatrix)
    ));
}

#[test]
fn t21_dot_exact_and_mismatch() {
    let u = vec![
        Rational::from(1i64),
        Rational::from(2i64),
        Rational::from(3i64),
    ];
    let v = vec![
        Rational::from(4i64),
        Rational::from(-5i64),
        Rational::from(6i64),
    ];
    assert_eq!(dot_exact(&u, &v).unwrap(), Rational::from(12i64));
    assert!(matches!(
        dot_exact(&u, &v[..2]),
        Err(LinalgError::InvalidVectorLength(_))
    ));
}

#[test]
fn t22_cross_3d_orthogonality_and_anticommutativity() {
    let u = vec![
        Rational::from(2i64),
        Rational::from(3i64),
        Rational::from(4i64),
    ];
    let v = vec![
        Rational::from(5i64),
        Rational::from(6i64),
        Rational::from(7i64),
    ];
    let w = cross_exact(&u, &v).unwrap();
    let w_rev = cross_exact(&v, &u).unwrap();
    assert_eq!(dot_exact(&u, &w).unwrap(), Rational::zero());
    assert_eq!(dot_exact(&v, &w).unwrap(), Rational::zero());
    for i in 0..3 {
        assert_eq!(&w[i] + &w_rev[i], Rational::zero());
    }
    assert!(matches!(
        cross_exact(&u[..2], &v[..2]),
        Err(LinalgError::InvalidVectorLength(_))
    ));
}

#[test]
fn t23_norm_sq_exact_and_ir_sqrt() {
    let v = vec![Rational::from(3i64), Rational::from(4i64)];
    assert_eq!(norm_sq_exact(&v), Rational::from(25i64));
    assert_eq!(
        eval_ir("norm([1, 2, 2])", DomainMode::Real).unwrap(),
        "sqrt(9)"
    );
}

#[test]
fn t24_lu_partial_pivoting_pa_equals_lu() {
    // First pivot is 0, forcing row permutation!
    let a = mat_f64(3, 3, &[0.0, 2.0, 1.0, 1.0, -2.0, -3.0, -1.0, 1.0, 2.0]);
    let res = lu_numeric(&a).unwrap();
    let pa = res.p.mul_f64(&a).unwrap();
    let lu = res.l.mul_f64(&res.u).unwrap();
    assert_mat_approx_eq(&pa, &lu, 1e-12);
    // L is unit lower triangular, U is upper triangular.
    for r in 0..3 {
        assert!((res.l.get(r, r) - 1.0).abs() < 1e-12);
        for c in (r + 1)..3 {
            assert!(res.l.get(r, c).abs() < 1e-12);
        }
        for c in 0..r {
            assert!(res.u.get(r, c).abs() < 1e-12);
        }
    }
}

#[test]
fn t25_qr_householder_orthogonality_and_reconstruction_square() {
    let a = mat_f64(
        3,
        3,
        &[12.0, -51.0, 4.0, 6.0, 167.0, -68.0, -4.0, 24.0, -41.0],
    );
    let res = qr_numeric(&a).unwrap();
    let qtq = res.q.transpose().mul_f64(&res.q).unwrap();
    assert_mat_approx_eq(&qtq, &Matrix::identity_f64(3).unwrap(), 1e-12);
    let qr = res.q.mul_f64(&res.r).unwrap();
    assert_mat_approx_eq(&qr, &a, 1e-11);
    for r in 0..3 {
        for c in 0..r {
            assert!(res.r.get(r, c).abs() < 1e-12);
        }
    }
}

#[test]
fn t26_qr_rectangular_tall_matrix() {
    let a = mat_f64(4, 2, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]);
    let res = qr_numeric(&a).unwrap();
    let qtq = res.q.transpose().mul_f64(&res.q).unwrap();
    assert_mat_approx_eq(&qtq, &Matrix::identity_f64(4).unwrap(), 1e-12);
    let qr = res.q.mul_f64(&res.r).unwrap();
    assert_mat_approx_eq(&qr, &a, 1e-12);
}

#[test]
fn t27_svd_square_reconstruction_and_singular_values() {
    let a = mat_f64(2, 2, &[3.0, 0.0, 0.0, -2.0]);
    let res = svd_numeric(&a).unwrap();
    assert!((res.s[0] - 3.0).abs() < 1e-12);
    assert!((res.s[1] - 2.0).abs() < 1e-12);
    let mut s_mat = Matrix::from_vec(2, 2, vec![0.0; 4]).unwrap();
    s_mat.set(0, 0, res.s[0]);
    s_mat.set(1, 1, res.s[1]);
    let recon = res.u.mul_f64(&s_mat).unwrap().mul_f64(&res.vt).unwrap();
    assert_mat_approx_eq(&recon, &a, 1e-12);
}

#[test]
fn t28_svd_rectangular_tall_and_wide() {
    let tall = mat_f64(3, 2, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    let rt = svd_numeric(&tall).unwrap();
    let utu = rt.u.transpose().mul_f64(&rt.u).unwrap();
    assert_mat_approx_eq(&utu, &Matrix::identity_f64(2).unwrap(), 1e-11);
    let mut st = Matrix::from_vec(2, 2, vec![0.0; 4]).unwrap();
    st.set(0, 0, rt.s[0]);
    st.set(1, 1, rt.s[1]);
    assert_mat_approx_eq(
        &rt.u.mul_f64(&st).unwrap().mul_f64(&rt.vt).unwrap(),
        &tall,
        1e-11,
    );

    let wide = tall.transpose();
    let rw = svd_numeric(&wide).unwrap();
    assert!((rw.s[0] - rt.s[0]).abs() < 1e-11);
    assert!((rw.s[1] - rt.s[1]).abs() < 1e-11);
}

#[test]
fn t29_eig_numeric_symmetric_3x3() {
    let a = mat_f64(3, 3, &[2.0, -1.0, 0.0, -1.0, 2.0, -1.0, 0.0, -1.0, 2.0]);
    let eigs = eig_numeric(&a).unwrap();
    // Exact eigenvalues: 2 + sqrt(2), 2, 2 - sqrt(2).
    let expected = [2.0 + 2.0f64.sqrt(), 2.0, 2.0 - 2.0f64.sqrt()];
    for (got, exp) in eigs.iter().zip(expected.iter()) {
        assert!((got.0 - exp).abs() < 1e-10, "got {got:?} expected {exp}");
        assert!(got.1.abs() < 1e-10);
    }
}

#[test]
fn t30_eig_numeric_nonsymmetric_complex_conjugates() {
    // 3×3 block-diagonal: real eigenvalue 5 + 90° rotation block with eigenvalues ±i.
    let a = mat_f64(3, 3, &[5.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0]);
    let eigs = eig_numeric(&a).unwrap();
    assert!((eigs[0].0 - 5.0).abs() < 1e-10 && eigs[0].1.abs() < 1e-10);
    assert!(eigs[1].0.abs() < 1e-10 && (eigs[1].1 - 1.0).abs() < 1e-10);
    assert!(eigs[2].0.abs() < 1e-10 && (eigs[2].1 + 1.0).abs() < 1e-10);
}

#[test]
fn t31_eig_2x2_exact_real_and_complex_domain_modes() {
    // Rotation matrix `[[0, -1], [1, 0]]`: eigenvalues `±i`.
    assert_eq!(
        eval_ir("eig([[0, -1], [1, 0]])", DomainMode::Real).unwrap(),
        "list()"
    );
    let cplx = eval_ir("eig([[0, -1], [1, 0]])", DomainMode::Complex).unwrap();
    assert!(
        cplx.contains('i'),
        "expected imaginary eigenvalues, got `{cplx}`"
    );

    // Symmetric `[[2, 1], [1, 2]]`: exact eigenvalues `3` and `1` (before simplify: `2 + (1/2)*sqrt(4)`).
    let real_eigs = eval_ir("eig([[2, 1], [1, 2]])", DomainMode::Real).unwrap();
    assert!(real_eigs.starts_with("list("));
}

#[test]
fn t32_ir_matrix_arithmetic_and_powers() {
    assert_eq!(
        eval_ir("[[1, 2], [3, 4]]^(-1)", DomainMode::Real).unwrap(),
        "[[-2, 1], [3/2, -(1/2)]]"
    );
    assert_eq!(
        eval_ir("[[1, 2], [3, 4]]^0", DomainMode::Real).unwrap(),
        "[[1, 0], [0, 1]]"
    );
    assert_eq!(
        eval_ir("det([[1, 2], [3, 4]])", DomainMode::Real).unwrap(),
        "-2"
    );
    assert_eq!(
        eval_ir("transpose([[1, 2, 3], [4, 5, 6]])", DomainMode::Real).unwrap(),
        "[[1, 4], [2, 5], [3, 6]]"
    );
}

#[test]
fn t33_ir_symbolic_det_2x2_and_3x3() {
    let d2 = eval_ir("det([[a, b], [c, d]])", DomainMode::Real).unwrap();
    assert!(d2.contains("a*d") && d2.contains("b*c"), "got `{d2}`");
    let d3 = eval_ir("det([[a, 0, 0], [0, b, 0], [0, 0, c]])", DomainMode::Real).unwrap();
    assert!(d3.contains('a') && d3.contains('b') && d3.contains('c'));
}

#[test]
fn t34_ir_cross_and_dot() {
    assert_eq!(
        eval_ir("cross([1, 0, 0], [0, 1, 0])", DomainMode::Real).unwrap(),
        "[0, 0, 1]"
    );
    assert_eq!(
        eval_ir("dot([1, 2, 3], [4, 5, 6])", DomainMode::Real).unwrap(),
        "32"
    );
}

#[test]
fn t35_cooperative_cancellation_respected() {
    let parsed = parse("det([[1, 2], [3, 4]])", &ParseConfig::default());
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext::default();
    let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
    let cancel = CancelToken::new();
    cancel.cancel();
    let res = eval_linalg_calls(&mut arena, &syms, id, DomainMode::Real, &cancel);
    assert!(matches!(res, Err(LinalgError::Interrupted(_))));
}
