use mathrix_num::Rational;
use mathrix_structures::{
    MeasureValue, group_check, lebesgue_measure, parse_real_set, sat, set_classify, tautology,
    truth_table,
};
use proptest::prelude::*;

#[test]
fn adv_real_set_disjoint_special_unions_exact_measure() {
    // Disjoint special + interval unions preserve exact Lebesgue measure via DisjointSpecialUnion.
    let cantor_union = parse_real_set("cantor U [2, 5]").unwrap();
    assert_eq!(
        lebesgue_measure(&cantor_union),
        MeasureValue::Finite(Rational::from_i64_pair(3, 1).unwrap())
    );

    let fat_union = parse_real_set("fat_cantor(1/3) U [2, 5]").unwrap();
    assert_eq!(
        lebesgue_measure(&fat_union),
        MeasureValue::Finite(Rational::from_i64_pair(11, 3).unwrap())
    );

    let harm_union = parse_real_set("harmonic U [2, 5]").unwrap();
    assert_eq!(
        lebesgue_measure(&harm_union),
        MeasureValue::Finite(Rational::from_i64_pair(3, 1).unwrap())
    );

    // Overlapping special + interval (Q overlaps [0, 1]) honestly reports UnsupportedSetOp.
    assert!(parse_real_set("Q U [0, 1]").is_err());
}

#[test]
fn adv_real_set_half_open_intervals_and_infix_precedence() {
    let half_union = parse_real_set("[0, 1) U [1, 2]").unwrap();
    assert_eq!(
        lebesgue_measure(&half_union),
        MeasureValue::Finite(Rational::from_i64_pair(2, 1).unwrap())
    );
    let cls = set_classify(&half_union);
    assert!(cls.closed && cls.bounded && cls.compact && cls.connected);

    let inter = parse_real_set("(0, 1] ∩ [1/2, 2)").unwrap();
    assert_eq!(
        lebesgue_measure(&inter),
        MeasureValue::Finite(Rational::from_i64_pair(1, 2).unwrap())
    );

    let comp = parse_real_set("complement([0, 1))").unwrap();
    assert_eq!(lebesgue_measure(&comp), MeasureValue::Infinite);
}

#[test]
fn adv_boolean_logic_rejects_t_f_as_constants() {
    // `t` and `f` MUST be treated as ordinary variables, NEVER as literal true/false.
    let tt_t = truth_table("t & !t").unwrap();
    assert_eq!(tt_t.vars, vec!["t".to_owned()]);
    assert!(!sat("t & !t").unwrap().satisfiable);

    let tt_f = truth_table("f | !f").unwrap();
    assert_eq!(tt_f.vars, vec!["f".to_owned()]);
    assert!(tautology("f | !f").unwrap().is_tautology);
}

#[test]
fn adv_finite_group_order_above_24_sets_subgroups_enumerated_false() {
    let make_cyclic = |n: usize| -> Vec<Vec<usize>> {
        (0..n)
            .map(|a| (0..n).map(|b| (a + b) % n).collect())
            .collect()
    };

    let z12 = group_check(&make_cyclic(12)).unwrap();
    assert!(z12.valid && z12.abelian && z12.subgroups_enumerated);
    assert_eq!(z12.subgroups.len(), 6); // divisors of 12: 1,2,3,4,6,12

    let z30 = group_check(&make_cyclic(30)).unwrap();
    assert!(z30.valid && z30.abelian);
    assert!(
        !z30.subgroups_enumerated,
        "order > 24 must honestly report subgroups_enumerated == false"
    );
}

#[test]
fn adv_group_check_rejects_invalid_and_non_associative_tables() {
    // Empty and non-square tables rejected.
    assert!(group_check(&[]).is_err());
    assert!(group_check(&[vec![0, 1], vec![0]]).is_err());

    // Subtraction mod 3: (a - b) mod 3 is NOT associative -> valid == false with witness.
    let sub3: Vec<Vec<usize>> = (0..3)
        .map(|a| (0..3).map(|b| (a + 3 - b) % 3).collect())
        .collect();
    let res = group_check(&sub3).unwrap();
    assert!(!res.valid);
    assert!(res.counterexample.is_some());
}

proptest! {
    #[test]
    fn prop_interval_intersection_measure_bounded_by_min(
        a1 in -20i64..=10,
        len1 in 1i64..=15,
        a2 in -20i64..=10,
        len2 in 1i64..=15,
    ) {
        let b1 = a1 + len1;
        let b2 = a2 + len2;
        let s1 = parse_real_set(&format!("[{a1}, {b1}]")).unwrap();
        let s2 = parse_real_set(&format!("[{a2}, {b2}]")).unwrap();
        let inter = parse_real_set(&format!("[{a1}, {b1}] ∩ [{a2}, {b2}]")).unwrap();

        let (MeasureValue::Finite(m1), MeasureValue::Finite(m2), MeasureValue::Finite(mi)) = (
            lebesgue_measure(&s1),
            lebesgue_measure(&s2),
            lebesgue_measure(&inter),
        ) else {
            prop_assert!(false, "bounded intervals must have finite measure");
            unreachable!();
        };
        prop_assert!(mi <= m1 && mi <= m2);
        prop_assert!(mi >= Rational::zero());
    }

    #[test]
    fn prop_boolean_demorgan_and_contrapositive_tautologies(
        invert_p in any::<bool>(),
        invert_q in any::<bool>()
    ) {
        let p = if invert_p { "!p" } else { "p" };
        let q = if invert_q { "!q" } else { "q" };
        let dm = format!("!({p} & {q}) <-> (!({p}) | !({q}))");
        prop_assert!(tautology(&dm).unwrap().is_tautology);

        let contra = format!("({p} -> {q}) <-> (!({q}) -> !({p}))");
        prop_assert!(tautology(&contra).unwrap().is_tautology);
    }

    #[test]
    fn prop_finite_cyclic_group_lagrange_and_abelian(n in 1usize..=20) {
        let table: Vec<Vec<usize>> = (0..n)
            .map(|a| (0..n).map(|b| (a + b) % n).collect())
            .collect();
        let res = group_check(&table).unwrap();
        prop_assert!(res.valid);
        prop_assert!(res.abelian);
        prop_assert!(res.subgroups_enumerated);
        for sg in &res.subgroups {
            prop_assert_eq!(n % sg.len(), 0, "Lagrange theorem violated");
        }
        for &ord in &res.element_orders {
            prop_assert_eq!(n % ord, 0, "element order must divide group order");
        }
    }
}
