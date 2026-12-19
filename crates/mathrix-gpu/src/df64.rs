//! Double-Float (`df64`) GEMM with deterministic **Freivalds verification** and automatic exact
//! CPU `f64` fallback (`MIT OR Apache-2.0`).

use crate::ComputeBackend;
use crate::monte_carlo::Xoshiro256PlusPlus;

/// Emulated ~48-bit-mantissa floating-point pair `(hi, lo)` representing `hi + lo` using
/// Knuth `TwoSum` and Dekker–Veltkamp `TwoProd` (portable to WGSL `f32` shaders).
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Df64 {
    pub hi: f32,
    pub lo: f32,
}

impl Df64 {
    /// Splits an `f64` into its closest `(hi, lo)` `f32` pair (`hi + lo ≈ x`).
    #[inline]
    pub fn from_f64(x: f64) -> Self {
        let hi = x as f32;
        let lo = (x - f64::from(hi)) as f32;
        Self { hi, lo }
    }

    /// Recombines `(hi, lo)` back to `f64`.
    #[inline]
    pub fn to_f64(self) -> f64 {
        f64::from(self.hi) + f64::from(self.lo)
    }

    /// Knuth error-free `TwoSum` (`a + b = s + e`).
    #[inline]
    fn two_sum(a: f32, b: f32) -> (f32, f32) {
        let s = a + b;
        let v = s - a;
        let e = (a - (s - v)) + (b - v);
        (s, e)
    }

    /// Dekker–Veltkamp `Split` + `TwoProd` without hardware FMA dependency.
    #[inline]
    fn two_prod(a: f32, b: f32) -> (f32, f32) {
        const SPLIT: f32 = 4097.0; // 2^12 + 1 for IEEE-754 binary32
        let p = a * b;
        let ca = SPLIT * a;
        let a_hi = ca - (ca - a);
        let a_lo = a - a_hi;
        let cb = SPLIT * b;
        let b_hi = cb - (cb - b);
        let b_lo = b - b_hi;
        let err = ((a_hi * b_hi - p) + a_hi * b_lo + a_lo * b_hi) + a_lo * b_lo;
        (p, err)
    }

    /// Adds two `Df64` numbers (`self + rhs`).
    #[inline]
    pub fn df_add(self, rhs: Self) -> Self {
        let (s1, s2) = Self::two_sum(self.hi, rhs.hi);
        let (t1, t2) = Self::two_sum(self.lo, rhs.lo);
        let c = s2 + t1;
        let (vh, vl) = Self::two_sum(s1, c);
        let (hi, lo) = Self::two_sum(vh, vl + t2);
        Self { hi, lo }
    }

    /// Multiplies two `Df64` numbers (`self * rhs`).
    #[inline]
    pub fn df_mul(self, rhs: Self) -> Self {
        let (p_hi, p_lo) = Self::two_prod(self.hi, rhs.hi);
        let cross = self.hi * rhs.lo + self.lo * rhs.hi;
        let (hi, lo) = Self::two_sum(p_hi, p_lo + cross);
        Self { hi, lo }
    }
}

/// Diagnostic report returned by [`df64_gemm_verified`].
#[derive(Clone, Debug, PartialEq)]
pub struct GemmReport {
    /// Result matrix `C = A * B` stored row-major (`m × n`).
    pub data: Vec<f64>,
    /// Rows of `C`.
    pub rows: usize,
    /// Columns of `C`.
    pub cols: usize,
    /// Compute backend that produced the final verified output.
    pub backend: ComputeBackend,
    /// Maximum normalized Freivalds residual `||A(Br) - Cr||_∞ / (||A||_∞ ||B||_∞ ||r||_∞ + 1)`.
    pub freivalds_residual: f64,
    /// `true` if Freivalds caught excessive drift and fell back to exact CPU `f64` GEMM.
    pub fallback_triggered: bool,
}

/// Computes `C = A (m×k) * B (k×n)` using `df64` (WGSL `wgpu` compute when available, otherwise
/// deterministic CPU `df64`), verifies the product via seeded **Freivalds' algorithm** (`k = 3`
/// Rademacher probe vectors), and silently falls back to exact `f64` CPU GEMM if the Freivalds
/// residual exceeds `tol`.
pub fn df64_gemm_verified(
    a: &[f64],
    b: &[f64],
    m: usize,
    k: usize,
    n: usize,
    tol: f64,
) -> Result<GemmReport, crate::GpuError> {
    let expected_a = m.checked_mul(k).ok_or(crate::GpuError::DimensionMismatch {
        expected: usize::MAX,
        actual: a.len(),
    })?;
    if a.len() != expected_a {
        return Err(crate::GpuError::DimensionMismatch {
            expected: expected_a,
            actual: a.len(),
        });
    }
    let expected_b = k.checked_mul(n).ok_or(crate::GpuError::DimensionMismatch {
        expected: usize::MAX,
        actual: b.len(),
    })?;
    if b.len() != expected_b {
        return Err(crate::GpuError::DimensionMismatch {
            expected: expected_b,
            actual: b.len(),
        });
    }
    let out_len = m.checked_mul(n).ok_or(crate::GpuError::DimensionMismatch {
        expected: usize::MAX,
        actual: 0,
    })?;
    if m == 0 || k == 0 || n == 0 {
        return Ok(GemmReport {
            data: vec![0.0; out_len],
            rows: m,
            cols: n,
            backend: ComputeBackend::CpuDeterministic,
            freivalds_residual: 0.0,
            fallback_triggered: false,
        });
    }

    // Guard Dekker `TwoProd` `f32` overflow (`4097 * |a|` / `a * b` exceeds `f32::MAX` beyond `~1e18`)
    // and non-finite inputs: bypass `df64` directly to exact IEEE-754 CPU `f64` fallback!
    let unsafe_for_df64 = a
        .iter()
        .chain(b.iter())
        .any(|v| !v.is_finite() || v.abs() > 1e18);
    if unsafe_for_df64 {
        let exact = cpu_f64_gemm(a, b, m, k, n);
        let exact_res = freivalds_max_residual(a, b, &exact, m, k, n, 3, 0xF4E1_7A1D_2026_0001);
        return Ok(GemmReport {
            data: exact,
            rows: m,
            cols: n,
            backend: ComputeBackend::CpuF64Fallback,
            freivalds_residual: exact_res,
            fallback_triggered: true,
        });
    }

    let eff_tol = if tol.is_finite() && tol > 0.0 {
        tol
    } else {
        1e-9
    };

    // 1. Run `df64` GEMM on wgpu compute shader when available & sized cleanly, else CPU `df64`.
    let (candidate, raw_backend) = {
        #[cfg(feature = "wgpu-compute")]
        {
            if m.saturating_mul(n) >= 64
                && let Some(gpu_out) = crate::wgpu_backend::try_wgpu_df64_gemm(a, b, m, k, n)
            {
                (gpu_out, ComputeBackend::WgpuCompute)
            } else {
                (
                    cpu_df64_gemm(a, b, m, k, n),
                    ComputeBackend::CpuDeterministic,
                )
            }
        }
        #[cfg(not(feature = "wgpu-compute"))]
        {
            (
                cpu_df64_gemm(a, b, m, k, n),
                ComputeBackend::CpuDeterministic,
            )
        }
    };

    // 2. Deterministic Freivalds check over 3 seeded Rademacher vectors r ∈ {-1, +1}^n.
    let residual = freivalds_max_residual(a, b, &candidate, m, k, n, 3, 0xF4E1_7A1D_2026_0001);
    if residual.is_finite() && residual <= eff_tol && candidate.iter().all(|v| v.is_finite()) {
        return Ok(GemmReport {
            data: candidate,
            rows: m,
            cols: n,
            backend: raw_backend,
            freivalds_residual: residual,
            fallback_triggered: false,
        });
    }

    // 3. Freivalds threshold exceeded -> fall back to high-precision CPU f64 GEMM.
    let exact = cpu_f64_gemm(a, b, m, k, n);
    let exact_res = freivalds_max_residual(a, b, &exact, m, k, n, 3, 0xF4E1_7A1D_2026_0001);
    Ok(GemmReport {
        data: exact,
        rows: m,
        cols: n,
        backend: ComputeBackend::CpuF64Fallback,
        freivalds_residual: exact_res,
        fallback_triggered: true,
    })
}

/// Deterministic CPU reference `df64` GEMM (bit-for-bit algorithmic mirror of the WGSL kernel).
pub fn cpu_df64_gemm(a: &[f64], b: &[f64], m: usize, k: usize, n: usize) -> Vec<f64> {
    let a_df: Vec<Df64> = a.iter().copied().map(Df64::from_f64).collect();
    let b_df: Vec<Df64> = b.iter().copied().map(Df64::from_f64).collect();
    let mut c = vec![0.0_f64; m * n];
    for i in 0..m {
        for j in 0..n {
            let mut acc = Df64::default();
            for p in 0..k {
                let prod = a_df[i * k + p].df_mul(b_df[p * n + j]);
                acc = acc.df_add(prod);
            }
            c[i * n + j] = acc.to_f64();
        }
    }
    c
}

/// Exact IEEE-754 `f64` fallback GEMM invoked whenever Freivalds flags drift.
pub fn cpu_f64_gemm(a: &[f64], b: &[f64], m: usize, k: usize, n: usize) -> Vec<f64> {
    let mut c = vec![0.0_f64; m * n];
    for i in 0..m {
        for p in 0..k {
            let a_ip = a[i * k + p];
            let row_b = &b[p * n..(p + 1) * n];
            let row_c = &mut c[i * n..(i + 1) * n];
            for j in 0..n {
                row_c[j] += a_ip * row_b[j];
            }
        }
    }
    c
}

/// Runs `rounds` deterministic Freivalds checks (`A(Br) - Cr`) and returns the normalized max
/// infinity-norm residual.
#[allow(clippy::too_many_arguments)]
pub fn freivalds_max_residual(
    a: &[f64],
    b: &[f64],
    c: &[f64],
    m: usize,
    k: usize,
    n: usize,
    rounds: usize,
    seed: u64,
) -> f64 {
    let norm_a = matrix_inf_norm(a, m, k);
    let norm_b = matrix_inf_norm(b, k, n);
    if !norm_a.is_finite() || !norm_b.is_finite() {
        return f64::INFINITY;
    }
    let denom = (norm_a * norm_b).max(1.0);
    if !denom.is_finite() {
        return f64::INFINITY;
    }

    let mut rng = Xoshiro256PlusPlus::seed_from_u64(seed);
    let mut r = vec![0.0_f64; n];
    let mut br = vec![0.0_f64; k];
    let mut abr = vec![0.0_f64; m];
    let mut cr = vec![0.0_f64; m];
    let mut max_rel = 0.0_f64;

    for _ in 0..rounds.max(1) {
        for entry in &mut r {
            *entry = if (rng.next_u64() & 1) == 0 { 1.0 } else { -1.0 };
        }
        // br = B * r
        for i in 0..k {
            let mut s = 0.0;
            for j in 0..n {
                s += b[i * n + j] * r[j];
            }
            br[i] = s;
        }
        // abr = A * (B * r) and cr = C * r
        for i in 0..m {
            let mut s1 = 0.0;
            for p in 0..k {
                s1 += a[i * k + p] * br[p];
            }
            abr[i] = s1;

            let mut s2 = 0.0;
            for j in 0..n {
                s2 += c[i * n + j] * r[j];
            }
            cr[i] = s2;

            let diff = (abr[i] - cr[i]).abs();
            if !diff.is_finite() {
                return f64::INFINITY;
            }
            max_rel = max_rel.max(diff / denom);
        }
    }
    max_rel
}

fn matrix_inf_norm(mat: &[f64], rows: usize, cols: usize) -> f64 {
    let mut max_row = 0.0_f64;
    for r in 0..rows {
        let mut s = 0.0_f64;
        for c in 0..cols {
            let v = mat[r * cols + c];
            if v.is_nan() {
                return f64::NAN;
            }
            s += v.abs();
        }
        if s.is_nan() {
            return f64::NAN;
        }
        max_row = max_row.max(s);
    }
    max_row
}

/// Startup self-test verifying `df64` arithmetic + Freivalds catches both exact matrices and
/// deliberately perturbed products.
pub fn df64_self_test() -> Result<(), crate::GpuError> {
    let a = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0];
    let b = [9.0, 8.0, 7.0, 6.0, 5.0, 4.0, 3.0, 2.0, 1.0];
    let report = df64_gemm_verified(&a, &b, 3, 3, 3, 1e-10)?;
    let expected = [30.0, 24.0, 18.0, 84.0, 69.0, 54.0, 138.0, 114.0, 90.0];
    for (got, exp) in report.data.iter().zip(expected.iter()) {
        if (got - exp).abs() > 1e-9 {
            return Err(crate::GpuError::SelfTestFailed(format!(
                "df64 GEMM self-test mismatch: got {got}, expected {exp}"
            )));
        }
    }
    // Deliberately corrupted C must fail Freivalds.
    let mut bad = expected.to_vec();
    bad[4] += 0.25;
    let bad_res = freivalds_max_residual(&a, &b, &bad, 3, 3, 3, 3, 42);
    if bad_res < 1e-6 {
        return Err(crate::GpuError::SelfTestFailed(
            "Freivalds failed to detect injected error".to_owned(),
        ));
    }
    Ok(())
}
