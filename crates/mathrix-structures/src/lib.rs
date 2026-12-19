#![forbid(unsafe_code)]

//! Mathematical structures engine (`GPL-3.0-or-later`, `#![forbid(unsafe_code)]`):
//! - 1D Tarski [`RealSet`] algebra, exact Lebesgue measure (`m(C_α) = 1 - α`), and exact
//!   topological/Borel/Baire classification.
//! - Bitmask finite topology verifier (`T0..T4`, connectedness, interior/closure/boundary).
//! - Minimal-atom finite σ-algebra generator (`|X| <= 62` without `2^n` blowup) and verifier.
//! - Finite group, ring, and field Cayley-table verifiers with concrete counterexamples.
//! - Exact propositional logic truth tables, tautology, and SAT decision procedures.

mod algebra;
mod eval;
mod logic;
mod real_set;
mod sigma_algebra;
mod topology;

pub use algebra::{GroupCheckResult, RingCheckResult, group_check, ring_check};
pub use eval::eval_structure_calls;
pub use logic::{
    MAX_LOGIC_VARS, PropExpr, SatResult, TautologyResult, TruthRow, TruthTable, parse_prop, sat,
    tautology, truth_table,
};
pub use real_set::{
    Endpoint, Interval, MeasureValue, RealSet, SetClassification, lebesgue_measure, parse_real_set,
    set_classify,
};
pub use sigma_algebra::{
    MAX_SIGMA_N, SigmaAlgebraCheck, SigmaAlgebraGenerated, sigma_algebra_check,
    sigma_algebra_generate,
};
pub use topology::{
    MAX_FINITE_TOPO_N, TopologyCheckResult, format_mask, topology_boundary, topology_check,
    topology_closure, topology_interior,
};

use mathrix_ir::Interrupted;
use thiserror::Error;

/// Errors raised by `mathrix-structures`.
#[derive(Debug, Error)]
pub enum StructureError {
    #[error("invalid real set: {0}")]
    InvalidSet(String),
    #[error("unsupported set operation: {0}")]
    UnsupportedSetOp(String),
    #[error("invalid propositional formula: {0}")]
    InvalidLogic(String),
    #[error("structure domain error: {0}")]
    Domain(String),
    #[error("interrupted: {0}")]
    Interrupted(#[from] Interrupted),
}

#[cfg(test)]
mod tests {
    use mathrix_num::{Integer, Rational};

    use super::*;

    #[test]
    fn real_set_lebesgue_measure_and_exact_classifications() {
        // Fat Cantor set C_(1/3) -> exact m = 2/3, compact, nowhere dense, NOT connected.
        let fat = parse_real_set("fat_cantor(1/3)").unwrap();
        assert_eq!(
            lebesgue_measure(&fat),
            MeasureValue::Finite(Rational::from_i64_pair(2, 3).unwrap())
        );
        let fat_c = set_classify(&fat);
        assert!(fat_c.closed && fat_c.bounded && fat_c.compact && fat_c.nowhere_dense);
        assert!(!fat_c.open && !fat_c.connected);

        // {1/n} harmonic: NOT closed, NOT compact, bounded, nowhere dense, m=0.
        let harm = set_classify(&parse_real_set("harmonic").unwrap());
        assert!(!harm.closed && !harm.compact && harm.bounded && harm.nowhere_dense);
        assert_eq!(harm.measure, MeasureValue::Finite(Rational::zero()));

        // Q: dense, F_sigma, NOT G_delta (Baire Category Theorem), m=0.
        let q = set_classify(&parse_real_set("Q").unwrap());
        assert!(q.dense && q.f_sigma && !q.g_delta && !q.open && !q.closed);
        assert_eq!(q.measure, MeasureValue::Finite(Rational::zero()));

        // R\Q: dense, G_delta, NOT F_sigma, m=inf.
        let ir = set_classify(&parse_real_set("R\\Q").unwrap());
        assert!(ir.dense && ir.g_delta && !ir.f_sigma);
        assert_eq!(ir.measure, MeasureValue::Infinite);

        // Cantor: compact, nowhere dense, m=0.
        let c = set_classify(&parse_real_set("cantor").unwrap());
        assert!(c.compact && c.nowhere_dense && !c.connected);
        assert_eq!(c.measure, MeasureValue::Finite(Rational::zero()));

        // Interval union & complement: [0, 1] U [2, 5] -> m = 4, compact, NOT connected.
        let u = parse_real_set("[0, 1] U [2, 5]").unwrap();
        assert_eq!(
            lebesgue_measure(&u),
            MeasureValue::Finite(Rational::from(4i64))
        );
        let uc = set_classify(&u);
        assert!(uc.compact && !uc.connected && !uc.open);

        // R \ {0} = (-inf, 0) U (0, inf) -> open, dense, NOT closed, NOT connected!
        let punct = parse_real_set("complement({0})").unwrap();
        let pc = set_classify(&punct);
        assert!(pc.open && pc.dense && !pc.closed && !pc.connected);
    }

    #[test]
    fn finite_topology_axioms_separation_and_closure_boundary() {
        // Sierpinski space on {0, 1}: tau = {{}, {1}, {0, 1}} -> valid, connected, T0, NOT T1!
        let sier = topology_check(2, &[0b00, 0b10, 0b11]).unwrap();
        assert!(sier.valid && sier.connected && sier.t0 && !sier.t1 && !sier.t2);

        // Closure of {1} in Sierpinski is {0, 1}; interior is {1}; boundary is {0}!
        assert_eq!(
            topology_closure(2, &[0b00, 0b10, 0b11], 0b10).unwrap(),
            0b11
        );
        assert_eq!(
            topology_interior(2, &[0b00, 0b10, 0b11], 0b10).unwrap(),
            0b10
        );
        assert_eq!(
            topology_boundary(2, &[0b00, 0b10, 0b11], 0b10).unwrap(),
            0b01
        );

        // Missing union counterexample on {0, 1, 2}: {{}, {0}, {1}, {0, 1, 2}} fails {0} U {1} = {0, 1}
        let bad = topology_check(3, &[0b000, 0b001, 0b010, 0b111]).unwrap();
        assert!(!bad.valid);
        assert!(bad.counterexample.as_deref().unwrap().contains("{0, 1}"));

        // Discrete topology on {0, 1} is T0..T4 and disconnected.
        let disc = topology_check(2, &[0b00, 0b01, 0b10, 0b11]).unwrap();
        assert!(
            disc.valid && !disc.connected && disc.t0 && disc.t1 && disc.t2 && disc.t3 && disc.t4
        );
    }

    #[test]
    fn sigma_algebra_handles_n20_minimal_atoms_without_2_to_20_blowup() {
        // |X| = 20 with 3 generators -> at most 2^3 = 8 atoms, computed instantaneously!
        let g1 = 0b0000_0000_0000_1111_1111u64; // {0..7}
        let g2 = 0b0000_0000_1111_1111_0000u64; // {4..11}
        let g3 = 0b1111_0000_0000_0000_0000u64; // {16..19}
        let gen_res = sigma_algebra_generate(20, &[g1, g2, g3]).unwrap();
        // Atoms: {0..3}, {4..7}, {8..11}, {12..15}, {16..19} -> 5 atoms, |sigma(G)| = 2^5 = 32!
        assert_eq!(gen_res.atom_count, 5);
        assert_eq!(gen_res.size, Integer::from(32u64));

        // Invalid sigma-algebra missing complement returns concrete counterexample.
        let bad = sigma_algebra_check(3, &[0b000, 0b001, 0b111]).unwrap();
        assert!(!bad.valid);
        assert!(
            bad.counterexample
                .as_deref()
                .unwrap()
                .contains("complement")
        );

        // Valid sigma-algebra {{}, {0}, {1,2}, {0,1,2}}
        let ok = sigma_algebra_check(3, &[0b000, 0b001, 0b110, 0b111]).unwrap();
        assert!(ok.valid && ok.atom_count == 2 && ok.size == 4);
    }

    #[test]
    fn group_and_ring_verifiers_with_counterexamples() {
        // Z/3Z cyclic group
        let z3 = vec![vec![0, 1, 2], vec![1, 2, 0], vec![2, 0, 1]];
        let g3 = group_check(&z3).unwrap();
        assert!(g3.valid && g3.abelian && g3.identity == Some(0));
        assert_eq!(g3.element_orders, vec![1, 3, 3]);
        assert_eq!(g3.subgroups.len(), 2);

        // Non-associative magma (rock-paper-scissors / subtraction mod 3) -> concrete (a, b, c) counterexample!
        let sub3 = vec![vec![0, 2, 1], vec![1, 0, 2], vec![2, 1, 0]];
        let g_bad = group_check(&sub3).unwrap();
        assert!(!g_bad.valid);
        assert!(
            g_bad
                .counterexample
                .as_deref()
                .unwrap()
                .contains("associativity")
        );

        // F_3 = (Z/3Z, +, *) is a field!
        let z3_mul = vec![vec![0, 0, 0], vec![0, 1, 2], vec![0, 2, 1]];
        let f3 = ring_check(&z3, &z3_mul).unwrap();
        assert!(f3.valid && f3.is_field && f3.is_integral_domain && f3.zero_divisors.is_empty());

        // Z/4Z is a commutative ring with unity, NOT an integral domain (2*2 = 0)!
        let z4_add = vec![
            vec![0, 1, 2, 3],
            vec![1, 2, 3, 0],
            vec![2, 3, 0, 1],
            vec![3, 0, 1, 2],
        ];
        let z4_mul = vec![
            vec![0, 0, 0, 0],
            vec![0, 1, 2, 3],
            vec![0, 2, 0, 2],
            vec![0, 3, 2, 1],
        ];
        let r4 = ring_check(&z4_add, &z4_mul).unwrap();
        assert!(
            r4.valid && r4.commutative && r4.has_unity && !r4.is_integral_domain && !r4.is_field
        );
        assert!(r4.zero_divisors.contains(&(2, 2)));
    }

    #[test]
    fn propositional_logic_tautology_sat_and_counterexample() {
        let t1 = tautology("(p -> q) <-> (!p | q)").unwrap();
        assert!(t1.is_tautology && t1.counterexample.is_none());

        let t2 = tautology("(p -> q) -> (q -> p)").unwrap();
        assert!(!t2.is_tautology);
        assert!(
            t2.counterexample
                .as_deref()
                .unwrap()
                .contains("p = false, q = true")
        );

        let s1 = sat("p & !p").unwrap();
        assert!(!s1.satisfiable && s1.model.is_none());

        let s2 = sat("p & !q").unwrap();
        assert!(s2.satisfiable && s2.model.as_deref() == Some("p = true, q = false"));
    }

    #[test]
    fn adversarial_real_set_half_open_and_special_unions() {
        // Half-open intervals inside `union(...)` and infix `U` MUST parse cleanly!
        let u1 = parse_real_set("union([0, 1), [1, 2])").unwrap();
        assert_eq!(
            lebesgue_measure(&u1),
            MeasureValue::Finite(Rational::from(2i64))
        );
        let c1 = set_classify(&u1);
        assert!(c1.closed && c1.compact && c1.connected);

        let u2 = parse_real_set("[0, 1) U [1, 2)").unwrap();
        assert_eq!(
            lebesgue_measure(&u2),
            MeasureValue::Finite(Rational::from(2i64))
        );

        // Special set + disjoint interval union: `fat_cantor(1/3) U (2, 3)` -> exact m = 5/3!
        let fc_u = parse_real_set("fat_cantor(1/3) U (2, 3)").unwrap();
        assert_eq!(
            lebesgue_measure(&fc_u),
            MeasureValue::Finite(Rational::from_i64_pair(5, 3).unwrap())
        );

        // `cantor U (2, 5)` -> m = 0 + 3 = 3!
        let c_u = parse_real_set("cantor U (2, 5)").unwrap();
        assert_eq!(
            lebesgue_measure(&c_u),
            MeasureValue::Finite(Rational::from(3i64))
        );
    }

    #[test]
    fn adversarial_logic_t_f_variables_and_group_order_over_24() {
        // `t -> f` MUST treat `t` and `f` as variables, NOT boolean literals `true -> false`!
        let tf = tautology("t -> f").unwrap();
        assert!(!tf.is_tautology);
        let s_tf = sat("t -> f").unwrap();
        assert!(s_tf.satisfiable);
        assert_eq!(
            truth_table("t -> f").unwrap().vars,
            vec!["f".to_owned(), "t".to_owned()]
        );

        // True boolean literals `true` / `false` still work!
        let lit = tautology("false -> p").unwrap();
        assert!(lit.is_tautology);
        let lit_false = sat("true & false").unwrap();
        assert!(!lit_false.satisfiable);

        // Cyclic group Z/25Z (order > 24): subgroups_enumerated MUST be false (never misleading `0`)!
        let n = 25usize;
        let z25: Vec<Vec<usize>> = (0..n)
            .map(|i| (0..n).map(|j| (i + j) % n).collect())
            .collect();
        let g25 = group_check(&z25).unwrap();
        assert!(g25.valid && g25.abelian);
        assert!(!g25.subgroups_enumerated);
    }

    #[test]
    fn adversarial_malformed_topology_family_rejected() {
        let mut arena = mathrix_ir::Arena::default();
        let syms = mathrix_ir::SymbolTable::new();
        let cancel = mathrix_ir::CancelToken::new();
        let two = arena.int(2i64).unwrap();
        let bad_str = arena.str_lit("[0, 1]").unwrap();
        let call = arena
            .intern(mathrix_ir::Node::Apply(
                mathrix_ir::Func::Builtin(mathrix_ir::BuiltinFn::TopologyCheck),
                vec![two, bad_str].into_boxed_slice(),
            ))
            .unwrap();
        assert!(eval_structure_calls(&mut arena, &syms, call, &cancel).is_err());
    }

    proptest::proptest! {
        #[test]
        fn prop_interval_union_measure_subadditive(
            a1 in -50i64..=50,
            len1 in 0i64..=30,
            a2 in -50i64..=50,
            len2 in 0i64..=30,
        ) {
            let b1 = a1 + len1;
            let b2 = a2 + len2;
            let s1 = parse_real_set(&format!("[{a1}, {b1}]")).unwrap();
            let s2 = parse_real_set(&format!("[{a2}, {b2}]")).unwrap();
            let su = parse_real_set(&format!("[{a1}, {b1}] U [{a2}, {b2}]")).unwrap();
            let si = parse_real_set(&format!("[{a1}, {b1}] ∩ [{a2}, {b2}]")).unwrap();
            let (MeasureValue::Finite(m1), MeasureValue::Finite(m2), MeasureValue::Finite(mu), MeasureValue::Finite(mi)) = (
                lebesgue_measure(&s1),
                lebesgue_measure(&s2),
                lebesgue_measure(&su),
                lebesgue_measure(&si),
            ) else {
                panic!("finite intervals must have finite measure");
            };
            // Inclusion-exclusion law: m(A U B) + m(A ∩ B) == m(A) + m(B)!
            proptest::prop_assert_eq!(mu + mi, m1 + m2);
        }

        #[test]
        fn prop_real_set_complement_involution(a in -20i64..=20, len in 1i64..=15) {
            let b = a + len;
            let orig = parse_real_set(&format!("[{a}, {b})")).unwrap();
            let dbl = parse_real_set(&format!("complement(complement([{a}, {b})))")).unwrap();
            proptest::prop_assert_eq!(orig, dbl);
        }
    }
}
