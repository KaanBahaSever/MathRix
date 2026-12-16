use std::cmp::Ordering;
use std::fmt;
use std::ops::{Add, Div, Mul, Neg, Rem, Sub};

use dashu_int::ops::{Abs, BitTest, DivRemEuclid, Gcd, PowerOfTwo, UnsignedAbs};
use dashu_int::{IBig, Sign, UBig};

use crate::NumError;

/// Arbitrary-precision signed integer backed by `dashu-int`.
///
/// Small values are stored inline by `dashu_int::IBig` without heap allocation.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct Integer(pub(crate) IBig);

impl Integer {
    /// Constant `0`.
    pub fn zero() -> Self {
        Self(IBig::ZERO)
    }

    /// Constant `1`.
    pub fn one() -> Self {
        Self(IBig::ONE)
    }

    /// Constant `-1`.
    pub fn neg_one() -> Self {
        Self(IBig::NEG_ONE)
    }

    /// Wraps an existing `dashu_int::IBig`.
    pub fn from_ibig(v: IBig) -> Self {
        Self(v)
    }

    /// Wraps an unsigned `dashu_int::UBig`.
    pub fn from_ubig(v: UBig) -> Self {
        Self(IBig::from(v))
    }

    /// Returns a reference to the underlying `IBig`.
    pub fn as_ibig(&self) -> &IBig {
        &self.0
    }

    /// Consumes self and returns the underlying `IBig`.
    pub fn into_ibig(self) -> IBig {
        self.0
    }

    /// Parses a base-10 signed integer string.
    pub fn parse_decimal(s: &str) -> Result<Self, NumError> {
        IBig::from_str_radix(s, 10)
            .map(Self)
            .map_err(|_| NumError::ParseError(s.to_owned()))
    }

    /// Parses a signed integer in `radix` (`2..=36`).
    pub fn parse_radix(s: &str, radix: u32) -> Result<Self, NumError> {
        if !(2..=36).contains(&radix) {
            return Err(NumError::InvalidRadix(radix));
        }
        IBig::from_str_radix(s, radix)
            .map(Self)
            .map_err(|_| NumError::ParseError(s.to_owned()))
    }

    /// Formats the integer in `radix` (`2..=36`).
    pub fn to_string_radix(&self, radix: u32) -> Result<String, NumError> {
        if !(2..=36).contains(&radix) {
            return Err(NumError::InvalidRadix(radix));
        }
        Ok(self.0.in_radix(radix).to_string())
    }

    /// Returns `true` if the integer equals zero.
    pub fn is_zero(&self) -> bool {
        self.0.is_zero()
    }

    /// Returns `true` if the integer equals one.
    pub fn is_one(&self) -> bool {
        self.0 == IBig::ONE
    }

    /// Returns `true` if the integer equals negative one.
    pub fn is_neg_one(&self) -> bool {
        self.0 == IBig::NEG_ONE
    }

    /// Returns `true` if strictly negative.
    pub fn is_negative(&self) -> bool {
        self.0.sign() == Sign::Negative && !self.0.is_zero()
    }

    /// Returns `true` if strictly positive.
    pub fn is_positive(&self) -> bool {
        self.0.sign() == Sign::Positive && !self.0.is_zero()
    }

    /// Returns `-1`, `0`, or `+1`.
    pub fn signum_i8(&self) -> i8 {
        if self.is_zero() {
            0
        } else if self.is_negative() {
            -1
        } else {
            1
        }
    }

    /// Returns the absolute value as an [`Integer`].
    pub fn abs(&self) -> Self {
        Self((&self.0).abs())
    }

    /// Returns the unsigned magnitude as a `UBig`.
    pub fn unsigned_abs(&self) -> UBig {
        (&self.0).unsigned_abs()
    }

    /// Returns the bit length of `|self|` (`0` for zero).
    pub fn bit_len(&self) -> usize {
        (&self.0).unsigned_abs().bit_len()
    }

    /// Attempts to convert to `i64`.
    pub fn to_i64(&self) -> Option<i64> {
        i64::try_from(&self.0).ok()
    }

    /// Attempts to convert to `u32`.
    pub fn to_u32(&self) -> Option<u32> {
        u32::try_from(&self.0).ok()
    }

    /// Attempts to convert to `u64`.
    pub fn to_u64(&self) -> Option<u64> {
        u64::try_from(&self.0).ok()
    }

    /// Exact non-negative integer power.
    pub fn pow_u32(&self, exp: u32) -> Self {
        Self(self.0.pow(exp as usize))
    }

    /// Non-negative greatest common divisor (`gcd(0, 0) = 0`).
    pub fn gcd(&self, other: &Self) -> Self {
        let g = (&self.0).unsigned_abs().gcd((&other.0).unsigned_abs());
        Self(IBig::from(g))
    }

    /// Non-negative least common multiple (`lcm(0, x) = 0`).
    pub fn lcm(&self, other: &Self) -> Self {
        if self.is_zero() || other.is_zero() {
            return Self::zero();
        }
        let a = (&self.0).unsigned_abs();
        let b = (&other.0).unsigned_abs();
        let g = (&a).gcd(&b);
        Self(IBig::from((a / g) * b))
    }

    /// Floor division and remainder `(q, r)` such that `self == q * rhs + r`,
    /// with `r` having the same sign as `rhs` (or `0`), and `|r| < |rhs|`.
    pub fn divrem_floor(&self, rhs: &Self) -> Result<(Self, Self), NumError> {
        if rhs.is_zero() {
            return Err(NumError::DivisionByZero);
        }
        let (mut q, r_u) = (&self.0).div_rem_euclid(&rhs.0);
        let mut r = IBig::from(r_u);
        // Euclidean division guarantees 0 <= r < |rhs|. For negative rhs with r > 0,
        // floor division satisfies q_floor = q_euclid - 1, r_floor = r_euclid + rhs (< 0).
        if rhs.is_negative() && !r.is_zero() {
            q -= IBig::ONE;
            r += &rhs.0;
        }
        Ok((Self(q), Self(r)))
    }

    /// Computes the integer `n`-th root of a non-negative integer: returns `(root, exact)`
    /// where `root^n <= self < (root + 1)^n` and `exact == (root^n == self)`.
    ///
    /// For odd `n` and negative `self`, returns the signed root `-root(|self|, n)`.
    /// For even `n` and negative `self`, or `n == 0`, returns [`NumError::DomainError`].
    pub fn integer_root(&self, n: u32) -> Result<(Self, bool), NumError> {
        if n == 0 {
            return Err(NumError::DomainError("0th root is undefined"));
        }
        if n == 1 {
            return Ok((self.clone(), true));
        }
        if self.is_zero() {
            return Ok((Self::zero(), true));
        }
        if self.is_negative() {
            if n % 2 == 0 {
                return Err(NumError::DomainError("even root of negative integer"));
            }
            let (r, exact) = self.abs().integer_root(n)?;
            return Ok((-r, exact));
        }
        let u = (&self.0).unsigned_abs();
        let root_u = u.nth_root(n as usize);
        let exact = root_u.pow(n as usize) == u;
        Ok((Self(IBig::from(root_u)), exact))
    }

    /// Checks whether `self` is a perfect `k`-th power for some `k >= 2` (`|self| >= 2`).
    /// Returns `Some((base, k))` with maximal `k` if so, or `None` otherwise.
    ///
    /// For `0` and `1`, returns `None` (trivial powers).
    pub fn is_perfect_power(&self) -> Option<(Self, u32)> {
        let u = (&self.0).unsigned_abs();
        if u <= UBig::ONE {
            return None;
        }
        let max_k = u.bit_len() as u32;
        let is_neg = self.is_negative();
        for k in (2..=max_k).rev() {
            if is_neg && k % 2 == 0 {
                continue;
            }
            let root = u.nth_root(k as usize);
            if root.pow(k as usize) == u {
                let signed = if is_neg {
                    -Self(IBig::from(root))
                } else {
                    Self(IBig::from(root))
                };
                return Some((signed, k));
            }
        }
        None
    }

    /// Lossy conversion to `f64` — **ONLY for plotting**, never for verification.
    pub fn to_f64_lossy(&self) -> f64 {
        let sign = if self.is_negative() { -1.0 } else { 1.0 };
        let u = (&self.0).unsigned_abs();
        let bl = u.bit_len();
        if bl == 0 {
            return 0.0;
        }
        if bl > 1024 {
            return sign * f64::INFINITY;
        }
        if bl <= 53 {
            let val: u64 = u64::try_from(&u).unwrap_or(0);
            return sign * (val as f64);
        }
        let shift = bl - 53;
        let top: u64 = u64::try_from(&(&u >> shift)).unwrap_or(0);
        // Scale by 2^shift using exact IEEE exponent scaling (no libm call).
        let scale = f64::from_bits(((1023 + shift as u64) & 0x7ff) << 52);
        sign * (top as f64) * scale
    }
}

/// Returns a guaranteed upper bound on the bit length of `|base|^|exp|`.
///
/// Rules (Sprint 1 Contract v1.1 §1):
/// - `|base| <= 1` ⇒ `Some(1)`.
/// - `exp == 0` ⇒ `Some(1)`.
/// - `exp < 0` ⇒ returns `pow_result_bits(base, -exp)` (bit length of the denominator),
///   preventing OOM on expressions like `2^(-(2^30))`.
/// - Returns `None` if the bit-length bound overflows `u64`.
///
/// Note: `0^negative` is a domain error handled by the simplifier (`Undefined`).
pub fn pow_result_bits(base: &Integer, exp: &Integer) -> Option<u64> {
    if exp.is_zero() {
        return Some(1);
    }
    let abs_base = (&base.0).unsigned_abs();
    if abs_base <= UBig::ONE {
        return Some(1);
    }
    let abs_exp = (&exp.0).unsigned_abs();
    let exp_u64 = u64::try_from(&abs_exp).ok()?;

    // Exact power of two: base = 2^k => bit_len(2^(k*e)) = k*e + 1.
    if abs_base.is_power_of_two() {
        let k = (abs_base.bit_len() - 1) as u64;
        return k.checked_mul(exp_u64)?.checked_add(1);
    }

    // General integer base >= 3: |base| < 2^(bit_len(base)), so
    // bit_len(|base|^e) <= e * bit_len(base).
    // Refine using top 16 bits for tighter upper bound when helpful, still >= exact bit_len.
    let bl = abs_base.bit_len() as u64;
    let bound = exp_u64.checked_mul(bl)?;
    Some(bound.max(1))
}

impl From<i64> for Integer {
    fn from(v: i64) -> Self {
        Self(IBig::from(v))
    }
}

impl From<i32> for Integer {
    fn from(v: i32) -> Self {
        Self(IBig::from(v))
    }
}

impl From<u64> for Integer {
    fn from(v: u64) -> Self {
        Self(IBig::from(v))
    }
}

impl From<u32> for Integer {
    fn from(v: u32) -> Self {
        Self(IBig::from(v))
    }
}

impl From<i128> for Integer {
    fn from(v: i128) -> Self {
        Self(IBig::from(v))
    }
}

impl fmt::Display for Integer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Neg for Integer {
    type Output = Self;
    fn neg(self) -> Self {
        Self(-self.0)
    }
}

impl Neg for &Integer {
    type Output = Integer;
    fn neg(self) -> Integer {
        Integer(-&self.0)
    }
}

impl Add for Integer {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self(self.0 + rhs.0)
    }
}

impl Add for &Integer {
    type Output = Integer;
    fn add(self, rhs: &Integer) -> Integer {
        Integer(&self.0 + &rhs.0)
    }
}

impl Sub for Integer {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self(self.0 - rhs.0)
    }
}

impl Sub for &Integer {
    type Output = Integer;
    fn sub(self, rhs: &Integer) -> Integer {
        Integer(&self.0 - &rhs.0)
    }
}

impl Mul for Integer {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        Self(self.0 * rhs.0)
    }
}

impl Mul for &Integer {
    type Output = Integer;
    fn mul(self, rhs: &Integer) -> Integer {
        Integer(&self.0 * &rhs.0)
    }
}

impl Div for &Integer {
    type Output = Integer;
    fn div(self, rhs: &Integer) -> Integer {
        Integer(&self.0 / &rhs.0)
    }
}

impl Rem for &Integer {
    type Output = Integer;
    fn rem(self, rhs: &Integer) -> Integer {
        Integer(&self.0 % &rhs.0)
    }
}

impl PartialEq<i64> for Integer {
    fn eq(&self, other: &i64) -> bool {
        self.0 == IBig::from(*other)
    }
}

impl PartialOrd<i64> for Integer {
    fn partial_cmp(&self, other: &i64) -> Option<Ordering> {
        Some(self.0.cmp(&IBig::from(*other)))
    }
}
