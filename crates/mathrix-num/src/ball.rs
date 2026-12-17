use std::cmp::Ordering;

use dashu_float::ops::SquareRoot;
use dashu_float::round::mode::HalfEven;
use dashu_float::{Context, FBig, Repr};
use dashu_int::ops::{BitTest, UnsignedAbs};
use dashu_int::{IBig, Sign, UBig};

use crate::decimal::round_positive_dyadic_to_decimal;
use crate::{DecimalRepr, Integer, Mag, Precision, Rational};

/// Rigorous midpoint-radius ball representing the closed real interval `[mid - rad, mid + rad]`.
///
/// Representation invariant:
/// - `mid` is stored as an exact binary `FBig<HalfEven, 2>` (with unlimited `dashu` context
///   precision so arithmetic on `mid` never suffers silent intermediate rounding; explicit
///   rounding happens only through [`round_fbig_to_prec`] and every rounding error is strictly
///   absorbed into `rad`).
/// - `rad` is a non-negative outward-rounded [`Mag`].
/// - Every operation preserves the fundamental enclosure property: if `x ∈ a` and `y ∈ b`,
///   then `op(x, y) ∈ op(a, b)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ball {
    mid: FBig<HalfEven, 2>,
    rad: Mag,
}

/// Estimated decimal magnitude of a huge power (`base^exp`) computed without materializing
/// the integer in memory (e.g., `2^(2^30)` → `323_228_497` digits, leading `"4.197157..."`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SizeEstimate {
    /// Total number of base-10 digits in the integer part (or denominator for negative exponents).
    pub digits: u64,
    /// Guaranteed leading decimal digits formatted as `"d.dddd..."` (e.g., `"4.1971"`).
    pub leading: String,
    /// Base-10 scientific exponent (`digits - 1` for positive powers).
    pub exp10: i64,
    /// Whether the exponent was negative (tiny reciprocal `1 / (base^|exp|)`).
    pub is_reciprocal: bool,
}

impl Ball {
    /// Exact zero ball (`0 ± 0`).
    pub fn zero() -> Self {
        Self {
            mid: FBig::ZERO,
            rad: Mag::ZERO,
        }
    }

    /// Exact one ball (`1 ± 0`).
    pub fn one() -> Self {
        Self {
            mid: FBig::ONE,
            rad: Mag::ZERO,
        }
    }

    /// Exact ball from `i64`.
    pub fn from_i64(v: i64) -> Self {
        Self {
            mid: fbig_exact(IBig::from(v), 0),
            rad: Mag::ZERO,
        }
    }

    /// Exact ball from an [`Integer`] (rounded to `prec` if larger than `prec` bits).
    pub fn from_integer(v: &Integer, prec: Precision) -> Self {
        let exact = fbig_exact(v.as_ibig().clone(), 0);
        let (mid, err) = round_fbig_to_prec(&exact, prec);
        Self { mid, rad: err }
    }

    /// Exact ball from an [`Integer`] without rounding.
    pub fn from_integer_exact(v: &Integer) -> Self {
        Self {
            mid: fbig_exact(v.as_ibig().clone(), 0),
            rad: Mag::ZERO,
        }
    }

    /// Rigorous ball enclosing a [`Rational`] at binary working precision `prec`.
    pub fn from_rational(r: &Rational, prec: Precision) -> Self {
        if r.is_zero() {
            return Self::zero();
        }
        let num = r.as_rbig().numerator();
        let den = r.as_rbig().denominator();
        let (mid, err) = div_ibig_ubig_to_fbig(num, den, prec);
        Self { mid, rad: err }
    }

    /// Returns a reference to the midpoint `FBig`.
    pub fn mid(&self) -> &FBig<HalfEven, 2> {
        &self.mid
    }

    /// Returns the outward-rounded error radius [`Mag`].
    pub fn rad(&self) -> Mag {
        self.rad
    }

    /// Alias for [`Self::rad`]: returns the outward-rounded error radius [`Mag`].
    pub fn radius(&self) -> Mag {
        self.rad
    }

    /// Returns `true` if the ball is exact (`rad == 0`) and finite.
    pub fn is_exact(&self) -> bool {
        self.rad.is_zero() && !self.mid.repr().is_infinite()
    }

    /// Returns `true` if `mid == 0` and `rad == 0`.
    pub fn is_exact_zero(&self) -> bool {
        self.rad.is_zero() && self.mid.repr().significand().is_zero()
    }

    /// Returns `true` if the ball is finite (both midpoint and radius finite).
    pub fn is_finite(&self) -> bool {
        self.rad.is_finite() && !self.mid.repr().is_infinite()
    }

    /// Returns `true` if `0` lies inside `[mid - rad, mid + rad]` (inclusive) or if unbounded.
    pub fn contains_zero(&self) -> bool {
        if !self.is_finite() {
            return true;
        }
        let Some(rad_fb) = self.rad.to_fbig_exact() else {
            return true;
        };
        let abs_mid = fbig_abs(&self.mid);
        abs_mid <= rad_fb
    }

    /// Returns `true` iff `0` is rigorously excluded from `[mid - rad, mid + rad]`.
    pub fn excludes_zero(&self) -> bool {
        !self.contains_zero()
    }

    /// Returns `true` if every point in the ball is strictly positive (`mid - rad > 0`).
    pub fn is_strictly_positive(&self) -> bool {
        if !self.is_finite() {
            return false;
        }
        if self.mid.repr().significand().sign() != Sign::Positive
            || self.mid.repr().significand().is_zero()
        {
            return false;
        }
        let Some(rad_fb) = self.rad.to_fbig_exact() else {
            return false;
        };
        self.mid > rad_fb
    }

    /// Returns `true` if every point in the ball is strictly negative (`mid + rad < 0`).
    pub fn is_strictly_negative(&self) -> bool {
        if !self.is_finite() {
            return false;
        }
        if self.mid.repr().significand().sign() != Sign::Negative
            || self.mid.repr().significand().is_zero()
        {
            return false;
        }
        let Some(rad_fb) = self.rad.to_fbig_exact() else {
            return false;
        };
        fbig_abs(&self.mid) > rad_fb
    }

    /// Returns `true` if every point in the ball is non-negative (`mid - rad >= 0`).
    pub fn is_non_negative(&self) -> bool {
        if !self.is_finite() {
            return false;
        }
        if self.mid.repr().significand().sign() == Sign::Negative
            && !self.mid.repr().significand().is_zero()
        {
            return false;
        }
        let Some(rad_fb) = self.rad.to_fbig_exact() else {
            return false;
        };
        self.mid >= rad_fb
    }

    /// Returns `true` if the exact rational `r` lies inside `[mid - rad, mid + rad]`.
    pub fn contains_rational(&self, r: &Rational) -> bool {
        if !self.is_finite() {
            return true;
        }
        let Some((lo_n, lo_e, hi_n, hi_e)) = self.exact_endpoints_dyadic() else {
            return true;
        };
        let lo_r = dyadic_to_rational(&lo_n, lo_e);
        let hi_r = dyadic_to_rational(&hi_n, hi_e);
        *r >= lo_r && *r <= hi_r
    }

    /// Returns `true` if two balls have a non-empty intersection (`|a.mid - b.mid| <= a.rad + b.rad`).
    pub fn overlaps(&self, other: &Self) -> bool {
        if !self.is_finite() || !other.is_finite() {
            return true;
        }
        let diff = fbig_abs(&(&self.mid - &other.mid));
        let Some(r_sum) = self.rad.add_up(other.rad).to_fbig_exact() else {
            return true;
        };
        diff <= r_sum
    }

    /// Estimated relative accuracy in bits: `floor(log2(|mid|)) - floor(log2(rad))`.
    /// Returns `None` if `rad == 0` (exact) or `mid == 0` or unbounded.
    pub fn rel_accuracy_bits(&self) -> Option<i64> {
        if !self.is_finite() || self.rad.is_zero() {
            return None;
        }
        let mid_log2 = fbig_log2_floor(&self.mid)?;
        let rad_log2 = self.rad.log2_floor()?;
        mid_log2.checked_sub(rad_log2)
    }

    /// Exact negation (`-mid ± rad`).
    pub fn neg(&self) -> Self {
        Self {
            mid: -&self.mid,
            rad: self.rad,
        }
    }

    /// Rigorous absolute value `|self|`.
    pub fn abs(&self) -> Self {
        if !self.is_finite() {
            return Self {
                mid: FBig::ZERO,
                rad: Mag::INF,
            };
        }
        if self.is_non_negative() {
            return self.clone();
        }
        if self.is_strictly_negative() {
            return self.neg();
        }
        // Interval straddles zero: [0, |mid| + rad] enclosed by (upper/2) ± (upper/2).
        let upper = Mag::from_fbig_abs_up(&self.mid).add_up(self.rad);
        let half_rad = upper.mul_up(Mag::from_pow2(-1));
        let mid = half_rad.to_fbig_exact().unwrap_or(FBig::ZERO);
        Self { mid, rad: half_rad }
    }

    /// Rigorous addition at working precision `prec`.
    pub fn add(&self, rhs: &Self, prec: Precision) -> Self {
        if !self.is_finite() || !rhs.is_finite() {
            return Self {
                mid: FBig::ZERO,
                rad: Mag::INF,
            };
        }
        let sum_exact = &self.mid + &rhs.mid;
        let (mid, round_err) = round_fbig_to_prec(&sum_exact, prec);
        let rad = self.rad.add_up(rhs.rad).add_up(round_err);
        Self { mid, rad }
    }

    /// Rigorous subtraction at working precision `prec`.
    pub fn sub(&self, rhs: &Self, prec: Precision) -> Self {
        self.add(&rhs.neg(), prec)
    }

    /// Rigorous multiplication at working precision `prec`.
    pub fn mul(&self, rhs: &Self, prec: Precision) -> Self {
        if !self.is_finite() || !rhs.is_finite() {
            return Self {
                mid: FBig::ZERO,
                rad: Mag::INF,
            };
        }
        let prod_exact = &self.mid * &rhs.mid;
        let (mid, round_err) = round_fbig_to_prec(&prod_exact, prec);

        let a_mag = Mag::from_fbig_abs_up(&self.mid);
        let b_mag = Mag::from_fbig_abs_up(&rhs.mid);
        let err = a_mag
            .mul_up(rhs.rad)
            .add_up(b_mag.mul_up(self.rad))
            .add_up(self.rad.mul_up(rhs.rad))
            .add_up(round_err);
        Self { mid, rad: err }
    }

    /// Rigorous division at working precision `prec`.
    /// Returns `None` if `rhs` contains zero (or is non-finite).
    pub fn div(&self, rhs: &Self, prec: Precision) -> Option<Self> {
        if !self.is_finite() || !rhs.is_finite() || rhs.contains_zero() {
            return None;
        }
        let b_lo = rhs.abs_lower_bound_mag()?;
        if b_lo.is_zero() {
            return None;
        }
        let (mid, round_err) = div_fbig_to_fbig(&self.mid, &rhs.mid, prec)?;
        let q_mag = Mag::from_fbig_abs_up(&mid).add_up(round_err);
        // |a/b - m_a/m_b| <= (r_a + |m_a/m_b| * r_b) / b_lo
        let num_err = self.rad.add_up(q_mag.mul_up(rhs.rad));
        let prop_err = num_err.div_up_by_lower(b_lo);
        let rad = prop_err.add_up(round_err);
        Some(Self { mid, rad })
    }

    /// Rigorous square root at working precision `prec`.
    /// Returns `None` if the ball contains any strictly negative number.
    pub fn sqrt(&self, prec: Precision) -> Option<Self> {
        if !self.is_finite() || !self.is_non_negative() {
            return None;
        }
        if self.is_exact_zero() {
            return Some(Self::zero());
        }
        let (mid, round_err) = sqrt_fbig_to_fbig(&self.mid, prec)?;
        if self.rad.is_zero() {
            return Some(Self {
                mid,
                rad: round_err,
            });
        }

        // If ball is strictly positive (lo > 0), compute tight radius:
        // |sqrt(x) - sqrt(m)| <= rad / (sqrt(lo) + sqrt(m)) <= rad / sqrt(lo).
        // If `rad` is wide enough that `mid - prop_err <= 0`, fall back to exact monotonic
        // endpoint enclosure `[sqrt_down(lo), sqrt_up(hi)]` so a strictly positive ball
        // ALWAYS yields a strictly positive square root.
        if let Some(lo_mag) = self.abs_lower_bound_mag() {
            let sqrt_lo = lo_mag.sqrt_down();
            if !sqrt_lo.is_zero() {
                let prop_err = self.rad.div_up_by_lower(sqrt_lo);
                let total_rad = prop_err.add_up(round_err);
                let candidate = Self {
                    mid,
                    rad: total_rad,
                };
                if candidate.is_strictly_positive() {
                    return Some(candidate);
                }
                let hi_mag = Mag::from_fbig_abs_up(&self.mid).add_up(self.rad);
                let sqrt_hi = hi_mag.sqrt_up();
                if let (Some(lo_fb), Some(hi_fb)) =
                    (sqrt_lo.to_fbig_exact(), sqrt_hi.to_fbig_exact())
                {
                    let sum = &lo_fb + &hi_fb;
                    let diff = &hi_fb - &lo_fb;
                    let mid_end = fbig_exact(
                        sum.repr().significand().clone(),
                        sum.repr().exponent().saturating_sub(1),
                    );
                    let rad_end = Mag::from_fbig_abs_up(&diff).mul_up(Mag::from_pow2(-1));
                    let (rmid, rerr) = round_fbig_to_prec(&mid_end, prec);
                    return Some(Self {
                        mid: rmid,
                        rad: rad_end.add_up(rerr),
                    });
                }
                return Some(candidate);
            }
        }

        // Ball touches 0 from the right ([0, mid + rad]): sqrt(x) lies in [0, sqrt(mid + rad)].
        let hi_mag = Mag::from_fbig_abs_up(&self.mid).add_up(self.rad);
        let hi_sqrt = hi_mag.sqrt_up();
        let half = hi_sqrt.mul_up(Mag::from_pow2(-1));
        let new_mid = half.to_fbig_exact().unwrap_or(FBig::ZERO);
        Some(Self {
            mid: new_mid,
            rad: half,
        })
    }

    /// Rigorous integer power `self^exp` via binary exponentiation.
    /// Returns `None` if `self` is non-finite, or if `exp <= 0` and `self` contains zero
    /// (covering both `0^0` and division by zero on negative exponents).
    pub fn pow_i64(&self, exp: i64, prec: Precision) -> Option<Self> {
        if !self.is_finite() {
            return None;
        }
        if exp == 0 {
            if self.contains_zero() {
                return None;
            }
            return Some(Self::one());
        }
        if exp < 0 && self.contains_zero() {
            return None;
        }
        if exp == 1 {
            return Some(self.clone());
        }
        let neg = exp < 0;
        let mut e = exp.unsigned_abs();
        let work_prec = Precision::clamped(prec.0.saturating_add(16));
        let mut base = self.clone();
        let mut acc = Self::one();
        while e > 0 {
            if e & 1 == 1 {
                acc = acc.mul(&base, work_prec);
            }
            e >>= 1;
            if e > 0 {
                base = base.mul(&base, work_prec);
            }
        }
        let res = if neg {
            Self::one().div(&acc, prec)?
        } else {
            acc.round_to(prec)
        };
        Some(res)
    }

    /// Rigorous `pi` via Machin's formula: `pi/4 = 4*atan(1/5) - atan(1/239)` with proven
    /// alternating-series remainder bounds (zero platform `libm`).
    pub fn pi(prec: Precision) -> Self {
        let guard = prec.0.saturating_add(32);
        let work = Precision::clamped(guard);
        let a5 = atan_recip_u32(5, work);
        let a239 = atan_recip_u32(239, work);
        let four = Self::from_i64(4);
        let quarter_pi = four.mul(&a5, work).sub(&a239, work);
        four.mul(&quarter_pi, prec)
    }

    /// Rigorous Euler's constant `e = exp(1)` (zero platform `libm`).
    pub fn e(prec: Precision) -> Self {
        Self::exp(&Self::one(), prec)
    }

    /// Rigorous `ln(2) = 2 * artanh(1/3)` with proven remainder bound (zero platform `libm`).
    pub fn ln2(prec: Precision) -> Self {
        let work = Precision::clamped(prec.0.saturating_add(32));
        let two = Self::from_i64(2);
        let artanh_third = artanh_recip_u32(3, work);
        two.mul(&artanh_third, prec)
    }

    /// Rigorous `ln(10) = ln(2) + 2*artanh(1/9) + 2*artanh(1/4)?` — computed via `ln(Ball(10))`.
    pub fn ln10(prec: Precision) -> Self {
        let work = Precision::clamped(prec.0.saturating_add(24));
        Self::ln(&Self::from_i64(10), work)
            .unwrap_or_else(Self::zero)
            .round_to(prec)
    }

    /// Rigorous exponential `exp(x)` using pure power-of-two halving reduction and Taylor
    /// series with proven geometric tail bound (zero platform `libm`).
    pub fn exp(&self, prec: Precision) -> Self {
        if !self.is_finite() {
            return Self {
                mid: FBig::ZERO,
                rad: Mag::INF,
            };
        }
        if self.is_exact_zero() {
            return Self::one();
        }

        // Choose halvings `s` such that |x * 2^-s| <= 2^-4.
        // Guard against astronomical exponents (`|x| >= 2^50`) where halving would exceed `s = 55`.
        let abs_x = Mag::from_fbig_abs_up(&self.mid).add_up(self.rad);
        let log2_x = abs_x.log2_floor().unwrap_or(-10);
        if log2_x > 50 {
            return Self {
                mid: FBig::ZERO,
                rad: Mag::INF,
            };
        }
        let s: u32 = if log2_x > -5 {
            u32::try_from(log2_x + 5).unwrap_or(55)
        } else {
            0
        };
        let work = Precision::clamped(prec.0.saturating_add(s).saturating_add(32));

        // Scale t = x * 2^-s exactly.
        let t = self.mul_pow2(-(i64::from(s)));

        // Taylor sum: sum_{n=0}^{N-1} t^n / n! until |t|^N / N! <= 2^-(work + 4).
        let t_mag = Mag::from_fbig_abs_up(&t.mid).add_up(t.rad);
        if t_mag >= Mag::from_pow2(-1) {
            return Self {
                mid: FBig::ZERO,
                rad: Mag::INF,
            };
        }
        let target = Mag::from_pow2(-(i64::from(work.0) + 4));

        let mut sum = Self::one();
        let mut term = Self::one();
        let mut n: u64 = 1;
        let max_terms = u64::from(work.0) + 128;
        let tail_mag = loop {
            let n_ball = Self::from_i64(n as i64);
            term = term
                .mul(&t, work)
                .div(&n_ball, work)
                .unwrap_or_else(Self::zero);
            sum = sum.add(&term, work);
            let term_mag = Mag::from_fbig_abs_up(&term.mid).add_up(term.rad);
            // Next term is bounded by term_mag * t_mag / (n + 1).
            // Since t_mag <= 1/16 and n >= 1, ratio <= 1/32, so geometric sum <= 2 * next_term.
            let next_bound = term_mag
                .mul_up(t_mag)
                .div_up_by_lower(Mag::from_u64_up(n + 1, 0));
            let tail = next_bound.mul_up(Mag::from_pow2(1));
            if tail <= target || n >= max_terms {
                break tail;
            }
            n += 1;
        };

        let mut acc = Self {
            mid: sum.mid,
            rad: sum.rad.add_up(tail_mag),
        };
        for _ in 0..s {
            acc = acc.mul(&acc, work);
        }
        acc.round_to(prec)
    }

    /// Rigorous natural logarithm `ln(x)` using binary exponent reduction + repeated `sqrt`
    /// reduction + `2 * artanh((m-1)/(m+1))` with proven tail bound (zero platform `libm`).
    /// Returns `None` if `self` touches `<= 0`.
    pub fn ln(&self, prec: Precision) -> Option<Self> {
        if !self.is_finite() || !self.is_strictly_positive() {
            return None;
        }
        if self.is_exact() && self.mid == FBig::<HalfEven, 2>::ONE {
            return Some(Self::zero());
        }

        // Write x = m * 2^k with m in [0.5, 2).
        let k = fbig_log2_floor(&self.mid).unwrap_or(0);
        let work = Precision::clamped(prec.0.saturating_add(48));
        let mut m = self.mul_pow2(-k);

        // Apply 4 square roots so m is very close to 1 (|u| = |(m-1)/(m+1)| < 2^-5).
        let sqrt_steps: u32 = 4;
        for _ in 0..sqrt_steps {
            m = m.sqrt(work)?;
        }

        // u = (m - 1) / (m + 1)
        let one = Self::one();
        let u = m.sub(&one, work).div(&m.add(&one, work), work)?;
        let u2 = u.mul(&u, work);
        let u_mag = Mag::from_fbig_abs_up(&u.mid).add_up(u.rad);
        let u2_mag = u_mag.mul_up(u_mag);

        // Ensure |u| < 1/2 so geometric tail bound 1 / (1 - u^2) <= 2 holds rigorously.
        if u_mag >= Mag::from_pow2(-1) {
            return None;
        }

        let target = Mag::from_pow2(-(i64::from(work.0) + 4));
        let mut sum = u.clone();
        let mut u_pow = u;
        let mut j: u64 = 1;
        let max_terms = u64::from(work.0) + 128;
        let tail_mag = loop {
            u_pow = u_pow.mul(&u2, work);
            let denom = 2 * j + 1;
            let term = u_pow.div(&Self::from_i64(denom as i64), work)?;
            sum = sum.add(&term, work);
            let term_mag = Mag::from_fbig_abs_up(&term.mid).add_up(term.rad);
            // Tail <= next_term / (1 - u^2) <= 2 * term_mag * u^2.
            let tail = term_mag.mul_up(u2_mag).mul_up(Mag::from_pow2(1));
            if tail <= target || j >= max_terms {
                break tail;
            }
            j += 1;
        };

        // ln(m_orig) = 2^(sqrt_steps + 1) * artanh(u)
        let ln_m = Self {
            mid: sum.mid,
            rad: sum.rad.add_up(tail_mag),
        }
        .mul_pow2(i64::from(sqrt_steps) + 1);

        let result = if k == 0 {
            ln_m
        } else {
            let ln2 = Self::ln2(work);
            ln_m.add(&Self::from_i64(k).mul(&ln2, work), work)
        };
        Some(result.round_to(prec))
    }

    /// Rigorous base-10 logarithm `log10(x) = ln(x) / ln(10)`.
    pub fn log10(&self, prec: Precision) -> Option<Self> {
        let work = Precision::clamped(prec.0.saturating_add(32));
        let lnx = self.ln(work)?;
        let ln10 = Self::ln10(work);
        lnx.div(&ln10, prec)
    }

    /// Rigorous simultaneous `(sin(x), cos(x))` via `pi/2` quadrant reduction and alternating
    /// Taylor series with proven remainder bounds (zero platform `libm`).
    pub fn sin_cos(&self, prec: Precision) -> (Self, Self) {
        if !self.is_finite() {
            let inf = Self {
                mid: FBig::ZERO,
                rad: Mag::INF,
            };
            return (inf.clone(), inf);
        }
        if self.is_exact_zero() {
            return (Self::zero(), Self::one());
        }

        // If radius >= pi, return [-1, 1] enclosure immediately.
        if self.rad >= Mag::from_pow2(1) {
            let unit = Self {
                mid: FBig::ZERO,
                rad: Mag::from_pow2(0),
            };
            return (unit.clone(), unit);
        }

        // Extra working precision for argument reduction proportional to log2(|x|).
        // If `|x|` is too large to reduce within `Precision::MAX`, return sound `[-1, 1]`.
        let x_bits_i64 = fbig_log2_floor(&self.mid).unwrap_or(0).max(0);
        let required_work = u64::from(prec.0)
            .saturating_add(x_bits_i64 as u64)
            .saturating_add(48);
        if required_work > u64::from(crate::MAX_PREC_BITS) {
            let unit = Self {
                mid: FBig::ZERO,
                rad: Mag::from_pow2(0),
            };
            return (unit.clone(), unit);
        }
        let x_bits = x_bits_i64 as u32;
        let work = Precision::clamped(required_work as u32);

        let half_pi = Self::pi(work).mul_pow2(-1);
        // q = round(x.mid / (pi/2))
        let q_ibig =
            match div_fbig_to_fbig(&self.mid, &half_pi.mid, Precision::clamped(x_bits + 64)) {
                Some((q_fb, _)) => fbig_round_nearest_ibig(&q_fb),
                None => IBig::ZERO,
            };
        let q_mod4 = ((&q_ibig % IBig::from(4)) + IBig::from(4)) % IBig::from(4);
        let quad = u8::try_from(&q_mod4).unwrap_or(0);

        let r = if q_ibig.is_zero() {
            self.clone()
        } else {
            let q_ball = Self::from_integer_exact(&Integer::from_ibig(q_ibig));
            self.sub(&q_ball.mul(&half_pi, work), work)
        };

        // Evaluate sin(r) and cos(r) via Taylor series on |r| < 2. If reduced radius exploded
        // (e.g. wide input ball), return sound `[-1, 1]` enclosure immediately.
        let r_mag = Mag::from_fbig_abs_up(&r.mid).add_up(r.rad);
        if !r.is_finite() || r_mag >= Mag::from_pow2(1) {
            let unit = Self {
                mid: FBig::ZERO,
                rad: Mag::from_pow2(0),
            };
            return (unit.clone(), unit);
        }
        let r2 = r.mul(&r, work);
        let r2_mag = r_mag.mul_up(r_mag);
        let target = Mag::from_pow2(-(i64::from(work.0) + 4));

        // sin(r) = sum_{k>=0} (-1)^k r^(2k+1) / (2k+1)!
        let mut sin_sum = r.clone();
        let mut s_term = r;
        let mut k: u64 = 1;
        let max_terms = u64::from(work.0) + 128;
        let sin_tail = loop {
            let d = (2 * k) * (2 * k + 1);
            s_term = s_term
                .mul(&r2, work)
                .div(&Self::from_i64(d as i64), work)
                .unwrap_or_else(Self::zero)
                .neg();
            sin_sum = sin_sum.add(&s_term, work);
            let tm = Mag::from_fbig_abs_up(&s_term.mid).add_up(s_term.rad);
            let next_d = (2 * k + 2) * (2 * k + 3);
            let next_d_mag = Mag::from_ubig_down(&UBig::from(next_d), 0);
            let next_b = tm.mul_up(r2_mag).div_up_by_lower(next_d_mag);
            // Geometric ratio r^2 / next_d <= 1/2 guarantees sum of remaining terms <= 2 * next_b.
            let ratio_ok = r2_mag.mul_up(Mag::from_pow2(1)) <= next_d_mag;
            let tail = next_b.mul_up(Mag::from_pow2(1));
            if (ratio_ok && tail <= target) || k >= max_terms {
                break if ratio_ok { tail } else { Mag::from_pow2(1) };
            }
            k += 1;
        };
        let s_r = Self {
            mid: sin_sum.mid,
            rad: sin_sum.rad.add_up(sin_tail),
        };

        // cos(r) = sum_{k>=0} (-1)^k r^(2k) / (2k)!
        let mut cos_sum = Self::one();
        let mut c_term = Self::one();
        let mut kc: u64 = 1;
        let cos_tail = loop {
            let d = (2 * kc - 1) * (2 * kc);
            c_term = c_term
                .mul(&r2, work)
                .div(&Self::from_i64(d as i64), work)
                .unwrap_or_else(Self::zero)
                .neg();
            cos_sum = cos_sum.add(&c_term, work);
            let tm = Mag::from_fbig_abs_up(&c_term.mid).add_up(c_term.rad);
            let next_d = (2 * kc + 1) * (2 * kc + 2);
            let next_d_mag = Mag::from_ubig_down(&UBig::from(next_d), 0);
            let next_b = tm.mul_up(r2_mag).div_up_by_lower(next_d_mag);
            let ratio_ok = r2_mag.mul_up(Mag::from_pow2(1)) <= next_d_mag;
            let tail = next_b.mul_up(Mag::from_pow2(1));
            if (ratio_ok && tail <= target) || kc >= max_terms {
                break if ratio_ok { tail } else { Mag::from_pow2(1) };
            }
            kc += 1;
        };
        let c_r = Self {
            mid: cos_sum.mid,
            rad: cos_sum.rad.add_up(cos_tail),
        };

        // Rotate by quadrant q mod 4:
        // q=0: ( s,  c), q=1: ( c, -s), q=2: (-s, -c), q=3: (-c,  s)
        let (sin_x, cos_x) = match quad {
            0 => (s_r, c_r),
            1 => (c_r, s_r.neg()),
            2 => (s_r.neg(), c_r.neg()),
            _ => (c_r.neg(), s_r),
        };
        (sin_x.round_to(prec), cos_x.round_to(prec))
    }

    /// Rigorous `sin(x)` at working precision `prec`.
    pub fn sin(&self, prec: Precision) -> Self {
        self.sin_cos(prec).0
    }

    /// Rigorous `cos(x)` at working precision `prec`.
    pub fn cos(&self, prec: Precision) -> Self {
        self.sin_cos(prec).1
    }

    /// Rigorous `tan(x) = sin(x) / cos(x)`. Returns `None` if `cos(x)` contains zero.
    pub fn tan(&self, prec: Precision) -> Option<Self> {
        let work = Precision::clamped(prec.0.saturating_add(16));
        let (s, c) = self.sin_cos(work);
        s.div(&c, prec)
    }

    /// Rigorous `cot(x) = cos(x) / sin(x)`. Returns `None` if `sin(x)` contains zero.
    pub fn cot(&self, prec: Precision) -> Option<Self> {
        let work = Precision::clamped(prec.0.saturating_add(16));
        let (s, c) = self.sin_cos(work);
        c.div(&s, prec)
    }

    /// Rigorous `sinh(x) = (exp(x) - exp(-x)) / 2` (zero platform `libm`).
    pub fn sinh(&self, prec: Precision) -> Self {
        let work = Precision::clamped(prec.0.saturating_add(24));
        let ep = self.exp(work);
        let em = self.neg().exp(work);
        ep.sub(&em, work).mul_pow2(-1).round_to(prec)
    }

    /// Rigorous `cosh(x) = (exp(x) + exp(-x)) / 2` (zero platform `libm`).
    pub fn cosh(&self, prec: Precision) -> Self {
        let work = Precision::clamped(prec.0.saturating_add(24));
        let ep = self.exp(work);
        let em = self.neg().exp(work);
        ep.add(&em, work).mul_pow2(-1).round_to(prec)
    }

    /// Rigorous overflow-free `tanh(x)` (zero platform `libm`).
    ///
    /// Uses `(1 - exp(-2x)) / (1 + exp(-2x))` for positive arguments and symmetry `tanh(-x) = -tanh(x)`
    /// for negative arguments, with a tight asymptotic enclosure `[1 - 2^(-prec-8), 1]` when `x` is
    /// so large that `2*exp(-2x) < 2^(-prec-8)` (preventing `exp(2x)` overflow on e.g. `tanh(1000)`).
    pub fn tanh(&self, prec: Precision) -> Option<Self> {
        if !self.is_finite() {
            return None;
        }
        if self.is_exact_zero() {
            return Some(Self::zero());
        }
        let work = Precision::clamped(prec.0.saturating_add(24));
        if self.is_strictly_negative() {
            return self.neg().tanh(prec).map(|b| b.neg());
        }
        if self.is_strictly_positive() {
            // Threshold `T = work.0 + 16`: for `x >= T`, `2*exp(-2x) < 2*2^(-2x) < 2^(-work.0 - 16)`.
            let thresh = Self::from_i64(i64::from(work.0) + 16);
            if self.sub(&thresh, work).is_strictly_positive() {
                return Some(
                    Self {
                        mid: FBig::ONE,
                        rad: Mag::from_pow2(-(i64::from(work.0) + 8)),
                    }
                    .round_to(prec),
                );
            }
            // Stable form `tanh(x) = (1 - exp(-2x)) / (1 + exp(-2x))` with `-2x < 0` (never overflows!).
            let e_neg_2x = self.mul_pow2(1).neg().exp(work);
            let one = Self::one();
            let num = one.sub(&e_neg_2x, work);
            let den = one.add(&e_neg_2x, work);
            return num.div(&den, prec);
        }
        // Interval straddles 0: `|x|` is bounded near 0; check if wide enough to cap within `[-1, 1]`.
        let mag = Mag::from_fbig_abs_up(&self.mid).add_up(self.rad);
        if mag > Mag::from_pow2(8) {
            return Some(Self {
                mid: FBig::ZERO,
                rad: Mag::from_pow2(0),
            });
        }
        let ep = self.exp(work);
        let em = self.neg().exp(work);
        let num = ep.sub(&em, work);
        let den = ep.add(&em, work);
        num.div(&den, prec)
    }

    /// Rigorous `atan(x)` using repeated half-angle reduction `atan(t) = 2*atan(t / (1 + sqrt(1+t^2)))`
    /// and alternating Taylor series with proven remainder bound (zero platform `libm`).
    pub fn atan(&self, prec: Precision) -> Self {
        if !self.is_finite() {
            return Self {
                mid: FBig::ZERO,
                rad: Mag::INF,
            };
        }
        if self.is_exact_zero() {
            return Self::zero();
        }
        let work = Precision::clamped(prec.0.saturating_add(48));
        // Repeatedly halve `t -> t / (1 + sqrt(1 + t^2))` until `|t| <= 1/16`.
        let mut t = self.clone();
        let mut halvings: i64 = 0;
        let one = Self::one();
        while halvings < 64 {
            let t_mag = Mag::from_fbig_abs_up(&t.mid).add_up(t.rad);
            if t_mag <= Mag::from_pow2(-4) {
                break;
            }
            let t2 = t.mul(&t, work);
            let Some(root) = one.add(&t2, work).sqrt(work) else {
                return Self {
                    mid: FBig::ZERO,
                    rad: Mag::INF,
                };
            };
            let denom = one.add(&root, work);
            let Some(next) = t.div(&denom, work) else {
                return Self {
                    mid: FBig::ZERO,
                    rad: Mag::INF,
                };
            };
            t = next;
            halvings += 1;
        }

        // Now `|t| <= 1/16`: alternating series `atan(t) = sum_{k>=0} (-1)^k t^(2k+1) / (2k+1)`.
        let t2 = t.mul(&t, work);
        let t2_mag = Mag::from_fbig_abs_up(&t2.mid).add_up(t2.rad);
        let target = Mag::from_pow2(-(i64::from(work.0) + 4));
        let mut sum = t.clone();
        let mut pow_t = t;
        let mut k: u64 = 1;
        let max_terms = u64::from(work.0) + 128;
        let tail_mag = loop {
            pow_t = pow_t.mul(&t2, work).neg();
            let denom = Self::from_i64((2 * k + 1) as i64);
            let term = pow_t.div(&denom, work).unwrap_or_else(Self::zero);
            sum = sum.add(&term, work);
            let tm = Mag::from_fbig_abs_up(&term.mid).add_up(term.rad);
            let next_b = tm.mul_up(t2_mag);
            let tail = next_b.mul_up(Mag::from_pow2(1));
            if tail <= target || k >= max_terms {
                break tail;
            }
            k += 1;
        };
        let reduced = Self {
            mid: sum.mid,
            rad: sum.rad.add_up(tail_mag),
        };
        reduced.mul_pow2(halvings).round_to(prec)
    }

    /// Rigorous `asin(x)` for `|x| <= 1` via `asin(x) = atan(x / sqrt(1 - x^2))`.
    /// Returns `None` if `|x| > 1` or if `1 - x^2` straddles zero without being an exact `±1`.
    pub fn asin(&self, prec: Precision) -> Option<Self> {
        if !self.is_finite() {
            return None;
        }
        if self.is_exact_zero() {
            return Some(Self::zero());
        }
        let work = Precision::clamped(prec.0.saturating_add(32));
        let one = Self::one();
        // Exact endpoints `x == ±1`
        if self.rad.is_zero() {
            let diff_pos = self.sub(&one, work);
            if diff_pos.is_exact_zero() {
                return Some(Self::pi(work).mul_pow2(-1).round_to(prec));
            }
            let diff_neg = self.add(&one, work);
            if diff_neg.is_exact_zero() {
                return Some(Self::pi(work).mul_pow2(-1).neg().round_to(prec));
            }
        }
        let one_minus_x2 = one.sub(&self.mul(self, work), work);
        if !one_minus_x2.is_strictly_positive() {
            return None;
        }
        let denom = one_minus_x2.sqrt(work)?;
        let ratio = self.div(&denom, work)?;
        Some(ratio.atan(prec))
    }

    /// Rigorous `acos(x) = pi/2 - asin(x)` for `|x| <= 1`.
    pub fn acos(&self, prec: Precision) -> Option<Self> {
        let work = Precision::clamped(prec.0.saturating_add(24));
        let half_pi = Self::pi(work).mul_pow2(-1);
        let a = self.asin(work)?;
        Some(half_pi.sub(&a, prec))
    }

    /// Guaranteed-digit decimal conversion (Sprint 1 Contract v1.1 §1).
    ///
    /// Returns `Some(DecimalRepr)` **only** when every real point in `[mid - rad, mid + rad]`
    /// rounds to the exact same `sig_digits` significant decimal digits (round half-to-even).
    /// An exact zero (`mid == 0 && rad == 0`) takes a fast path and returns `"0"`.
    /// Returns `None` when the interval straddles zero or a rounding boundary, signaling the
    /// caller to double working precision up to `Precision::max_for_digits(sig_digits)`.
    pub fn to_decimal(&self, sig_digits: u32) -> Option<DecimalRepr> {
        if sig_digits == 0 || !self.is_finite() {
            return None;
        }
        if self.is_exact_zero() {
            return Some(DecimalRepr::zero());
        }
        if self.contains_zero() {
            return None;
        }
        let negative = self.is_strictly_negative();
        let abs_ball = if negative { self.neg() } else { self.clone() };
        let (lo_n, lo_e, hi_n, hi_e) = abs_ball.exact_endpoints_dyadic()?;
        if lo_n.sign() != Sign::Positive || lo_n.is_zero() {
            return None;
        }
        let lo_dec = round_positive_dyadic_to_decimal(&lo_n.unsigned_abs(), lo_e, sig_digits)?;
        let hi_dec = round_positive_dyadic_to_decimal(&hi_n.unsigned_abs(), hi_e, sig_digits)?;
        if lo_dec == hi_dec {
            Some(DecimalRepr {
                negative,
                digits: lo_dec.digits,
                exp10: lo_dec.exp10,
            })
        } else {
            None
        }
    }

    /// Lossy conversion of midpoint to `f64` — **ONLY for plotting**, never for verification.
    pub fn to_f64_lossy(&self) -> f64 {
        self.mid.to_f64().value()
    }

    /// Exact multiplication by `2^shift`.
    fn mul_pow2(&self, shift: i64) -> Self {
        let repr = self.mid.repr();
        let new_mid = if repr.significand().is_zero() || repr.is_infinite() {
            self.mid.clone()
        } else {
            let new_exp = (repr.exponent() as i64).saturating_add(shift);
            let exp_isize = isize::try_from(new_exp).unwrap_or(isize::MAX);
            fbig_exact(repr.significand().clone(), exp_isize)
        };
        let new_rad = self.rad.mul_up(Mag::from_pow2(shift));
        Self {
            mid: new_mid,
            rad: new_rad,
        }
    }

    /// Rounds the midpoint to `prec` bits, folding any rounding error into `rad`.
    fn round_to(&self, prec: Precision) -> Self {
        if !self.is_finite() {
            return self.clone();
        }
        let (mid, err) = round_fbig_to_prec(&self.mid, prec);
        Self {
            mid,
            rad: self.rad.add_up(err),
        }
    }

    /// Computes a rigorous **lower bound** on `|self|` (returns `None` if `self` contains zero).
    fn abs_lower_bound_mag(&self) -> Option<Mag> {
        if self.contains_zero() {
            return None;
        }
        let abs_mid = fbig_abs(&self.mid);
        let rad_fb = self.rad.to_fbig_exact()?;
        let lo = &abs_mid - &rad_fb;
        if lo.repr().significand().sign() != Sign::Positive || lo.repr().significand().is_zero() {
            return None;
        }
        let u = lo.repr().significand().unsigned_abs();
        let exp = lo.repr().exponent() as i64;
        Some(Mag::from_ubig_down(&u, exp))
    }

    /// Returns exact dyadic endpoints `(lo_sig, lo_exp, hi_sig, hi_exp)` representing
    /// `mid - rad` and `mid + rad`.
    fn exact_endpoints_dyadic(&self) -> Option<(IBig, i64, IBig, i64)> {
        let rad_fb = self.rad.to_fbig_exact()?;
        let lo = &self.mid - &rad_fb;
        let hi = &self.mid + &rad_fb;
        Some((
            lo.repr().significand().clone(),
            lo.repr().exponent() as i64,
            hi.repr().significand().clone(),
            hi.repr().exponent() as i64,
        ))
    }
}

/// Estimates the base-10 digit count and leading digits of `|base|^exp` without materializing
/// the huge integer (e.g. `2^(2^30)` → `323_228_497` digits, leading `"4.1971..."`).
///
/// Computed strictly via arbitrary-precision [`Ball`] arithmetic (zero platform `libm`).
pub fn estimate_pow_decimal(
    base: &Integer,
    exp: &Integer,
    leading_digits: u32,
) -> Option<SizeEstimate> {
    let abs_base = base.abs();
    if abs_base <= 1 || exp.is_zero() {
        return None;
    }
    let is_reciprocal = exp.is_negative();
    let abs_exp = exp.abs();
    let lead_n = leading_digits.clamp(4, 32);

    let mut prec = Precision::clamped(
        (abs_exp.bit_len() as u32)
            .saturating_add(lead_n * 4)
            .saturating_add(96),
    );
    let p_max = Precision::clamped(prec.0.saturating_mul(4));

    loop {
        let b_ball = Ball::from_integer(&abs_base, prec);
        let log10_b = b_ball.log10(prec)?;
        let e_ball = Ball::from_integer(&abs_exp, prec);
        let l_ball = e_ball.mul(&log10_b, prec);

        // Extract exact floor(L) only if both endpoints agree on the integer floor!
        if let Some((lo_s, lo_e, hi_s, hi_e)) = l_ball.exact_endpoints_dyadic() {
            let floor_lo = dyadic_floor_ibig(&lo_s, lo_e);
            let floor_hi = dyadic_floor_ibig(&hi_s, hi_e);
            if floor_lo == floor_hi {
                let digits_ibig = &floor_lo + IBig::ONE;
                let digits = u64::try_from(&digits_ibig).ok()?;
                let exp10 = i64::try_from(&floor_lo).ok()?;

                // Fractional part f = L - floor(L) in [0, 1).
                let floor_ball = Ball::from_integer_exact(&Integer::from_ibig(floor_lo));
                let frac = l_ball.sub(&floor_ball, prec);
                // mantissa = 10^f = exp(f * ln(10)) in [1, 10).
                let ln10 = Ball::ln10(prec);
                let mantissa = frac.mul(&ln10, prec).exp(prec);
                if let Some(dec) = mantissa.to_decimal(lead_n) {
                    let leading = dec.to_plain_string('.');
                    return Some(SizeEstimate {
                        digits,
                        leading,
                        exp10,
                        is_reciprocal,
                    });
                }
            }
        }

        if prec.0 >= p_max.0 {
            return None;
        }
        prec = prec.doubled_capped(p_max);
    }
}

/// Computes `atan(1 / k)` rigorously using the alternating Taylor series.
fn atan_recip_u32(k: u32, prec: Precision) -> Ball {
    let k_ball = Ball::from_i64(i64::from(k));
    let k2_ball = Ball::from_i64(i64::from(k) * i64::from(k));
    let mut term = Ball::one().div(&k_ball, prec).unwrap_or_else(Ball::zero);
    let mut sum = term.clone();
    let target = Mag::from_pow2(-(i64::from(prec.0) + 4));

    let mut j: u64 = 1;
    let max_terms = u64::from(prec.0) + 128;
    let tail = loop {
        term = term.div(&k2_ball, prec).unwrap_or_else(Ball::zero).neg();
        let denom = Ball::from_i64((2 * j + 1) as i64);
        let contrib = term.div(&denom, prec).unwrap_or_else(Ball::zero);
        sum = sum.add(&contrib, prec);
        // Alternating series: exact remainder <= magnitude of the next omitted term.
        let next_term_bound = Mag::from_fbig_abs_up(&contrib.mid)
            .add_up(contrib.rad)
            .div_up_by_lower(Mag::from_u64_up(u64::from(k) * u64::from(k), 0));
        if next_term_bound <= target || j >= max_terms {
            break next_term_bound;
        }
        j += 1;
    };
    Ball {
        mid: sum.mid,
        rad: sum.rad.add_up(tail),
    }
}

/// Computes `artanh(1 / k)` rigorously for `k >= 3`.
fn artanh_recip_u32(k: u32, prec: Precision) -> Ball {
    let k_ball = Ball::from_i64(i64::from(k));
    let k2 = u64::from(k) * u64::from(k);
    let k2_ball = Ball::from_i64(k2 as i64);
    let mut term = Ball::one().div(&k_ball, prec).unwrap_or_else(Ball::zero);
    let mut sum = term.clone();
    let target = Mag::from_pow2(-(i64::from(prec.0) + 4));

    let mut j: u64 = 1;
    let max_terms = u64::from(prec.0) + 128;
    let tail = loop {
        term = term.div(&k2_ball, prec).unwrap_or_else(Ball::zero);
        let denom = Ball::from_i64((2 * j + 1) as i64);
        let contrib = term.div(&denom, prec).unwrap_or_else(Ball::zero);
        sum = sum.add(&contrib, prec);
        // Geometric tail bounded by next_term / (1 - 1/k^2) <= 2 * contrib / k^2.
        let tail_b = Mag::from_fbig_abs_up(&contrib.mid)
            .add_up(contrib.rad)
            .mul_up(Mag::from_pow2(1))
            .div_up_by_lower(Mag::from_u64_up(k2, 0));
        if tail_b <= target || j >= max_terms {
            break tail_b;
        }
        j += 1;
    };
    Ball {
        mid: sum.mid,
        rad: sum.rad.add_up(tail),
    }
}

/// Constructs an exact unlimited-precision `FBig<HalfEven, 2>` from `(significand, exponent)`.
fn fbig_exact(sig: IBig, exp: isize) -> FBig<HalfEven, 2> {
    if sig.is_zero() {
        return FBig::ZERO;
    }
    FBig::from_repr(Repr::<2>::new(sig, exp), Context::new(0))
}

fn fbig_abs(x: &FBig<HalfEven, 2>) -> FBig<HalfEven, 2> {
    if x.repr().significand().sign() == Sign::Negative {
        -x
    } else {
        x.clone()
    }
}

fn fbig_log2_floor(x: &FBig<HalfEven, 2>) -> Option<i64> {
    let repr = x.repr();
    if repr.is_infinite() {
        return None;
    }
    let bl = repr.significand().unsigned_abs().bit_len();
    if bl == 0 {
        return None;
    }
    (repr.exponent() as i64).checked_add(bl as i64 - 1)
}

/// Rounds an exact `FBig` to `prec` bits (round half-to-even) using pure integer shifts,
/// returning `(rounded_unlimited_fbig, exact_upper_bound_on_rounding_error)`.
fn round_fbig_to_prec(x: &FBig<HalfEven, 2>, prec: Precision) -> (FBig<HalfEven, 2>, Mag) {
    let repr = x.repr();
    if repr.is_infinite() {
        return (x.clone(), Mag::INF);
    }
    let sig = repr.significand();
    if sig.is_zero() {
        return (FBig::ZERO, Mag::ZERO);
    }
    let u = sig.unsigned_abs();
    let bl = u.bit_len();
    let p = prec.bits();
    if bl <= p {
        // Already fits within `prec` bits with zero rounding error!
        return (fbig_exact(sig.clone(), repr.exponent()), Mag::ZERO);
    }
    let shift = bl - p;
    let mut hi = &u >> shift;
    let half_bit = u.bit(shift - 1);
    let lower_bits = shift > 1 && u.trailing_zeros().is_none_or(|tz| tz < shift - 1);
    let inexact = half_bit || lower_bits;
    if half_bit && (lower_bits || hi.bit(0)) {
        hi += UBig::ONE;
    }
    let Ok(shift_isize) = isize::try_from(shift) else {
        return (FBig::ZERO, Mag::INF);
    };
    let Some(new_exp) = repr.exponent().checked_add(shift_isize) else {
        return (FBig::ZERO, Mag::INF);
    };
    let signed = if sig.sign() == Sign::Negative {
        -IBig::from(hi)
    } else {
        IBig::from(hi)
    };
    let err = if inexact {
        // Rounding error <= 0.5 * 2^new_exp = 2^(new_exp - 1).
        Mag::from_pow2(new_exp as i64 - 1)
    } else {
        Mag::ZERO
    };
    (fbig_exact(signed, new_exp), err)
}

/// Exact integer binary division `num / den` rounded to `prec` bits (returns `(mid, round_err)`).
fn div_ibig_ubig_to_fbig(num: &IBig, den: &UBig, prec: Precision) -> (FBig<HalfEven, 2>, Mag) {
    if num.is_zero() {
        return (FBig::ZERO, Mag::ZERO);
    }
    let neg = num.sign() == Sign::Negative;
    let u_num = num.unsigned_abs();
    let p = prec.bits() as i64;
    // Choose shift so quotient has at least `p + 1` bits.
    let diff_bits = (u_num.bit_len() as i64) - (den.bit_len() as i64);
    let shift = (p + 2 - diff_bits).max(0) as usize;
    let scaled = &u_num << shift;
    let q = &scaled / den;
    let rem = &scaled % den;
    let exact_rem = rem.is_zero();

    let mut q_ibig = IBig::from(q);
    if neg {
        q_ibig = -q_ibig;
    }
    let raw_exp = -(shift as isize);
    let raw_fb = fbig_exact(q_ibig, raw_exp);
    let (mid, r_err) = round_fbig_to_prec(&raw_fb, prec);
    let div_err = if exact_rem {
        Mag::ZERO
    } else {
        // Truncation error of floor(scaled / den) * 2^raw_exp is strictly < 2^raw_exp.
        Mag::from_pow2(raw_exp as i64)
    };
    (mid, r_err.add_up(div_err))
}

/// Exact binary division `a / b` of two `FBig`s rounded to `prec` bits.
fn div_fbig_to_fbig(
    a: &FBig<HalfEven, 2>,
    b: &FBig<HalfEven, 2>,
    prec: Precision,
) -> Option<(FBig<HalfEven, 2>, Mag)> {
    let ra = a.repr();
    let rb = b.repr();
    if ra.is_infinite() || rb.is_infinite() || rb.significand().is_zero() {
        return None;
    }
    if ra.significand().is_zero() {
        return Some((FBig::ZERO, Mag::ZERO));
    }
    let neg =
        (ra.significand().sign() == Sign::Negative) ^ (rb.significand().sign() == Sign::Negative);
    let num = if neg {
        -IBig::from(ra.significand().unsigned_abs())
    } else {
        IBig::from(ra.significand().unsigned_abs())
    };
    let den = rb.significand().unsigned_abs();
    let (q_fb, q_err) = div_ibig_ubig_to_fbig(&num, &den, prec);
    let exp_delta = (ra.exponent() as i64) - (rb.exponent() as i64);
    let q_repr = q_fb.repr();
    let final_exp = (q_repr.exponent() as i64).saturating_add(exp_delta);
    let mid = fbig_exact(
        q_repr.significand().clone(),
        isize::try_from(final_exp).unwrap_or(isize::MAX),
    );
    let err = q_err.mul_up(Mag::from_pow2(exp_delta));
    Some((mid, err))
}

/// Exact binary square root of a non-negative `FBig` rounded to `prec` bits.
fn sqrt_fbig_to_fbig(x: &FBig<HalfEven, 2>, prec: Precision) -> Option<(FBig<HalfEven, 2>, Mag)> {
    let repr = x.repr();
    if repr.is_infinite() {
        return None;
    }
    if repr.significand().is_zero() {
        return Some((FBig::ZERO, Mag::ZERO));
    }
    if repr.significand().sign() == Sign::Negative {
        return None;
    }
    let u = repr.significand().unsigned_abs();
    let exp = repr.exponent() as i64;
    let p = prec.bits() as i64;

    // Ensure shifted exponent is even and shifted significand has >= 2*(p + 2) bits.
    let target_bits = 2 * (p + 2);
    let mut shift = (target_bits - (u.bit_len() as i64)).max(0);
    if (exp - shift) & 1 != 0 {
        shift += 1;
    }
    let scaled = &u << (shift as usize);
    let root = scaled.sqrt();
    let exact = &root * &root == scaled;
    let raw_exp = (exp - shift) / 2;
    let raw_fb = fbig_exact(IBig::from(root), isize::try_from(raw_exp).ok()?);
    let (mid, r_err) = round_fbig_to_prec(&raw_fb, prec);
    let trunc_err = if exact {
        Mag::ZERO
    } else {
        // floor(sqrt(scaled)) is within 1 of true sqrt(scaled) => error < 2^raw_exp.
        Mag::from_pow2(raw_exp)
    };
    Some((mid, r_err.add_up(trunc_err)))
}

fn dyadic_to_rational(sig: &IBig, exp: i64) -> Rational {
    if sig.is_zero() {
        return Rational::zero();
    }
    if exp >= 0 {
        let s = usize::try_from(exp).unwrap_or(0);
        Rational::from_integer(Integer::from_ibig(sig << s))
    } else {
        let s = usize::try_from(-exp).unwrap_or(0);
        let den = UBig::ONE << s;
        Rational(dashu_ratio::RBig::from_parts(sig.clone(), den))
    }
}

fn dyadic_floor_ibig(sig: &IBig, exp: i64) -> IBig {
    if sig.is_zero() {
        return IBig::ZERO;
    }
    if exp >= 0 {
        let s = usize::try_from(exp).unwrap_or(0);
        sig << s
    } else {
        let s = usize::try_from(-exp).unwrap_or(0);
        // Right shift on signed IBig in dashu truncates or floors? Compute floor explicitly!
        let neg = sig.sign() == Sign::Negative;
        let u = sig.unsigned_abs();
        let q = &u >> s;
        let has_rem = u.trailing_zeros().is_none_or(|tz| tz < s);
        if neg {
            if has_rem {
                -(IBig::from(q) + IBig::ONE)
            } else {
                -IBig::from(q)
            }
        } else {
            IBig::from(q)
        }
    }
}

fn fbig_round_nearest_ibig(x: &FBig<HalfEven, 2>) -> IBig {
    let repr = x.repr();
    let sig = repr.significand();
    let exp = repr.exponent() as i64;
    if sig.is_zero() {
        return IBig::ZERO;
    }
    if exp >= 0 {
        return sig << (exp as usize);
    }
    let s = (-exp) as usize;
    let neg = sig.sign() == Sign::Negative;
    let u = sig.unsigned_abs();
    let mut q = &u >> s;
    let half = u.bit(s - 1);
    let rem_low = s > 1 && u.trailing_zeros().is_none_or(|tz| tz < s - 1);
    if half && (rem_low || q.bit(0)) {
        q += UBig::ONE;
    }
    if neg { -IBig::from(q) } else { IBig::from(q) }
}

impl PartialOrd for Ball {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        let diff = self.sub(other, Precision::DEFAULT);
        if diff.is_strictly_positive() {
            Some(Ordering::Greater)
        } else if diff.is_strictly_negative() {
            Some(Ordering::Less)
        } else if diff.is_exact_zero() {
            Some(Ordering::Equal)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::pow_result_bits;

    #[test]
    fn sqrt8_plus_2_guaranteed_20_digits() {
        let p = Precision(128);
        let b8 = Ball::from_i64(8);
        let s8 = b8.sqrt(p).unwrap();
        let res = s8.add(&Ball::from_i64(2), p);
        let dec = res.to_decimal(20).unwrap();
        assert_eq!(dec.to_canonical_string(), "4.8284271247461900976");
        assert_eq!(dec.digits, "48284271247461900976");
        assert_eq!(dec.exp10, 0);
    }

    #[test]
    fn pi_guaranteed_30_digits() {
        let p = Precision(160);
        let pi = Ball::pi(p);
        let dec = pi.to_decimal(30).unwrap();
        assert_eq!(dec.to_plain_string('.'), "3.14159265358979323846264338328");
    }

    #[test]
    fn e_and_ln_and_trig_identities() {
        let p = Precision(160);
        let e = Ball::e(p);
        let e_dec = e.to_decimal(20).unwrap();
        assert_eq!(e_dec.to_plain_string('.'), "2.7182818284590452354");

        // ln(e) encloses 1
        let ln_e = e.ln(p).unwrap();
        assert!(ln_e.contains_rational(&Rational::one()));

        // sin(pi/6) encloses 1/2
        let pi_over_6 = Ball::pi(p).div(&Ball::from_i64(6), p).unwrap();
        let half = Rational::from_i64_pair(1, 2).unwrap();
        assert!(pi_over_6.sin(p).contains_rational(&half));

        // cos(pi/3) encloses 1/2
        let pi_over_3 = Ball::pi(p).div(&Ball::from_i64(3), p).unwrap();
        assert!(pi_over_3.cos(p).contains_rational(&half));

        // sin^2(1) + cos^2(1) encloses 1
        let (s, c) = Ball::one().sin_cos(p);
        let pyth = s.mul(&s, p).add(&c.mul(&c, p), p);
        assert!(pyth.contains_rational(&Rational::one()));
    }

    #[test]
    fn exact_zero_fast_path_in_to_decimal() {
        let z = Ball::zero();
        let d = z.to_decimal(20).unwrap();
        assert_eq!(d.digits, "0");
        assert!(!d.negative);
        assert_eq!(d.exp10, 0);
    }

    #[test]
    fn size_guard_and_estimate_2_pow_2_pow_30() {
        let two = Integer::from(2);
        let exp = Integer::from(1i64 << 30);
        let bits = pow_result_bits(&two, &exp).unwrap();
        assert_eq!(bits, (1u64 << 30) + 1);

        // Negative exponent guard prevents denominator OOM too!
        let neg_bits = pow_result_bits(&two, &(-exp.clone())).unwrap();
        assert_eq!(neg_bits, bits);

        // Edge cases
        assert_eq!(pow_result_bits(&Integer::from(1), &exp), Some(1));
        assert_eq!(pow_result_bits(&Integer::from(-1), &exp), Some(1));
        assert_eq!(pow_result_bits(&Integer::from(0), &exp), Some(1));
        assert_eq!(pow_result_bits(&two, &Integer::zero()), Some(1));

        // Rigorous decimal size estimate for 2^(2^30)
        let est = estimate_pow_decimal(&two, &exp, 8).unwrap();
        assert_eq!(est.digits, 323_228_497);
        assert_eq!(est.exp10, 323_228_496);
        assert!(!est.is_reciprocal);
        assert!(
            est.leading.starts_with("4.197157"),
            "unexpected leading digits: {}",
            est.leading
        );
    }

    #[test]
    fn integer_exact_operations() {
        assert_eq!(Integer::from(12).gcd(&Integer::from(18)), 6);
        assert_eq!(Integer::from(12).lcm(&Integer::from(18)), 36);
        let (q, r) = Integer::from(-7).divrem_floor(&Integer::from(3)).unwrap();
        assert_eq!(q, -3);
        assert_eq!(r, 2);
        let (q2, r2) = Integer::from(7).divrem_floor(&Integer::from(-3)).unwrap();
        assert_eq!(q2, -3);
        assert_eq!(r2, -2);
        assert_eq!(
            Integer::from(27).integer_root(3).unwrap(),
            (Integer::from(3), true)
        );
        assert_eq!(
            Integer::from(-27).integer_root(3).unwrap(),
            (Integer::from(-3), true)
        );
        assert!(Integer::from(-4).integer_root(2).is_err());
        assert_eq!(
            Integer::from(64).is_perfect_power(),
            Some((Integer::from(2), 6))
        );
    }

    #[test]
    fn rational_decimal_parsing_and_zero_den_guard() {
        assert!(Rational::from_i64_pair(1, 0).is_err());
        assert_eq!(
            Rational::from_decimal_str("0.1").unwrap(),
            Rational::from_i64_pair(1, 10).unwrap()
        );
        assert_eq!(
            Rational::from_decimal_str("-1.5e-3").unwrap(),
            Rational::from_i64_pair(-3, 2000).unwrap()
        );
    }

    proptest! {
        #[test]
        fn prop_ball_enclosure_over_random_rationals(
            a_n in -1000i64..=1000,
            a_d in 1i64..=1000,
            b_n in -1000i64..=1000,
            b_d in 1i64..=1000,
            prec_bits in 24u32..=128,
        ) {
            let ra = Rational::from_i64_pair(a_n, a_d).unwrap();
            let rb = Rational::from_i64_pair(b_n, b_d).unwrap();
            let prec = Precision(prec_bits);

            let ba = Ball::from_rational(&ra, prec);
            let bb = Ball::from_rational(&rb, prec);

            prop_assert!(ba.contains_rational(&ra));
            prop_assert!(bb.contains_rational(&rb));

            let sum_r = &ra + &rb;
            let sum_b = ba.add(&bb, prec);
            prop_assert!(sum_b.contains_rational(&sum_r));

            let sub_r = &ra - &rb;
            let sub_b = ba.sub(&bb, prec);
            prop_assert!(sub_b.contains_rational(&sub_r));

            let mul_r = &ra * &rb;
            let mul_b = ba.mul(&bb, prec);
            prop_assert!(mul_b.contains_rational(&mul_r));

            if !rb.is_zero() {
                if let Some(div_b) = ba.div(&bb, prec) {
                    let div_r = ra.checked_div(&rb).unwrap();
                    prop_assert!(div_b.contains_rational(&div_r));
                }
            }
        }

        #[test]
        fn prop_ball_sqrt_enclosure(
            n in 0i64..=10_000,
            d in 1i64..=1000,
            prec_bits in 32u32..=128,
        ) {
            // Square of a rational has exact rational square root!
            let r = Rational::from_i64_pair(n, d).unwrap();
            let r2 = &r * &r;
            let prec = Precision(prec_bits);
            let b2 = Ball::from_rational(&r2, prec);
            if let Some(root_b) = b2.sqrt(prec) {
                prop_assert!(root_b.contains_rational(&r));
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        #[test]
        fn prop_ball_transcendental_identities(
            a_n in -40i64..=40,
            a_d in 1i64..=20,
            b_n in -40i64..=40,
            b_d in 1i64..=20,
            pos_n in 1i64..=200,
            pos_d in 1i64..=50,
            k in -4i64..=4,
            prec_bits in 48u32..=128,
        ) {
            let prec = Precision(prec_bits);
            let ra = Rational::from_i64_pair(a_n, a_d).unwrap();
            let rb = Rational::from_i64_pair(b_n, b_d).unwrap();
            let rp = Rational::from_i64_pair(pos_n, pos_d).unwrap();
            let zero = Rational::zero();
            let one = Rational::one();

            // 1. exp(ln(x)) encloses x for positive rational x.
            let bp = Ball::from_rational(&rp, prec);
            let ln_p = bp.ln(prec).expect("positive rational has finite ln");
            let exp_ln_p = ln_p.exp(prec);
            prop_assert!(exp_ln_p.contains_rational(&rp));

            // 2. sin(a)^2 + cos(a)^2 encloses 1.
            let ba = Ball::from_rational(&ra, prec);
            let (sa, ca) = ba.sin_cos(prec);
            let pythag = sa.mul(&sa, prec).add(&ca.mul(&ca, prec), prec);
            prop_assert!(pythag.contains_rational(&one));

            // 3. tan(a) overlaps sin(a) / cos(a) whenever defined.
            if let (Some(ta), Some(ratio)) = (ba.tan(prec), sa.div(&ca, prec)) {
                prop_assert!(ta.sub(&ratio, prec).contains_rational(&zero));
            }

            // 4. exp(a + b) overlaps exp(a) * exp(b).
            let bb = Ball::from_rational(&rb, prec);
            let exp_sum = ba.add(&bb, prec).exp(prec);
            let exp_prod = ba.exp(prec).mul(&bb.exp(prec), prec);
            prop_assert!(exp_sum.sub(&exp_prod, prec).contains_rational(&zero));

            // 5. pow_i64 & abs enclosure on exact rational.
            let pow_r = if k >= 0 {
                let mut acc = Rational::one();
                for _ in 0..k {
                    acc = &acc * &rp;
                }
                acc
            } else {
                let mut acc = Rational::one();
                for _ in 0..(-k) {
                    acc = &acc * &rp;
                }
                Rational::one().checked_div(&acc).unwrap()
            };
            if let Some(pow_b) = bp.pow_i64(k, prec) {
                prop_assert!(pow_b.contains_rational(&pow_r));
            }
            let abs_ra = if a_n < 0 { -&ra } else { ra.clone() };
            prop_assert!(ba.abs().contains_rational(&abs_ra));

            // 6. log10(10^k) encloses k (exact integer power of 10).
            let ten_pow_k = if k >= 0 {
                let mut acc = Rational::one();
                let ten = Rational::from(10);
                for _ in 0..k {
                    acc = &acc * &ten;
                }
                acc
            } else {
                let mut acc = Rational::one();
                let ten = Rational::from(10);
                for _ in 0..(-k) {
                    acc = &acc * &ten;
                }
                Rational::one().checked_div(&acc).unwrap()
            };
            let log10_b = Ball::from_rational(&ten_pow_k, prec).log10(prec).unwrap();
            prop_assert!(log10_b.contains_rational(&Rational::from(k)));

            // 7. to_decimal monotonicity & consistency for exact non-negative rationals.
            let lo_r = if ra <= rb { &ra } else { &rb };
            let hi_r = if ra <= rb { &rb } else { &ra };
            let d_lo = Ball::from_rational(lo_r, Precision(96)).to_decimal(10);
            let d_hi = Ball::from_rational(hi_r, Precision(96)).to_decimal(10);
            if let (Some(dl), Some(dh)) = (d_lo, d_hi) {
                let pl = Rational::from_decimal_str(&dl.to_plain_string('.')).unwrap();
                let ph = Rational::from_decimal_str(&dh.to_plain_string('.')).unwrap();
                prop_assert!(pl <= ph);
            }
        }

        #[test]
        fn prop_mag_outward_rounding_invariants(
            a_val in 1u64..=1_000_000_000_000u64,
            a_exp in -60i64..=60,
            b_val in 1u64..=1_000_000_000_000u64,
            b_exp in -60i64..=60,
        ) {
            let ma_up = Mag::from_u64_up(a_val, a_exp);
            let ma_dn = Mag::from_ubig_down(&UBig::from(a_val), a_exp);
            let mb_up = Mag::from_u64_up(b_val, b_exp);
            let mb_dn = Mag::from_ubig_down(&UBig::from(b_val), b_exp);

            let mag_to_rat = |m: Mag| -> Rational {
                let f = m.to_fbig_exact().unwrap();
                let repr = f.repr();
                let sig = Integer::from_ibig(repr.significand().clone());
                let exp = repr.exponent();
                if exp >= 0 {
                    let pow2 = Integer::from_ibig(IBig::ONE << (exp as usize));
                    Rational::from_integer(&sig * &pow2)
                } else {
                    let pow2 = Integer::from_ibig(IBig::ONE << ((-exp) as usize));
                    Rational::new(sig, pow2).unwrap()
                }
            };

            let u64_pow2_rat = |v: u64, e: i64| -> Rational {
                let num = Integer::from_ibig(IBig::from(v));
                if e >= 0 {
                    let pow2 = Integer::from_ibig(IBig::ONE << (e as usize));
                    Rational::from_integer(&num * &pow2)
                } else {
                    let pow2 = Integer::from_ibig(IBig::ONE << ((-e) as usize));
                    Rational::new(num, pow2).unwrap()
                }
            };

            let ra = u64_pow2_rat(a_val, a_exp);
            let rb = u64_pow2_rat(b_val, b_exp);

            // from_ubig_down <= exact <= from_u64_up
            prop_assert!(mag_to_rat(ma_dn) <= ra);
            prop_assert!(ra <= mag_to_rat(ma_up));
            prop_assert!(mag_to_rat(mb_dn) <= rb);
            prop_assert!(rb <= mag_to_rat(mb_up));

            // add_up >= exact sum
            let sum_m = ma_up.add_up(mb_up);
            prop_assert!(mag_to_rat(sum_m) >= &mag_to_rat(ma_up) + &mag_to_rat(mb_up));

            // mul_up >= exact product
            let prod_m = ma_up.mul_up(mb_up);
            prop_assert!(mag_to_rat(prod_m) >= &mag_to_rat(ma_up) * &mag_to_rat(mb_up));

            // div_up_by_lower >= exact quotient (using lower bound for denominator)
            if !mb_dn.is_zero() {
                let div_m = ma_up.div_up_by_lower(mb_dn);
                let exact_q = ra.checked_div(&rb).unwrap();
                prop_assert!(mag_to_rat(div_m) >= exact_q);
            }

            // sqrt_down^2 <= ma_up <= sqrt_up^2
            let sq_up = mag_to_rat(ma_up.sqrt_up());
            let sq_dn = mag_to_rat(ma_up.sqrt_down());
            let ma_r = mag_to_rat(ma_up);
            prop_assert!(&sq_dn * &sq_dn <= ma_r);
            prop_assert!(ma_r <= &sq_up * &sq_up);
        }
    }
}
