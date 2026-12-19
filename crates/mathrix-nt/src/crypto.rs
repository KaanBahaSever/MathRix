//! Elliptic curves over prime fields `𝔽_p`, Diffie–Hellman key exchange, AES `GF(2^8)` S-Box &
//! field arithmetic, and Linear Feedback Shift Registers (`LFSR`).

use dashu_int::ops::BitTest;
use mathrix_ir::{CancelToken, Interrupted};
use mathrix_num::Integer;

use crate::{is_prime, mod_inv, mod_pow};

/// Maximum prime field size `p` allowed when enumerating all points `E(𝔽_p)` (OOM guard).
pub const MAX_EC_ENUM_PRIME: u64 = 4_096;

/// A point on a short Weierstrass elliptic curve `y² ≡ x³ + a x + b (mod p)`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum EcPoint {
    /// Identity element (point at infinity `𝒪`).
    Infinity,
    /// Affine point `(x, y) ∈ 𝔽_p × 𝔽_p`.
    Affine(Integer, Integer),
}

#[inline]
fn mod_pos(a: &Integer, p: &Integer) -> Integer {
    a.divrem_floor(p).expect("modulus is non-zero").1
}

/// Validates that `p >= 5` is prime and the curve `y² = x³ + a x + b` is non-singular
/// (`4a³ + 27b² ≢ 0 (mod p)`).
pub fn validate_ec_curve(
    p: &Integer,
    a: &Integer,
    b: &Integer,
    cancel: &CancelToken,
) -> Result<(), String> {
    if p < &Integer::from(5u32) {
        return Err("elliptic curve field prime p must be >= 5".to_owned());
    }
    let prime_ok = is_prime(p, cancel).map_err(|_| "cancelled".to_owned())?;
    if !prime_ok {
        return Err(format!(
            "modulus p = {p} must be prime for 𝔽_p elliptic curve"
        ));
    }
    let a3 = mod_pos(&(a.clone() * a.clone() * a.clone()), p);
    let b2 = mod_pos(&(b.clone() * b.clone()), p);
    let disc = mod_pos(&(Integer::from(4u32) * a3 + Integer::from(27u32) * b2), p);
    if disc.is_zero() {
        return Err("elliptic curve is singular (4a^3 + 27b^2 ≡ 0 mod p)".to_owned());
    }
    Ok(())
}

/// Checks whether affine point `(x, y)` lies on `y² ≡ x³ + a x + b (mod p)`.
pub fn ec_is_on_curve(p: &Integer, a: &Integer, b: &Integer, pt: &EcPoint) -> bool {
    match pt {
        EcPoint::Infinity => true,
        EcPoint::Affine(x, y) => {
            let lhs = mod_pos(&(y.clone() * y.clone()), p);
            let x2 = mod_pos(&(x.clone() * x.clone()), p);
            let x3 = mod_pos(&(x2 * x.clone()), p);
            let rhs = mod_pos(&(x3 + a.clone() * x.clone() + b.clone()), p);
            lhs == rhs
        }
    }
}

/// Exact group law addition `P + Q` on `y² ≡ x³ + a x + b (mod p)`.
pub fn ec_add(
    p: &Integer,
    a: &Integer,
    b: &Integer,
    pt1: &EcPoint,
    pt2: &EcPoint,
    cancel: &CancelToken,
) -> Result<EcPoint, String> {
    validate_ec_curve(p, a, b, cancel)?;
    if !ec_is_on_curve(p, a, b, pt1) || !ec_is_on_curve(p, a, b, pt2) {
        return Err(
            "input point does not lie on elliptic curve y^2 = x^3 + a*x + b (mod p)".to_owned(),
        );
    }
    ec_add_unchecked(p, a, pt1, pt2)
}

fn ec_add_unchecked(
    p: &Integer,
    a: &Integer,
    pt1: &EcPoint,
    pt2: &EcPoint,
) -> Result<EcPoint, String> {
    match (pt1, pt2) {
        (EcPoint::Infinity, q) | (q, EcPoint::Infinity) => Ok(q.clone()),
        (EcPoint::Affine(x1, y1), EcPoint::Affine(x2, y2)) => {
            let x1m = mod_pos(x1, p);
            let y1m = mod_pos(y1, p);
            let x2m = mod_pos(x2, p);
            let y2m = mod_pos(y2, p);

            let lambda = if x1m == x2m {
                if mod_pos(&(y1m.clone() + y2m.clone()), p).is_zero() {
                    return Ok(EcPoint::Infinity);
                }
                // Point doubling: λ = (3 x1² + a) / (2 y1) mod p
                let num = mod_pos(
                    &(Integer::from(3u32) * x1m.clone() * x1m.clone() + a.clone()),
                    p,
                );
                let den = mod_pos(&(Integer::from(2u32) * y1m.clone()), p);
                let inv = mod_inv(&den, p)
                    .ok_or_else(|| "non-invertible denominator in EC doubling".to_owned())?;
                mod_pos(&(num * inv), p)
            } else {
                let num = mod_pos(&(y2m - y1m.clone()), p);
                let den = mod_pos(&(x2m.clone() - x1m.clone()), p);
                let inv = mod_inv(&den, p)
                    .ok_or_else(|| "non-invertible denominator in EC addition".to_owned())?;
                mod_pos(&(num * inv), p)
            };

            let x3 = mod_pos(&(lambda.clone() * lambda.clone() - x1m.clone() - x2m), p);
            let y3 = mod_pos(&(lambda * (x1m - x3.clone()) - y1m), p);
            Ok(EcPoint::Affine(x3, y3))
        }
    }
}

/// Scalar multiplication `[k]P` on `y² ≡ x³ + a x + b (mod p)` via binary double-and-add.
pub fn ec_mul(
    p: &Integer,
    a: &Integer,
    b: &Integer,
    k: &Integer,
    pt: &EcPoint,
    cancel: &CancelToken,
) -> Result<EcPoint, String> {
    validate_ec_curve(p, a, b, cancel)?;
    if !ec_is_on_curve(p, a, b, pt) {
        return Err("base point does not lie on elliptic curve".to_owned());
    }
    if k.is_zero() || matches!(pt, EcPoint::Infinity) {
        return Ok(EcPoint::Infinity);
    }

    let mut base = if k.is_negative() {
        match pt {
            EcPoint::Infinity => EcPoint::Infinity,
            EcPoint::Affine(x, y) => EcPoint::Affine(mod_pos(x, p), mod_pos(&(-y.clone()), p)),
        }
    } else {
        pt.clone()
    };

    let mut acc = EcPoint::Infinity;
    let abs_k = k.unsigned_abs();
    let bits = abs_k.bit_len();
    for bit_idx in 0..bits {
        if cancel.is_cancelled() {
            return Err("cancelled".to_owned());
        }
        if dashu_int::ops::BitTest::bit(&abs_k, bit_idx) {
            acc = ec_add_unchecked(p, a, &acc, &base)?;
        }
        if bit_idx + 1 < bits {
            base = ec_add_unchecked(p, a, &base, &base)?;
        }
    }
    Ok(acc)
}

/// Enumerates all affine points `(x, y) ∈ E(𝔽_p)` plus total group order `#E(𝔽_p) = affine.len() + 1`
/// (counting point at infinity `𝒪`). Guarded by `p <= 4096`.
pub fn ec_points(
    p: u64,
    a: i64,
    b: i64,
    cancel: &CancelToken,
) -> Result<(Vec<(u64, u64)>, usize), String> {
    if p > MAX_EC_ENUM_PRIME {
        return Err(format!(
            "ec_points prime p={p} exceeds enumeration limit {MAX_EC_ENUM_PRIME}"
        ));
    }
    let p_big = Integer::from(p);
    let a_big = Integer::from(a);
    let b_big = Integer::from(b);
    validate_ec_curve(&p_big, &a_big, &b_big, cancel)?;

    let a_mod = a.rem_euclid(p as i64) as u64;
    let b_mod = b.rem_euclid(p as i64) as u64;

    // Precompute quadratic residues y^2 mod p -> list of y values in O(p).
    let mut sq_map: Vec<Vec<u64>> = vec![Vec::new(); p as usize];
    for y in 0..p {
        let y2 = (y * y) % p;
        sq_map[y2 as usize].push(y);
    }

    let mut pts = Vec::new();
    for x in 0..p {
        if x.trailing_zeros() >= 7 && cancel.is_cancelled() {
            return Err("cancelled".to_owned());
        }
        let x2 = (x * x) % p;
        let x3 = (x2 * x) % p;
        let rhs = (x3 + (a_mod * x) % p + b_mod) % p;
        for &y in &sq_map[rhs as usize] {
            pts.push((x, y));
        }
    }
    let order = pts.len() + 1; // +1 for point at infinity O
    Ok((pts, order))
}

/// Diffie–Hellman key exchange over `ℤ_p*`: returns `Some((A = g^a mod p, B = g^b mod p, shared = g^(ab) mod p))`.
pub fn dh_exchange(
    p: &Integer,
    g: &Integer,
    a: &Integer,
    b: &Integer,
    cancel: &CancelToken,
) -> Result<Option<(Integer, Integer, Integer)>, Interrupted> {
    let Some(pub_a) = mod_pow(g, a, p, cancel)? else {
        return Ok(None);
    };
    let Some(pub_b) = mod_pow(g, b, p, cancel)? else {
        return Ok(None);
    };
    let Some(shared) = mod_pow(&pub_b, a, p, cancel)? else {
        return Ok(None);
    };
    Ok(Some((pub_a, pub_b, shared)))
}

/// Exact AES Rijndael field multiplication in `GF(2^8) = 𝔽_2[x] / (x^8 + x^4 + x^3 + x + 1)`
/// (irreducible polynomial `0x11B`).
#[inline]
pub const fn aes_gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p: u8 = 0;
    let mut i = 0;
    while i < 8 {
        if (b & 1) != 0 {
            p ^= a;
        }
        let hi_bit = a & 0x80;
        a <<= 1;
        if hi_bit != 0 {
            a ^= 0x1B;
        }
        b >>= 1;
        i += 1;
    }
    p
}

/// Exact FIPS-197 AES `SubBytes` S-Box computed directly from first principles (`x^(-1)` in
/// `GF(2^8)` followed by the Rijndael affine map over `𝔽_2`).
pub const fn aes_sbox(byte: u8) -> u8 {
    // x^254 = x^(-1) in GF(2^8)* (and 0^254 = 0)
    let inv = gf_pow_u8(byte, 254);
    inv ^ inv.rotate_left(1) ^ inv.rotate_left(2) ^ inv.rotate_left(3) ^ inv.rotate_left(4) ^ 0x63
}

const fn gf_pow_u8(mut base: u8, mut exp: u8) -> u8 {
    let mut acc: u8 = 1;
    if base == 0 && exp > 0 {
        return 0;
    }
    while exp > 0 {
        if (exp & 1) != 0 {
            acc = aes_gf_mul(acc, base);
        }
        base = aes_gf_mul(base, base);
        exp >>= 1;
    }
    acc
}

/// Fibonacci Linear Feedback Shift Register (`LFSR`):
/// given 1-based tap positions `taps` (e.g. `[4, 3]` for `x^4 + x^3 + 1`), initial bit vector
/// `seed` (length = register degree `m`), generates `steps` output bits.
pub fn lfsr(taps: &[usize], seed: &[u8], steps: usize) -> Result<Vec<u8>, String> {
    if seed.is_empty() || seed.len() > 64 {
        return Err("LFSR seed must have between 1 and 64 bits".to_owned());
    }
    if taps.is_empty() {
        return Err("LFSR requires at least one 1-based tap position".to_owned());
    }
    let m = seed.len();
    for &t in taps {
        if t == 0 || t > m {
            return Err(format!("LFSR tap {t} out of range 1..={m}"));
        }
    }
    let count = steps.min(4_096);
    let mut state: Vec<u8> = seed.iter().map(|&b| b & 1).collect();
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let out_bit = state[m - 1];
        out.push(out_bit);
        let mut fb = 0u8;
        for &t in taps {
            fb ^= state[t - 1];
        }
        for i in (1..m).rev() {
            state[i] = state[i - 1];
        }
        state[0] = fb;
    }
    Ok(out)
}
