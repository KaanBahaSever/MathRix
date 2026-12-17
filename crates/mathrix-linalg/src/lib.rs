#![forbid(unsafe_code)]

//! Reusable pure-Rust exact & numerical linear algebra crate (`MIT OR Apache-2.0`).
//!
//! Zero GPL and zero C/FFI dependencies — clean for standalone reuse in scientific, aerospace,
//! and engineering applications alongside MathRix.
//!
//! - **Exact rational engine ([`exact`]):** zero-rounding-error arithmetic over
//!   [`mathrix_num::Rational`] (`add`, `sub`, `mul`, `pow`, `transpose`, `trace`, exact `det`
//!   even on ill-conditioned Hilbert matrices, Gauss-Jordan `rref`, `rank`, `inv`, `nullspace`,
//!   `matsolve`, `dot`, 3D `cross`, exact `norm_sq`).
//! - **Numerical decompositions ([`numeric`]):** partial-pivoted `PA = LU`, Householder `QR`,
//!   one-sided Jacobi `SVD`, and Hessenberg + Francis implicit double-shift QR `eig` for general
//!   real `n × n` matrices.
//! - **CoreIR bridge ([`ir_eval`]):** evaluates matrix arithmetic and linear-algebra built-ins
//!   directly on [`mathrix_ir::Arena`].

pub mod exact;
pub mod ir_eval;
pub mod numeric;

use mathrix_ir::Interrupted;
use thiserror::Error;

pub use exact::{
    cross_exact, det_exact, dot_exact, inv_exact, matsolve_exact, norm_sq_exact, nullspace_exact,
    pow_exact, rank_exact, rref_exact, trace_exact,
};
pub use ir_eval::eval_linalg_calls;
pub use numeric::{
    LuResult, QrResult, SvdResult, eig_numeric, lu_numeric, qr_numeric, svd_numeric,
};

/// Errors returned by linear algebra operations.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum LinalgError {
    /// Operand matrix or vector dimensions are incompatible.
    #[error("matrix dimension mismatch: {0}")]
    DimensionMismatch(String),
    /// Operation requires a square (`n × n`) matrix.
    #[error("matrix must be square, got {rows}×{cols}")]
    NotSquare {
        /// Row count.
        rows: usize,
        /// Column count.
        cols: usize,
    },
    /// Matrix is singular (non-invertible or system has no unique solution).
    #[error("matrix is singular")]
    SingularMatrix,
    /// Vector length invalid for the requested operation (e.g. `cross` requires 3D vectors).
    #[error("invalid vector length: {0}")]
    InvalidVectorLength(String),
    /// Matrix exponent is invalid (must be an exact integer).
    #[error("matrix exponent must be a small exact integer")]
    InvalidPower,
    /// Operation requires numeric entries that could not be converted.
    #[error("operation requires numeric matrix entries: {0}")]
    NonNumericEntry(String),
    /// Evaluation was cancelled or hit resource limits.
    #[error("{0}")]
    Interrupted(#[from] Interrupted),
}

/// Dense row-major `rows × cols` matrix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Matrix<T> {
    rows: usize,
    cols: usize,
    data: Vec<T>,
}

impl<T> Matrix<T> {
    /// Creates a new `rows × cols` matrix from row-major `data`.
    pub fn from_vec(rows: usize, cols: usize, data: Vec<T>) -> Result<Self, LinalgError> {
        if rows == 0 || cols == 0 || data.len() != rows.saturating_mul(cols) {
            return Err(LinalgError::DimensionMismatch(format!(
                "invalid matrix dimensions {rows}×{cols} for {} entries",
                data.len()
            )));
        }
        Ok(Self { rows, cols, data })
    }

    /// Number of rows.
    #[inline]
    pub const fn rows(&self) -> usize {
        self.rows
    }

    /// Number of columns.
    #[inline]
    pub const fn cols(&self) -> usize {
        self.cols
    }

    /// Returns `true` if `rows == cols`.
    #[inline]
    pub const fn is_square(&self) -> bool {
        self.rows == self.cols
    }

    /// Row-major underlying slice.
    #[inline]
    pub fn as_slice(&self) -> &[T] {
        &self.data
    }

    /// Mutable row-major slice.
    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [T] {
        &mut self.data
    }

    /// Consumes the matrix and returns its row-major `Vec<T>`.
    #[inline]
    pub fn into_vec(self) -> Vec<T> {
        self.data
    }

    /// Gets reference to entry `(r, c)`.
    #[inline]
    pub fn get(&self, r: usize, c: usize) -> &T {
        &self.data[r * self.cols + c]
    }

    /// Gets mutable reference to entry `(r, c)`.
    #[inline]
    pub fn get_mut(&mut self, r: usize, c: usize) -> &mut T {
        &mut self.data[r * self.cols + c]
    }

    /// Sets entry `(r, c)`.
    #[inline]
    pub fn set(&mut self, r: usize, c: usize, val: T) {
        self.data[r * self.cols + c] = val;
    }

    /// Returns the transpose `Aᵀ` (`cols × rows`).
    pub fn transpose(&self) -> Self
    where
        T: Clone,
    {
        let mut out = Vec::with_capacity(self.data.len());
        for c in 0..self.cols {
            for r in 0..self.rows {
                out.push(self.get(r, c).clone());
            }
        }
        Self {
            rows: self.cols,
            cols: self.rows,
            data: out,
        }
    }
}
