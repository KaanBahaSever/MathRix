//! Conservative `f64` interval arithmetic ([`Interval64`]) with outward ULP rounding
//! (`f64::next_down` / `f64::next_up`), exact trig extremum enclosure, and pole/domain flags.
//!
//! Used by [`crate::sampler`] to detect asymptotes (`1/(x-1)`, `tan(x)`), domain cutoffs
//! (`ln(x)`, `sqrt(x)`), and guaranteed continuous brackets without ever drawing fake vertical
//! jump lines across singularities.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// Conservative outward widening in ULPs applied to platform `libm` transcendental evaluations
/// (ADR-0007: `Visual` precision tag only — never used for exact/guaranteed verification).
const TRANSCENDENTAL_ULPS: u32 = 4;

/// Closed real interval `[lo, hi]` with outward-rounded `f64` endpoints.
///
/// An empty/invalid domain result is represented by `lo.is_nan() || hi.is_nan()` (`Self::EMPTY`).
/// An unbounded / pole enclosure is represented by `[-inf, +inf]` (`Self::ENTIRE`).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Interval64 {
    /// Lower bound (inclusive).
    pub lo: f64,
    /// Upper bound (inclusive).
    pub hi: f64,
}

/// Output of evaluating a bytecode [`crate::Program`] over [`Interval64`] inputs.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct IntervalEval {
    /// Conservative enclosure of all finite values taken on the valid subset of the input box.
    pub range: Interval64,
    /// `true` if a division-by-zero pole, `tan` asymptote, or `ln(0+)` singularity occurred.
    pub pole: bool,
    /// `true` if part (or all) of the input interval fell outside the real domain (e.g. `sqrt`
    /// or `ln` straddling `0`).
    pub partial_domain: bool,
}

impl IntervalEval {
    /// Clean enclosure with no pole or domain violation.
    #[inline]
    pub const fn clean(range: Interval64) -> Self {
        Self {
            range,
            pole: false,
            partial_domain: false,
        }
    }
}

impl Interval64 {
    /// Empty interval (no real values in domain).
    pub const EMPTY: Self = Self {
        lo: f64::NAN,
        hi: f64::NAN,
    };

    /// Entire extended real line `[-inf, +inf]` (pole or indeterminate overflow).
    pub const ENTIRE: Self = Self {
        lo: f64::NEG_INFINITY,
        hi: f64::INFINITY,
    };

    /// Degenerate point interval `[x, x]`, or [`Self::EMPTY`] if `x` is `NaN`.
    #[inline]
    pub fn point(x: f64) -> Self {
        if x.is_nan() {
            Self::EMPTY
        } else {
            Self { lo: x, hi: x }
        }
    }

    /// Constructs `[a.min(b), a.max(b)]`, or [`Self::EMPTY`] if either endpoint is `NaN`.
    #[inline]
    pub fn new(a: f64, b: f64) -> Self {
        if a.is_nan() || b.is_nan() {
            Self::EMPTY
        } else if a <= b {
            Self { lo: a, hi: b }
        } else {
            Self { lo: b, hi: a }
        }
    }

    /// Returns `true` if the interval is empty (`NaN` endpoints).
    #[inline]
    pub fn is_empty(self) -> bool {
        self.lo.is_nan() || self.hi.is_nan()
    }

    /// Returns `true` if both endpoints are finite.
    #[inline]
    pub fn is_finite(self) -> bool {
        self.lo.is_finite() && self.hi.is_finite()
    }

    /// Returns `true` if `self` equals `[-inf, +inf]`.
    #[inline]
    pub fn is_entire(self) -> bool {
        self.lo == f64::NEG_INFINITY && self.hi == f64::INFINITY
    }

    /// Returns `true` if `x ∈ [lo, hi]` (always `false` if empty or `x` is `NaN`).
    #[inline]
    pub fn contains(self, x: f64) -> bool {
        !self.is_empty() && !x.is_nan() && x >= self.lo && x <= self.hi
    }

    /// Returns `true` if `0.0 ∈ [lo, hi]`.
    #[inline]
    pub fn contains_zero(self) -> bool {
        self.contains(0.0)
    }

    /// Widens finite endpoints outward by `ulps` steps of `next_down` / `next_up`.
    #[inline]
    pub fn widen_ulp(self, ulps: u32) -> Self {
        if self.is_empty() {
            return Self::EMPTY;
        }
        Self {
            lo: step_down(self.lo, ulps),
            hi: step_up(self.hi, ulps),
        }
    }

    /// Conservative interval negation `-self` (exact in IEEE-754).
    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn neg(self) -> Self {
        if self.is_empty() {
            Self::EMPTY
        } else {
            Self {
                lo: -self.hi,
                hi: -self.lo,
            }
        }
    }

    /// Outward-rounded interval addition `self + rhs`.
    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn add(self, rhs: Self) -> Self {
        if self.is_empty() || rhs.is_empty() {
            return Self::EMPTY;
        }
        let lo = self.lo + rhs.lo;
        let hi = self.hi + rhs.hi;
        if lo.is_nan() || hi.is_nan() {
            return Self::ENTIRE;
        }
        Self {
            lo: lo.next_down(),
            hi: hi.next_up(),
        }
    }

    /// Outward-rounded interval subtraction `self - rhs`.
    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn sub(self, rhs: Self) -> Self {
        self.add(rhs.neg())
    }

    /// Outward-rounded interval multiplication `self * rhs`.
    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn mul(self, rhs: Self) -> Self {
        if self.is_empty() || rhs.is_empty() {
            return Self::EMPTY;
        }
        let p1 = self.lo * rhs.lo;
        let p2 = self.lo * rhs.hi;
        let p3 = self.hi * rhs.lo;
        let p4 = self.hi * rhs.hi;
        if p1.is_nan() || p2.is_nan() || p3.is_nan() || p4.is_nan() {
            // `0 * inf` indeterminate product: conservatively widen to ENTIRE.
            return Self::ENTIRE;
        }
        let lo = p1.min(p2).min(p3).min(p4).next_down();
        let hi = p1.max(p2).max(p3).max(p4).next_up();
        Self { lo, hi }
    }

    /// Outward-rounded interval division `self / rhs`.
    ///
    /// Returns `(Interval64::ENTIRE, true)` whenever `rhs.contains_zero()`.
    #[inline]
    pub fn div_checked(self, rhs: Self) -> (Self, bool) {
        if self.is_empty() || rhs.is_empty() {
            return (Self::EMPTY, false);
        }
        if rhs.contains_zero() {
            return (Self::ENTIRE, true);
        }
        let q1 = self.lo / rhs.lo;
        let q2 = self.lo / rhs.hi;
        let q3 = self.hi / rhs.lo;
        let q4 = self.hi / rhs.hi;
        if q1.is_nan() || q2.is_nan() || q3.is_nan() || q4.is_nan() {
            return (Self::ENTIRE, true);
        }
        let lo = q1.min(q2).min(q3).min(q4).next_down();
        let hi = q1.max(q2).max(q3).max(q4).next_up();
        (Self { lo, hi }, false)
    }

    /// Exact interval absolute value `|self|`.
    #[inline]
    pub fn abs(self) -> Self {
        if self.is_empty() {
            Self::EMPTY
        } else if self.lo >= 0.0 {
            self
        } else if self.hi <= 0.0 {
            self.neg()
        } else {
            Self {
                lo: 0.0,
                hi: (-self.lo).max(self.hi),
            }
        }
    }

    /// Conservative interval square root `√self`.
    ///
    /// Returns `(range, partial_domain)`: when `lo < 0 <= hi`, clamps the domain to `[0, hi]` and
    /// sets `partial_domain = true`. When `hi < 0`, returns `(EMPTY, true)`.
    #[inline]
    pub fn sqrt_checked(self) -> (Self, bool) {
        if self.is_empty() {
            return (Self::EMPTY, false);
        }
        if self.hi < 0.0 {
            return (Self::EMPTY, true);
        }
        if self.lo < 0.0 {
            let hi = step_up(self.hi.sqrt(), 2);
            return (Self { lo: 0.0, hi }, true);
        }
        let lo = step_down(self.lo.sqrt(), 2).max(0.0);
        let hi = step_up(self.hi.sqrt(), 2);
        (Self { lo, hi }, false)
    }

    /// Conservative interval cube root `∛self` (monotonic on all reals).
    #[inline]
    pub fn cbrt(self) -> Self {
        if self.is_empty() {
            return Self::EMPTY;
        }
        Self {
            lo: step_down(self.lo.cbrt(), TRANSCENDENTAL_ULPS),
            hi: step_up(self.hi.cbrt(), TRANSCENDENTAL_ULPS),
        }
    }

    /// Conservative interval `exp(self)` (strictly increasing, `> 0`).
    #[inline]
    pub fn exp(self) -> Self {
        if self.is_empty() {
            return Self::EMPTY;
        }
        Self {
            lo: step_down(self.lo.exp(), TRANSCENDENTAL_ULPS).max(0.0),
            hi: step_up(self.hi.exp(), TRANSCENDENTAL_ULPS),
        }
    }

    /// Conservative interval natural logarithm `ln(self)`.
    ///
    /// Returns `(range, pole, partial_domain)`. Straddling `0` sets `pole = true` and
    /// `partial_domain = true` (since `ln(0+) = -∞`).
    #[inline]
    pub fn ln_checked(self) -> (Self, bool, bool) {
        if self.is_empty() {
            return (Self::EMPTY, false, false);
        }
        if self.hi <= 0.0 {
            return (Self::EMPTY, false, true);
        }
        if self.lo <= 0.0 {
            let hi = step_up(self.hi.ln(), TRANSCENDENTAL_ULPS);
            return (
                Self {
                    lo: f64::NEG_INFINITY,
                    hi,
                },
                true,
                true,
            );
        }
        let lo = step_down(self.lo.ln(), TRANSCENDENTAL_ULPS);
        let hi = step_up(self.hi.ln(), TRANSCENDENTAL_ULPS);
        (Self { lo, hi }, false, false)
    }

    /// Conservative interval base-10 logarithm `log10(self)`.
    #[inline]
    pub fn log10_checked(self) -> (Self, bool, bool) {
        if self.is_empty() {
            return (Self::EMPTY, false, false);
        }
        if self.hi <= 0.0 {
            return (Self::EMPTY, false, true);
        }
        if self.lo <= 0.0 {
            let hi = step_up(self.hi.log10(), TRANSCENDENTAL_ULPS);
            return (
                Self {
                    lo: f64::NEG_INFINITY,
                    hi,
                },
                true,
                true,
            );
        }
        let lo = step_down(self.lo.log10(), TRANSCENDENTAL_ULPS);
        let hi = step_up(self.hi.log10(), TRANSCENDENTAL_ULPS);
        (Self { lo, hi }, false, false)
    }

    /// Conservative interval `sin(self)` accounting for internal extrema at `±π/2 + 2kπ`.
    pub fn sin(self) -> Self {
        if self.is_empty() {
            return Self::EMPTY;
        }
        if !self.is_finite() || (self.hi - self.lo) >= TAU {
            return Self { lo: -1.0, hi: 1.0 };
        }
        // Guard against extreme argument magnitude where `f64` spacing exceeds π.
        if self.lo.abs().max(self.hi.abs()) > 1e14 {
            return Self { lo: -1.0, hi: 1.0 };
        }

        let s_lo = self.lo.sin();
        let s_hi = self.hi.sin();
        let mut lo = step_down(s_lo.min(s_hi), TRANSCENDENTAL_ULPS).max(-1.0);
        let mut hi = step_up(s_lo.max(s_hi), TRANSCENDENTAL_ULPS).min(1.0);

        // Widen the extremum check window slightly so floating-point division never misses a peak.
        let eps = 1e-12 * (1.0 + self.lo.abs().max(self.hi.abs()));
        let check_lo = self.lo - eps;
        let check_hi = self.hi + eps;

        // Maximum +1 at π/2 + 2kπ.
        let k_max = ((check_lo - FRAC_PI_2) / TAU).ceil();
        let peak = FRAC_PI_2 + k_max * TAU;
        if peak <= check_hi {
            hi = 1.0;
        }

        // Minimum -1 at -π/2 + 2kπ.
        let k_min = ((check_lo + FRAC_PI_2) / TAU).ceil();
        let trough = -FRAC_PI_2 + k_min * TAU;
        if trough <= check_hi {
            lo = -1.0;
        }

        Self { lo, hi }
    }

    /// Conservative interval `cos(self)` accounting for internal extrema at `kπ`.
    pub fn cos(self) -> Self {
        if self.is_empty() {
            return Self::EMPTY;
        }
        if !self.is_finite() || (self.hi - self.lo) >= TAU {
            return Self { lo: -1.0, hi: 1.0 };
        }
        if self.lo.abs().max(self.hi.abs()) > 1e14 {
            return Self { lo: -1.0, hi: 1.0 };
        }

        let c_lo = self.lo.cos();
        let c_hi = self.hi.cos();
        let mut lo = step_down(c_lo.min(c_hi), TRANSCENDENTAL_ULPS).max(-1.0);
        let mut hi = step_up(c_lo.max(c_hi), TRANSCENDENTAL_ULPS).min(1.0);

        let eps = 1e-12 * (1.0 + self.lo.abs().max(self.hi.abs()));
        let check_lo = self.lo - eps;
        let check_hi = self.hi + eps;

        // Maximum +1 at 2kπ.
        let k_max = (check_lo / TAU).ceil();
        if k_max * TAU <= check_hi {
            hi = 1.0;
        }

        // Minimum -1 at (2k + 1)π.
        let k_min = ((check_lo - PI) / TAU).ceil();
        if PI + k_min * TAU <= check_hi {
            lo = -1.0;
        }

        Self { lo, hi }
    }

    /// Conservative interval `tan(self)` with exact pole detection at `(k + 1/2)π`.
    ///
    /// Returns `(Interval64::ENTIRE, true)` whenever the interval crosses or touches an asymptote.
    pub fn tan_checked(self) -> (Self, bool) {
        if self.is_empty() {
            return (Self::EMPTY, false);
        }
        if !self.is_finite() || (self.hi - self.lo) >= PI {
            return (Self::ENTIRE, true);
        }
        if self.lo.abs().max(self.hi.abs()) > 1e14 {
            return (Self::ENTIRE, true);
        }

        let eps = 1e-12 * (1.0 + self.lo.abs().max(self.hi.abs()));
        let check_lo = self.lo - eps;
        let check_hi = self.hi + eps;

        let k_pole = ((check_lo - FRAC_PI_2) / PI).ceil();
        let pole_x = FRAC_PI_2 + k_pole * PI;
        if pole_x <= check_hi {
            return (Self::ENTIRE, true);
        }

        let t_lo = self.lo.tan();
        let t_hi = self.hi.tan();
        if !t_lo.is_finite() || !t_hi.is_finite() || t_lo > t_hi {
            return (Self::ENTIRE, true);
        }
        (
            Self {
                lo: step_down(t_lo, TRANSCENDENTAL_ULPS),
                hi: step_up(t_hi, TRANSCENDENTAL_ULPS),
            },
            false,
        )
    }

    /// Conservative exact integer power `self^n` with automatic pole detection for `n < 0`.
    pub fn pow_int_checked(self, n: i32) -> (Self, bool, bool) {
        if self.is_empty() {
            return (Self::EMPTY, false, false);
        }
        if n == 0 {
            return (Self::point(1.0), false, self.contains_zero());
        }
        if n == 1 {
            return (self, false, false);
        }
        if n < 0 {
            let pos = if n == i32::MIN {
                // `x^(-2^31)` is even and tiny/huge; handle via square of `x^(2^30)`.
                let half = self.pow_pos_int(1 << 30);
                half.mul(half)
            } else {
                self.pow_pos_int(-n)
            };
            let (q, pole) = Self::point(1.0).div_checked(pos);
            return (q, pole, false);
        }
        (self.pow_pos_int(n), false, false)
    }

    /// Outward-rounded exact positive integer power via `O(log n)` interval binary exponentiation
    /// (sound for arbitrary `n`, including large exponents like `n = 256` or `n = 1000`).
    fn pow_pos_int(self, n: i32) -> Self {
        debug_assert!(n > 0);
        let exp = n.unsigned_abs();
        if exp % 2 == 1 {
            // Odd power is strictly monotone on ℝ: enclose endpoints with outward binary pow.
            let lo_iv = Self::point(self.lo).pow_pos_point_binary(exp);
            let hi_iv = Self::point(self.hi).pow_pos_point_binary(exp);
            Self {
                lo: lo_iv.lo,
                hi: hi_iv.hi,
            }
        } else if self.lo >= 0.0 {
            let lo_iv = Self::point(self.lo).pow_pos_point_binary(exp);
            let hi_iv = Self::point(self.hi).pow_pos_point_binary(exp);
            Self {
                lo: lo_iv.lo.max(0.0),
                hi: hi_iv.hi,
            }
        } else if self.hi <= 0.0 {
            let lo_iv = Self::point(-self.hi).pow_pos_point_binary(exp);
            let hi_iv = Self::point(-self.lo).pow_pos_point_binary(exp);
            Self {
                lo: lo_iv.lo.max(0.0),
                hi: hi_iv.hi,
            }
        } else {
            let m = (-self.lo).max(self.hi);
            let hi_iv = Self::point(m).pow_pos_point_binary(exp);
            Self {
                lo: 0.0,
                hi: hi_iv.hi,
            }
        }
    }

    fn pow_pos_point_binary(self, mut exp: u32) -> Self {
        let mut base = self;
        let mut acc = Self::point(1.0);
        while exp > 0 {
            if (exp & 1) != 0 {
                acc = acc.mul(base);
            }
            exp >>= 1;
            if exp > 0 {
                base = base.mul(base);
            }
        }
        acc
    }

    /// Outward-rounded enclosure of `|x|^(numer/denom)` for a positive finite scalar `x > 0`,
    /// computed via `exp(ln([x]) * ([numer] / [denom]))` AND widened to enclose scalar
    /// `x.powf(numer/denom)` so both exact real values and `eval_f64` are strictly contained.
    fn pow_pos_odd_rat_point(x: f64, numer: i32, denom: i32) -> Self {
        debug_assert!(x >= 0.0);
        if x == 0.0 {
            return if numer > 0 {
                Self::point(0.0)
            } else {
                Self::ENTIRE
            };
        }
        let (ln_x, _, _) = Self::point(x).ln_checked();
        let (rat_iv, _) = Self::point(f64::from(numer)).div_checked(Self::point(f64::from(denom)));
        let exact_iv = ln_x.mul(rat_iv).exp();
        let scalar = x.powf(f64::from(numer) / f64::from(denom));
        let lo = if scalar.is_finite() {
            exact_iv.lo.min(scalar).max(0.0)
        } else {
            exact_iv.lo.max(0.0)
        };
        let hi = if scalar.is_finite() {
            exact_iv.hi.max(scalar)
        } else {
            exact_iv.hi
        };
        Self { lo, hi }
    }

    /// Conservative exact odd-denominator rational power `self^(numer/denom)` (`denom >= 3` odd,
    /// reduced fraction). Uses outward-rounded interval `exp(ln(|x|) * ([p]/[q]))` so large
    /// exponents and extreme magnitudes (`1e±300^(2/3)`) never under-enclose, supports negative
    /// real bases (`x^(2/3)`, `x^(1/5)`), and detects vertical poles at `0` when `numer < 0`.
    pub fn pow_odd_rat_checked(self, numer: i32, denom: i32) -> (Self, bool, bool) {
        if self.is_empty() {
            return (Self::EMPTY, false, false);
        }
        if numer == 0 {
            return (Self::point(1.0), false, self.contains_zero());
        }
        let eval_signed = |x: f64| -> Self {
            let mag = Self::pow_pos_odd_rat_point(x.abs(), numer, denom);
            if x < 0.0 && numer % 2 != 0 {
                mag.neg()
            } else {
                mag
            }
        };
        if numer < 0 {
            if self.contains_zero() {
                return (Self::ENTIRE, true, false);
            }
            let a = eval_signed(self.lo);
            let b = eval_signed(self.hi);
            return (
                Self {
                    lo: a.lo.min(b.lo),
                    hi: a.hi.max(b.hi),
                },
                false,
                false,
            );
        }
        // Positive numerator.
        if numer % 2 != 0 {
            // Strictly increasing on all of ℝ.
            let lo_iv = eval_signed(self.lo);
            let hi_iv = eval_signed(self.hi);
            (
                Self {
                    lo: lo_iv.lo,
                    hi: hi_iv.hi,
                },
                false,
                false,
            )
        } else if self.lo >= 0.0 {
            let lo_iv = Self::pow_pos_odd_rat_point(self.lo, numer, denom);
            let hi_iv = Self::pow_pos_odd_rat_point(self.hi, numer, denom);
            (
                Self {
                    lo: lo_iv.lo.max(0.0),
                    hi: hi_iv.hi,
                },
                false,
                false,
            )
        } else if self.hi <= 0.0 {
            let lo_iv = Self::pow_pos_odd_rat_point(-self.hi, numer, denom);
            let hi_iv = Self::pow_pos_odd_rat_point(-self.lo, numer, denom);
            (
                Self {
                    lo: lo_iv.lo.max(0.0),
                    hi: hi_iv.hi,
                },
                false,
                false,
            )
        } else {
            let m = (-self.lo).max(self.hi);
            let hi_iv = Self::pow_pos_odd_rat_point(m, numer, denom);
            (
                Self {
                    lo: 0.0,
                    hi: hi_iv.hi,
                },
                false,
                false,
            )
        }
    }

    /// General real power `self ^ exp`, aligned strictly with scalar real `Op::Pow` semantics:
    /// defined for `self > 0` (`exp(exp * ln(self))`), or `self == 0` when `exp > 0` (`= 0`).
    /// Exact integer and odd-denominator rational powers use [`Self::pow_int_checked`] and
    /// [`Self::pow_odd_rat_checked`].
    pub fn pow_checked(self, exp: Self) -> (Self, bool, bool) {
        if self.is_empty() || exp.is_empty() {
            return (Self::EMPTY, false, false);
        }
        if self.hi < 0.0 {
            return (Self::EMPTY, false, true);
        }
        if self.hi == 0.0 {
            if exp.hi <= 0.0 {
                return (Self::EMPTY, exp.lo < 0.0, true);
            }
            if exp.lo > 0.0 {
                return (Self::point(0.0), false, self.lo < 0.0);
            }
            return (Self::point(0.0), exp.lo < 0.0, true);
        }
        if self.lo <= 0.0 {
            if exp.lo > 0.0 {
                // On `[0, hi]` with `exp > 0`, `a^b` increases with `a` from `0` up to `hi^exp`.
                let hi_pow = Self::point(self.hi).ln_checked().0.mul(exp).exp();
                return (
                    Self {
                        lo: 0.0,
                        hi: hi_pow.hi.max(0.0),
                    },
                    false,
                    self.lo < 0.0,
                );
            }
            return (
                Self {
                    lo: 0.0,
                    hi: f64::INFINITY,
                },
                true,
                true,
            );
        }

        let (ln_a, pole, partial) = self.ln_checked();
        let prod = ln_a.mul(exp);
        (prod.exp(), pole, partial)
    }
}

/// Scalar evaluation of `x^(numer/denom)` for odd `denom >= 3` (`numer` reduced).
#[inline]
pub(crate) fn pow_odd_rat_f64(x: f64, numer: i32, denom: i32) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    if x == 0.0 {
        return if numer > 0 { 0.0 } else { f64::NAN };
    }
    let exp = f64::from(numer) / f64::from(denom);
    let mag = x.abs().powf(exp);
    if x < 0.0 && numer % 2 != 0 { -mag } else { mag }
}

#[inline]
fn step_down(mut x: f64, ulps: u32) -> f64 {
    if !x.is_finite() {
        return x;
    }
    for _ in 0..ulps {
        x = x.next_down();
    }
    x
}

#[inline]
fn step_up(mut x: f64, ulps: u32) -> f64 {
    if !x.is_finite() {
        return x;
    }
    for _ in 0..ulps {
        x = x.next_up();
    }
    x
}
