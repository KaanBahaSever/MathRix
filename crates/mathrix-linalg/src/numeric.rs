//! Pure-Rust numerically stable `f64` matrix decompositions:
//! - Partial-pivoted `P * A = L * U`
//! - Householder `A = Q * R`
//! - One-sided Jacobi `A = U * diag(s) * Vᵀ`
//! - Hessenberg + Francis implicit double-shift QR eigenvalues for general real `n × n` matrices

use crate::{LinalgError, Matrix};

impl Matrix<f64> {
    /// Creates an `n × n` `f64` identity matrix.
    pub fn identity_f64(n: usize) -> Result<Self, LinalgError> {
        if n == 0 {
            return Err(LinalgError::DimensionMismatch(
                "identity matrix size must be >= 1".to_owned(),
            ));
        }
        let mut data = vec![0.0; n * n];
        for i in 0..n {
            data[i * n + i] = 1.0;
        }
        Self::from_vec(n, n, data)
    }

    /// Standard `f64` matrix multiplication `self * rhs`.
    pub fn mul_f64(&self, rhs: &Self) -> Result<Self, LinalgError> {
        if self.cols != rhs.rows {
            return Err(LinalgError::DimensionMismatch(format!(
                "cannot multiply {}×{} by {}×{}",
                self.rows, self.cols, rhs.rows, rhs.cols
            )));
        }
        let mut data = vec![0.0; self.rows * rhs.cols];
        for i in 0..self.rows {
            for k in 0..self.cols {
                let aik = *self.get(i, k);
                if aik == 0.0 {
                    continue;
                }
                for j in 0..rhs.cols {
                    data[i * rhs.cols + j] += aik * *rhs.get(k, j);
                }
            }
        }
        Self::from_vec(self.rows, rhs.cols, data)
    }
}

/// Partial-pivoted LU factorization `P * A = L * U`.
#[derive(Clone, Debug)]
pub struct LuResult {
    /// Permutation matrix `P`.
    pub p: Matrix<f64>,
    /// Unit lower-triangular factor `L`.
    pub l: Matrix<f64>,
    /// Upper-triangular factor `U`.
    pub u: Matrix<f64>,
}

/// Computes partial-pivoted LU factorization `P * A = L * U` for square `n × n` matrix `A`.
pub fn lu_numeric(a: &Matrix<f64>) -> Result<LuResult, LinalgError> {
    if !a.is_square() {
        return Err(LinalgError::NotSquare {
            rows: a.rows,
            cols: a.cols,
        });
    }
    let n = a.rows;
    let mut u = a.clone();
    let mut l = Matrix::identity_f64(n)?;
    let mut perm: Vec<usize> = (0..n).collect();

    for k in 0..n {
        let mut pivot_row = k;
        let mut max_val = u.get(k, k).abs();
        for r in (k + 1)..n {
            let v = u.get(r, k).abs();
            if v > max_val {
                max_val = v;
                pivot_row = r;
            }
        }
        if pivot_row != k {
            perm.swap(k, pivot_row);
            for c in k..n {
                let tmp = *u.get(k, c);
                let sw = *u.get(pivot_row, c);
                u.set(k, c, sw);
                u.set(pivot_row, c, tmp);
            }
            for c in 0..k {
                let tmp = *l.get(k, c);
                let sw = *l.get(pivot_row, c);
                l.set(k, c, sw);
                l.set(pivot_row, c, tmp);
            }
        }
        let pivot = *u.get(k, k);
        if pivot.abs() < 1e-15 {
            continue;
        }
        for r in (k + 1)..n {
            let factor = *u.get(r, k) / pivot;
            l.set(r, k, factor);
            u.set(r, k, 0.0);
            for c in (k + 1)..n {
                let val = *u.get(r, c) - factor * *u.get(k, c);
                u.set(r, c, val);
            }
        }
    }

    let mut p_data = vec![0.0; n * n];
    for (row, &orig_row) in perm.iter().enumerate() {
        p_data[row * n + orig_row] = 1.0;
    }
    let p = Matrix::from_vec(n, n, p_data)?;
    Ok(LuResult { p, l, u })
}

/// Householder QR factorization `A = Q * R`.
#[derive(Clone, Debug)]
pub struct QrResult {
    /// Orthogonal `m × m` matrix `Q` (`Qᵀ Q = I`).
    pub q: Matrix<f64>,
    /// Upper-triangular `m × n` matrix `R`.
    pub r: Matrix<f64>,
}

/// Computes numerically stable Householder QR factorization `A = Q * R` for any `m × n` matrix `A`.
pub fn qr_numeric(a: &Matrix<f64>) -> Result<QrResult, LinalgError> {
    let m = a.rows;
    let n = a.cols;
    let mut r = a.clone();
    let mut q = Matrix::identity_f64(m)?;
    let steps = m.min(n);

    for k in 0..steps {
        let mut norm_sq = 0.0;
        for i in k..m {
            let v = *r.get(i, k);
            norm_sq += v * v;
        }
        let norm = norm_sq.sqrt();
        if norm < 1e-15 {
            continue;
        }
        let x0 = *r.get(k, k);
        let sign = if x0 >= 0.0 { 1.0 } else { -1.0 };
        let alpha = -sign * norm;

        let mut v = vec![0.0; m - k];
        v[0] = x0 - alpha;
        for i in (k + 1)..m {
            v[i - k] = *r.get(i, k);
        }
        let v_norm_sq: f64 = v.iter().map(|x| x * x).sum();
        if v_norm_sq < 1e-30 {
            continue;
        }
        let beta = 2.0 / v_norm_sq;

        // Apply `H_k` from the left to `R[k..m, k..n]`.
        for j in k..n {
            let mut dot = 0.0;
            for i in k..m {
                dot += v[i - k] * *r.get(i, j);
            }
            let scale = beta * dot;
            for i in k..m {
                let updated = *r.get(i, j) - scale * v[i - k];
                r.set(i, j, updated);
            }
        }
        for i in (k + 1)..m {
            r.set(i, k, 0.0);
        }

        // Accumulate `Q = Q * H_k` on columns `k..m`.
        for i in 0..m {
            let mut dot = 0.0;
            for j in k..m {
                dot += *q.get(i, j) * v[j - k];
            }
            let scale = beta * dot;
            for j in k..m {
                let updated = *q.get(i, j) - scale * v[j - k];
                q.set(i, j, updated);
            }
        }
    }

    Ok(QrResult { q, r })
}

/// Thin Singular Value Decomposition `A = U * diag(s) * Vᵀ`.
#[derive(Clone, Debug)]
pub struct SvdResult {
    /// Left singular vectors `U` (`m × k`, orthonormal columns, `k = min(m, n)`).
    pub u: Matrix<f64>,
    /// Non-negative singular values sorted descending (`len == k`).
    pub s: Vec<f64>,
    /// Transposed right singular vectors `Vᵀ` (`k × n`, orthonormal rows).
    pub vt: Matrix<f64>,
}

/// Computes thin SVD `A = U * diag(s) * Vᵀ` via one-sided Jacobi orthogonalization.
pub fn svd_numeric(a: &Matrix<f64>) -> Result<SvdResult, LinalgError> {
    if a.rows < a.cols {
        // Transpose, compute thin SVD of `Aᵀ = U' Σ V'ᵀ`, then `A = V' Σ U'ᵀ`.
        let at = a.transpose();
        let res = svd_tall_jacobi(&at)?;
        return Ok(SvdResult {
            u: res.vt.transpose(),
            s: res.s,
            vt: res.u.transpose(),
        });
    }
    svd_tall_jacobi(a)
}

fn svd_tall_jacobi(a: &Matrix<f64>) -> Result<SvdResult, LinalgError> {
    let m = a.rows;
    let n = a.cols;
    // `b` starts as `A`; we apply right Jacobi rotations so columns of `b` become orthogonal:
    // `B = A * V = U * diag(s)`.
    let mut b = a.clone();
    let mut v = Matrix::identity_f64(n)?;

    let max_sweeps = 60usize;
    let eps = 1e-14;

    for _sweep in 0..max_sweeps {
        let mut converged = true;
        for p in 0..n {
            for q in (p + 1)..n {
                let mut app = 0.0;
                let mut aqq = 0.0;
                let mut apq = 0.0;
                for i in 0..m {
                    let bp = *b.get(i, p);
                    let bq = *b.get(i, q);
                    app += bp * bp;
                    aqq += bq * bq;
                    apq += bp * bq;
                }
                if apq.abs() <= eps * (app * aqq).sqrt() {
                    continue;
                }
                converged = false;
                let tau = (aqq - app) / (2.0 * apq);
                let t = if tau >= 0.0 {
                    1.0 / (tau + tau.hypot(1.0))
                } else {
                    -1.0 / (-tau + tau.hypot(1.0))
                };
                let c = 1.0 / t.hypot(1.0);
                let s = c * t;

                for i in 0..m {
                    let bp = *b.get(i, p);
                    let bq = *b.get(i, q);
                    b.set(i, p, c * bp - s * bq);
                    b.set(i, q, s * bp + c * bq);
                }
                for i in 0..n {
                    let vp = *v.get(i, p);
                    let vq = *v.get(i, q);
                    v.set(i, p, c * vp - s * vq);
                    v.set(i, q, s * vp + c * vq);
                }
            }
        }
        if converged {
            break;
        }
    }

    // Extract column norms as singular values and sort descending.
    let mut norms: Vec<(usize, f64)> = (0..n)
        .map(|j| {
            let mut sum = 0.0;
            for i in 0..m {
                let val = *b.get(i, j);
                sum += val * val;
            }
            (j, sum.sqrt())
        })
        .collect();
    norms.sort_by(|a, b| b.1.total_cmp(&a.1));

    let mut s_vals = Vec::with_capacity(n);
    let mut u_data = vec![0.0; m * n];
    let mut vt_data = vec![0.0; n * n];

    for (new_col, &(old_col, sigma)) in norms.iter().enumerate() {
        s_vals.push(sigma);
        if sigma > 1e-14 {
            for i in 0..m {
                u_data[i * n + new_col] = *b.get(i, old_col) / sigma;
            }
        }
        for i in 0..n {
            vt_data[new_col * n + i] = *v.get(i, old_col);
        }
    }

    // Orthonormalize any zero-singular-value columns of `U` via modified Gram-Schmidt.
    for col in 0..n {
        if s_vals[col] > 1e-14 {
            continue;
        }
        for candidate_row in 0..m {
            let mut w = vec![0.0; m];
            w[candidate_row] = 1.0;
            for prev in 0..col {
                let mut dot = 0.0;
                for i in 0..m {
                    dot += w[i] * u_data[i * n + prev];
                }
                for i in 0..m {
                    w[i] -= dot * u_data[i * n + prev];
                }
            }
            let wn: f64 = w.iter().map(|x| x * x).sum::<f64>().sqrt();
            if wn > 1e-10 {
                for i in 0..m {
                    u_data[i * n + col] = w[i] / wn;
                }
                break;
            }
        }
    }

    Ok(SvdResult {
        u: Matrix::from_vec(m, n, u_data)?,
        s: s_vals,
        vt: Matrix::from_vec(n, n, vt_data)?,
    })
}

/// Computes all `n` complex eigenvalues `(re, im)` of a general real `n × n` matrix via
/// Householder Hessenberg reduction followed by Francis implicit double-shift QR iteration.
pub fn eig_numeric(a: &Matrix<f64>) -> Result<Vec<(f64, f64)>, LinalgError> {
    if !a.is_square() {
        return Err(LinalgError::NotSquare {
            rows: a.rows,
            cols: a.cols,
        });
    }
    let n = a.rows;
    if n == 1 {
        return Ok(vec![(*a.get(0, 0), 0.0)]);
    }

    let mut h = hessenberg_reduce(a);
    let mut eigs = Vec::with_capacity(n);

    let eps = 1e-13;
    let mut hi = n;
    let mut iter_count = 0usize;
    let max_iters = 80 * n;

    while hi > 0 {
        if hi == 1 {
            eigs.push((*h.get(0, 0), 0.0));
            break;
        }
        if hi == 2 {
            push_2x2_eigs(&h, 0, &mut eigs);
            break;
        }

        // Deflate any tiny subdiagonal entry `h[hi - 1, hi - 2]`.
        let mut split = 0usize;
        for i in (1..hi).rev() {
            let scale = h.get(i - 1, i - 1).abs() + h.get(i, i).abs();
            let tol = if scale > 0.0 { eps * scale } else { eps };
            if h.get(i, i - 1).abs() <= tol {
                h.set(i, i - 1, 0.0);
                split = i;
                break;
            }
        }

        if split == hi - 1 {
            eigs.push((*h.get(hi - 1, hi - 1), 0.0));
            hi -= 1;
            iter_count = 0;
            continue;
        }
        if split == hi - 2 {
            push_2x2_eigs(&h, hi - 2, &mut eigs);
            hi -= 2;
            iter_count = 0;
            continue;
        }

        iter_count += 1;
        if iter_count > max_iters {
            // Fallback: extract remaining diagonal/2×2 blocks safely without looping forever.
            let mut idx = 0usize;
            while idx < hi {
                if idx + 1 < hi && h.get(idx + 1, idx).abs() > 1e-10 {
                    push_2x2_eigs(&h, idx, &mut eigs);
                    idx += 2;
                } else {
                    eigs.push((*h.get(idx, idx), 0.0));
                    idx += 1;
                }
            }
            break;
        }

        // Francis implicit double-shift QR step on active block `H[split..hi, split..hi]`.
        let (s, t) = if iter_count % 10 == 0 {
            // Exceptional Wilkinson-style shift breaks cyclic stagnation (e.g. permutation/rotation matrices).
            let w = h.get(hi - 1, hi - 2).abs() + h.get(hi - 2, hi - 3).abs();
            (1.5 * w, w * w)
        } else {
            let a11 = *h.get(hi - 2, hi - 2);
            let a12 = *h.get(hi - 2, hi - 1);
            let a21 = *h.get(hi - 1, hi - 2);
            let a22 = *h.get(hi - 1, hi - 1);
            (a11 + a22, a11 * a22 - a12 * a21)
        };

        francis_double_shift_step(&mut h, split, hi, s, t);
    }

    // Deterministic ordering: descending real part, then descending imaginary part.
    eigs.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)));
    Ok(eigs)
}

fn push_2x2_eigs(h: &Matrix<f64>, i: usize, out: &mut Vec<(f64, f64)>) {
    let a = *h.get(i, i);
    let b = *h.get(i, i + 1);
    let c = *h.get(i + 1, i);
    let d = *h.get(i + 1, i + 1);
    let tr = a + d;
    let diff = a - d;
    let disc = diff * diff + 4.0 * b * c;
    if disc >= 0.0 {
        let sd = disc.sqrt();
        out.push((f64::midpoint(tr, sd), 0.0));
        out.push((0.5 * (tr - sd), 0.0));
    } else {
        let im = 0.5 * (-disc).sqrt();
        out.push((0.5 * tr, im));
        out.push((0.5 * tr, -im));
    }
}

fn hessenberg_reduce(a: &Matrix<f64>) -> Matrix<f64> {
    let n = a.rows;
    let mut h = a.clone();
    if n <= 2 {
        return h;
    }
    for k in 0..(n - 2) {
        let m = n - k - 1;
        let mut x = vec![0.0; m];
        let mut norm_sq = 0.0;
        for (i, slot) in x.iter_mut().enumerate() {
            let v = *h.get(k + 1 + i, k);
            *slot = v;
            norm_sq += v * v;
        }
        let norm = norm_sq.sqrt();
        if norm < 1e-15 {
            continue;
        }
        let sign = if x[0] >= 0.0 { 1.0 } else { -1.0 };
        x[0] += sign * norm;
        let v_norm_sq: f64 = x.iter().map(|v| v * v).sum();
        if v_norm_sq < 1e-30 {
            continue;
        }
        let beta = 2.0 / v_norm_sq;

        // Left multiply: `H[k+1..n, k..n] = (I - beta v v^T) H[k+1..n, k..n]`
        for j in k..n {
            let mut dot = 0.0;
            for (i, &xi) in x.iter().enumerate() {
                dot += xi * *h.get(k + 1 + i, j);
            }
            let scale = beta * dot;
            for (i, &xi) in x.iter().enumerate() {
                let v = *h.get(k + 1 + i, j) - scale * xi;
                h.set(k + 1 + i, j, v);
            }
        }
        for i in (k + 2)..n {
            h.set(i, k, 0.0);
        }

        // Right multiply: `H[0..n, k+1..n] = H[0..n, k+1..n] (I - beta v v^T)`
        for i in 0..n {
            let mut dot = 0.0;
            for (j, &xj) in x.iter().enumerate() {
                dot += *h.get(i, k + 1 + j) * xj;
            }
            let scale = beta * dot;
            for (j, &xj) in x.iter().enumerate() {
                let v = *h.get(i, k + 1 + j) - scale * xj;
                h.set(i, k + 1 + j, v);
            }
        }
    }
    h
}

fn francis_double_shift_step(h: &mut Matrix<f64>, lo: usize, hi: usize, s: f64, t: f64) {
    let n = h.rows;
    let h00 = *h.get(lo, lo);
    let h01 = *h.get(lo, lo + 1);
    let h10 = *h.get(lo + 1, lo);
    let h11 = *h.get(lo + 1, lo + 1);
    let h21 = *h.get(lo + 2, lo + 1);

    let mut x = h00 * h00 + h01 * h10 - s * h00 + t;
    let mut y = h10 * (h00 + h11 - s);
    let mut z = h10 * h21;

    for k in lo..(hi - 2) {
        let (v0, v1, v2, beta) = householder3(x, y, z);
        if beta > 0.0 {
            let q = if k > lo { k - 1 } else { lo };
            // Left multiply on rows `k..k+3`, cols `q..n`.
            for j in q..n {
                let dot = v0 * *h.get(k, j) + v1 * *h.get(k + 1, j) + v2 * *h.get(k + 2, j);
                let sc = beta * dot;
                h.set(k, j, *h.get(k, j) - sc * v0);
                h.set(k + 1, j, *h.get(k + 1, j) - sc * v1);
                h.set(k + 2, j, *h.get(k + 2, j) - sc * v2);
            }
            // Right multiply on rows `0..min(k+4, hi)`, cols `k..k+3`.
            let r_end = (k + 4).min(hi);
            for i in 0..r_end {
                let dot = *h.get(i, k) * v0 + *h.get(i, k + 1) * v1 + *h.get(i, k + 2) * v2;
                let sc = beta * dot;
                h.set(i, k, *h.get(i, k) - sc * v0);
                h.set(i, k + 1, *h.get(i, k + 1) - sc * v1);
                h.set(i, k + 2, *h.get(i, k + 2) - sc * v2);
            }
        }
        x = *h.get(k + 1, k);
        y = *h.get(k + 2, k);
        if k + 3 < hi {
            z = *h.get(k + 3, k);
        }
    }

    // Final 2×2 Householder reflector at `(hi - 2, hi - 1)`.
    let (v0, v1, beta) = householder2(x, y);
    if beta > 0.0 {
        let k = hi - 2;
        for j in (k - 1)..n {
            let dot = v0 * *h.get(k, j) + v1 * *h.get(k + 1, j);
            let sc = beta * dot;
            h.set(k, j, *h.get(k, j) - sc * v0);
            h.set(k + 1, j, *h.get(k + 1, j) - sc * v1);
        }
        for i in 0..hi {
            let dot = *h.get(i, k) * v0 + *h.get(i, k + 1) * v1;
            let sc = beta * dot;
            h.set(i, k, *h.get(i, k) - sc * v0);
            h.set(i, k + 1, *h.get(i, k + 1) - sc * v1);
        }
    }
}

fn householder3(x: f64, y: f64, z: f64) -> (f64, f64, f64, f64) {
    let sigma = y * y + z * z;
    if sigma == 0.0 {
        return (1.0, 0.0, 0.0, 0.0);
    }
    let mu = (x * x + sigma).sqrt();
    let v0 = if x <= 0.0 { x - mu } else { -sigma / (x + mu) };
    let beta = 2.0 * v0 * v0 / (sigma + v0 * v0);
    (1.0, y / v0, z / v0, beta)
}

fn householder2(x: f64, y: f64) -> (f64, f64, f64) {
    if y == 0.0 {
        return (1.0, 0.0, 0.0);
    }
    let mu = x.hypot(y);
    let v0 = if x <= 0.0 {
        x - mu
    } else {
        -(y * y) / (x + mu)
    };
    let beta = 2.0 * v0 * v0 / (y * y + v0 * v0);
    (1.0, y / v0, beta)
}
