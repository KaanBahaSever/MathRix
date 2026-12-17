#![forbid(unsafe_code)]

//! Brutal adversarial edge-case test suite for `mathrix-nt` (number theory & cryptography)
//! and `comb`/`perm` combinatorics (`mathrix-simplify`):
//! - Edge integers, Carmichael numbers, strong pseudoprimes, 64-bit max prime, Mersenne primes
//! - `proptest` (256 random integers) for `factor` product & primality and `egcd` Bézout identity
//! - `gcd(0,0)`, `lcm(0,5)`, negative exponents & boundary moduli in `modpow`/`modinv`
//! - 2048-bit RSA round-trip, non-coprime CRT (solvable + unsolvable), Jacobi quadratic reciprocity
//! - `comb`/`perm` identities, negative/fractional args, and OOM guard `comb(10^9, 5*10^8)`

use mathrix_ir::{
    Arena, Budget, CancelToken, DisplayOptions, EvalContext, SymbolTable, lower, to_display,
};
use mathrix_nt::{
    crt, divisors, euler_totient, eval_nt_calls, extended_gcd, factor_integer, gcd_many, is_prime,
    jacobi_symbol, lcm_many, mod_inv, mod_pow,
};
use mathrix_num::Integer;
use mathrix_rules::RewriteCtx;
use mathrix_simplify::{SimplifyGoal, simplify};
use mathrix_steps::NoopSink;
use mathrix_syntax::{ParseConfig, parse, print_code};
use proptest::prelude::*;

fn eval_expr(src: &str) -> String {
    let parsed = parse(src, &ParseConfig::default());
    assert!(!parsed.ast.has_errors(), "parse failed for `{src}`");
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let ctx = EvalContext::default();
    let id = lower(&parsed.ast, &mut arena, &mut syms, &ctx).unwrap();
    let budget = Budget::default();
    let cancel = CancelToken::new();
    let mut sink = NoopSink;
    let out = {
        let mut rcx = RewriteCtx::new(&mut arena, &syms, &ctx, &budget, &cancel, &mut sink);
        let s1 = simplify(&mut rcx, id, SimplifyGoal::Auto).unwrap();
        let after = eval_nt_calls(&mut rcx, s1).unwrap();
        if after == s1 {
            after
        } else {
            simplify(&mut rcx, after, SimplifyGoal::Auto).unwrap()
        }
    };
    print_code(&to_display(&arena, &syms, out, &DisplayOptions::default()))
}

fn int_str(s: &str) -> Integer {
    Integer::parse_decimal(s).unwrap()
}

#[test]
fn adv_primality_edges_carmichaels_pseudoprimes_and_mersennes() {
    let cancel = CancelToken::new();
    // Edge integers
    for non_prime in [-17i64, -2, -1, 0, 1, 4, 6, 9, 15, 25] {
        assert!(!is_prime(&Integer::from(non_prime), &cancel).unwrap());
    }
    for prime in [2i64, 3, 5, 7, 11, 13, 17, 19, 97, 997] {
        assert!(is_prime(&Integer::from(prime), &cancel).unwrap());
    }

    // Carmichael numbers & strong pseudoprimes MUST all be composite!
    for composite in [
        "561",
        "1105",
        "1729",
        "2465",
        "2821",
        "6601",
        "8911",
        "2047",
        "3277",
        "341550071728321",
    ] {
        assert!(
            !is_prime(&int_str(composite), &cancel).unwrap(),
            "{composite} is composite (Carmichael/pseudoprime), must NOT be reported prime!"
        );
    }

    // Largest 64-bit unsigned prime: 2^64 - 59 = 18446744073709551557
    assert!(is_prime(&int_str("18446744073709551557"), &cancel).unwrap());

    // Mersenne primes: M_61, M_89, M_107, M_127
    for exp in [61u32, 89, 107, 127] {
        let m = Integer::from(2i64).pow_u32(exp) - Integer::one();
        assert!(
            is_prime(&m, &cancel).unwrap(),
            "M_{exp} = {m} MUST be detected as prime!"
        );
    }

    // Large semiprime p * q must be composite and factorable cleanly
    let p = int_str("1000000007");
    let q = int_str("1000000009");
    let pq = &p * &q;
    assert!(!is_prime(&pq, &cancel).unwrap());
    let fac = factor_integer(&pq, &cancel).unwrap();
    assert_eq!(fac.factors, vec![(p, 1), (q, 1)]);
}

#[test]
fn adv_gcd_lcm_modpow_modinv_crt_jacobi_edges() {
    let cancel = CancelToken::new();

    // gcd / lcm zeros and negatives
    assert_eq!(
        gcd_many(&[Integer::zero(), Integer::zero()]),
        Integer::zero()
    );
    assert_eq!(
        lcm_many(&[Integer::zero(), Integer::from(5i64)]),
        Integer::zero()
    );
    assert_eq!(
        gcd_many(&[Integer::from(-48i64), Integer::from(18i64)]),
        Integer::from(6i64)
    );

    // modpow edge cases: 0^0 mod m, m=1, m=0, m<0, negative exponent
    assert_eq!(
        mod_pow(
            &Integer::zero(),
            &Integer::zero(),
            &Integer::from(7i64),
            &cancel
        )
        .unwrap(),
        Some(Integer::one())
    );
    assert_eq!(
        mod_pow(
            &Integer::from(5i64),
            &Integer::from(3i64),
            &Integer::one(),
            &cancel
        )
        .unwrap(),
        Some(Integer::zero())
    );
    assert_eq!(
        mod_pow(
            &Integer::from(5i64),
            &Integer::from(3i64),
            &Integer::zero(),
            &cancel
        )
        .unwrap(),
        None
    );
    assert_eq!(
        mod_pow(
            &Integer::from(5i64),
            &Integer::from(3i64),
            &Integer::from(-7i64),
            &cancel
        )
        .unwrap(),
        None
    );
    // Negative exponent: 3^(-1) mod 11 = 4, 3^(-2) mod 11 = 5
    assert_eq!(
        mod_pow(
            &Integer::from(3i64),
            &Integer::from(-1i64),
            &Integer::from(11i64),
            &cancel
        )
        .unwrap(),
        Some(Integer::from(4i64))
    );
    assert_eq!(
        mod_pow(
            &Integer::from(3i64),
            &Integer::from(-2i64),
            &Integer::from(11i64),
            &cancel
        )
        .unwrap(),
        Some(Integer::from(5i64))
    );
    // Negative exponent with non-coprime base -> None (`undefined`)
    assert_eq!(
        mod_pow(
            &Integer::from(6i64),
            &Integer::from(-1i64),
            &Integer::from(9i64),
            &cancel
        )
        .unwrap(),
        None
    );

    // modinv edges: gcd != 1, m <= 1
    assert_eq!(mod_inv(&Integer::from(6i64), &Integer::from(9i64)), None);
    assert_eq!(mod_inv(&Integer::from(1i64), &Integer::one()), None);
    assert_eq!(mod_inv(&Integer::from(2i64), &Integer::zero()), None);
    assert_eq!(mod_inv(&Integer::from(2i64), &Integer::from(-5i64)), None);

    // 2048-bit RSA encrypt/decrypt round-trip using two 1024-bit deterministic primes (next prime above 2^1023 + offsets)
    let p = next_prime_above(
        Integer::from(2i64).pow_u32(1023) + Integer::from(12345i64),
        &cancel,
    );
    let q = next_prime_above(
        Integer::from(2i64).pow_u32(1023) + Integer::from(9_876_543i64),
        &cancel,
    );
    let n = &p * &q;
    assert!(
        n.bit_len() >= 2046,
        "expected ~2048-bit modulus, got {}",
        n.bit_len()
    );
    let phi = (&p - &Integer::one()) * (&q - &Integer::one());
    let e = Integer::from(65_537i64);
    let d = mod_inv(&e, &phi).expect("65537 coprime with phi");
    let msg = int_str("314159265358979323846264338327950288419716939937510");
    let cipher = mod_pow(&msg, &e, &n, &cancel).unwrap().unwrap();
    let plain = mod_pow(&cipher, &d, &n, &cancel).unwrap().unwrap();
    assert_eq!(plain, msg);

    // Non-coprime CRT: solvable (`x ≡ 2 (mod 6), x ≡ 5 (mod 9)` -> `x ≡ 14 (mod 18)`) & unsolvable (`x ≡ 1 (mod 4), x ≡ 2 (mod 6)`)
    let (sol, lcm_m) = crt(
        &Integer::from(2i64),
        &Integer::from(6i64),
        &Integer::from(5i64),
        &Integer::from(9i64),
    )
    .expect("compatible non-coprime CRT must solve");
    assert_eq!(sol, Integer::from(14i64));
    assert_eq!(lcm_m, Integer::from(18i64));
    assert!(
        crt(
            &Integer::from(1i64),
            &Integer::from(4i64),
            &Integer::from(2i64),
            &Integer::from(6i64)
        )
        .is_none()
    );

    // Jacobi symbol: invalid even/negative n -> None; odd primes satisfy quadratic reciprocity!
    assert_eq!(
        jacobi_symbol(&Integer::from(3i64), &Integer::from(4i64)),
        None
    );
    assert_eq!(
        jacobi_symbol(&Integer::from(3i64), &Integer::from(-5i64)),
        None
    );
    assert_eq!(jacobi_symbol(&Integer::from(3i64), &Integer::zero()), None);
    let odd_primes = [3i64, 5, 7, 11, 13, 17, 19, 23, 29, 31];
    for &p_i in &odd_primes {
        for &q_i in &odd_primes {
            if p_i == q_i {
                continue;
            }
            let jp = jacobi_symbol(&Integer::from(p_i), &Integer::from(q_i)).unwrap();
            let jq = jacobi_symbol(&Integer::from(q_i), &Integer::from(p_i)).unwrap();
            let expected_prod: i8 = if ((p_i - 1) / 2) * ((q_i - 1) / 2) % 2 == 0 {
                1
            } else {
                -1
            };
            assert_eq!(jp * jq, expected_prod, "QR failed for p={p_i}, q={q_i}");
        }
    }

    // Totient & divisors edge cases
    assert_eq!(euler_totient(&Integer::zero(), &cancel).unwrap(), None);
    assert_eq!(euler_totient(&Integer::from(-5i64), &cancel).unwrap(), None);
    assert_eq!(divisors(&Integer::zero(), &cancel).unwrap(), None);
    assert_eq!(
        divisors(&Integer::from(-6i64), &cancel).unwrap(),
        Some(vec![
            Integer::from(1i64),
            Integer::from(2i64),
            Integer::from(3i64),
            Integer::from(6i64),
        ])
    );
}

fn next_prime_above(mut n: Integer, cancel: &CancelToken) -> Integer {
    if &n % &Integer::from(2i64) == Integer::zero() {
        n = &n + &Integer::one();
    }
    while !is_prime(&n, cancel).unwrap() {
        n = &n + &Integer::from(2i64);
    }
    n
}

#[test]
fn adv_comb_and_perm_edges_identities_and_oom_guard() {
    assert_eq!(eval_expr("comb(0, 0)"), "1");
    assert_eq!(eval_expr("perm(0, 0)"), "1");
    assert_eq!(eval_expr("comb(5, 7)"), "0");
    assert_eq!(eval_expr("perm(5, 7)"), "0");
    assert_eq!(eval_expr("comb(5, -1)"), "0");
    assert_eq!(eval_expr("perm(5, -1)"), "0");
    assert_eq!(eval_expr("comb(-5, 2)"), "undefined");
    assert_eq!(eval_expr("perm(-5, 2)"), "undefined");
    assert_eq!(eval_expr("comb(5/2, 1)"), "undefined");

    // Pascal's identity & perm(n,k) == comb(n,k)*k!
    for n in 1..=10 {
        for k in 1..n {
            let lhs = eval_expr(&format!("comb({n}, {k})"));
            let rhs = eval_expr(&format!(
                "comb({}, {}) + comb({}, {k})",
                n - 1,
                k - 1,
                n - 1
            ));
            assert_eq!(lhs, rhs, "Pascal identity failed for ({n},{k})");

            let p_val = eval_expr(&format!("perm({n}, {k})"));
            let c_fact = eval_expr(&format!("comb({n}, {k}) * {k}!"));
            assert_eq!(p_val, c_fact, "perm == comb*k! failed for ({n},{k})");
        }
    }

    // OOM guard: `comb(10^9, 5*10^8)` must NOT allocate gigabytes or panic — remains unevaluated!
    let huge = eval_expr("comb(1000000000, 500000000)");
    assert!(
        huge.starts_with("comb("),
        "OOM guard must keep gigantic comb symbolic, got `{huge}`"
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn prop_factor_product_and_primality(n in -1_000_000i64..=1_000_000i64) {
        let cancel = CancelToken::new();
        let ni = Integer::from(n);
        let fac = factor_integer(&ni, &cancel).unwrap();
        if n == 0 {
            prop_assert!(fac.factors.is_empty());
        } else {
            prop_assert_eq!(fac.negative, n < 0);
            let mut prod = Integer::one();
            for (p, e) in &fac.factors {
                prop_assert!(is_prime(p, &cancel).unwrap(), "factor {p} not prime");
                prop_assert!(*e >= 1);
                prod = prod * p.pow_u32(*e);
            }
            prop_assert_eq!(prod, ni.abs());
        }
    }

    #[test]
    fn prop_egcd_bezout_identity(a in -100_000i64..=100_000i64, b in -100_000i64..=100_000i64) {
        let ai = Integer::from(a);
        let bi = Integer::from(b);
        let (g, x, y) = extended_gcd(&ai, &bi);
        prop_assert!(!g.is_negative());
        prop_assert_eq!(&ai * &x + &bi * &y, g.clone());
        prop_assert_eq!(g, gcd_many(&[ai, bi]));
    }
}
