#![forbid(unsafe_code)]

//! Brutal adversarial edge-case test suite for `mathrix-units`:
//! - Exact affine temperature round-trips (`C -> F -> K -> C`, `-40 C == -40 F`, `0 K == -273.15 C`)
//! - Compound SI dimensional equivalences (`kg*m/s^2 <-> N`, `N*m <-> J`, `J/s <-> W`, `N/m^2 <-> Pa`, `1/s <-> Hz`)
//! - Exact `π` angular conversions (`deg <-> rad`), zero/negative inputs, mismatched dimensions, invalid syntax

use mathrix_num::Rational;
use mathrix_units::{UnitDim, UnitError, convert_f64, convert_rational, parse_unit};

fn r_dec(s: &str) -> Rational {
    Rational::from_decimal_str(s).unwrap()
}

#[test]
fn adv_temperature_exact_round_trips_and_fixed_points() {
    // -40 C == -40 F
    assert_eq!(
        convert_rational(&Rational::from(-40i64), "C", "F")
            .unwrap()
            .coeff,
        Rational::from(-40i64)
    );
    // 0 K == -273.15 C
    assert_eq!(
        convert_rational(&Rational::zero(), "K", "C").unwrap().coeff,
        r_dec("-273.15")
    );
    // Exact rational cycle `C -> F -> K -> C` across negative, zero, and hot values!
    for temp_str in ["-273.15", "-40", "0", "37", "100", "1500.25"] {
        let c0 = r_dec(temp_str);
        let f = convert_rational(&c0, "C", "F").unwrap().coeff;
        let k = convert_rational(&f, "F", "K").unwrap().coeff;
        let c1 = convert_rational(&k, "K", "C").unwrap().coeff;
        assert_eq!(c1, c0, "C->F->K->C round-trip failed for {temp_str}");
    }
}

#[test]
fn adv_compound_si_equivalences_and_parentheses() {
    let pairs = [
        ("kg*m/s^2", "N"),
        ("N*m", "J"),
        ("J/s", "W"),
        ("N/m^2", "Pa"),
        ("1/s", "Hz"),
        ("(kg*m)/(s*s)", "N"),
        ("kg*m^2/s^2", "J"),
        ("kg*m^2/s^3", "W"),
        ("kg/(m*s^2)", "Pa"),
    ];
    for (u1, u2) in pairs {
        let p1 = parse_unit(u1).unwrap();
        let p2 = parse_unit(u2).unwrap();
        assert_eq!(p1.dim, p2.dim, "dimension mismatch for `{u1}` vs `{u2}`");
        let cv = convert_rational(&Rational::from(42i64), u1, u2).unwrap();
        assert_eq!(
            cv.coeff,
            Rational::from(42i64),
            "`{u1}` -> `{u2}` scale != 1"
        );
        assert_eq!(cv.pi_pow, 0);
    }
}

#[test]
fn adv_zero_negative_and_exact_angle_conversions() {
    // Zero and negative values across linear and angular scales
    assert_eq!(
        convert_rational(&Rational::zero(), "km/h", "m/s")
            .unwrap()
            .coeff,
        Rational::zero()
    );
    assert_eq!(
        convert_rational(&Rational::from(-72i64), "km/h", "m/s")
            .unwrap()
            .coeff,
        Rational::from(-20i64)
    );
    assert_eq!(
        convert_rational(&Rational::from(-180i64), "deg", "rad")
            .unwrap()
            .coeff,
        Rational::from(-1i64)
    );
    assert_eq!(
        convert_rational(&Rational::from(-180i64), "deg", "rad")
            .unwrap()
            .pi_pow,
        1
    );
    // Exact rad -> deg -> rad round trip (`pi_pow` cancels cleanly!)
    let to_rad = convert_rational(&Rational::from(90i64), "deg", "rad").unwrap();
    assert_eq!(to_rad.coeff, Rational::from_i64_pair(1, 2).unwrap());
    assert_eq!(to_rad.pi_pow, 1);
    let back_deg = convert_rational(&to_rad.coeff, "rad", "deg").unwrap();
    assert_eq!(back_deg.coeff, Rational::from(90i64));
    assert_eq!(back_deg.pi_pow + to_rad.pi_pow, 0);
}

#[test]
fn adv_dimension_mismatches_malformed_units_and_nonfinite_inputs() {
    let bad_pairs = [
        ("m", "kg"),
        ("m/s", "m/s^2"),
        ("N", "Pa"),
        ("J", "W"),
        ("K", "m"),
        ("deg", "s"),
        ("Hz", "s"),
    ];
    for (a, b) in bad_pairs {
        assert!(
            matches!(
                convert_rational(&Rational::one(), a, b),
                Err(UnitError::DimensionMismatch { .. })
            ),
            "expected DimensionMismatch for `{a}` -> `{b}`"
        );
    }

    // Malformed / adversarial unit strings must NEVER panic!
    for bad in [
        "",
        "   ",
        "((m)",
        "m^",
        "m^999",
        "m^^2",
        "1//s",
        "C/s",
        "F^2",
        "unknown_unit",
    ] {
        assert!(parse_unit(bad).is_err(), "expected error for `{bad}`");
    }

    // Non-finite floats rejected cleanly
    assert!(convert_f64(f64::NAN, "m", "ft").is_err());
    assert!(convert_f64(f64::INFINITY, "m", "ft").is_err());
    assert!(convert_f64(f64::NEG_INFINITY, "C", "K").is_err());

    // Overflow guard on `UnitDim::pow`
    assert!(matches!(
        UnitDim::LENGTH
            .pow(127)
            .and_then(|d| d.checked_mul(UnitDim::LENGTH)),
        Err(UnitError::ExponentOverflow)
    ));
}
