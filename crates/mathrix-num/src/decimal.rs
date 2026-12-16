use std::cmp::Ordering;

use dashu_int::UBig;
use dashu_int::ops::BitTest;

/// Exact base-10 normalized decimal representation.
///
/// Value convention:
/// - For zero: `negative = false`, `digits = "0"`, `exp10 = 0`.
/// - For non-zero: `(-1)^negative * (d_0 . d_1 d_2 ... d_{k-1}) * 10^exp10`, where `digits`
///   consists solely of ASCII `'0'..='9'` with `d_0 != '0'`.
///
/// Examples:
/// - `4.8284` → `DecimalRepr { negative: false, digits: "48284", exp10: 0 }`
/// - `123.45` → `DecimalRepr { negative: false, digits: "12345", exp10: 2 }`
/// - `0.005`  → `DecimalRepr { negative: false, digits: "5", exp10: -3 }`
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DecimalRepr {
    /// Sign flag (`false` for zero and positive numbers).
    pub negative: bool,
    /// Significant ASCII decimal digits (`"0"` for zero; otherwise no leading `'0'`).
    pub digits: String,
    /// Base-10 scientific exponent of the leading digit.
    pub exp10: i64,
}

impl DecimalRepr {
    /// Exact zero decimal representation.
    pub fn zero() -> Self {
        Self {
            negative: false,
            digits: "0".to_owned(),
            exp10: 0,
        }
    }

    /// Formats using canonical `.` decimal mark in plain fixed notation when `exp10` is moderate
    /// (`-6 <= exp10 < sig_digits + 6`), or scientific notation otherwise.
    pub fn to_canonical_string(&self) -> String {
        if self.digits == "0" {
            return "0".to_owned();
        }
        let len = self.digits.len() as i64;
        if self.exp10 >= -4 && self.exp10 < len.max(12) {
            self.to_plain_string('.')
        } else {
            self.to_sci_string('.')
        }
    }

    /// Formats in fixed-point notation with the given decimal mark (`'.'` or `','`).
    pub fn to_plain_string(&self, mark: char) -> String {
        if self.digits == "0" {
            return "0".to_owned();
        }
        let mut out = String::new();
        if self.negative {
            out.push('-');
        }
        let len = self.digits.len() as i64;
        if self.exp10 < 0 {
            out.push('0');
            out.push(mark);
            for _ in 0..(-self.exp10 - 1) {
                out.push('0');
            }
            out.push_str(&self.digits);
        } else if self.exp10 + 1 >= len {
            out.push_str(&self.digits);
            for _ in 0..(self.exp10 + 1 - len) {
                out.push('0');
            }
        } else {
            let split = (self.exp10 + 1) as usize;
            out.push_str(&self.digits[..split]);
            out.push(mark);
            out.push_str(&self.digits[split..]);
        }
        out
    }

    /// Formats in scientific notation (e.g. `4.1971e323228496`).
    pub fn to_sci_string(&self, mark: char) -> String {
        if self.digits == "0" {
            return "0".to_owned();
        }
        let mut out = String::new();
        if self.negative {
            out.push('-');
        }
        out.push_str(&self.digits[..1]);
        if self.digits.len() > 1 {
            out.push(mark);
            out.push_str(&self.digits[1..]);
        }
        if self.exp10 != 0 {
            out.push('e');
            out.push_str(&self.exp10.to_string());
        }
        out
    }
}

/// Rounds an exact strictly-positive dyadic rational `num * 2^exp2` (`num > 0`) to
/// `sig_digits` significant decimal digits using exact IEEE round-half-to-even.
///
/// Uses pure integer arithmetic (`UBig`) — zero floating-point rounding ambiguity.
pub(crate) fn round_positive_dyadic_to_decimal(
    num: &UBig,
    exp2: i64,
    sig_digits: u32,
) -> Option<DecimalRepr> {
    // Guard against astronomical exponents that would blow up 5^|k| materialization.
    const MAX_DEC_EXP10: i64 = 100_000;

    if num.is_zero() || sig_digits == 0 {
        return None;
    }

    // Step 1: Compute exact k = floor(log10(num * 2^exp2)).
    let msb_log2 = i128::from(num.bit_len() as i64 - 1) + i128::from(exp2);
    let est_k = (msb_log2 * 301_029_995) / 1_000_000_000;
    if est_k.abs() > i128::from(MAX_DEC_EXP10) {
        return None;
    }
    let mut k = est_k as i64;

    // Refine k using exact comparison of `num * 2^exp2` against `10^k`.
    while cmp_dyadic_pow10(num, exp2, k) == Ordering::Less {
        k -= 1;
    }
    while cmp_dyadic_pow10(num, exp2, k + 1) != Ordering::Less {
        k += 1;
    }

    // Step 2: Scale by 10^shift where shift = (sig_digits - 1) - k, so the scaled value
    // lies in [10^(sig_digits - 1), 10^sig_digits).
    let shift = i64::from(sig_digits - 1).checked_sub(k)?;

    // Represent x * 10^shift = P / Q with exact positive UBig P, Q.
    // x * 10^shift = num * 2^(exp2 + shift) * 5^shift.
    let exp2_total = exp2.checked_add(shift)?;
    let (mut p, mut q) = (num.clone(), UBig::ONE);

    if exp2_total >= 0 {
        let s = usize::try_from(exp2_total).ok()?;
        p <<= s;
    } else {
        let s = usize::try_from(-exp2_total).ok()?;
        q <<= s;
    }

    if shift >= 0 {
        let s = usize::try_from(shift).ok()?;
        p *= UBig::from(5u32).pow(s);
    } else {
        let s = usize::try_from(-shift).ok()?;
        q *= UBig::from(5u32).pow(s);
    }

    // Step 3: Exact Euclidean division P = quot * Q + rem, then round half-to-even.
    let mut quot = &p / &q;
    let rem = &p % &q;
    let twice_rem = &rem << 1;
    match twice_rem.cmp(&q) {
        Ordering::Greater => quot += UBig::ONE,
        Ordering::Equal => {
            if quot.bit(0) {
                quot += UBig::ONE;
            }
        }
        Ordering::Less => {}
    }

    // Handle carry-over (e.g. 9.9999 -> 10.000).
    let limit = UBig::from(10u32).pow(sig_digits as usize);
    let mut final_exp10 = k;
    if quot >= limit {
        quot /= UBig::from(10u32);
        final_exp10 = final_exp10.checked_add(1)?;
    }

    let digits = quot.to_string();
    Some(DecimalRepr {
        negative: false,
        digits,
        exp10: final_exp10,
    })
}

/// Compares exact positive dyadic `num * 2^exp2` against `10^k = 2^k * 5^k`.
fn cmp_dyadic_pow10(num: &UBig, exp2: i64, k: i64) -> Ordering {
    // Compare num * 2^(exp2 - k) vs 5^k.
    let diff2 = exp2 - k;
    let mut lhs = num.clone();
    let mut rhs = UBig::ONE;

    if diff2 >= 0 {
        if let Ok(s) = usize::try_from(diff2) {
            lhs <<= s;
        } else {
            return Ordering::Greater;
        }
    } else if let Ok(s) = usize::try_from(-diff2) {
        rhs <<= s;
    } else {
        return Ordering::Less;
    }

    if k >= 0 {
        if let Ok(s) = usize::try_from(k) {
            rhs *= UBig::from(5u32).pow(s);
        } else {
            return Ordering::Less;
        }
    } else if let Ok(s) = usize::try_from(-k) {
        lhs *= UBig::from(5u32).pow(s);
    } else {
        return Ordering::Greater;
    }

    lhs.cmp(&rhs)
}
