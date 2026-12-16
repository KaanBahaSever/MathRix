use std::cmp::Ordering;

use dashu_float::round::mode::HalfEven;
use dashu_float::{Context, FBig};
use dashu_int::ops::{BitTest, UnsignedAbs};
use dashu_int::{IBig, UBig};

/// Non-negative outward-rounded error radius representing `man * 2^exp`.
///
/// Representation invariants:
/// - `ZERO` is `{ man: 0, exp: 0 }`.
/// - `INF` is `{ man: u32::MAX, exp: i64::MAX }`.
/// - All finite non-zero values are normalized so bit 31 of `man` is `1`
///   (i.e. `man >= 1 << 31`), and every arithmetic operation rounds **strictly UP**
///   so the true mathematical bound never exceeds `man * 2^exp`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Mag {
    /// 32-bit unsigned significand (normalized with MSB = 1 when finite and non-zero).
    pub man: u32,
    /// Binary exponent (`value = man * 2^exp`).
    pub exp: i64,
}

impl Mag {
    /// Exact zero radius.
    pub const ZERO: Self = Self { man: 0, exp: 0 };

    /// Positive infinity (unbounded error radius).
    pub const INF: Self = Self {
        man: u32::MAX,
        exp: i64::MAX,
    };

    /// Returns `true` if the radius is exactly zero.
    pub const fn is_zero(self) -> bool {
        self.man == 0
    }

    /// Returns `true` if the radius is infinite.
    pub const fn is_infinite(self) -> bool {
        self.man == u32::MAX && self.exp == i64::MAX
    }

    /// Returns `true` if finite (zero or positive finite).
    pub const fn is_finite(self) -> bool {
        !self.is_infinite()
    }

    /// Exact representation of `2^e`.
    pub const fn from_pow2(e: i64) -> Self {
        match e.checked_sub(31) {
            Some(exp) if exp < i64::MAX => Self {
                man: 1u32 << 31,
                exp,
            },
            Some(_) => Self::INF,
            // Underflow beyond i64::MIN: return smallest positive normalized Mag (strictly > 2^e).
            None => Self {
                man: 1u32 << 31,
                exp: i64::MIN,
            },
        }
    }

    /// Outward-rounded construction from `val * 2^exp`.
    pub fn from_u64_up(val: u64, exp: i64) -> Self {
        if val == 0 {
            return Self::ZERO;
        }
        let lz = val.leading_zeros();
        let bit_len = 64 - lz; // 1..=64
        if bit_len <= 32 {
            let shift_left = 32 - bit_len;
            let man = (val as u32) << shift_left;
            match exp.checked_sub(i64::from(shift_left)) {
                Some(new_exp) if new_exp < i64::MAX => Self { man, exp: new_exp },
                Some(_) => Self::INF,
                None => Self {
                    man: 1u32 << 31,
                    exp: i64::MIN,
                },
            }
        } else {
            let shift_right = bit_len - 32; // 1..=32
            let mut hi = val >> shift_right;
            let mask = (1u64 << shift_right) - 1;
            if (val & mask) != 0 {
                hi += 1;
            }
            let mut extra = i64::from(shift_right);
            if hi > u64::from(u32::MAX) {
                // hi == 1 << 32; shifting right by 1 gives 1 << 31 exactly.
                hi >>= 1;
                extra += 1;
            }
            match exp.checked_add(extra) {
                Some(new_exp) if new_exp < i64::MAX => Self {
                    man: hi as u32,
                    exp: new_exp,
                },
                _ => Self::INF,
            }
        }
    }

    /// Outward-rounded construction from `val * 2^exp` where `val: u128`.
    pub fn from_u128_up(val: u128, exp: i64) -> Self {
        if val == 0 {
            return Self::ZERO;
        }
        let bit_len = 128 - val.leading_zeros(); // 1..=128
        if bit_len <= 64 {
            return Self::from_u64_up(val as u64, exp);
        }
        let shift_right = bit_len - 32; // 33..=96
        let mut hi = (val >> shift_right) as u64;
        let mask = (1u128 << shift_right) - 1;
        if (val & mask) != 0 {
            hi += 1;
        }
        let mut extra = i64::from(shift_right);
        if hi > u64::from(u32::MAX) {
            hi >>= 1;
            extra += 1;
        }
        match exp.checked_add(extra) {
            Some(new_exp) if new_exp < i64::MAX => Self {
                man: hi as u32,
                exp: new_exp,
            },
            _ => Self::INF,
        }
    }

    /// Outward-rounded upper bound on `u * 2^exp` for an arbitrary `UBig`.
    pub fn from_ubig_up(u: &UBig, exp: i64) -> Self {
        let bl = u.bit_len();
        if bl == 0 {
            return Self::ZERO;
        }
        if bl <= 64 {
            let v = u64::try_from(u).unwrap_or(u64::MAX);
            return Self::from_u64_up(v, exp);
        }
        let shift = bl - 32;
        let top_u = u >> shift;
        let mut hi = u64::try_from(&top_u).unwrap_or(u64::MAX);
        let has_low_bits = u.trailing_zeros().is_none_or(|tz| tz < shift);
        if has_low_bits {
            hi += 1;
        }
        let Ok(mut extra) = i64::try_from(shift) else {
            return Self::INF;
        };
        if hi > u64::from(u32::MAX) {
            hi >>= 1;
            extra = match extra.checked_add(1) {
                Some(e) => e,
                None => return Self::INF,
            };
        }
        match exp.checked_add(extra) {
            Some(new_exp) if new_exp < i64::MAX => Self {
                man: hi as u32,
                exp: new_exp,
            },
            _ => Self::INF,
        }
    }

    /// Outward-rounded upper bound on `|x|` for a binary `FBig`.
    pub fn from_fbig_abs_up(x: &FBig<HalfEven, 2>) -> Self {
        let repr = x.repr();
        if repr.is_infinite() {
            return Self::INF;
        }
        let sig = repr.significand().unsigned_abs();
        if sig.is_zero() {
            return Self::ZERO;
        }
        let exp = repr.exponent() as i64;
        Self::from_ubig_up(&sig, exp)
    }

    /// Outward-rounded sum `self + rhs >= exact_sum`.
    pub fn add_up(self, rhs: Self) -> Self {
        if self.is_infinite() || rhs.is_infinite() {
            return Self::INF;
        }
        if self.is_zero() {
            return rhs;
        }
        if rhs.is_zero() {
            return self;
        }
        let (a, b) = if self.exp >= rhs.exp {
            (self, rhs)
        } else {
            (rhs, self)
        };
        let diff = i128::from(a.exp) - i128::from(b.exp);
        if diff >= 33 {
            // b.man * 2^b.exp < 2^(32 + b.exp) <= 2^(a.exp - 1) < 1 * 2^a.exp.
            return Self::from_u64_up(u64::from(a.man) + 1, a.exp);
        }
        let sum = (u128::from(a.man) << (diff as u32)) + u128::from(b.man);
        Self::from_u128_up(sum, b.exp)
    }

    /// Outward-rounded product `self * rhs >= exact_product`.
    pub fn mul_up(self, rhs: Self) -> Self {
        if self.is_infinite() || rhs.is_infinite() {
            return Self::INF;
        }
        if self.is_zero() || rhs.is_zero() {
            return Self::ZERO;
        }
        let prod = u64::from(self.man) * u64::from(rhs.man);
        match self.exp.checked_add(rhs.exp) {
            Some(exp) => Self::from_u64_up(prod, exp),
            None if self.exp > 0 => Self::INF,
            None => Self {
                man: 1u32 << 31,
                exp: i64::MIN,
            },
        }
    }

    /// Outward-rounded quotient `self / rhs >= exact_quotient` (returns `INF` if `rhs == 0`).
    ///
    /// Note: `rhs` must be a **lower bound** on the denominator when bounding `num / den`.
    pub fn div_up_by_lower(self, denom_lower: Self) -> Self {
        if self.is_infinite() || denom_lower.is_zero() || denom_lower.is_infinite() {
            return Self::INF;
        }
        if self.is_zero() {
            return Self::ZERO;
        }
        // Compute ceil((self.man << 33) / denom_lower.man) at exponent (self.exp - denom_lower.exp - 33).
        let num = u128::from(self.man) << 33;
        let den = u128::from(denom_lower.man);
        let q = num.div_ceil(den);
        let exp = i128::from(self.exp) - i128::from(denom_lower.exp) - 33;
        if exp >= i128::from(i64::MAX) {
            return Self::INF;
        }
        if exp <= i128::from(i64::MIN) {
            return Self {
                man: 1u32 << 31,
                exp: i64::MIN,
            };
        }
        Self::from_u128_up(q, exp as i64)
    }

    /// Converts this exact finite `Mag` (`man * 2^exp`) losslessly into a binary `FBig`.
    pub fn to_fbig_exact(self) -> Option<FBig<HalfEven, 2>> {
        if self.is_infinite() {
            return None;
        }
        if self.is_zero() {
            return Some(FBig::ZERO);
        }
        let exp_isize = isize::try_from(self.exp).ok()?;
        let repr = dashu_float::Repr::<2>::new(IBig::from(self.man), exp_isize);
        Some(FBig::from_repr(repr, Context::new(0)))
    }

    /// Returns `floor(log2(self))` for finite non-zero `Mag` (`None` for zero or infinite).
    pub fn log2_floor(self) -> Option<i64> {
        if self.is_zero() || self.is_infinite() {
            return None;
        }
        // Since man has bit 31 set: 2^31 <= man < 2^32 => 2^(exp+31) <= val < 2^(exp+32).
        self.exp.checked_add(31)
    }

    /// Outward-rounded upper bound on `sqrt(self)`.
    pub fn sqrt_up(self) -> Self {
        if self.is_zero() {
            return Self::ZERO;
        }
        if self.is_infinite() {
            return Self::INF;
        }
        // `self.man` has bit 31 set (`2^31 <= man < 2^32`).
        // Shift by 31 for odd `exp` (`scaled < 2^63`, `exp - 31` even) or 30 for even `exp`
        // (`scaled < 2^62`, `exp - 30` even) so `scaled` never overflows `u64` and `r^2` fits safely.
        let (scaled, shift): (u64, i128) = if self.exp & 1 != 0 {
            (u64::from(self.man) << 31, 31)
        } else {
            (u64::from(self.man) << 30, 30)
        };
        let half_exp = (i128::from(self.exp) - shift) / 2;
        let mut r = isqrt_u64(scaled);
        if u128::from(r) * u128::from(r) < u128::from(scaled) {
            r += 1;
        }
        Self::from_u64_up(r, half_exp as i64)
    }

    /// Exact comparison between two normalized `Mag` values.
    pub fn cmp_exact(self, other: Self) -> Ordering {
        match (self.is_infinite(), other.is_infinite()) {
            (true, true) => return Ordering::Equal,
            (true, false) => return Ordering::Greater,
            (false, true) => return Ordering::Less,
            (false, false) => {}
        }
        match (self.is_zero(), other.is_zero()) {
            (true, true) => return Ordering::Equal,
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            (false, false) => {}
        }
        // Both normalized with bit 31 set, so larger exp always implies strictly larger value.
        self.exp
            .cmp(&other.exp)
            .then_with(|| self.man.cmp(&other.man))
    }

    /// Constructs a **lower** bound (rounded DOWN) on `u * 2^exp` — used internally for
    /// rigorous denominator/sqrt lower bounds.
    pub(crate) fn from_ubig_down(u: &UBig, exp: i64) -> Self {
        let bl = u.bit_len();
        if bl == 0 {
            return Self::ZERO;
        }
        if bl <= 32 {
            let v = u32::try_from(u).unwrap_or(0);
            let shift = 32 - bl as u32;
            match exp.checked_sub(i64::from(shift)) {
                Some(new_exp) if new_exp < i64::MAX => Self {
                    man: v << shift,
                    exp: new_exp,
                },
                Some(_) => Self::INF,
                None => Self::ZERO,
            }
        } else {
            let shift = bl - 32;
            let top = u >> shift;
            let man = u32::try_from(&top).unwrap_or(u32::MAX);
            let Ok(extra) = i64::try_from(shift) else {
                return Self::INF;
            };
            match exp.checked_add(extra) {
                Some(new_exp) if new_exp < i64::MAX => Self { man, exp: new_exp },
                _ => Self::INF,
            }
        }
    }

    /// Lower bound on `sqrt(self)` (rounded DOWN) for finite positive `self`.
    pub(crate) fn sqrt_down(self) -> Self {
        if self.is_zero() {
            return Self::ZERO;
        }
        if self.is_infinite() {
            return Self::INF;
        }
        let (scaled, shift): (u64, i128) = if self.exp & 1 != 0 {
            (u64::from(self.man) << 31, 31)
        } else {
            (u64::from(self.man) << 30, 30)
        };
        let half_exp = (i128::from(self.exp) - shift) / 2;
        let r = isqrt_u64(scaled);
        // r^2 <= scaled, so r * 2^half_exp <= sqrt(self).
        Self::from_ubig_down(&UBig::from(r), half_exp as i64)
    }

    /// Formats an approximate scientific error bound string like `"1.2e-20"` (pure integer math, no libm).
    pub fn to_bound_string(self) -> String {
        if self.is_zero() {
            return "0".to_owned();
        }
        if self.is_infinite() {
            return "inf".to_owned();
        }
        // Rough base-10 exponent: log10(2) ≈ 0.3010299956639812 ≈ 1233 / 4096 (accurate to 4e-5).
        let Some(log2) = self.log2_floor() else {
            return "0".to_owned();
        };
        // Compute ceiling power of 10: 10^k >= 2^(log2 + 1) => k = ceil((log2 + 1) * log10(2)).
        let exp10 = ((i128::from(log2) + 1) * 301_030).div_euclid(1_000_000) as i64 + 1;
        format!("1e{exp10}")
    }
}

impl Ord for Mag {
    fn cmp(&self, other: &Self) -> Ordering {
        self.cmp_exact(*other)
    }
}

impl PartialOrd for Mag {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Exact integer floor square root of `u64` (pure integer Newton iteration, zero float/libm).
fn isqrt_u64(n: u64) -> u64 {
    if n < 2 {
        return n;
    }
    let shift = (64 - n.leading_zeros()).div_ceil(2);
    let mut x = 1u64 << shift;
    loop {
        let next = x.midpoint(n / x);
        if next >= x {
            return x;
        }
        x = next;
    }
}
