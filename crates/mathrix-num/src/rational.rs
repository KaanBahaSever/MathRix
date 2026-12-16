use std::fmt;
use std::ops::{Add, Mul, Neg, Sub};

use dashu_int::ops::UnsignedAbs;
use dashu_int::{IBig, UBig};
use dashu_ratio::RBig;

use crate::{Integer, NumError};

/// Always-reduced exact rational number with strictly positive denominator.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct Rational(pub(crate) RBig);

impl Rational {
    /// Constant `0`.
    pub fn zero() -> Self {
        Self(RBig::ZERO)
    }

    /// Constant `1`.
    pub fn one() -> Self {
        Self(RBig::ONE)
    }

    /// Constructs a reduced rational `num / den`. Returns [`NumError::DivisionByZero`] if `den == 0`.
    pub fn new(num: Integer, den: Integer) -> Result<Self, NumError> {
        if den.is_zero() {
            return Err(NumError::DivisionByZero);
        }
        let (n, d) = if den.is_negative() {
            (-num.into_ibig(), den.into_ibig().unsigned_abs())
        } else {
            (num.into_ibig(), den.into_ibig().unsigned_abs())
        };
        Ok(Self(RBig::from_parts(n, d)))
    }

    /// Convenience constructor from `i64` numerator and denominator.
    pub fn from_i64_pair(num: i64, den: i64) -> Result<Self, NumError> {
        Self::new(Integer::from(num), Integer::from(den))
    }

    /// Constructs a rational from an [`Integer`].
    pub fn from_integer(v: Integer) -> Self {
        Self(RBig::from(v.into_ibig()))
    }

    /// Parses an exact decimal string (including scientific notation like `1.5e-3` or `-0.25`)
    /// into its exact [`Rational`] value.
    pub fn from_decimal_str(s: &str) -> Result<Self, NumError> {
        let s = s.trim();
        if s.is_empty() {
            return Err(NumError::ParseError(s.to_owned()));
        }
        let (neg, rest) = if let Some(r) = s.strip_prefix('-') {
            (true, r)
        } else if let Some(r) = s.strip_prefix('+') {
            (false, r)
        } else {
            (false, s)
        };

        let (mantissa, exp10): (&str, i64) = if let Some(idx) = rest.find(['e', 'E']) {
            let (m, e_str) = rest.split_at(idx);
            let e_part = &e_str[1..];
            let e: i64 = e_part
                .parse()
                .map_err(|_| NumError::ParseError(s.to_owned()))?;
            (m, e)
        } else {
            (rest, 0)
        };

        let (int_part, frac_part) = if let Some(dot) = mantissa.find('.') {
            let (a, b) = mantissa.split_at(dot);
            (a, &b[1..])
        } else {
            (mantissa, "")
        };

        if (int_part.is_empty() && frac_part.is_empty())
            || !int_part.bytes().all(|b| b.is_ascii_digit())
            || !frac_part.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(NumError::ParseError(s.to_owned()));
        }

        let mut digits = String::with_capacity(int_part.len() + frac_part.len());
        digits.push_str(int_part);
        digits.push_str(frac_part);
        let num_u =
            UBig::from_str_radix(&digits, 10).map_err(|_| NumError::ParseError(s.to_owned()))?;
        let mut num = IBig::from(num_u);
        if neg {
            num = -num;
        }
        if num.is_zero() {
            return Ok(Self::zero());
        }

        let net_exp = exp10
            .checked_sub(frac_part.len() as i64)
            .ok_or_else(|| NumError::ParseError(s.to_owned()))?;

        // Guard against huge explicit exponents in decimal literals (e.g. 1e1000000000).
        let abs_exp = net_exp.unsigned_abs();
        if abs_exp > 10_000_000 {
            return Err(NumError::DomainError(
                "decimal literal exponent exceeds exact rational size limit",
            ));
        }

        let ten = UBig::from(10u32);
        if net_exp >= 0 {
            let scale = IBig::from(ten.pow(abs_exp as usize));
            Ok(Self(RBig::from(num * scale)))
        } else {
            let den = ten.pow(abs_exp as usize);
            Ok(Self(RBig::from_parts(num, den)))
        }
    }

    /// Returns a reference to the underlying `dashu_ratio::RBig`.
    pub fn as_rbig(&self) -> &RBig {
        &self.0
    }

    /// Returns the reduced numerator as an [`Integer`].
    pub fn numer(&self) -> Integer {
        Integer(self.0.numerator().clone())
    }

    /// Returns the strictly positive reduced denominator as an [`Integer`].
    pub fn denom(&self) -> Integer {
        Integer(IBig::from(self.0.denominator().clone()))
    }

    /// Returns `true` if the value is zero.
    pub fn is_zero(&self) -> bool {
        self.0.is_zero()
    }

    /// Returns `true` if the value is one.
    pub fn is_one(&self) -> bool {
        self.0 == RBig::ONE
    }

    /// Returns `true` if the denominator equals 1 (i.e. this rational is an integer).
    pub fn is_integer(&self) -> bool {
        *self.0.denominator() == UBig::ONE
    }

    /// Returns the integer value if `self.is_integer()`.
    pub fn to_integer(&self) -> Option<Integer> {
        if self.is_integer() {
            Some(self.numer())
        } else {
            None
        }
    }

    /// Returns `true` if strictly negative.
    pub fn is_negative(&self) -> bool {
        self.0 < RBig::ZERO
    }

    /// Returns `true` if strictly positive.
    pub fn is_positive(&self) -> bool {
        self.0 > RBig::ZERO
    }

    /// Returns the absolute value.
    pub fn abs(&self) -> Self {
        if self.is_negative() {
            -self
        } else {
            self.clone()
        }
    }

    /// Checked exact division returning [`NumError::DivisionByZero`] on zero divisor.
    pub fn checked_div(&self, rhs: &Self) -> Result<Self, NumError> {
        if rhs.is_zero() {
            return Err(NumError::DivisionByZero);
        }
        Ok(Self(&self.0 / &rhs.0))
    }

    /// Exact integer power (`exp` may be negative for non-zero base; `0^0` returns `DomainError`).
    pub fn pow_i32(&self, exp: i32) -> Result<Self, NumError> {
        if exp == 0 {
            if self.is_zero() {
                return Err(NumError::DomainError("0^0 is undefined"));
            }
            return Ok(Self::one());
        }
        if exp < 0 {
            if self.is_zero() {
                return Err(NumError::DivisionByZero);
            }
            let inv = Self::one().checked_div(self)?;
            let pos = exp.unsigned_abs() as usize;
            return Ok(Self(inv.0.pow(pos)));
        }
        Ok(Self(self.0.pow(exp as usize)))
    }

    /// Lossy conversion to `f64` — **ONLY for plotting**, never for verification.
    pub fn to_f64_lossy(&self) -> f64 {
        self.0.to_f64().value()
    }
}

impl From<Integer> for Rational {
    fn from(v: Integer) -> Self {
        Self::from_integer(v)
    }
}

impl From<i64> for Rational {
    fn from(v: i64) -> Self {
        Self(RBig::from(v))
    }
}

impl fmt::Display for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Neg for Rational {
    type Output = Self;
    fn neg(self) -> Self {
        Self(-self.0)
    }
}

impl Neg for &Rational {
    type Output = Rational;
    fn neg(self) -> Rational {
        Rational(-&self.0)
    }
}

impl Add for Rational {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self(self.0 + rhs.0)
    }
}

impl Add for &Rational {
    type Output = Rational;
    fn add(self, rhs: &Rational) -> Rational {
        Rational(&self.0 + &rhs.0)
    }
}

impl Sub for Rational {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self(self.0 - rhs.0)
    }
}

impl Sub for &Rational {
    type Output = Rational;
    fn sub(self, rhs: &Rational) -> Rational {
        Rational(&self.0 - &rhs.0)
    }
}

impl Mul for Rational {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        Self(self.0 * rhs.0)
    }
}

impl Mul for &Rational {
    type Output = Rational;
    fn mul(self, rhs: &Rational) -> Rational {
        Rational(&self.0 * &rhs.0)
    }
}
