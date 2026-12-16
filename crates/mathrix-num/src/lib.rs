#![forbid(unsafe_code)]

//! Arbitrary-precision exact and rigorous ball arithmetic for MathRix.
//!
//! This crate forms the pure-Rust numerical foundation of MathRix:
//! - [`Integer`]: arbitrary-precision signed integer backed by `dashu-int`.
//! - [`Rational`]: always-reduced exact rational with strictly positive denominator.
//! - [`Mag`]: non-negative outward-rounded error radius (`man * 2^exp`).
//! - [`Ball`]: rigorous midpoint-radius interval (`mid ± rad`) with guaranteed decimal conversion.
//! - [`pow_result_bits`] and [`estimate_pow_decimal`]: OOM-safe size guards for huge powers.
//!
//! **Zero platform `libm` rule:** no `f64` transcendental functions are called anywhere in this
//! crate. Every transcendental function (`pi`, `e`, `exp`, `ln`, `sin`, `cos`, `tan`, `log10`)
//! is computed with pure arbitrary-precision ball arithmetic and proven remainder bounds.

mod ball;
mod decimal;
mod integer;
mod mag;
mod rational;

pub use ball::{Ball, SizeEstimate, estimate_pow_decimal};
pub use decimal::DecimalRepr;
pub use integer::{Integer, pow_result_bits};
pub use mag::Mag;
pub use rational::Rational;

use thiserror::Error;

/// Minimum supported binary working precision in bits.
pub const MIN_PREC_BITS: u32 = 2;

/// Maximum supported binary working precision in bits (`2^24`).
pub const MAX_PREC_BITS: u32 = 1 << 24;

/// Binary working precision in bits (`MIN_PREC_BITS <= p <= MAX_PREC_BITS`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Precision(pub u32);

impl Precision {
    /// Default interactive working precision (128 bits, ~38 decimal digits).
    pub const DEFAULT: Self = Self(128);

    /// Constructs a validated binary precision.
    pub fn new(bits: u32) -> Result<Self, NumError> {
        if !(MIN_PREC_BITS..=MAX_PREC_BITS).contains(&bits) {
            return Err(NumError::InvalidPrecision(bits));
        }
        Ok(Self(bits))
    }

    /// Constructs a precision clamped to `[MIN_PREC_BITS, MAX_PREC_BITS]`.
    pub fn clamped(bits: u32) -> Self {
        Self(bits.clamp(MIN_PREC_BITS, MAX_PREC_BITS))
    }

    /// Returns the bit count as `usize`.
    pub fn bits(self) -> usize {
        self.0 as usize
    }

    /// Computes the Sprint 1 contract precision ceiling for `sig_digits` significant decimal digits:
    /// `p_max = 64 * sig_digits + 256`, capped at [`MAX_PREC_BITS`].
    pub fn max_for_digits(sig_digits: u32) -> Self {
        let p = sig_digits.saturating_mul(64).saturating_add(256);
        Self::clamped(p)
    }

    /// Returns a precision doubled for adaptive refinement, capped at `limit`.
    pub fn doubled_capped(self, limit: Self) -> Self {
        Self::clamped(self.0.saturating_mul(2).min(limit.0))
    }
}

/// Three-valued truth result used by rigorous zero tests and comparisons.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Tri {
    /// Mathematically proven true.
    True,
    /// Mathematically proven false.
    False,
    /// Neither proven nor refuted within the current precision or algorithm.
    Unknown,
}

/// Errors returned by exact and ball numerical operations.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum NumError {
    /// Division by zero or zero denominator when constructing a [`Rational`].
    #[error("division by zero")]
    DivisionByZero,

    /// Requested precision is outside `[MIN_PREC_BITS, MAX_PREC_BITS]`.
    #[error("precision {0} bits is out of range [{MIN_PREC_BITS}, {MAX_PREC_BITS}]")]
    InvalidPrecision(u32),

    /// Input string could not be parsed as an integer or decimal.
    #[error("invalid numeric literal: {0}")]
    ParseError(String),

    /// Requested radix is outside `2..=36`.
    #[error("invalid radix {0}: expected 2..=36")]
    InvalidRadix(u32),

    /// Mathematical domain error (e.g., even root of negative integer, `0^0`, etc.).
    #[error("domain error: {0}")]
    DomainError(&'static str),
}
