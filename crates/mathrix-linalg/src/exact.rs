//! Exact rational linear algebra over [`mathrix_num::Rational`] (zero rounding error).

use mathrix_num::Rational;

use crate::{LinalgError, Matrix};

/// Exact rational reciprocal `1 / r` (returns `None` when `r == 0`).
pub(crate) fn rat_inv(r: &Rational) -> Option<Rational> {
    if r.is_zero() {
        return None;
    }
    Rational::new(r.denom(), r.numer()).ok()
}

/// Exact rational division `a / b`.
#[allow(dead_code)]
pub(crate) fn rat_div(a: &Rational, b: &Rational) -> Option<Rational> {
    Some(a * &rat_inv(b)?)
}

impl Matrix<Rational> {
    /// Creates an `n × n` exact identity matrix.
    pub fn identity_exact(n: usize) -> Result<Self, LinalgError> {
        if n == 0 {
            return Err(LinalgError::DimensionMismatch(
                "identity matrix size must be >= 1".to_owned(),
            ));
        }
        let mut data = vec![Rational::zero(); n * n];
        for i in 0..n {
            data[i * n + i] = Rational::one();
        }
        Self::from_vec(n, n, data)
    }

    /// Exact elementwise addition `self + rhs`.
    pub fn add_exact(&self, rhs: &Self) -> Result<Self, LinalgError> {
        if self.rows != rhs.rows || self.cols != rhs.cols {
            return Err(LinalgError::DimensionMismatch(format!(
                "cannot add {}×{} and {}×{}",
                self.rows, self.cols, rhs.rows, rhs.cols
            )));
        }
        let data = self
            .data
            .iter()
            .zip(rhs.data.iter())
            .map(|(a, b)| a + b)
            .collect();
        Self::from_vec(self.rows, self.cols, data)
    }

    /// Exact elementwise subtraction `self - rhs`.
    pub fn sub_exact(&self, rhs: &Self) -> Result<Self, LinalgError> {
        if self.rows != rhs.rows || self.cols != rhs.cols {
            return Err(LinalgError::DimensionMismatch(format!(
                "cannot subtract {}×{} and {}×{}",
                self.rows, self.cols, rhs.rows, rhs.cols
            )));
        }
        let data = self
            .data
            .iter()
            .zip(rhs.data.iter())
            .map(|(a, b)| a - b)
            .collect();
        Self::from_vec(self.rows, self.cols, data)
    }

    /// Exact scalar multiplication `c * self`.
    pub fn scale_exact(&self, scalar: &Rational) -> Self {
        let data = self.data.iter().map(|v| v * scalar).collect();
        Self {
            rows: self.rows,
            cols: self.cols,
            data,
        }
    }

    /// Exact matrix multiplication `self * rhs`.
    pub fn mul_exact(&self, rhs: &Self) -> Result<Self, LinalgError> {
        if self.cols != rhs.rows {
            return Err(LinalgError::DimensionMismatch(format!(
                "cannot multiply {}×{} by {}×{}",
                self.rows, self.cols, rhs.rows, rhs.cols
            )));
        }
        let mut data = vec![Rational::zero(); self.rows * rhs.cols];
        for i in 0..self.rows {
            for k in 0..self.cols {
                let aik = self.get(i, k);
                if aik.is_zero() {
                    continue;
                }
                for j in 0..rhs.cols {
                    let bkj = rhs.get(k, j);
                    if !bkj.is_zero() {
                        let idx = i * rhs.cols + j;
                        data[idx] = &data[idx] + &(aik * bkj);
                    }
                }
            }
        }
        Self::from_vec(self.rows, rhs.cols, data)
    }
}

/// Exact integer power `A^k` for square matrix `A` (`k == 0 => I`, `k < 0 => inv(A)^|k|`).
pub fn pow_exact(a: &Matrix<Rational>, exp: i64) -> Result<Matrix<Rational>, LinalgError> {
    if !a.is_square() {
        return Err(LinalgError::NotSquare {
            rows: a.rows,
            cols: a.cols,
        });
    }
    if exp == 0 {
        return Matrix::identity_exact(a.rows);
    }
    let (mut base, mut p) = if exp < 0 {
        let inv = inv_exact(a)?;
        (inv, exp.unsigned_abs())
    } else {
        (a.clone(), exp.unsigned_abs())
    };
    let mut acc = Matrix::identity_exact(a.rows)?;
    while p > 0 {
        if p & 1 == 1 {
            acc = acc.mul_exact(&base)?;
        }
        p >>= 1;
        if p > 0 {
            base = base.mul_exact(&base)?;
        }
    }
    Ok(acc)
}

/// Exact matrix trace `tr(A) = Σ A_{i,i}`.
pub fn trace_exact(a: &Matrix<Rational>) -> Result<Rational, LinalgError> {
    if !a.is_square() {
        return Err(LinalgError::NotSquare {
            rows: a.rows,
            cols: a.cols,
        });
    }
    let mut sum = Rational::zero();
    for i in 0..a.rows {
        sum = &sum + a.get(i, i);
    }
    Ok(sum)
}

/// Exact determinant via fraction-preserving Gaussian elimination with exact `Rational` arithmetic
/// (zero floating-point error even on high-order Hilbert matrices).
pub fn det_exact(a: &Matrix<Rational>) -> Result<Rational, LinalgError> {
    if !a.is_square() {
        return Err(LinalgError::NotSquare {
            rows: a.rows,
            cols: a.cols,
        });
    }
    let n = a.rows;
    let mut m = a.clone();
    let mut det = Rational::one();
    let mut sign_neg = false;

    for col in 0..n {
        let Some(pivot_row) = (col..n).find(|&r| !m.get(r, col).is_zero()) else {
            return Ok(Rational::zero());
        };
        if pivot_row != col {
            for c in col..n {
                let tmp = m.get(col, c).clone();
                let swapped = m.get(pivot_row, c).clone();
                m.set(col, c, swapped);
                m.set(pivot_row, c, tmp);
            }
            sign_neg = !sign_neg;
        }
        let pivot = m.get(col, col).clone();
        det = &det * &pivot;
        let inv_pivot = rat_inv(&pivot).expect("nonzero pivot");

        for r in (col + 1)..n {
            let factor_num = m.get(r, col).clone();
            if factor_num.is_zero() {
                continue;
            }
            let factor = &factor_num * &inv_pivot;
            m.set(r, col, Rational::zero());
            for c in (col + 1)..n {
                let cur = m.get(r, c).clone();
                let pv = m.get(col, c).clone();
                m.set(r, c, &cur - &(&factor * &pv));
            }
        }
    }

    if sign_neg { Ok(-det) } else { Ok(det) }
}

/// Exact Reduced Row Echelon Form (`RREF`) via Gauss-Jordan elimination.
///
/// Returns `(rref_matrix, pivot_columns)`.
pub fn rref_exact(a: &Matrix<Rational>) -> (Matrix<Rational>, Vec<usize>) {
    let mut m = a.clone();
    let mut pivots = Vec::new();
    let mut lead_row = 0usize;

    for col in 0..m.cols {
        if lead_row >= m.rows {
            break;
        }
        let Some(pivot_row) = (lead_row..m.rows).find(|&r| !m.get(r, col).is_zero()) else {
            continue;
        };
        if pivot_row != lead_row {
            for c in 0..m.cols {
                let tmp = m.get(lead_row, c).clone();
                let swapped = m.get(pivot_row, c).clone();
                m.set(lead_row, c, swapped);
                m.set(pivot_row, c, tmp);
            }
        }
        let pivot = m.get(lead_row, col).clone();
        let inv_pivot = rat_inv(&pivot).expect("nonzero pivot");
        for c in col..m.cols {
            let v = m.get(lead_row, c).clone();
            m.set(lead_row, c, &v * &inv_pivot);
        }
        for r in 0..m.rows {
            if r == lead_row {
                continue;
            }
            let factor = m.get(r, col).clone();
            if factor.is_zero() {
                continue;
            }
            m.set(r, col, Rational::zero());
            for c in (col + 1)..m.cols {
                let cur = m.get(r, c).clone();
                let pv = m.get(lead_row, c).clone();
                m.set(r, c, &cur - &(&factor * &pv));
            }
        }
        pivots.push(col);
        lead_row += 1;
    }

    (m, pivots)
}

/// Exact matrix rank (`dim(col(A))`).
pub fn rank_exact(a: &Matrix<Rational>) -> usize {
    rref_exact(a).1.len()
}

/// Exact matrix inverse `A⁻¹` via Gauss-Jordan elimination on `[A | I]`.
///
/// Returns [`LinalgError::SingularMatrix`] when `det(A) == 0`.
pub fn inv_exact(a: &Matrix<Rational>) -> Result<Matrix<Rational>, LinalgError> {
    if !a.is_square() {
        return Err(LinalgError::NotSquare {
            rows: a.rows,
            cols: a.cols,
        });
    }
    let n = a.rows;
    let mut aug_data = Vec::with_capacity(n * 2 * n);
    for r in 0..n {
        for c in 0..n {
            aug_data.push(a.get(r, c).clone());
        }
        for c in 0..n {
            aug_data.push(if r == c {
                Rational::one()
            } else {
                Rational::zero()
            });
        }
    }
    let aug = Matrix::from_vec(n, 2 * n, aug_data)?;
    let (reduced, pivots) = rref_exact(&aug);
    if pivots.len() < n || pivots[..n].iter().enumerate().any(|(i, &p)| p != i) {
        return Err(LinalgError::SingularMatrix);
    }

    let mut inv_data = Vec::with_capacity(n * n);
    for r in 0..n {
        for c in 0..n {
            inv_data.push(reduced.get(r, n + c).clone());
        }
    }
    Matrix::from_vec(n, n, inv_data)
}

/// Exact basis of the nullspace `{ x : A * x = 0 }`.
///
/// Returns one basis vector (`Vec<Rational>` of length `a.cols()`) per free variable.
pub fn nullspace_exact(a: &Matrix<Rational>) -> Vec<Vec<Rational>> {
    let (rref, pivots) = rref_exact(a);
    let mut is_pivot = vec![false; a.cols];
    for &p in &pivots {
        is_pivot[p] = true;
    }
    let mut basis = Vec::new();
    for free_col in 0..a.cols {
        if is_pivot[free_col] {
            continue;
        }
        let mut vec = vec![Rational::zero(); a.cols];
        vec[free_col] = Rational::one();
        for (row_idx, &p_col) in pivots.iter().enumerate() {
            let entry = rref.get(row_idx, free_col);
            if !entry.is_zero() {
                vec[p_col] = -entry.clone();
            }
        }
        basis.push(vec);
    }
    basis
}

/// Exact linear system solver `A * x = b`.
///
/// Accepts `b` as an `n × 1` column vector or `1 × n` row vector (or general `n × k` RHS matrix)
/// and returns the unique exact solution `x` with matching shape (`1 × n` if `b` was `1 × n`,
/// otherwise `n × k`). Returns [`LinalgError::SingularMatrix`] if inconsistent or non-unique.
pub fn matsolve_exact(
    a: &Matrix<Rational>,
    b: &Matrix<Rational>,
) -> Result<Matrix<Rational>, LinalgError> {
    if !a.is_square() {
        return Err(LinalgError::NotSquare {
            rows: a.rows,
            cols: a.cols,
        });
    }
    let n = a.rows;
    let row_vec_b = b.rows == 1 && b.cols == n && n > 1;
    let b_mat = if row_vec_b { b.transpose() } else { b.clone() };
    if b_mat.rows != n {
        return Err(LinalgError::DimensionMismatch(format!(
            "matsolve expects RHS with {n} rows, got {}×{}",
            b.rows, b.cols
        )));
    }
    let k = b_mat.cols;
    let mut aug_data = Vec::with_capacity(n * (n + k));
    for r in 0..n {
        for c in 0..n {
            aug_data.push(a.get(r, c).clone());
        }
        for c in 0..k {
            aug_data.push(b_mat.get(r, c).clone());
        }
    }
    let aug = Matrix::from_vec(n, n + k, aug_data)?;
    let (reduced, pivots) = rref_exact(&aug);
    if pivots.len() < n || pivots[..n].iter().enumerate().any(|(i, &p)| p != i) {
        return Err(LinalgError::SingularMatrix);
    }
    let mut sol = Vec::with_capacity(n * k);
    for r in 0..n {
        for c in 0..k {
            sol.push(reduced.get(r, n + c).clone());
        }
    }
    if row_vec_b {
        Matrix::from_vec(1, n, sol)
    } else {
        Matrix::from_vec(n, k, sol)
    }
}

/// Exact vector dot product `u · v` (accepts row `1 × n` or column `n × 1` vectors of equal length).
pub fn dot_exact(u: &[Rational], v: &[Rational]) -> Result<Rational, LinalgError> {
    if u.is_empty() || u.len() != v.len() {
        return Err(LinalgError::InvalidVectorLength(format!(
            "dot product requires equal non-empty lengths, got {} and {}",
            u.len(),
            v.len()
        )));
    }
    let mut acc = Rational::zero();
    for (a, b) in u.iter().zip(v.iter()) {
        acc = acc + (a * b);
    }
    Ok(acc)
}

/// Exact 3D vector cross product `u × v`.
pub fn cross_exact(u: &[Rational], v: &[Rational]) -> Result<[Rational; 3], LinalgError> {
    if u.len() != 3 || v.len() != 3 {
        return Err(LinalgError::InvalidVectorLength(format!(
            "cross product requires 3D vectors, got lengths {} and {}",
            u.len(),
            v.len()
        )));
    }
    let c0 = (&u[1] * &v[2]) - (&u[2] * &v[1]);
    let c1 = (&u[2] * &v[0]) - (&u[0] * &v[2]);
    let c2 = (&u[0] * &v[1]) - (&u[1] * &v[0]);
    Ok([c0, c1, c2])
}

/// Exact squared Euclidean (vector) / Frobenius (matrix) norm `∑ v_i^2`.
pub fn norm_sq_exact(entries: &[Rational]) -> Rational {
    let mut acc = Rational::zero();
    for v in entries {
        acc = acc + (v * v);
    }
    acc
}
