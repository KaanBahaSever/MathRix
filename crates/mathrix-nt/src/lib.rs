#![forbid(unsafe_code)]

//! Pure-Rust arbitrary-precision number theory and cryptography engine for MathRix.
//!
//! All algorithms operate over [`mathrix_num::Integer`] (`dashu-int`), enforce cooperative
//! cancellation via [`CancelToken`], guard against exponential memory blowup, and emit traceable
//! EN/TR step explanations into [`RewriteCtx`].
//!
//! Supported operations:
//! - [`is_prime`] (`isprime(n)`): deterministic Miller–Rabin for all `< 2^64`, plus 25-base
//!   Miller–Rabin + Strong Lucas (BPSW) for arbitrary-precision integers.
//! - [`factor_integer`] (`factor(n)`): trial division + Brent–Pollard Rho returning prime-power
//!   factorization.
//! - [`gcd_many`], [`lcm_many`], [`extended_gcd`] (`gcd`, `lcm`, `egcd`).
//! - [`mod_pow`], [`mod_inv`] (`modpow`, `modinv`): binary square-and-multiply supporting
//!   2048-bit+ RSA integers.
//! - [`euler_totient`] (`totient` / `phi`), [`divisors`] (upper-bound guarded), [`crt`]
//!   (Chinese Remainder Theorem), and [`jacobi_symbol`] (`jacobi`).

pub mod coding;
pub mod crypto;

use std::collections::BTreeMap;

pub use coding::{hamming_decode, hamming_encode, linear_code_weight};
pub use crypto::{
    EcPoint, MAX_EC_ENUM_PRIME, aes_gf_mul, aes_sbox, dh_exchange, ec_add, ec_is_on_curve, ec_mul,
    ec_points, lfsr, validate_ec_curve,
};

use dashu_int::UBig;
use dashu_int::ops::BitTest;
use mathrix_ir::{BuiltinFn, CancelToken, Constant, ExprId, Func, Interrupted, Node};
use mathrix_num::Integer;
use mathrix_rules::RewriteCtx;
use mathrix_steps::{ExprPath, RuleId, Step, StepKind, StepLevel, Template};
use smallvec::SmallVec;

#[inline]
fn check_cancel(cancel: &CancelToken) -> Result<(), Interrupted> {
    if cancel.is_cancelled() {
        Err(Interrupted::Cancelled)
    } else {
        Ok(())
    }
}

#[inline]
fn divmod_nonzero(a: &Integer, m: &Integer) -> (Integer, Integer) {
    a.divrem_floor(m).expect("divisor is non-zero")
}

#[inline]
fn rem_pos(a: &Integer, m: &Integer) -> Integer {
    divmod_nonzero(a, m).1
}

/// Maximum number of positive divisors enumerated by [`divisors`] to prevent OOM blowup.
pub const MAX_DIVISORS: usize = 10_000;

/// Maximum Brent–Pollard Rho inner iterations per cofactor before returning
/// [`Interrupted::BudgetExceeded`].
const MAX_RHO_STEPS: usize = 400_000;

/// Maximum bit length for factoring attempts so giant RSA semiprimes fail gracefully under budget.
const MAX_FACTOR_BITS: usize = 256;

/// Canonical Sprint 6 number-theory `RuleId`s that must exist in `locales/{en,tr}.toml`.
pub const SPRINT6_NT_RULE_IDS: &[RuleId] = &[
    RuleId("nt.isprime"),
    RuleId("nt.factor"),
    RuleId("nt.gcd"),
    RuleId("nt.lcm"),
    RuleId("nt.egcd"),
    RuleId("nt.modpow"),
    RuleId("nt.modinv"),
    RuleId("nt.totient"),
    RuleId("nt.divisors"),
    RuleId("nt.crt"),
    RuleId("nt.jacobi"),
];

/// Exact prime-power factorization of an integer: `(-1 if negative) * ∏ p^e`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Factorization {
    /// Whether the original integer was strictly negative.
    pub negative: bool,
    /// Sorted `(prime, exponent)` pairs with `prime >= 2` and `exponent >= 1`.
    pub factors: Vec<(Integer, u32)>,
}

// ============================================================================
// Primality Testing (Deterministic u64 MR + Arbitrary-Precision BPSW/MR-25)
// ============================================================================

/// First 12 primes — provably 100% deterministic Miller–Rabin base set for all `n < 2^64`.
const DET_MR_BASES_U64: [u64; 12] = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37];

/// First 25 primes used for arbitrary-precision trial division & Miller–Rabin witnesses.
const SMALL_PRIMES: [u64; 25] = [
    2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53, 59, 61, 67, 71, 73, 79, 83, 89, 97,
];

/// Tests whether `n` is a prime integer (`n >= 2`).
///
/// - For all `n < 2^64`, uses the 12-base deterministic Miller–Rabin suite (100% exact).
/// - For larger arbitrary-precision integers, runs small-prime trial division, 25-base strong
///   Miller–Rabin, and the Strong Lucas probable prime test (BPSW).
pub fn is_prime(n: &Integer, cancel: &CancelToken) -> Result<bool, Interrupted> {
    check_cancel(cancel)?;
    if !n.is_positive() || n.is_one() {
        return Ok(false);
    }
    if let Some(v) = n.to_u64() {
        return Ok(is_prime_u64(v));
    }
    is_prime_ubig(&n.unsigned_abs(), cancel)
}

fn is_prime_u64(n: u64) -> bool {
    if n < 2 {
        return false;
    }
    for &p in &DET_MR_BASES_U64 {
        if n == p {
            return true;
        }
        if n % p == 0 {
            return false;
        }
    }
    let d_full = n - 1;
    let s = d_full.trailing_zeros();
    let d = d_full >> s;

    'witness: for &a in &DET_MR_BASES_U64 {
        if a >= n {
            continue;
        }
        let mut x = pow_mod_u64(a, d, n);
        if x == 1 || x == n - 1 {
            continue;
        }
        for _ in 1..s {
            x = mul_mod_u64(x, x, n);
            if x == n - 1 {
                continue 'witness;
            }
        }
        return false;
    }
    true
}

#[inline]
fn mul_mod_u64(a: u64, b: u64, m: u64) -> u64 {
    ((u128::from(a) * u128::from(b)) % u128::from(m)) as u64
}

fn pow_mod_u64(mut base: u64, mut exp: u64, m: u64) -> u64 {
    if m == 1 {
        return 0;
    }
    let mut res = 1u64;
    base %= m;
    while exp > 0 {
        if exp & 1 == 1 {
            res = mul_mod_u64(res, base, m);
        }
        base = mul_mod_u64(base, base, m);
        exp >>= 1;
    }
    res
}

fn is_prime_ubig(n: &UBig, cancel: &CancelToken) -> Result<bool, Interrupted> {
    if n <= &UBig::ONE {
        return Ok(false);
    }
    for &p in &SMALL_PRIMES {
        let pu = UBig::from(p);
        if n == &pu {
            return Ok(true);
        }
        if (n % &pu) == UBig::ZERO {
            return Ok(false);
        }
    }

    // Write `n - 1 = d * 2^s` with `d` odd.
    let n_minus_1 = n - UBig::ONE;
    let s = n_minus_1.trailing_zeros().unwrap_or(0);
    let d = &n_minus_1 >> s;

    for &a in &SMALL_PRIMES {
        check_cancel(cancel)?;
        let au = UBig::from(a);
        if &au >= n {
            continue;
        }
        let mut x = pow_mod_ubig(&au, &d, n, cancel)?;
        if x == UBig::ONE || x == n_minus_1 {
            continue;
        }
        let mut composite = true;
        for _ in 1..s {
            check_cancel(cancel)?;
            x = (&x * &x) % n;
            if x == n_minus_1 {
                composite = false;
                break;
            }
        }
        if composite {
            return Ok(false);
        }
    }

    // Complete BPSW with a Strong Lucas probable prime check (eliminates all MR-only pseudoprimes).
    strong_lucas_prp(&Integer::from_ubig(n.clone()), cancel)
}

/// Strong Lucas probable prime test using Selfridge's parameter selection (`D = 5, -7, 9, -11, ...`).
fn strong_lucas_prp(n: &Integer, cancel: &CancelToken) -> Result<bool, Interrupted> {
    check_cancel(cancel)?;
    // Reject perfect squares immediately so Selfridge's D-search is guaranteed to terminate.
    if let Ok((_, true)) = n.integer_root(2) {
        return Ok(false);
    }

    let mut d_abs = 5i64;
    let mut sign = 1i64;
    let d_val = loop {
        check_cancel(cancel)?;
        let cand = Integer::from(d_abs * sign);
        let j = jacobi_symbol(&cand, n).unwrap_or(0);
        if j == -1 {
            break cand;
        }
        if j == 0 && &cand.abs() < n {
            return Ok(false);
        }
        d_abs += 2;
        sign = -sign;
    };

    // P = 1, Q = (1 - D) / 4.
    let q_val = divmod_nonzero(&(&Integer::one() - &d_val), &Integer::from(4i64)).0;
    let n_plus_1 = (n + &Integer::one()).unsigned_abs();
    let s = n_plus_1.trailing_zeros().unwrap_or(0);
    let d_odd = &n_plus_1 >> s;

    let (mut u, mut v, mut qk) = lucas_uv_mod(&d_val, &q_val, &d_odd, n, cancel)?;
    if u.is_zero() || v.is_zero() {
        return Ok(true);
    }
    let two = Integer::from(2i64);
    for _ in 1..s {
        check_cancel(cancel)?;
        // V_{2k} = V_k^2 - 2 * Q^k (mod n)
        let v2 = &v * &v;
        let sub = &two * &qk;
        v = rem_pos(&(&v2 - &sub), n);
        if v.is_zero() {
            return Ok(true);
        }
        qk = rem_pos(&(&qk * &qk), n);
        u = rem_pos(&(&u * &v), n);
    }
    Ok(false)
}

/// Computes `(U_k, V_k, Q^k) mod n` for Lucas sequence with `P = 1, Q = q, D = d_val`.
fn lucas_uv_mod(
    d_val: &Integer,
    q: &Integer,
    k: &UBig,
    n: &Integer,
    cancel: &CancelToken,
) -> Result<(Integer, Integer, Integer), Interrupted> {
    let bits = k.bit_len();
    let mut u = Integer::one();
    let mut v = Integer::one();
    let mut qk = rem_pos(q, n);
    let two = Integer::from(2i64);

    let div2_mod = |x: Integer| -> Integer {
        let r = rem_pos(&x, n);
        if (&r % &two).is_zero() {
            divmod_nonzero(&r, &two).0
        } else {
            divmod_nonzero(&(&r + n), &two).0
        }
    };

    for i in (0..bits.saturating_sub(1)).rev() {
        if i % 32 == 0 {
            check_cancel(cancel)?;
        }
        // Double step: U_{2m} = U_m * V_m, V_{2m} = V_m^2 - 2*Q^m, Q^{2m} = (Q^m)^2
        let u_new = rem_pos(&(&u * &v), n);
        let v_new = rem_pos(&(&(&v * &v) - &(&two * &qk)), n);
        let qk_new = rem_pos(&(&qk * &qk), n);
        u = u_new;
        v = v_new;
        qk = qk_new;

        if k.bit(i) {
            // Add 1 step (`P = 1`): U_{m+1} = (U_m + V_m)/2, V_{m+1} = (D*U_m + V_m)/2
            let u_add = div2_mod(&u + &v);
            let v_add = div2_mod(&(d_val * &u) + &v);
            let qk_add = rem_pos(&(&qk * q), n);
            u = u_add;
            v = v_add;
            qk = qk_add;
        }
    }
    Ok((u, v, qk))
}

// ============================================================================
// Integer Prime Factorization (Trial Division + Brent–Pollard Rho)
// ============================================================================

/// Factors an integer `n` into its sorted prime-power factorization.
///
/// For `n == 0` or `|n| == 1`, returns an empty `factors` vector.
pub fn factor_integer(n: &Integer, cancel: &CancelToken) -> Result<Factorization, Interrupted> {
    check_cancel(cancel)?;
    if n.is_zero() {
        return Ok(Factorization {
            negative: false,
            factors: Vec::new(),
        });
    }
    let negative = n.is_negative();
    let mut rem = n.abs();
    if rem.is_one() {
        return Ok(Factorization {
            negative,
            factors: Vec::new(),
        });
    }
    if rem.bit_len() > MAX_FACTOR_BITS {
        // Still allow trivial prime detection before enforcing factoring budget.
        if is_prime(&rem, cancel)? {
            return Ok(Factorization {
                negative,
                factors: vec![(rem, 1)],
            });
        }
        return Err(Interrupted::BudgetExceeded);
    }

    let mut counts: BTreeMap<Integer, u32> = BTreeMap::new();

    // 1. Fast trial division up to 10,000.
    let mut pull = |d: u64, rem: &mut Integer| {
        let di = Integer::from(d);
        let mut exp = 0u32;
        while (&*rem % &di).is_zero() {
            *rem = &*rem / &di;
            exp += 1;
        }
        if exp > 0 {
            *counts.entry(di).or_insert(0) += exp;
        }
    };
    pull(2, &mut rem);
    pull(3, &mut rem);
    let mut d = 5u64;
    while d <= 10_000 {
        if d % 600 == 5 {
            check_cancel(cancel)?;
        }
        let d_sq = Integer::from(d * d);
        if d_sq > rem {
            break;
        }
        pull(d, &mut rem);
        pull(d + 2, &mut rem);
        d += 6;
    }

    if rem > Integer::one() {
        let mut stack = vec![rem];
        while let Some(cur) = stack.pop() {
            check_cancel(cancel)?;
            if cur.is_one() {
                continue;
            }
            if is_prime(&cur, cancel)? {
                *counts.entry(cur).or_insert(0) += 1;
                continue;
            }
            // Fast exact square split (e.g. `p^2` where Pollard Rho can otherwise spin longer).
            if let Ok((root, true)) = cur.integer_root(2) {
                stack.push(root.clone());
                stack.push(root);
                continue;
            }
            let factor = brent_pollard_rho(&cur, cancel)?;
            let other = &cur / &factor;
            stack.push(factor);
            stack.push(other);
        }
    }

    Ok(Factorization {
        negative,
        factors: counts.into_iter().collect(),
    })
}

/// Brent's cycle-finding variant of Pollard's Rho algorithm with batched GCDs.
fn brent_pollard_rho(n: &Integer, cancel: &CancelToken) -> Result<Integer, Interrupted> {
    if let Some(v) = n.to_u64() {
        return Ok(Integer::from(brent_rho_u64(v, cancel)?));
    }
    let nu = n.unsigned_abs();
    let mut steps = 0usize;
    for c_val in 1u64..128 {
        let c = UBig::from(c_val);
        let mut y = UBig::from(2u64);
        let mut r = 1usize;
        let mut q = UBig::ONE;
        let mut g = UBig::ONE;
        let mut ys = y.clone();
        let mut x = y.clone();
        let m = 128usize;

        while g == UBig::ONE {
            x.clone_from(&y);
            for _ in 0..r {
                y = ((&y * &y) + &c) % &nu;
            }
            let mut k = 0usize;
            while k < r && g == UBig::ONE {
                check_cancel(cancel)?;
                ys.clone_from(&y);
                let limit = m.min(r - k);
                for _ in 0..limit {
                    y = ((&y * &y) + &c) % &nu;
                    let diff = if x >= y { &x - &y } else { &y - &x };
                    q = (&q * &diff) % &nu;
                    steps += 1;
                    if steps > MAX_RHO_STEPS {
                        return Err(Interrupted::BudgetExceeded);
                    }
                }
                g = ubig_gcd(&q, &nu);
                k += limit;
            }
            r <<= 1;
        }
        if g == nu {
            loop {
                check_cancel(cancel)?;
                ys = ((&ys * &ys) + &c) % &nu;
                let diff = if x >= ys { &x - &ys } else { &ys - &x };
                g = ubig_gcd(&diff, &nu);
                if g > UBig::ONE {
                    break;
                }
            }
        }
        if g > UBig::ONE && g < nu {
            return Ok(Integer::from_ubig(g));
        }
    }
    Err(Interrupted::BudgetExceeded)
}

fn brent_rho_u64(n: u64, cancel: &CancelToken) -> Result<u64, Interrupted> {
    if n % 2 == 0 {
        return Ok(2);
    }
    let mut steps = 0usize;
    for c in 1u64..128 {
        let mut y = 2u64 % n;
        let mut r = 1usize;
        let mut q = 1u64;
        let mut g = 1u64;
        let mut ys = y;
        let mut x = y;
        let m = 128usize;

        while g == 1 {
            x = y;
            for _ in 0..r {
                y = (mul_mod_u64(y, y, n) + c) % n;
            }
            let mut k = 0usize;
            while k < r && g == 1 {
                check_cancel(cancel)?;
                ys = y;
                let limit = m.min(r - k);
                for _ in 0..limit {
                    y = (mul_mod_u64(y, y, n) + c) % n;
                    let diff = x.abs_diff(y);
                    q = mul_mod_u64(q, diff, n);
                    steps += 1;
                    if steps > MAX_RHO_STEPS {
                        return Err(Interrupted::BudgetExceeded);
                    }
                }
                g = gcd_u64(q, n);
                k += limit;
            }
            r <<= 1;
        }
        if g == n {
            loop {
                check_cancel(cancel)?;
                ys = (mul_mod_u64(ys, ys, n) + c) % n;
                g = gcd_u64(x.abs_diff(ys), n);
                if g > 1 {
                    break;
                }
            }
        }
        if g > 1 && g < n {
            return Ok(g);
        }
    }
    Err(Interrupted::BudgetExceeded)
}

#[inline]
fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

fn ubig_gcd(a: &UBig, b: &UBig) -> UBig {
    if a == &UBig::ZERO {
        return b.clone();
    }
    if b == &UBig::ZERO {
        return a.clone();
    }
    Integer::from_ubig(a.clone())
        .gcd(&Integer::from_ubig(b.clone()))
        .unsigned_abs()
}

// ============================================================================
// GCD, LCM, Extended GCD, Modular Exponentiation & Inverse, Totient, Divisors, CRT, Jacobi
// ============================================================================

/// Greatest common divisor of 2+ integers (always non-negative; `gcd(0, 0) = 0`).
pub fn gcd_many(vals: &[Integer]) -> Integer {
    let mut acc = Integer::zero();
    for v in vals {
        if v.is_zero() {
            continue;
        }
        if acc.is_zero() {
            acc = v.abs();
        } else {
            acc = acc.gcd(v);
        }
    }
    acc
}

/// Least common multiple of 2+ integers (always non-negative; returns `0` if any argument is `0`).
pub fn lcm_many(vals: &[Integer]) -> Integer {
    if vals.is_empty() {
        return Integer::zero();
    }
    let mut acc = vals[0].abs();
    for v in &vals[1..] {
        acc = acc.lcm(v);
        if acc.is_zero() {
            return acc;
        }
    }
    acc
}

/// Extended Euclidean algorithm returning `(g, x, y)` such that `g = gcd(a, b) >= 0` and
/// `a * x + b * y == g`.
pub fn extended_gcd(a: &Integer, b: &Integer) -> (Integer, Integer, Integer) {
    let mut old_r = a.clone();
    let mut r = b.clone();
    let mut old_s = Integer::one();
    let mut s = Integer::zero();
    let mut old_t = Integer::zero();
    let mut t = Integer::one();

    while !r.is_zero() {
        let (q, rem) = divmod_nonzero(&old_r, &r);
        old_r = r;
        r = rem;

        let next_s = &old_s - &(&q * &s);
        old_s = s;
        s = next_s;

        let next_t = &old_t - &(&q * &t);
        old_t = t;
        t = next_t;
    }

    if old_r.is_negative() {
        (-old_r, -old_s, -old_t)
    } else {
        (old_r, old_s, old_t)
    }
}

/// Fast binary modular exponentiation `base^exp mod m` supporting arbitrarily large RSA integers.
///
/// Returns `Ok(None)` when `m <= 0` or when `exp < 0` and `gcd(base, m) != 1`.
pub fn mod_pow(
    base: &Integer,
    exp: &Integer,
    modulus: &Integer,
    cancel: &CancelToken,
) -> Result<Option<Integer>, Interrupted> {
    check_cancel(cancel)?;
    if !modulus.is_positive() {
        return Ok(None);
    }
    if modulus.is_one() {
        return Ok(Some(Integer::zero()));
    }
    if exp.is_negative() {
        let Some(inv) = mod_inv(base, modulus) else {
            return Ok(None);
        };
        let pos_exp = exp.abs();
        return mod_pow(&inv, &pos_exp, modulus, cancel);
    }

    let base_norm = rem_pos(base, modulus).unsigned_abs();
    let exp_u = exp.unsigned_abs();
    let mod_u = modulus.unsigned_abs();
    let res = pow_mod_ubig(&base_norm, &exp_u, &mod_u, cancel)?;
    Ok(Some(Integer::from_ubig(res)))
}

fn pow_mod_ubig(
    base: &UBig,
    exp: &UBig,
    modulus: &UBig,
    cancel: &CancelToken,
) -> Result<UBig, Interrupted> {
    if modulus == &UBig::ONE {
        return Ok(UBig::ZERO);
    }
    let mut result = UBig::ONE;
    let mut cur = base % modulus;
    let bits = exp.bit_len();
    for i in 0..bits {
        if i % 64 == 0 {
            check_cancel(cancel)?;
        }
        if exp.bit(i) {
            result = (&result * &cur) % modulus;
        }
        if i + 1 < bits {
            cur = (&cur * &cur) % modulus;
        }
    }
    Ok(result)
}

/// Modular multiplicative inverse `a^(-1) mod m` normalized to `[1, m - 1]`.
///
/// Returns `None` when `m <= 1` or `gcd(a, m) != 1`.
pub fn mod_inv(a: &Integer, modulus: &Integer) -> Option<Integer> {
    if !modulus.is_positive() || modulus.is_one() {
        return None;
    }
    let (g, x, _) = extended_gcd(a, modulus);
    if !g.is_one() {
        return None;
    }
    Some(rem_pos(&x, modulus))
}

/// Euler's totient function `φ(n)` for positive integers `n >= 1`.
///
/// Returns `Ok(None)` for `n <= 0`.
pub fn euler_totient(n: &Integer, cancel: &CancelToken) -> Result<Option<Integer>, Interrupted> {
    check_cancel(cancel)?;
    if !n.is_positive() {
        return Ok(None);
    }
    if n.is_one() {
        return Ok(Some(Integer::one()));
    }
    let fac = factor_integer(n, cancel)?;
    let mut acc = Integer::one();
    for (p, e) in fac.factors {
        check_cancel(cancel)?;
        let p_minus_1 = &p - &Integer::one();
        let p_pow = if e > 1 {
            p.pow_u32(e - 1)
        } else {
            Integer::one()
        };
        acc = &acc * &(&p_pow * &p_minus_1);
    }
    Ok(Some(acc))
}

/// Sorted positive divisors of a non-zero integer `n`, guarded by [`MAX_DIVISORS`].
///
/// Returns `Ok(None)` when `n == 0`.
pub fn divisors(n: &Integer, cancel: &CancelToken) -> Result<Option<Vec<Integer>>, Interrupted> {
    check_cancel(cancel)?;
    if n.is_zero() {
        return Ok(None);
    }
    let fac = factor_integer(n, cancel)?;
    let mut total_count = 1usize;
    for &(_, e) in &fac.factors {
        let mult = (e as usize).saturating_add(1);
        total_count = total_count.saturating_mul(mult);
        if total_count > MAX_DIVISORS {
            return Err(Interrupted::BudgetExceeded);
        }
    }

    let mut divs = Vec::with_capacity(total_count);
    divs.push(Integer::one());
    for (p, e) in fac.factors {
        check_cancel(cancel)?;
        let existing_len = divs.len();
        let mut p_pow = Integer::one();
        for _ in 0..e {
            p_pow = &p_pow * &p;
            for i in 0..existing_len {
                divs.push(&divs[i] * &p_pow);
            }
        }
    }
    divs.sort();
    Ok(Some(divs))
}

/// Solves the pair of congruences `x ≡ a1 (mod m1)` and `x ≡ a2 (mod m2)` using the generalized
/// Chinese Remainder Theorem, returning `Some((x, lcm(m1, m2)))` with `0 <= x < lcm(m1, m2)`.
///
/// Returns `None` if `m1 <= 0`, `m2 <= 0`, or `(a2 - a1)` is not divisible by `gcd(m1, m2)`.
pub fn crt(a1: &Integer, m1: &Integer, a2: &Integer, m2: &Integer) -> Option<(Integer, Integer)> {
    if !m1.is_positive() || !m2.is_positive() {
        return None;
    }
    let (g, u, _) = extended_gcd(m1, m2);
    let diff = a2 - a1;
    let (q, rem) = divmod_nonzero(&diff, &g);
    if !rem.is_zero() {
        return None;
    }
    let m1_g = m1 / &g;
    let m2_g = m2 / &g;
    let lcm = &m1_g * m2;
    let k = rem_pos(&(&q * &u), &m2_g);
    let x = rem_pos(&(a1 + &(m1 * &k)), &lcm);
    Some((x, lcm))
}

/// Evaluates the Jacobi symbol `(a / n)` for any integer `a` and odd positive integer `n`.
///
/// Returns `None` if `n <= 0` or `n` is even.
pub fn jacobi_symbol(a: &Integer, n: &Integer) -> Option<i8> {
    let two = Integer::from(2i64);
    if !n.is_positive() || (n % &two).is_zero() {
        return None;
    }
    let mut a_cur = rem_pos(a, n);
    let mut n_cur = n.clone();
    let mut result = 1i8;
    let four = Integer::from(4i64);
    let eight = Integer::from(8i64);

    while !a_cur.is_zero() {
        let mut twos = 0u32;
        while (&a_cur % &two).is_zero() {
            a_cur = &a_cur / &two;
            twos += 1;
        }
        if twos % 2 == 1 {
            let n_mod_8 = (&n_cur % &eight).to_i64().unwrap_or(0);
            if n_mod_8 == 3 || n_mod_8 == 5 {
                result = -result;
            }
        }
        std::mem::swap(&mut a_cur, &mut n_cur);
        let a_mod_4 = (&a_cur % &four).to_i64().unwrap_or(0);
        let n_mod_4 = (&n_cur % &four).to_i64().unwrap_or(0);
        if a_mod_4 == 3 && n_mod_4 == 3 {
            result = -result;
        }
        a_cur = rem_pos(&a_cur, &n_cur);
    }
    if n_cur.is_one() {
        Some(result)
    } else {
        Some(0)
    }
}

// ============================================================================
// CoreIR Bottom-Up Evaluator (`eval_nt_calls`)
// ============================================================================

/// Returns `true` if `expr` is a top-level `factor(...)` call (used by the worker so a prime
/// factorization `2^3 * 3^2 * 5` is not folded right back into `360` by post-simplification).
pub fn is_top_level_factor_call(arena: &mathrix_ir::Arena, expr: ExprId) -> bool {
    matches!(
        arena.get(expr),
        Node::Apply(Func::Builtin(BuiltinFn::Factor), args) if args.len() == 1
    )
}

/// Evaluates all number-theory and cryptography [`BuiltinFn`] calls embedded inside `expr`
/// (bottom-up), emitting localized EN/TR steps into `rcx.sink`.
pub fn eval_nt_calls(rcx: &mut RewriteCtx<'_>, expr: ExprId) -> Result<ExprId, Interrupted> {
    rcx.tick()?;
    match rcx.arena.get(expr).clone() {
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Str(_) => Ok(expr),
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut changed = false;
            let mut next = Vec::with_capacity(entries.len());
            for &e in &entries {
                let ne = eval_nt_calls(rcx, e)?;
                if ne != e {
                    changed = true;
                }
                next.push(ne);
            }
            if changed {
                rcx.arena.matrix(rows, cols, next)
            } else {
                Ok(expr)
            }
        }
        Node::Add(xs) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(xs.len());
            for &c in &xs {
                let nc = eval_nt_calls(rcx, c)?;
                if nc != c {
                    changed = true;
                }
                next.push(nc);
            }
            if changed {
                rcx.arena.add(next)
            } else {
                Ok(expr)
            }
        }
        Node::Mul(xs) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(xs.len());
            for &c in &xs {
                let nc = eval_nt_calls(rcx, c)?;
                if nc != c {
                    changed = true;
                }
                next.push(nc);
            }
            if changed {
                rcx.arena.mul(next)
            } else {
                Ok(expr)
            }
        }
        Node::Pow(b, e) => {
            let nb = eval_nt_calls(rcx, b)?;
            let ne = eval_nt_calls(rcx, e)?;
            if nb != b || ne != e {
                rcx.arena.pow(nb, ne)
            } else {
                Ok(expr)
            }
        }
        Node::Rel(op, l, r) => {
            let nl = eval_nt_calls(rcx, l)?;
            let nr = eval_nt_calls(rcx, r)?;
            if nl != l || nr != r {
                rcx.arena.rel(op, nl, nr)
            } else {
                Ok(expr)
            }
        }
        Node::Apply(Func::Builtin(bf), args) => {
            let mut changed = false;
            let mut next_args = Vec::with_capacity(args.len());
            for &a in &args {
                let na = eval_nt_calls(rcx, a)?;
                if na != a {
                    changed = true;
                }
                next_args.push(na);
            }
            let rebuilt = if changed {
                rcx.arena.apply_builtin(bf, next_args.clone())?
            } else {
                expr
            };
            eval_nt_builtin(rcx, rebuilt, bf, &next_args)
        }
        Node::Apply(f, args) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(args.len());
            for &a in &args {
                let na = eval_nt_calls(rcx, a)?;
                if na != a {
                    changed = true;
                }
                next.push(na);
            }
            if changed {
                rcx.arena.intern(Node::Apply(f, next.into_boxed_slice()))
            } else {
                Ok(expr)
            }
        }
    }
}

fn eval_nt_builtin(
    rcx: &mut RewriteCtx<'_>,
    before: ExprId,
    bf: BuiltinFn,
    args: &[ExprId],
) -> Result<ExprId, Interrupted> {
    let ints = |ids: &[ExprId], arena: &mathrix_ir::Arena| -> Option<Vec<Integer>> {
        let mut out = Vec::with_capacity(ids.len());
        for &id in ids {
            let Node::Integer(i) = arena.get(id) else {
                return None;
            };
            out.push(i.clone());
        }
        Some(out)
    };

    match bf {
        BuiltinFn::IsPrime if args.len() == 1 => {
            let Some(vals) = ints(args, rcx.arena) else {
                return Ok(before);
            };
            let prime = is_prime(&vals[0], rcx.cancel)?;
            let out = rcx.arena.constant(if prime {
                Constant::True
            } else {
                Constant::False
            })?;
            record_nt_step(rcx, "nt.isprime", before, out);
            Ok(out)
        }
        BuiltinFn::Factor if args.len() == 1 => {
            let Some(vals) = ints(args, rcx.arena) else {
                return Ok(before);
            };
            let n = &vals[0];
            if n.is_zero() || n.is_one() || n.is_neg_one() {
                let out = rcx.arena.int(n.clone())?;
                record_nt_step(rcx, "nt.factor", before, out);
                return Ok(out);
            }
            let fac = factor_integer(n, rcx.cancel)?;
            let mut factors = Vec::with_capacity(fac.factors.len() + usize::from(fac.negative));
            if fac.negative {
                factors.push(rcx.arena.int(-1i64)?);
            }
            for (p, e) in fac.factors {
                let p_id = rcx.arena.int(p)?;
                if e == 1 {
                    factors.push(p_id);
                } else {
                    let e_id = rcx.arena.int(Integer::from(e))?;
                    factors.push(rcx.arena.pow(p_id, e_id)?);
                }
            }
            let out = if factors.len() == 1 {
                factors[0]
            } else {
                rcx.arena.mul(factors)?
            };
            record_nt_step(rcx, "nt.factor", before, out);
            Ok(out)
        }
        BuiltinFn::Gcd if args.len() >= 2 => {
            let Some(vals) = ints(args, rcx.arena) else {
                return Ok(before);
            };
            let out = rcx.arena.int(gcd_many(&vals))?;
            record_nt_step(rcx, "nt.gcd", before, out);
            Ok(out)
        }
        BuiltinFn::Lcm if args.len() >= 2 => {
            let Some(vals) = ints(args, rcx.arena) else {
                return Ok(before);
            };
            let out = rcx.arena.int(lcm_many(&vals))?;
            record_nt_step(rcx, "nt.lcm", before, out);
            Ok(out)
        }
        BuiltinFn::Egcd if args.len() == 2 => {
            let Some(vals) = ints(args, rcx.arena) else {
                return Ok(before);
            };
            let (g, x, y) = extended_gcd(&vals[0], &vals[1]);
            let g_id = rcx.arena.int(g)?;
            let x_id = rcx.arena.int(x)?;
            let y_id = rcx.arena.int(y)?;
            let out = rcx
                .arena
                .apply_builtin(BuiltinFn::List, vec![g_id, x_id, y_id])?;
            record_nt_step(rcx, "nt.egcd", before, out);
            Ok(out)
        }
        BuiltinFn::ModPow if args.len() == 3 => {
            let Some(vals) = ints(args, rcx.arena) else {
                return Ok(before);
            };
            let out = match mod_pow(&vals[0], &vals[1], &vals[2], rcx.cancel)? {
                Some(v) => rcx.arena.int(v)?,
                None => rcx.arena.constant(Constant::Undefined)?,
            };
            record_nt_step(rcx, "nt.modpow", before, out);
            Ok(out)
        }
        BuiltinFn::ModInv if args.len() == 2 => {
            let Some(vals) = ints(args, rcx.arena) else {
                return Ok(before);
            };
            let out = match mod_inv(&vals[0], &vals[1]) {
                Some(v) => rcx.arena.int(v)?,
                None => rcx.arena.constant(Constant::Undefined)?,
            };
            record_nt_step(rcx, "nt.modinv", before, out);
            Ok(out)
        }
        BuiltinFn::Totient if args.len() == 1 => {
            let Some(vals) = ints(args, rcx.arena) else {
                return Ok(before);
            };
            let out = match euler_totient(&vals[0], rcx.cancel)? {
                Some(v) => rcx.arena.int(v)?,
                None => rcx.arena.constant(Constant::Undefined)?,
            };
            record_nt_step(rcx, "nt.totient", before, out);
            Ok(out)
        }
        BuiltinFn::Divisors if args.len() == 1 => {
            let Some(vals) = ints(args, rcx.arena) else {
                return Ok(before);
            };
            let out = match divisors(&vals[0], rcx.cancel)? {
                Some(ds) => {
                    let mut ids = Vec::with_capacity(ds.len());
                    for d in ds {
                        ids.push(rcx.arena.int(d)?);
                    }
                    rcx.arena.apply_builtin(BuiltinFn::List, ids)?
                }
                None => rcx.arena.constant(Constant::Undefined)?,
            };
            record_nt_step(rcx, "nt.divisors", before, out);
            Ok(out)
        }
        BuiltinFn::Crt if args.len() == 4 => {
            let Some(vals) = ints(args, rcx.arena) else {
                return Ok(before);
            };
            let out = match crt(&vals[0], &vals[1], &vals[2], &vals[3]) {
                Some((x, _lcm)) => rcx.arena.int(x)?,
                None => rcx.arena.constant(Constant::Undefined)?,
            };
            record_nt_step(rcx, "nt.crt", before, out);
            Ok(out)
        }
        BuiltinFn::Jacobi if args.len() == 2 => {
            let Some(vals) = ints(args, rcx.arena) else {
                return Ok(before);
            };
            let out = match jacobi_symbol(&vals[0], &vals[1]) {
                Some(j) => rcx.arena.int(i64::from(j))?,
                None => rcx.arena.constant(Constant::Undefined)?,
            };
            record_nt_step(rcx, "nt.jacobi", before, out);
            Ok(out)
        }
        BuiltinFn::EcAdd if args.len() == 7 => {
            let Some(vals) = ints(args, rcx.arena) else {
                return Ok(before);
            };
            let p1 = EcPoint::Affine(vals[3].clone(), vals[4].clone());
            let p2 = EcPoint::Affine(vals[5].clone(), vals[6].clone());
            match ec_add(&vals[0], &vals[1], &vals[2], &p1, &p2, rcx.cancel) {
                Ok(EcPoint::Infinity) => rcx.arena.constant(Constant::Infinity),
                Ok(EcPoint::Affine(x, y)) => {
                    let xi = rcx.arena.int(x)?;
                    let yi = rcx.arena.int(y)?;
                    rcx.arena.matrix(1, 2, vec![xi, yi])
                }
                Err(_) => rcx.arena.constant(Constant::Undefined),
            }
        }
        BuiltinFn::EcMul if args.len() == 6 => {
            let Some(vals) = ints(args, rcx.arena) else {
                return Ok(before);
            };
            let pt = EcPoint::Affine(vals[4].clone(), vals[5].clone());
            match ec_mul(&vals[0], &vals[1], &vals[2], &vals[3], &pt, rcx.cancel) {
                Ok(EcPoint::Infinity) => rcx.arena.constant(Constant::Infinity),
                Ok(EcPoint::Affine(x, y)) => {
                    let xi = rcx.arena.int(x)?;
                    let yi = rcx.arena.int(y)?;
                    rcx.arena.matrix(1, 2, vec![xi, yi])
                }
                Err(_) => rcx.arena.constant(Constant::Undefined),
            }
        }
        BuiltinFn::EcPoints if args.len() == 3 => {
            let Some(vals) = ints(args, rcx.arena) else {
                return Ok(before);
            };
            let (Some(p), Some(a), Some(b)) =
                (vals[0].to_u64(), vals[1].to_i64(), vals[2].to_i64())
            else {
                return rcx.arena.constant(Constant::Undefined);
            };
            match ec_points(p, a, b, rcx.cancel) {
                Ok((pts, order)) => {
                    let ord_id = rcx.arena.int(Integer::from(order as u64))?;
                    let mut out = Vec::with_capacity(pts.len().min(64) + 1);
                    out.push(ord_id);
                    for (x, y) in pts.into_iter().take(64) {
                        let xi = rcx.arena.int(Integer::from(x))?;
                        let yi = rcx.arena.int(Integer::from(y))?;
                        out.push(rcx.arena.matrix(1, 2, vec![xi, yi])?);
                    }
                    rcx.arena.apply_builtin(BuiltinFn::List, out)
                }
                Err(_) => rcx.arena.constant(Constant::Undefined),
            }
        }
        BuiltinFn::DhExchange if args.len() == 4 => {
            let Some(vals) = ints(args, rcx.arena) else {
                return Ok(before);
            };
            let Some((pub_a, pub_b, shared)) =
                dh_exchange(&vals[0], &vals[1], &vals[2], &vals[3], rcx.cancel)?
            else {
                return rcx.arena.constant(Constant::Undefined);
            };
            let a_id = rcx.arena.int(pub_a)?;
            let b_id = rcx.arena.int(pub_b)?;
            let s_id = rcx.arena.int(shared)?;
            rcx.arena
                .apply_builtin(BuiltinFn::List, vec![a_id, b_id, s_id])
        }
        BuiltinFn::AesSbox if args.len() == 1 => {
            let Some(vals) = ints(args, rcx.arena) else {
                return Ok(before);
            };
            let Some(b) = vals[0].to_u64().and_then(|v| u8::try_from(v).ok()) else {
                return rcx.arena.constant(Constant::Undefined);
            };
            rcx.arena.int(i64::from(aes_sbox(b)))
        }
        BuiltinFn::AesGfMul if args.len() == 2 => {
            let Some(vals) = ints(args, rcx.arena) else {
                return Ok(before);
            };
            let (Some(a), Some(b)) = (
                vals[0].to_u64().and_then(|v| u8::try_from(v).ok()),
                vals[1].to_u64().and_then(|v| u8::try_from(v).ok()),
            ) else {
                return rcx.arena.constant(Constant::Undefined);
            };
            rcx.arena.int(i64::from(aes_gf_mul(a, b)))
        }
        BuiltinFn::Lfsr if args.len() == 3 => {
            let (Some(taps_raw), Some(seed_raw), Some(steps)) = (
                extract_u64_vec(rcx.arena, args[0]),
                extract_u64_vec(rcx.arena, args[1]),
                match rcx.arena.get(args[2]) {
                    Node::Integer(n) => n.to_u64().map(|v| v as usize),
                    _ => None,
                },
            ) else {
                return Ok(before);
            };
            let taps: Vec<usize> = taps_raw.into_iter().map(|v| v as usize).collect();
            let seed: Vec<u8> = seed_raw.into_iter().map(|v| (v & 1) as u8).collect();
            match lfsr(&taps, &seed, steps) {
                Ok(bits) => {
                    let ids: Vec<ExprId> = bits
                        .into_iter()
                        .map(|b| rcx.arena.int(i64::from(b)))
                        .collect::<Result<_, _>>()?;
                    let cols = u16::try_from(ids.len()).unwrap_or(0);
                    rcx.arena.matrix(1, cols, ids)
                }
                Err(_) => rcx.arena.constant(Constant::Undefined),
            }
        }
        BuiltinFn::HammingEncode if args.len() == 1 => {
            let Some(raw) = extract_u64_vec(rcx.arena, args[0]) else {
                return Ok(before);
            };
            let bits: Vec<u8> = raw.into_iter().map(|v| (v & 1) as u8).collect();
            match hamming_encode(&bits) {
                Ok(cw) => {
                    let ids: Vec<ExprId> = cw
                        .into_iter()
                        .map(|b| rcx.arena.int(i64::from(b)))
                        .collect::<Result<_, _>>()?;
                    let cols = u16::try_from(ids.len()).unwrap_or(0);
                    rcx.arena.matrix(1, cols, ids)
                }
                Err(_) => rcx.arena.constant(Constant::Undefined),
            }
        }
        BuiltinFn::HammingDecode if args.len() == 1 => {
            let Some(raw) = extract_u64_vec(rcx.arena, args[0]) else {
                return Ok(before);
            };
            let bits: Vec<u8> = raw.into_iter().map(|v| (v & 1) as u8).collect();
            match hamming_decode(&bits) {
                Ok((dec, errs)) => {
                    let dec_ids: Vec<ExprId> = dec
                        .into_iter()
                        .map(|b| rcx.arena.int(i64::from(b)))
                        .collect::<Result<_, _>>()?;
                    let dec_cols = u16::try_from(dec_ids.len()).unwrap_or(0);
                    let dec_vec = rcx.arena.matrix(1, dec_cols, dec_ids)?;
                    let err_id = if errs.len() <= 1 {
                        let err_pos = errs.first().copied().unwrap_or(0);
                        rcx.arena.int(Integer::from(err_pos as u64))?
                    } else {
                        let err_ids: Vec<ExprId> = errs
                            .into_iter()
                            .map(|e| rcx.arena.int(Integer::from(e as u64)))
                            .collect::<Result<_, _>>()?;
                        let err_cols = u16::try_from(err_ids.len()).unwrap_or(0);
                        rcx.arena.matrix(1, err_cols, err_ids)?
                    };
                    rcx.arena
                        .apply_builtin(BuiltinFn::List, vec![dec_vec, err_id])
                }
                Err(_) => rcx.arena.constant(Constant::Undefined),
            }
        }
        BuiltinFn::LinearCodeWeight if args.len() == 1 => {
            let Node::Matrix {
                rows,
                cols,
                entries,
            } = rcx.arena.get(args[0]).clone()
            else {
                return Ok(before);
            };
            let r_cnt = usize::from(rows);
            let c_cnt = usize::from(cols);
            let mut gen_mat = Vec::with_capacity(r_cnt);
            for r in 0..r_cnt {
                let mut row = Vec::with_capacity(c_cnt);
                for c in 0..c_cnt {
                    let Node::Integer(n) = rcx.arena.get(entries[r * c_cnt + c]) else {
                        return Ok(before);
                    };
                    row.push((n.to_i64().unwrap_or(0).rem_euclid(2)) as u8);
                }
                gen_mat.push(row);
            }
            match linear_code_weight(&gen_mat) {
                Ok(d_min) => rcx.arena.int(Integer::from(d_min as u64)),
                Err(_) => rcx.arena.constant(Constant::Undefined),
            }
        }
        _ => Ok(before),
    }
}

fn extract_u64_vec(arena: &mathrix_ir::Arena, id: ExprId) -> Option<Vec<u64>> {
    let slice: &[ExprId] = match arena.get(id) {
        Node::Matrix { entries, .. } => entries,
        Node::Apply(Func::Builtin(BuiltinFn::List), args) => args,
        _ => return None,
    };
    let mut out = Vec::with_capacity(slice.len());
    for &e in slice {
        let Node::Integer(n) = arena.get(e) else {
            return None;
        };
        out.push(n.to_u64()?);
    }
    Some(out)
}

fn record_nt_step(rcx: &mut RewriteCtx<'_>, rule: &'static str, before: ExprId, after: ExprId) {
    if !rcx.sink.enabled() {
        return;
    }
    rcx.sink.record(Step {
        rule: RuleId(rule),
        kind: StepKind::Rewrite,
        path: ExprPath::root(),
        before,
        after,
        why: Template::simple(rule),
        level: StepLevel::Student,
        assumptions: SmallVec::new(),
        children: Vec::new(),
    });
}

#[cfg(test)]
mod tests {
    use mathrix_ir::{
        Arena, Budget, CancelToken, DisplayOptions, EvalContext, SymbolTable, lower, to_display,
    };
    use mathrix_simplify::{SimplifyGoal, simplify};
    use mathrix_steps::{Lang, Localizer, StepLevel, TraceSink};
    use mathrix_syntax::{ParseConfig, parse, print_code};

    use super::*;

    fn eval_nt_str(src: &str) -> String {
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let ctx = EvalContext::default();
        let parsed = parse(src, &ParseConfig::default());
        assert!(
            !parsed.ast.has_errors(),
            "parse failed for `{src}`: {:?}",
            parsed.diagnostics
        );
        let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
        let budget = Budget::default();
        let cancel = CancelToken::new();
        let mut sink = TraceSink::new(StepLevel::Student);
        let out_id = {
            let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
            let pre = simplify(&mut rcx, id, SimplifyGoal::Auto).unwrap();
            eval_nt_calls(&mut rcx, pre).unwrap()
        };
        print_code(&to_display(
            &arena,
            &syms,
            out_id,
            &DisplayOptions::default(),
        ))
    }

    #[test]
    fn primality_handles_edge_cases_carmichael_and_mersenne_primes() {
        let cancel = CancelToken::new();
        // Negatives, 0, 1
        for n in [-17i64, -1, 0, 1, 4, 9, 15, 25, 100] {
            assert!(!is_prime(&Integer::from(n), &cancel).unwrap(), "n={n}");
        }
        // Small & medium primes
        for p in [2i64, 3, 5, 7, 11, 13, 97, 999_983, 1_000_000_007] {
            assert!(is_prime(&Integer::from(p), &cancel).unwrap(), "p={p}");
        }
        // Carmichael numbers MUST be composite!
        for c in [561i64, 1105, 1729, 2465, 2821, 6601, 8911, 41041] {
            assert!(
                !is_prime(&Integer::from(c), &cancel).unwrap(),
                "Carmichael number {c} falsely reported prime"
            );
        }
        // Large u64 strong pseudoprime `341550071728321 = 10670053 * 32010157`
        assert!(!is_prime(&Integer::from(341_550_071_728_321i64), &cancel).unwrap());
        // Mersenne primes M61 = 2^61 - 1 and M89 = 2^89 - 1 (tests arbitrary-precision BPSW!)
        let m61 = &Integer::from(2i64).pow_u32(61) - &Integer::one();
        assert!(is_prime(&m61, &cancel).unwrap());
        let m89 = &Integer::from(2i64).pow_u32(89) - &Integer::one();
        assert!(is_prime(&m89, &cancel).unwrap());
        // Composite Mersenne M67 = 2^67 - 1 = 193707721 * 761838257287
        let m67 = &Integer::from(2i64).pow_u32(67) - &Integer::one();
        assert!(!is_prime(&m67, &cancel).unwrap());
    }

    #[test]
    fn factorization_handles_zero_one_negatives_carmichael_and_large_composites() {
        assert_eq!(eval_nt_str("factor(0)"), "0");
        assert_eq!(eval_nt_str("factor(1)"), "1");
        assert_eq!(eval_nt_str("factor(-1)"), "-1");
        assert_eq!(eval_nt_str("factor(17)"), "17");
        assert_eq!(eval_nt_str("factor(360)"), "2^3*3^2*5");
        assert_eq!(eval_nt_str("factor(-360)"), "-(2^3*3^2*5)");
        assert_eq!(eval_nt_str("factor(561)"), "3*11*17");
        assert_eq!(eval_nt_str("factor(1729)"), "7*13*19");
        assert_eq!(eval_nt_str("factor(2^32 + 1)"), "641*6700417");
        // Verify product of factors equals original for M67 = 2^67 - 1!
        let cancel = CancelToken::new();
        let m67 = &Integer::from(2i64).pow_u32(67) - &Integer::one();
        let fac = factor_integer(&m67, &cancel).unwrap();
        assert_eq!(fac.factors.len(), 2);
        assert_eq!(fac.factors[0].0, Integer::from(193_707_721i64));
        assert_eq!(fac.factors[1].0, Integer::from(761_838_257_287i64));
    }

    #[test]
    fn gcd_lcm_egcd_and_bezout_identity() {
        assert_eq!(eval_nt_str("gcd(48, 18)"), "6");
        assert_eq!(eval_nt_str("gcd(48, 18, 30)"), "6");
        assert_eq!(eval_nt_str("gcd(-48, 18)"), "6");
        assert_eq!(eval_nt_str("gcd(0, 0)"), "0");
        assert_eq!(eval_nt_str("lcm(12, 18)"), "36");
        assert_eq!(eval_nt_str("lcm(4, 6, 15)"), "60");
        assert_eq!(eval_nt_str("lcm(0, 7)"), "0");

        for (a, b) in [(240i64, 46), (-240, 46), (1071, 462), (0, -9), (17, 31)] {
            let ai = Integer::from(a);
            let bi = Integer::from(b);
            let (g, x, y) = extended_gcd(&ai, &bi);
            assert_eq!(g, ai.gcd(&bi));
            assert_eq!(&(&ai * &x) + &(&bi * &y), g);
        }
        assert_eq!(eval_nt_str("egcd(240, 46)"), "list(2, -9, 47)");
    }

    #[test]
    fn rsa_256bit_modpow_and_modinv_and_edge_cases() {
        let cancel = CancelToken::new();
        // 256-bit RSA round-trip: two 128-bit primes p, q -> n = p*q, e = 65537, d = e^-1 mod phi(n).
        let p = Integer::parse_decimal("340282366920938463463374607431768211297").unwrap();
        let q = Integer::parse_decimal("340282366920938463463374607431768211283").unwrap();
        assert!(is_prime(&p, &cancel).unwrap());
        assert!(is_prime(&q, &cancel).unwrap());
        let n = &p * &q;
        let phi_n = &(&p - &Integer::one()) * &(&q - &Integer::one());
        let e = Integer::from(65_537i64);
        let d = mod_inv(&e, &phi_n).expect("e invertible mod phi(n)");
        let msg = Integer::parse_decimal("123456789012345678901234567890123456789").unwrap();
        let ct = mod_pow(&msg, &e, &n, &cancel).unwrap().unwrap();
        let pt = mod_pow(&ct, &d, &n, &cancel).unwrap().unwrap();
        assert_eq!(pt, msg);

        // Non-coprime modinv & negative/zero modulus -> undefined!
        assert_eq!(eval_nt_str("modinv(3, 11)"), "4");
        assert_eq!(eval_nt_str("modinv(2, 4)"), "undefined");
        assert_eq!(eval_nt_str("modinv(5, 0)"), "undefined");
        assert_eq!(eval_nt_str("modpow(2, 10, 1000)"), "24");
        assert_eq!(eval_nt_str("modpow(3, -1, 11)"), "4");
        assert_eq!(eval_nt_str("modpow(2, -1, 4)"), "undefined");
        assert_eq!(eval_nt_str("modpow(2, 5, 0)"), "undefined");
    }

    #[test]
    fn totient_divisors_crt_jacobi_and_localization_complete() {
        assert_eq!(eval_nt_str("isprime(999983)"), "true");
        assert_eq!(eval_nt_str("isprime(1729)"), "false");
        assert_eq!(eval_nt_str("totient(1)"), "1");
        assert_eq!(eval_nt_str("totient(12)"), "4");
        assert_eq!(eval_nt_str("phi(36)"), "12");
        assert_eq!(eval_nt_str("totient(999983)"), "999982");
        assert_eq!(eval_nt_str("totient(0)"), "undefined");
        assert_eq!(eval_nt_str("totient(-5)"), "undefined");

        assert_eq!(eval_nt_str("divisors(12)"), "list(1, 2, 3, 4, 6, 12)");
        assert_eq!(eval_nt_str("divisors(-6)"), "list(1, 2, 3, 6)");
        assert_eq!(eval_nt_str("divisors(0)"), "undefined");

        assert_eq!(eval_nt_str("crt(2, 3, 3, 5)"), "8");
        assert_eq!(eval_nt_str("crt(1, 4, 3, 6)"), "9");
        assert_eq!(eval_nt_str("crt(1, 4, 2, 6)"), "undefined");
        assert_eq!(eval_nt_str("crt(1, 0, 2, 5)"), "undefined");

        assert_eq!(eval_nt_str("jacobi(2, 15)"), "1");
        assert_eq!(eval_nt_str("jacobi(5, 9)"), "1");
        assert_eq!(eval_nt_str("jacobi(2, 7)"), "1");
        assert_eq!(eval_nt_str("jacobi(3, 7)"), "-1");
        assert_eq!(eval_nt_str("jacobi(6, 9)"), "0");
        assert_eq!(eval_nt_str("jacobi(3, 4)"), "undefined");

        // Cancellation honored immediately.
        let cancel = CancelToken::new();
        cancel.cancel();
        assert!(is_prime(&Integer::from(999_983i64), &cancel).is_err());

        // Localization completeness for all SPRINT6_NT_RULE_IDS in EN & TR.
        let loc_en = Localizer::load(Lang::En);
        let loc_tr = Localizer::load(Lang::Tr);
        for &rule in SPRINT6_NT_RULE_IDS {
            let tpl = Template::simple(rule.0);
            let en = loc_en.render(&tpl, &|_| String::new());
            let tr = loc_tr.render(&tpl, &|_| String::new());
            assert!(!en.is_empty() && en != rule.0, "missing EN key {}", rule.0);
            assert!(!tr.is_empty() && tr != rule.0, "missing TR key {}", rule.0);
            assert_ne!(en, tr, "EN and TR identical for {}", rule.0);
        }
    }

    #[test]
    fn sprint12_elliptic_curves_crypto_and_coding_theory_work_cleanly() {
        // Curve y^2 = x^3 + 2x + 2 (mod 17), P = (5, 1): 2P = (6, 3), 19P = O (order 19).
        assert_eq!(eval_nt_str("ec_add(17, 2, 2, 5, 1, 5, 1)"), "[6, 3]");
        assert_eq!(eval_nt_str("ec_mul(17, 2, 2, 2, 5, 1)"), "[6, 3]");
        assert_eq!(eval_nt_str("ec_mul(17, 2, 2, 19, 5, 1)"), "inf");
        let pts_out = eval_nt_str("ec_points(17, 2, 2)");
        assert!(
            pts_out.starts_with("list(19,"),
            "expected order 19 for y^2=x^3+2x+2 mod 17, got {pts_out}"
        );

        // Diffie-Hellman: p=23, g=5, a=6, b=15 -> A=8, B=19, shared=2
        assert_eq!(eval_nt_str("dh_exchange(23, 5, 6, 15)"), "list(8, 19, 2)");

        // FIPS-197 AES S-Box & GF(2^8) multiplication vectors
        assert_eq!(eval_nt_str("aes_sbox(0)"), "99"); // 0x63
        assert_eq!(eval_nt_str("aes_sbox(83)"), "237"); // 0x53 -> 0xED
        assert_eq!(eval_nt_str("aes_sbox(255)"), "22"); // 0xFF -> 0x16
        assert_eq!(eval_nt_str("aes_gf_mul(87, 131)"), "193"); // 0x57 * 0x83 = 0xC1

        // 4-bit maximal-length LFSR (taps [4, 3], seed [1, 0, 0, 1]) has period 15
        let seq = lfsr(&[4, 3], &[1, 0, 0, 1], 16).unwrap();
        assert_eq!(seq.len(), 16);
        assert_eq!(seq[0], seq[15]);
        assert_eq!(
            eval_nt_str("lfsr([4, 3], [1, 0, 0, 1], 5)"),
            "[1, 0, 0, 1, 1]"
        );

        // Hamming(7,4) encode + single-bit flip syndrome decode
        assert_eq!(
            eval_nt_str("hamming_encode([1, 0, 1, 1])"),
            "[0, 1, 1, 0, 0, 1, 1]"
        );
        // Flip bit #5 (1-based: 0 -> 1): [0, 1, 1, 0, 1, 1, 1] -> decodes back to [1, 0, 1, 1], err=5
        assert_eq!(
            eval_nt_str("hamming_decode([0, 1, 1, 0, 1, 1, 1])"),
            "list([1, 0, 1, 1], 5)"
        );

        // Hamming(7,4) generator matrix has exact minimum distance d_min = 3
        let g = "[[1,0,0,0,1,1,0],[0,1,0,0,1,0,1],[0,0,1,0,0,1,1],[0,0,0,1,1,1,1]]";
        assert_eq!(eval_nt_str(&format!("linear_code_weight({g})")), "3");

        // Multi-block Hamming decode MUST report ALL global 1-based error positions (not drop block 2+)!
        // Block 1 has bit #5 flipped (`pos=5`); Block 2 has bit #3 flipped (`pos=7+3=10`).
        let multi = eval_nt_str("hamming_decode([0,1,1,0,1,1,1, 0,1,0,0,0,1,1])");
        assert_eq!(multi, "list([1, 0, 1, 1, 1, 0, 1, 1], [5, 10])");
    }
}
