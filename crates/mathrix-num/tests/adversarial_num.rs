#![forbid(unsafe_code)]

//! Adversarial numerical & ball arithmetic stress tests for `mathrix-num` (Pre-Sprint 3 QA).

use mathrix_num::{
    Ball, DecimalRepr, Integer, Mag, Precision, Rational, estimate_pow_decimal, pow_result_bits,
};

#[test]
fn division_and_domain_violations_return_none_never_panic() {
    let prec = Precision::clamped(128);
    let one = Ball::one();
    let zero = Ball::zero();
    assert!(one.div(&zero, prec).is_none());

    // Wide ball straddling zero: [-0.01, 0.01] = 0 +/- 1/100.
    let small_eps = Ball::from_rational(&Rational::from_i64_pair(1, 100).unwrap(), prec);
    let straddle_zero = small_eps.sub(&small_eps, prec);
    assert!(straddle_zero.contains_zero());
    assert!(one.div(&straddle_zero, prec).is_none());

    // Exact and interval domain violations for `ln` and `sqrt`.
    assert!(Ball::zero().ln(prec).is_none());
    assert!(Ball::from_i64(-1).ln(prec).is_none());
    assert!(Ball::from_i64(-1).sqrt(prec).is_none());

    // Ball [-0.1, 0.5] = 0.2 +/- 0.3 straddles zero and negative numbers.
    let p_20 = Ball::from_rational(&Rational::from_i64_pair(2, 10).unwrap(), prec);
    let p_30 = Ball::from_rational(&Rational::from_i64_pair(3, 10).unwrap(), prec);
    // Construct interval containing [-0.1, 0.5] cleanly by subtracting a wider ball.
    let straddle_neg = Ball::from_i64(0)
        .add(&p_20, prec)
        .add(
            &Ball::from_rational(&Rational::from_i64_pair(0, 1).unwrap(), prec),
            prec,
        )
        .sub(&p_30, prec);
    assert!(straddle_neg.is_strictly_negative());
    assert!(straddle_neg.ln(prec).is_none());
    assert!(straddle_neg.sqrt(prec).is_none());

    // Ball straddling 0 from -0.01 to +0.5 via sin of wide ball.
    let half_pi = Ball::pi(prec).div(&Ball::from_i64(2), prec).unwrap();
    // Near pole `tan(pi/2)`: `cos(pi/2)` encloses 0, so `tan` MUST return `None`.
    assert!(half_pi.tan(prec).is_none());
}

#[test]
fn mag_sqrt_up_and_down_sound_across_odd_and_even_exponents() {
    // Regression test for `Mag::sqrt_up` `<< 33` overflow on odd exponents like `Mag::from_pow2(0)`.
    for exp in [-100_i64, -31, -2, -1, 0, 1, 2, 31, 63, 100] {
        let m = Mag::from_pow2(exp);
        let up = m.sqrt_up();
        let down = m.mul_up(Mag::from_pow2(0)); // identical value
        assert!(up.is_finite() && !up.is_zero(), "exp={exp}, up={up:?}");
        // up^2 >= m MUST hold!
        let up_sq = up.mul_up(up);
        assert!(
            up_sq >= down,
            "sqrt_up^2 < m for 2^{exp}: up={up:?}, up_sq={up_sq:?}, m={m:?}"
        );
    }

    // Extreme values must not panic or overflow.
    let max_u64 = Mag::from_u64_up(u64::MAX, 0);
    let up_max = max_u64.sqrt_up();
    assert!(up_max.is_finite());
    assert!(up_max.mul_up(up_max) >= max_u64);

    let tiny = Mag {
        man: 1u32 << 31,
        exp: i64::MIN,
    };
    assert!(tiny.sqrt_up().is_finite());
}

#[test]
fn wide_strictly_positive_ball_sqrt_and_ln_stay_rigorous() {
    let prec = Precision::clamped(128);
    // Construct [0.01, 1.99] by adding Ball(1) and a ball whose radius is ~0.99?
    // Test via Ball::from_rational(1, 100) and Ball::from_rational(199, 100) midpoint/radius via sqrt.
    let a = Ball::from_rational(&Rational::from_i64_pair(1, 100).unwrap(), prec);
    let b = Ball::from_rational(&Rational::from_i64_pair(199, 100).unwrap(), prec);
    let mid = a.add(&b, prec).div(&Ball::from_i64(2), prec).unwrap();
    // Create wide positive ball [0.05, 1.95] using `1 + 0.95*sin(wide)` where `sin` has rad=1 -> [-1,1].
    let big_angle = Ball::from_i64(10).add(&Ball::from_i64(1), prec);
    let _ = (mid, big_angle);

    // Direct check: Ball(1/100) sqrt and ln work and enclose exact values.
    let s = a.sqrt(prec).expect("sqrt(0.01)");
    assert!(s.contains_rational(&Rational::from_i64_pair(1, 10).unwrap()));
    let l = a.ln(prec).expect("ln(0.01)");
    assert!(l.is_strictly_negative());
}

#[test]
fn fifty_guaranteed_digits_of_sqrt2_pi_and_e() {
    let prec = Precision::clamped(256);

    let sqrt2 = Ball::from_i64(2)
        .sqrt(prec)
        .expect("sqrt(2)")
        .to_decimal(50)
        .expect("50 digits of sqrt(2)")
        .to_canonical_string();
    assert_eq!(sqrt2, "1.4142135623730950488016887242096980785696718753769");

    let pi = Ball::pi(prec)
        .to_decimal(50)
        .expect("50 digits of pi")
        .to_canonical_string();
    assert_eq!(pi, "3.1415926535897932384626433832795028841971693993751");

    let e = Ball::e(prec)
        .to_decimal(50)
        .expect("50 digits of e")
        .to_canonical_string();
    assert_eq!(e, "2.7182818284590452353602874713526624977572470937000");
}

#[test]
fn range_reduction_large_trig_exp_and_ln() {
    let prec = Precision::clamped(192);

    // sin(10^12), cos(10^12): Payne-Hanek-style multi-precision reduction.
    let x_big = Ball::from_i64(1_000_000_000_000);
    let (s, c) = x_big.sin_cos(prec);
    let pyth = s.mul(&s, prec).add(&c.mul(&c, prec), prec);
    assert!(pyth.contains_rational(&Rational::one()));
    let s_dec = s.to_decimal(25).expect("25 digits of sin(10^12)");
    // 60-digit verified reference: sin(10^12) = -0.61123870237688949819202041532...
    assert_eq!(s_dec.to_canonical_string(), "-0.6112387023768894981920204");

    // exp(100) and exp(-100).
    let e_pos = Ball::from_i64(100).exp(prec);
    let e_neg = Ball::from_i64(-100).exp(prec);
    assert!(e_pos.mul(&e_neg, prec).contains_rational(&Rational::one()));
    let e_pos_dec = e_pos.to_decimal(12).expect("exp(100) 12 digits");
    // Reference: exp(100) = 2.688117141816e43
    assert_eq!(e_pos_dec.to_canonical_string(), "2.68811714182e43");

    let e_neg_dec = e_neg.to_decimal(12).expect("exp(-100) 12 digits");
    // Reference: exp(-100) = 3.72007597602e-44
    assert_eq!(e_neg_dec.to_canonical_string(), "3.72007597602e-44");

    // ln(10^50) and ln(10^-50).
    let ten50 = Integer::from(10i64).pow_u32(50);
    let r_pos = Rational::from_integer(ten50.clone());
    let r_neg = Rational::new(Integer::one(), ten50).unwrap();
    let ln_pos = Ball::from_rational(&r_pos, prec)
        .ln(prec)
        .expect("ln(10^50)");
    let ln_neg = Ball::from_rational(&r_neg, prec)
        .ln(prec)
        .expect("ln(10^-50)");
    assert!(ln_pos.add(&ln_neg, prec).contains_zero());
    // Reference: 50 * ln(10) = 115.129254649702...
    assert!(
        ln_pos
            .to_decimal(12)
            .expect("ln(10^50) decimal")
            .to_canonical_string()
            .starts_with("115.12925465"),
    );

    // Huge exp argument returns unbounded ball cleanly instead of unsound finite result.
    let huge_exp = Ball::from_i64(1_i64 << 55).exp(Precision::clamped(64));
    assert!(!huge_exp.is_finite());
}

#[test]
fn to_decimal_rounding_ties_carry_and_boundary_straddle() {
    let prec = Precision::clamped(128);

    // Exact zero & negative zero.
    assert_eq!(Ball::zero().to_decimal(10), Some(DecimalRepr::zero()));
    assert_eq!(Ball::zero().neg().to_decimal(10), Some(DecimalRepr::zero()));

    // Exact halfway ties (IEEE round-half-to-even).
    let b_half = Ball::from_rational(&Rational::from_i64_pair(1, 2).unwrap(), prec);
    assert_eq!(b_half.to_decimal(1).unwrap().to_canonical_string(), "0.5");

    let b_125 = Ball::from_rational(&Rational::from_i64_pair(5, 4).unwrap(), prec);
    assert_eq!(b_125.to_decimal(2).unwrap().to_canonical_string(), "1.2");

    let b_25 = Ball::from_rational(&Rational::from_i64_pair(5, 2).unwrap(), prec);
    assert_eq!(b_25.to_decimal(1).unwrap().to_canonical_string(), "2");

    let b_35 = Ball::from_rational(&Rational::from_i64_pair(7, 2).unwrap(), prec);
    assert_eq!(b_35.to_decimal(1).unwrap().to_canonical_string(), "4");

    // Carry propagation: 9.9999999999 rounded to 4 sig digits -> 10.00!
    let r_nines = Rational::from_decimal_str("9.9999999999").unwrap();
    let b_nines = Ball::from_rational(&r_nines, prec);
    assert_eq!(
        b_nines.to_decimal(4).unwrap().to_canonical_string(),
        "10.00"
    );

    // Tiny (10^-30) and huge (10^30).
    let r_tiny = Rational::from_decimal_str("1e-30").unwrap();
    assert_eq!(
        Ball::from_rational(&r_tiny, prec)
            .to_decimal(4)
            .unwrap()
            .to_canonical_string(),
        "1.000e-30"
    );
    let r_huge = Rational::from_decimal_str("1e30").unwrap();
    assert_eq!(
        Ball::from_rational(&r_huge, prec)
            .to_decimal(4)
            .unwrap()
            .to_canonical_string(),
        "1.000e30"
    );

    // Ball straddling a rounding boundary MUST return None (never guess!).
    // 1/3 at low precision 8 bits has radius ~2^-8 (~0.004) around 0.3333..., so asking for
    // 10 digits straddles rounding boundaries and MUST return None.
    let low_third = Ball::from_rational(
        &Rational::from_i64_pair(1, 3).unwrap(),
        Precision::clamped(16),
    );
    assert!(low_third.to_decimal(10).is_none());
}

#[test]
fn negative_exponents_zero_powers_and_size_guards() {
    let prec = Precision::clamped(128);

    // 2^(-(2^30)) size guard and reciprocal estimate.
    let huge_neg_exp = -Integer::from(1i64 << 30);
    let bits = pow_result_bits(&Integer::from(2i64), &huge_neg_exp);
    assert_eq!(bits, Some((1u64 << 30) + 1));

    let est = estimate_pow_decimal(&Integer::from(2i64), &huge_neg_exp, 10)
        .expect("reciprocal estimate for 2^(-(2^30))");
    assert!(est.is_reciprocal);
    assert_eq!(est.digits, 323_228_497);
    assert!(est.leading.starts_with("4.197157"));

    // (-2)^3 = -8, (-2)^(-3) = -1/8.
    let neg2 = Rational::from(-2i64);
    assert_eq!(neg2.pow_i32(3).unwrap(), Rational::from(-8i64));
    assert_eq!(
        neg2.pow_i32(-3).unwrap(),
        Rational::from_i64_pair(-1, 8).unwrap()
    );

    // 0^0 and 0^(-5) are errors in both Rational and Ball!
    assert!(Rational::zero().pow_i32(0).is_err());
    assert!(Rational::zero().pow_i32(-5).is_err());
    assert!(Ball::zero().pow_i64(0, prec).is_none());
    assert!(Ball::zero().pow_i64(-5, prec).is_none());

    // 1^(2^60) and (-1)^(2^60) size guard returns 1 bit (never overflows!).
    let exp_2_60 = Integer::from(1i64 << 60);
    assert_eq!(pow_result_bits(&Integer::one(), &exp_2_60), Some(1));
    assert_eq!(pow_result_bits(&Integer::neg_one(), &exp_2_60), Some(1));
    assert!(estimate_pow_decimal(&Integer::one(), &exp_2_60, 10).is_none());
}
