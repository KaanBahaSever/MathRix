#![forbid(unsafe_code)]

//! Four-layer mathematical representation and execution primitives for MathRix (ADR-0003).
//!
//! Layers provided here:
//! - [`surface`]: `SurfaceAst` faithful to user input with byte spans.
//! - [`arena`]: per-job, lock-free, hash-consed `CoreIR` DAG with Structural Normal Form (SNF)
//!   and deterministic Cohen total order (`Arena::cmp`).
//! - [`lower`]: `SurfaceAst → CoreIR` lowering (exact decimal rationals, TI-Nspire degree mode).
//! - [`display`]: `CoreIR → DisplayIR` human-readable de-canonicalizer.
//! - [`exec`]: `CancelToken`, `Budget`, `Interrupted`, `AngleMode`, `DomainMode`, `EvalContext`.

pub mod arena;
pub mod display;
pub mod exec;
pub mod lower;
pub mod surface;
pub mod symbol;

pub use arena::{Arena, ArenaLimits, BuiltinFn, Constant, ExprId, Func, Node, RelOp};
pub use display::{DNode, DisplayOptions, Sign, to_display};
pub use exec::{AngleMode, Budget, CancelToken, DomainMode, EvalContext, Interrupted};
pub use lower::{LowerError, lower};
pub use surface::{SId, SNode, SNodeKind, Span, SurfaceAst};
pub use symbol::{Assumptions, SymbolId, SymbolTable};

#[cfg(test)]
mod tests {
    use std::cmp::Ordering;

    use mathrix_num::Rational;
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn snf_flattens_and_normalizes_rationals_and_pow_one() {
        let mut arena = Arena::default();
        let mut syms = SymbolTable::new();
        let x = arena.sym(syms.intern("x")).unwrap();
        let y = arena.sym(syms.intern("y")).unwrap();
        let z = arena.sym(syms.intern("z")).unwrap();

        // Nested Add flattens.
        let xy = arena.add(vec![x, y]).unwrap();
        let xyz = arena.add(vec![xy, z]).unwrap();
        assert_eq!(arena.get(xyz), &Node::Add(vec![x, y, z].into_boxed_slice()));

        // Empty/singleton Add & Mul collapse.
        assert_eq!(arena.add(vec![]).unwrap(), arena.int(0i64).unwrap());
        assert_eq!(arena.add(vec![x]).unwrap(), x);
        assert_eq!(arena.mul(vec![]).unwrap(), arena.int(1i64).unwrap());
        assert_eq!(arena.mul(vec![x]).unwrap(), x);

        // Rational with denom 1 normalizes to Integer and deduplicates with int().
        let r_int = arena.rat(Rational::from_i64_pair(6, 3).unwrap()).unwrap();
        let two = arena.int(2i64).unwrap();
        assert_eq!(r_int, two);
        assert!(matches!(arena.get(r_int), Node::Integer(i) if *i == 2i64));

        // Pow(x, 1) collapses to x.
        let one = arena.int(1i64).unwrap();
        assert_eq!(arena.pow(x, one).unwrap(), x);
    }

    #[test]
    fn hash_consing_deduplicates_identical_subgraphs() {
        let mut arena = Arena::default();
        let mut syms = SymbolTable::new();
        let x = arena.sym(syms.intern("x")).unwrap();
        let two = arena.int(2i64).unwrap();
        let a = arena.pow(x, two).unwrap();
        let b = arena.pow(x, two).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn arena_node_limit_returns_budget_exceeded() {
        let mut arena = Arena::new(ArenaLimits { max_nodes: 3 });
        let _ = arena.int(1i64).unwrap();
        let _ = arena.int(2i64).unwrap();
        let _ = arena.int(3i64).unwrap();
        // Re-interning an existing node succeeds even at capacity.
        assert!(arena.int(2i64).is_ok());
        // A 4th distinct node fails cleanly.
        assert_eq!(arena.int(4i64), Err(Interrupted::BudgetExceeded));
    }

    #[test]
    fn symbol_order_depends_on_name_not_insertion_order() {
        let mut syms1 = SymbolTable::new();
        let z1 = syms1.intern("z");
        let a1 = syms1.intern("a");
        let mut arena1 = Arena::default();
        let ez1 = arena1.sym(z1).unwrap();
        let ea1 = arena1.sym(a1).unwrap();

        let mut syms2 = SymbolTable::new();
        let a2 = syms2.intern("a");
        let z2 = syms2.intern("z");
        let mut arena2 = Arena::default();
        let ea2 = arena2.sym(a2).unwrap();
        let ez2 = arena2.sym(z2).unwrap();

        assert_eq!(arena1.cmp(&syms1, ea1, ez1), Ordering::Less);
        assert_eq!(arena2.cmp(&syms2, ea2, ez2), Ordering::Less);
    }

    #[test]
    fn arena_import_preserves_structure() {
        let mut syms = SymbolTable::new();
        let x_sym = syms.intern("x");
        let mut a1 = Arena::default();
        let x1 = a1.sym(x_sym).unwrap();
        let two1 = a1.int(2i64).unwrap();
        let p1 = a1.pow(x1, two1).unwrap();
        let sum1 = a1.add(vec![p1, x1]).unwrap();

        let mut a2 = Arena::default();
        let imported = a2.import(&a1, sum1).unwrap();
        let x2 = a2.sym(x_sym).unwrap();
        let two2 = a2.int(2i64).unwrap();
        let p2 = a2.pow(x2, two2).unwrap();
        let sum2 = a2.add(vec![p2, x2]).unwrap();
        assert_eq!(imported, sum2);
    }

    #[test]
    fn shorter_slice_is_smaller_on_add_mul_tiebreak() {
        let mut syms = SymbolTable::new();
        let x_s = syms.intern("x");
        let y_s = syms.intern("y");
        let mut arena = Arena::default();
        let x = arena.sym(x_s).unwrap();
        let y = arena.sym(y_s).unwrap();
        let one = arena.int(1i64).unwrap();
        let short = arena.add(vec![x, y]).unwrap();
        let long = arena.add(vec![one, x, y]).unwrap();
        assert_eq!(arena.cmp(&syms, short, long), Ordering::Less);
        assert_eq!(arena.cmp(&syms, long, short), Ordering::Greater);
    }

    #[test]
    fn degree_lowering_does_not_double_scale_explicit_degree() {
        // sin(30°) under Degree mode should equal sin(30 * 1/180 * pi), NOT scaled twice.
        let ast = SurfaceAst {
            nodes: vec![
                SNode {
                    kind: SNodeKind::IntLit("30".into()),
                    span: Span::new(4, 6),
                },
                SNode {
                    kind: SNodeKind::Degree(SId(0)),
                    span: Span::new(4, 8),
                },
                SNode {
                    kind: SNodeKind::Call {
                        name: "sin".into(),
                        args: vec![SId(1)],
                    },
                    span: Span::new(0, 9),
                },
            ],
            root: SId(2),
        };
        let mut syms = SymbolTable::new();
        let mut a_rad = Arena::default();
        let mut a_deg = Arena::default();
        let id_rad = lower(&ast, &mut a_rad, &mut syms, &EvalContext::default()).unwrap();
        let id_deg = lower(
            &ast,
            &mut a_deg,
            &mut syms,
            &EvalContext {
                angle: AngleMode::Degree,
                ..EvalContext::default()
            },
        )
        .unwrap();
        let imported = a_rad.import(&a_deg, id_deg).unwrap();
        assert_eq!(id_rad, imported);
    }

    // Strategy generating small arbitrary CoreIR expressions for total-order law proptests.
    #[derive(Clone, Debug)]
    enum GenExpr {
        Int(i16),
        Rat(i16, u8),
        Sym(u8),
        Const(u8),
        Add(Vec<GenExpr>),
        Mul(Vec<GenExpr>),
        Pow(Box<GenExpr>, Box<GenExpr>),
        Sin(Box<GenExpr>),
    }

    fn arb_expr() -> impl Strategy<Value = GenExpr> {
        let leaf = prop_oneof![
            (-10i16..=10).prop_map(GenExpr::Int),
            (-10i16..=10, 2u8..=7).prop_map(|(n, d)| GenExpr::Rat(n, d)),
            (0u8..4).prop_map(GenExpr::Sym),
            (0u8..4).prop_map(GenExpr::Const),
        ];
        leaf.prop_recursive(3, 24, 4, |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 2..=4).prop_map(GenExpr::Add),
                prop::collection::vec(inner.clone(), 2..=4).prop_map(GenExpr::Mul),
                (inner.clone(), inner.clone())
                    .prop_map(|(a, b)| GenExpr::Pow(Box::new(a), Box::new(b))),
                inner.prop_map(|a| GenExpr::Sin(Box::new(a))),
            ]
        })
    }

    fn build_gen(g: &GenExpr, arena: &mut Arena, syms: &mut SymbolTable) -> ExprId {
        match g {
            GenExpr::Int(n) => arena.int(i64::from(*n)).unwrap(),
            GenExpr::Rat(n, d) => {
                let r = Rational::from_i64_pair(i64::from(*n), i64::from(*d)).unwrap();
                arena.rat(r).unwrap()
            }
            GenExpr::Sym(idx) => {
                let names = ["x", "y", "a", "alpha"];
                let s = syms.intern(names[*idx as usize]);
                arena.sym(s).unwrap()
            }
            GenExpr::Const(idx) => {
                let cs = [Constant::Pi, Constant::E, Constant::I, Constant::EulerGamma];
                arena.constant(cs[*idx as usize]).unwrap()
            }
            GenExpr::Add(xs) => {
                let ids = xs.iter().map(|c| build_gen(c, arena, syms)).collect();
                arena.add(ids).unwrap()
            }
            GenExpr::Mul(xs) => {
                let ids = xs.iter().map(|c| build_gen(c, arena, syms)).collect();
                arena.mul(ids).unwrap()
            }
            GenExpr::Pow(a, b) => {
                let ia = build_gen(a, arena, syms);
                let ib = build_gen(b, arena, syms);
                arena.pow(ia, ib).unwrap()
            }
            GenExpr::Sin(a) => {
                let ia = build_gen(a, arena, syms);
                arena.apply_builtin(BuiltinFn::Sin, vec![ia]).unwrap()
            }
        }
    }

    fn verify_snf(arena: &Arena, id: ExprId) {
        match arena.get(id) {
            Node::Rational(r) => assert!(!r.is_integer(), "SNF violated: integer Rational"),
            Node::Add(xs) => {
                assert!(xs.len() >= 2, "SNF violated: Add len < 2");
                for &c in xs {
                    assert!(
                        !matches!(arena.get(c), Node::Add(_)),
                        "SNF violated: nested Add"
                    );
                    verify_snf(arena, c);
                }
            }
            Node::Mul(xs) => {
                assert!(xs.len() >= 2, "SNF violated: Mul len < 2");
                for &c in xs {
                    assert!(
                        !matches!(arena.get(c), Node::Mul(_)),
                        "SNF violated: nested Mul"
                    );
                    verify_snf(arena, c);
                }
            }
            Node::Pow(b, e) => {
                assert!(
                    !matches!(arena.get(*e), Node::Integer(i) if i.is_one()),
                    "SNF violated: Pow(_, 1)"
                );
                verify_snf(arena, *b);
                verify_snf(arena, *e);
            }
            Node::Apply(_, args) => {
                for &a in args {
                    verify_snf(arena, a);
                }
            }
            Node::Rel(_, a, b) => {
                verify_snf(arena, *a);
                verify_snf(arena, *b);
            }
            Node::Integer(_)
            | Node::Symbol(_)
            | Node::Constant(_)
            | Node::Matrix { .. }
            | Node::Str(_) => {}
        }
    }

    proptest! {
        #[test]
        fn total_order_and_snf_invariants(a in arb_expr(), b in arb_expr(), c in arb_expr()) {
            let mut arena = Arena::default();
            let mut syms = SymbolTable::new();
            let ia = build_gen(&a, &mut arena, &mut syms);
            let ib = build_gen(&b, &mut arena, &mut syms);
            let ic = build_gen(&c, &mut arena, &mut syms);

            verify_snf(&arena, ia);
            verify_snf(&arena, ib);
            verify_snf(&arena, ic);

            // Reflexivity
            prop_assert_eq!(arena.cmp(&syms, ia, ia), Ordering::Equal);

            // Antisymmetry & strictness (Equal <=> same ExprId)
            let ab = arena.cmp(&syms, ia, ib);
            let ba = arena.cmp(&syms, ib, ia);
            prop_assert_eq!(ab, ba.reverse());
            prop_assert_eq!(ab == Ordering::Equal, ia == ib);

            // Transitivity
            let bc = arena.cmp(&syms, ib, ic);
            let ac = arena.cmp(&syms, ia, ic);
            if ab != Ordering::Greater && bc != Ordering::Greater {
                prop_assert_ne!(ac, Ordering::Greater);
            }
            if ab != Ordering::Less && bc != Ordering::Less {
                prop_assert_ne!(ac, Ordering::Less);
            }
        }
    }

    #[test]
    fn arena_cmp_total_order_across_all_node_variants() {
        let mut syms = SymbolTable::new();
        let x_s = syms.intern("x");
        let y_s = syms.intern("y");
        let f_s = syms.intern("f");
        let mut arena = Arena::default();

        let n_neg = arena.int(-5i64).unwrap();
        let n_rat = arena.rat(Rational::from_i64_pair(1, 2).unwrap()).unwrap();
        let n_int = arena.int(2i64).unwrap();
        let c_pi = arena.constant(Constant::Pi).unwrap();
        let c_inf = arena.constant(Constant::Infinity).unwrap();
        let c_undef = arena.constant(Constant::Undefined).unwrap();
        let s_x = arena.sym(x_s).unwrap();
        let s_y = arena.sym(y_s).unwrap();
        let pow_xy = arena.pow(s_x, n_int).unwrap();
        let mul_xy = arena.mul(vec![s_x, s_y]).unwrap();
        let add_xy = arena.add(vec![s_x, s_y]).unwrap();
        let fn_log10 = arena.apply_builtin(BuiltinFn::Log10, vec![s_x]).unwrap();
        let fn_logb = arena
            .apply_builtin(BuiltinFn::LogBase, vec![n_int, s_x])
            .unwrap();
        let fn_sin = arena.apply_builtin(BuiltinFn::Sin, vec![s_x]).unwrap();
        let fn_user = arena.apply_user(f_s, vec![s_x]).unwrap();
        let rel_eq = arena.rel(RelOp::Eq, s_x, s_y).unwrap();
        let rel_lt = arena.rel(RelOp::Lt, s_x, s_y).unwrap();

        let all = [
            n_neg, n_rat, n_int, c_pi, c_inf, c_undef, s_x, s_y, pow_xy, mul_xy, add_xy, fn_log10,
            fn_logb, fn_sin, fn_user, rel_eq, rel_lt,
        ];

        for &a in &all {
            assert_eq!(arena.cmp(&syms, a, a), Ordering::Equal);
            for &b in &all {
                let ab = arena.cmp(&syms, a, b);
                let ba = arena.cmp(&syms, b, a);
                assert_eq!(ab, ba.reverse());
                assert_eq!(ab == Ordering::Equal, a == b);
                for &c in &all {
                    let bc = arena.cmp(&syms, b, c);
                    let ac = arena.cmp(&syms, a, c);
                    if ab != Ordering::Greater && bc != Ordering::Greater {
                        assert_ne!(ac, Ordering::Greater);
                    }
                }
            }
        }
    }
}
