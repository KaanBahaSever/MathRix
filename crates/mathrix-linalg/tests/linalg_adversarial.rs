#![forbid(unsafe_code)]

//! Brutal adversarial edge-case & property-based test suite for `mathrix-linalg`:
//! - 1×1, non-square errors, ragged/empty matrix parser & lowering safety
//! - Singular matrices, Jordan block `[[2,1],[0,2]]`, rotation `[[0,-1],[1,0]]` (`ℝ` vs `ℂ`)
//! - 6×6 Hilbert exact rational determinant (`1 / 186313420339200000`)
//! - `A^0 = I`, `A^(-2) = inv(A)^2`
//! - `proptest` invariants: `det(A*B) == det(A)*det(B)`, `A*inv(A) == I`, `rank + nullity == cols`,
//!   `P*A ≈ L*U`, `Q^T*Q ≈ I` & `Q*R ≈ A`, `U*Σ*V^T ≈ A`

use mathrix_ir::{
    Arena, CancelToken, DisplayOptions, DomainMode, EvalContext, SymbolTable, lower, to_display,
};
use mathrix_linalg::{
    LinalgError, Matrix, det_exact, eig_numeric, eval_linalg_calls, inv_exact, lu_numeric,
    nullspace_exact, pow_exact, qr_numeric, rank_exact, svd_numeric, trace_exact,
};
use mathrix_num::{Integer, Rational};
use mathrix_syntax::{ParseConfig, parse, print_code};
use proptest::prelude::*;

fn eval_ir(src: &str, domain: DomainMode) -> Result<String, LinalgError> {
    let parsed = parse(src, &ParseConfig::default());
    assert!(!parsed.ast.has_errors(), "parse failed for `{src}`");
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

fn mat_from_i64(rows: usize, cols: usize, vals: &[i64]) -> Matrix<Rational> {
    Matrix::from_vec(
        rows,
        cols,
        vals.iter().map(|&v| Rational::from(v)).collect(),
    )
    .unwrap()
}

fn mat_f64_from_i64(rows: usize, cols: usize, vals: &[i64]) -> Matrix<f64> {
    Matrix::from_vec(rows, cols, vals.iter().map(|&v| v as f64).collect()).unwrap()
}

fn max_abs_diff(a: &Matrix<f64>, b: &Matrix<f64>) -> f64 {
    a.as_slice()
        .iter()
        .zip(b.as_slice().iter())
        .map(|(x, y)| (x - y).abs())
        .fold(0.0f64, f64::max)
}

#[test]
fn adv_1x1_nonsquare_ragged_and_empty_safety() {
    // 1×1 matrix operations
    let m1 = mat_from_i64(1, 1, &[7]);
    assert_eq!(det_exact(&m1).unwrap(), Rational::from(7i64));
    assert_eq!(trace_exact(&m1).unwrap(), Rational::from(7i64));
    assert_eq!(
        inv_exact(&m1).unwrap(),
        Matrix::from_vec(1, 1, vec![Rational::from_i64_pair(1, 7).unwrap()]).unwrap()
    );
    assert_eq!(eval_ir("det([[7]])", DomainMode::Real).unwrap(), "7");
    assert_eq!(eval_ir("eig([[7]])", DomainMode::Real).unwrap(), "list(7)");

    // Non-square 2×3 must reject det, inv, trace, eig, lu cleanly (never panic!)
    let rect_r = mat_from_i64(2, 3, &[1, 2, 3, 4, 5, 6]);
    let rect_f = mat_f64_from_i64(2, 3, &[1, 2, 3, 4, 5, 6]);
    assert!(matches!(
        det_exact(&rect_r),
        Err(LinalgError::NotSquare { .. })
    ));
    assert!(matches!(
        inv_exact(&rect_r),
        Err(LinalgError::NotSquare { .. })
    ));
    assert!(matches!(
        trace_exact(&rect_r),
        Err(LinalgError::NotSquare { .. })
    ));
    assert!(matches!(
        lu_numeric(&rect_f),
        Err(LinalgError::NotSquare { .. })
    ));
    assert!(matches!(
        eig_numeric(&rect_f),
        Err(LinalgError::NotSquare { .. })
    ));
    assert!(eval_ir("det([[1, 2, 3], [4, 5, 6]])", DomainMode::Real).is_err());
    assert!(eval_ir("inv([[1, 2, 3], [4, 5, 6]])", DomainMode::Real).is_err());
    assert!(eval_ir("eig([[1, 2, 3], [4, 5, 6]])", DomainMode::Real).is_err());

    // Ragged `[[1, 2], [3]]` and empty `[]` / `[[]]` must NEVER panic!
    let ragged = parse("[[1, 2], [3]]", &ParseConfig::default());
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    assert!(lower(&ragged.ast, &mut arena, &mut syms, &EvalContext::default()).is_err());

    assert!(parse("[]", &ParseConfig::default()).ast.has_errors());
    assert!(parse("[[]]", &ParseConfig::default()).ast.has_errors());
}

#[test]
fn adv_jordan_block_rotation_powers_and_hilbert_6x6() {
    // Jordan block `[[2, 1], [0, 2]]` has repeated eigenvalue `2, 2`
    assert_eq!(
        eval_ir("eig([[2, 1], [0, 2]])", DomainMode::Real).unwrap(),
        "list(2, 2)"
    );
    let jb = mat_f64_from_i64(2, 2, &[2, 1, 0, 2]);
    let eigs = eig_numeric(&jb).unwrap();
    assert!((eigs[0].0 - 2.0).abs() < 1e-10 && (eigs[1].0 - 2.0).abs() < 1e-10);

    // 90° rotation `[[0, -1], [1, 0]]`: empty real eig, `±i` in complex
    assert_eq!(
        eval_ir("eig([[0, -1], [1, 0]])", DomainMode::Real).unwrap(),
        "list()"
    );
    let cplx = eval_ir("eig([[0, -1], [1, 0]])", DomainMode::Complex).unwrap();
    assert!(cplx.contains('i'), "expected ±i, got `{cplx}`");

    // 6×6 Hilbert exact determinant: det(H_6) = 1 / 186,313,420,339,200,000 exact!
    let mut h6_data = Vec::with_capacity(36);
    for i in 0..6i64 {
        for j in 0..6i64 {
            h6_data.push(Rational::from_i64_pair(1, i + j + 1).unwrap());
        }
    }
    let h6 = Matrix::from_vec(6, 6, h6_data).unwrap();
    let expected_h6 = Rational::new(
        Integer::one(),
        Integer::parse_decimal("186313420339200000").unwrap(),
    )
    .unwrap();
    assert_eq!(det_exact(&h6).unwrap(), expected_h6);

    // `A^0 = I` and `A^(-2) = inv(A)^2`
    let a = mat_from_i64(3, 3, &[2, 1, 0, 1, 3, 1, 0, 1, 2]);
    assert_eq!(
        pow_exact(&a, 0).unwrap(),
        Matrix::identity_exact(3).unwrap()
    );
    let a_inv = inv_exact(&a).unwrap();
    assert_eq!(pow_exact(&a, -2).unwrap(), a_inv.mul_exact(&a_inv).unwrap());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn prop_det_multiplicative_and_inv_identity(
        a_vals in prop::collection::vec(-5i64..=5i64, 9),
        b_vals in prop::collection::vec(-5i64..=5i64, 9),
    ) {
        let a = mat_from_i64(3, 3, &a_vals);
        let b = mat_from_i64(3, 3, &b_vals);
        let ab = a.mul_exact(&b).unwrap();
        let det_a = det_exact(&a).unwrap();
        let det_b = det_exact(&b).unwrap();
        prop_assert_eq!(det_exact(&ab).unwrap(), &det_a * &det_b);

        if det_a.is_zero() {
            prop_assert!(matches!(inv_exact(&a), Err(LinalgError::SingularMatrix)));
        } else {
            let a_inv = inv_exact(&a).unwrap();
            prop_assert_eq!(a.mul_exact(&a_inv).unwrap(), Matrix::identity_exact(3).unwrap());
        }
    }

    #[test]
    fn prop_rank_nullity_theorem(vals in prop::collection::vec(-4i64..=4i64, 12)) {
        let a = mat_from_i64(3, 4, &vals);
        let r = rank_exact(&a);
        let nullity = nullspace_exact(&a).len();
        prop_assert_eq!(r + nullity, 4);
    }

    #[test]
    fn prop_numeric_lu_qr_svd_reconstructions(vals in prop::collection::vec(-6i64..=6i64, 9)) {
        let a = mat_f64_from_i64(3, 3, &vals);
        // PA = LU
        let lu = lu_numeric(&a).unwrap();
        let pa = lu.p.mul_f64(&a).unwrap();
        let lu_prod = lu.l.mul_f64(&lu.u).unwrap();
        prop_assert!(max_abs_diff(&pa, &lu_prod) < 1e-10);

        // Q^T Q = I and Q R = A
        let qr = qr_numeric(&a).unwrap();
        let qtq = qr.q.transpose().mul_f64(&qr.q).unwrap();
        prop_assert!(max_abs_diff(&qtq, &Matrix::identity_f64(3).unwrap()) < 1e-10);
        let qr_prod = qr.q.mul_f64(&qr.r).unwrap();
        prop_assert!(max_abs_diff(&qr_prod, &a) < 1e-10);

        // U Σ V^T = A
        let svd = svd_numeric(&a).unwrap();
        let mut s_mat = Matrix::from_vec(3, 3, vec![0.0; 9]).unwrap();
        for (i, &sv) in svd.s.iter().enumerate().take(3) {
            s_mat.set(i, i, sv);
        }
        let recon = svd.u.mul_f64(&s_mat).unwrap().mul_f64(&svd.vt).unwrap();
        prop_assert!(max_abs_diff(&recon, &a) < 1e-9);
    }
}
