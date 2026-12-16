#![forbid(unsafe_code)]

//! Fast bytecode evaluator, conservative [`Interval64`] arithmetic, and asymptote-safe 2D
//! Cartesian & Polar curve samplers for MathRix (`MIT OR Apache-2.0`).
//!
//! Designed for 120 FPS interactive visualization (`Visual` precision tag, ADR-0007):
//! - [`Program::compile`] compiles `CoreIR` expressions into flat stack bytecode.
//! - [`Program::eval_f64`] and [`Program::eval_batch_1d`] evaluate tightly with zero per-point
//!   heap allocations.
//! - [`Program::eval_interval`] evaluates conservatively over [`Interval64`] boxes using
//!   `f64::next_down` / `f64::next_up` outward rounding and exact trig extremum/pole tracking.
//! - [`sample_curve_2d`] and [`sample_polar_2d`] split polylines cleanly at every pole, vertical
//!   asymptote, and domain cutoff — never drawing fake vertical jump lines across singularities.

pub mod interval;
pub mod sampler;
pub mod vm;

pub use interval::{Interval64, IntervalEval};
pub use sampler::{PlotPolylines, sample_curve_2d, sample_polar_2d};
pub use vm::{CompileError, MAX_PROGRAM_OPS, Op, Program};

#[cfg(test)]
mod tests {
    use std::f64::consts::{PI, TAU};

    use mathrix_ir::{Arena, EvalContext, SymbolTable, lower};
    use mathrix_syntax::{ParseConfig, parse};
    use proptest::prelude::*;

    use super::*;

    fn compile_1d(src: &str, var_name: &str) -> Program {
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let parsed = parse(src, &ParseConfig::default());
        assert!(
            !parsed.ast.has_errors(),
            "parse failed on `{src}`: {:?}",
            parsed.diagnostics
        );
        let id = lower(&parsed.ast, &mut arena, &mut syms, &EvalContext::default()).unwrap();
        let v = syms.intern(var_name);
        Program::compile(&arena, &syms, id, &[v]).unwrap()
    }

    #[test]
    fn asymptote_1_over_x_minus_1_splits_with_zero_vertical_jump() {
        let prog = compile_1d("1 / (x - 1)", "x");
        let plot = sample_curve_2d(&prog, -5.0, 5.0, -10.0, 10.0, 400);
        assert!(
            plot.polylines.len() >= 2,
            "1/(x-1) must split into at least 2 disconnected branches, got {}",
            plot.polylines.len()
        );
        assert!(plot.discontinuity_count >= 1);
        // No polyline segment may bridge across x = 1!
        for seg in &plot.polylines {
            for win in seg.windows(2) {
                assert!(
                    !(win[0][0] < 1.0 && win[1][0] > 1.0),
                    "fake vertical bridge across x = 1: {:?} -> {:?}",
                    win[0],
                    win[1]
                );
            }
        }
    }

    #[test]
    fn tan_x_splits_cleanly_at_all_poles_and_finds_roots() {
        let prog = compile_1d("tan(x)", "x");
        let plot = sample_curve_2d(&prog, -4.0, 4.0, -10.0, 10.0, 600);
        // Poles at -pi/2 (-1.57) and +pi/2 (+1.57) => at least 3 branches.
        assert!(
            plot.polylines.len() >= 3,
            "tan(x) on [-4, 4] must have >= 3 branches, got {}",
            plot.polylines.len()
        );
        for seg in &plot.polylines {
            for win in seg.windows(2) {
                for pole in [-1.5 * PI, -0.5 * PI, 0.5 * PI, 1.5 * PI] {
                    assert!(
                        !(win[0][0] < pole && win[1][0] > pole),
                        "tan(x) bridged across pole {pole}: {:?} -> {:?}",
                        win[0],
                        win[1]
                    );
                }
            }
        }
        // Should detect roots near -pi, 0, and +pi.
        assert!(
            plot.roots.iter().any(|r| r[0].abs() < 1e-6),
            "expected root at 0 in {:?}",
            plot.roots
        );
        assert!(
            plot.roots.iter().any(|r| (r[0] - PI).abs() < 1e-4),
            "expected root at +pi in {:?}",
            plot.roots
        );
    }

    #[test]
    fn ln_and_sqrt_domain_cutoffs_emit_only_valid_side() {
        let prog_ln = compile_1d("ln(x)", "x");
        let plot_ln = sample_curve_2d(&prog_ln, -5.0, 5.0, -10.0, 10.0, 400);
        assert!(!plot_ln.polylines.is_empty());
        for seg in &plot_ln.polylines {
            for &[x, y] in seg {
                assert!(x > 0.0 && y.is_finite());
            }
        }
        // Root at x = 1.
        assert!(
            plot_ln.roots.iter().any(|r| (r[0] - 1.0).abs() < 1e-5),
            "expected root of ln(x) at 1, got {:?}",
            plot_ln.roots
        );

        let prog_sq = compile_1d("sqrt(x)", "x");
        let plot_sq = sample_curve_2d(&prog_sq, -4.0, 4.0, -5.0, 5.0, 400);
        assert!(!plot_sq.polylines.is_empty());
        for seg in &plot_sq.polylines {
            for &[x, y] in seg {
                assert!(x >= 0.0 && y >= 0.0);
            }
        }
    }

    #[test]
    fn quadratic_roots_refined_to_high_accuracy() {
        let prog = compile_1d("x^2 - 4*x + 2", "x");
        let plot = sample_curve_2d(&prog, -2.0, 6.0, -5.0, 10.0, 200);
        assert_eq!(plot.polylines.len(), 1);
        assert_eq!(plot.roots.len(), 2, "got {:?}", plot.roots);
        assert!((plot.roots[0][0] - (2.0 - 2.0_f64.sqrt())).abs() < 1e-9);
        assert!((plot.roots[1][0] - (2.0 + 2.0_f64.sqrt())).abs() < 1e-9);
    }

    #[test]
    fn polar_samplers_handle_cardioid_rose_spiral_circle_and_poles() {
        // 1. Circle r = 3: all points have radius 3.
        let p_circle = compile_1d("3", "theta");
        let circle = sample_polar_2d(&p_circle, 0.0, TAU, 256);
        assert_eq!(circle.polylines.len(), 1);
        assert!((circle.x_bounds[0] + 3.0).abs() < 0.05);
        assert!((circle.x_bounds[1] - 3.0).abs() < 0.05);
        for &[x, y] in &circle.polylines[0] {
            assert!((x.hypot(y) - 3.0).abs() < 1e-9);
        }

        // 2. Cardioid r = 1 + cos(theta): x_max = 2 at theta = 0, passes through origin at pi.
        let p_card = compile_1d("1 + cos(theta)", "theta");
        let card = sample_polar_2d(&p_card, 0.0, TAU, 360);
        assert_eq!(card.polylines.len(), 1);
        assert!((card.x_bounds[1] - 2.0).abs() < 1e-6);

        // 3. Four-petal rose r = cos(2*theta): MUST handle negative r faithfully (reaches all 4 axes!).
        let p_rose = compile_1d("cos(2*theta)", "theta");
        let rose = sample_polar_2d(&p_rose, 0.0, TAU, 720);
        assert_eq!(rose.polylines.len(), 1);
        assert!((rose.x_bounds[0] + 1.0).abs() < 0.02);
        assert!((rose.x_bounds[1] - 1.0).abs() < 0.02);
        assert!((rose.y_bounds[0] + 1.0).abs() < 0.02);
        assert!((rose.y_bounds[1] - 1.0).abs() < 0.02);

        // 4. Archimedes spiral r = theta on [0, 2*pi]: max radius = 2*pi.
        let p_spiral = compile_1d("theta", "theta");
        let spiral = sample_polar_2d(&p_spiral, 0.0, TAU, 360);
        assert_eq!(spiral.polylines.len(), 1);
        assert!((spiral.x_bounds[1] - TAU).abs() < 1e-6);

        // 5. Polar asymptote r = 1 / cos(theta) (vertical line x = 1 with poles at ±pi/2):
        //    MUST split cleanly at poles!
        let p_sec = compile_1d("1 / cos(theta)", "theta");
        let sec = sample_polar_2d(&p_sec, 0.0, TAU, 720);
        assert!(sec.polylines.len() >= 2);
        assert!(sec.discontinuity_count >= 2);
    }

    #[test]
    fn eval_batch_1d_matches_scalar_eval_f64() {
        let prog = compile_1d("sin(x) * exp(-x^2 / 10) + abs(x - 1)", "x");
        let xs: Vec<f64> = (-200..=200).map(|k| f64::from(k) * 0.05).collect();
        let mut out = vec![0.0; xs.len()];
        prog.eval_batch_1d(&xs, &mut out);
        for (&x, &y) in xs.iter().zip(out.iter()) {
            assert_eq!(y.to_bits(), prog.eval_f64(&[x]).to_bits());
        }
    }

    #[test]
    fn compile_rejects_unbound_and_undefined_cleanly() {
        let mut syms = SymbolTable::new();
        let mut arena = Arena::default();
        let x = syms.intern("x");

        let p_unbound = parse("x + y", &ParseConfig::default());
        let id_u = lower(
            &p_unbound.ast,
            &mut arena,
            &mut syms,
            &EvalContext::default(),
        )
        .unwrap();
        assert!(matches!(
            Program::compile(&arena, &syms, id_u, &[x]),
            Err(CompileError::UnboundSymbol(name)) if name == "y"
        ));

        let p_undef = parse("undefined", &ParseConfig::default());
        let id_d = lower(&p_undef.ast, &mut arena, &mut syms, &EvalContext::default()).unwrap();
        assert!(matches!(
            Program::compile(&arena, &syms, id_d, &[x]),
            Err(CompileError::UnsupportedConstant("undefined"))
        ));
    }

    #[test]
    fn audit_regressions_pow_odd_rat_gaps_clipping_and_bounds() {
        // #4a: `(-2)^(x/x)`, `x^x`, `(-1)^4000000000`, `x^(x+5)`, `1/x^(-1.5)` MUST satisfy
        // strict point/box enclosure with zero divergence between `eval_f64` and `eval_interval`.
        let tricky = [
            ("(-2)^(x/x)", -2.0, 2.0, 1.0),
            ("x^x", -2.0, 2.0, -1.0),
            ("(-1)^4000000000", -1.0, 1.0, 0.0),
            ("x^(x + 5)", -0.1, 0.1, 0.05),
            ("1 / x^(-1.5)", -0.1, 0.1, 0.05),
        ];
        for (src, lo, hi, x) in tricky {
            let prog = compile_1d(src, "x");
            let y = prog.eval_f64(&[x]);
            let iv_pt = prog.eval_interval(&[Interval64::point(x)]);
            let iv_box = prog.eval_interval(&[Interval64::new(lo, hi)]);
            if y.is_finite() {
                assert!(
                    iv_pt.range.contains(y),
                    "point enclosure failed for `{src}` at x={x}: y={y}, iv={iv_pt:?}"
                );
                assert!(
                    iv_box.range.contains(y),
                    "box enclosure failed for `{src}` on [{lo}, {hi}] at x={x}: y={y}, iv={iv_box:?}"
                );
            }
        }
        // `1 / x^(-1.5)` must NOT report a fake root at `x = 0`!
        let p_inv = compile_1d("1 / x^(-1.5)", "x");
        let s_inv = sample_curve_2d(&p_inv, -1.0, 1.0, -10.0, 10.0, 200);
        assert!(
            s_inv.roots.is_empty(),
            "1/x^(-1.5) must not emit fake root at 0, got {:?}",
            s_inv.roots
        );

        // #4b: Odd-denominator rational powers `x^(2/3)` and `nthroot(5, x)` plot smoothly on x < 0.
        let p_two_thirds = compile_1d("x^(2/3)", "x");
        assert!((p_two_thirds.eval_f64(&[-8.0]) - 4.0).abs() < 1e-12);
        let s_tt = sample_curve_2d(&p_two_thirds, -8.0, 8.0, -2.0, 6.0, 200);
        assert_eq!(s_tt.polylines.len(), 1);
        assert_eq!(s_tt.discontinuity_count, 0);

        let p_root5 = compile_1d("nthroot(5, x)", "x");
        assert!((p_root5.eval_f64(&[-32.0]) + 2.0).abs() < 1e-12);
        let s_r5 = sample_curve_2d(&p_root5, -32.0, 32.0, -4.0, 4.0, 200);
        assert_eq!(s_r5.polylines.len(), 1);
        assert_eq!(s_r5.discontinuity_count, 0);

        // Negative odd-denominator power `x^(-2/3)` flags pole at 0 and splits cleanly.
        let p_neg_odd = compile_1d("x^(-2/3)", "x");
        let s_no = sample_curve_2d(&p_neg_odd, -4.0, 4.0, -2.0, 10.0, 200);
        assert!(s_no.polylines.len() >= 2);
        assert!(s_no.discontinuity_count >= 1);

        // #10: `sqrt(x^2 - 0.0001)` MUST split across `(-0.01, +0.01)` — NEVER bridge the NaN gap!
        let p_gap = compile_1d("sqrt(x^2 - 0.0001)", "x");
        let s_gap = sample_curve_2d(&p_gap, -1.0, 1.0, -1.0, 2.0, 100);
        assert!(
            s_gap.polylines.len() >= 2,
            "expected split across (-0.01, 0.01), got {} segments",
            s_gap.polylines.len()
        );
        assert!(s_gap.discontinuity_count >= 1);
        for seg in &s_gap.polylines {
            for w in seg.windows(2) {
                assert!(
                    !(w[0][0] < -0.01 && w[1][0] > 0.01),
                    "bridged NaN gap from {:?} to {:?}",
                    w[0],
                    w[1]
                );
            }
        }

        // #15a: Smooth off-screen clipping (`y = x^2` on `[-10, 10]`, `y ∈ [-10, 10]`) MUST have
        // `discontinuity_count == 0`!
        let p_sq = compile_1d("x^2", "x");
        let s_sq = sample_curve_2d(&p_sq, -10.0, 10.0, -10.0, 10.0, 200);
        assert_eq!(s_sq.discontinuity_count, 0);

        // #15b: Large smooth polar circle `r = 20000` plots cleanly (cap raised to 1e9).
        let p_big_polar = compile_1d("20000", "theta");
        let s_big = sample_polar_2d(&p_big_polar, 0.0, TAU, 180);
        assert_eq!(s_big.polylines.len(), 1);
        assert_eq!(s_big.discontinuity_count, 0);

        // #15c: Zoomed root dedup at `1e-8` scale preserves distinct roots at `±1e-9`.
        let p_zoom = compile_1d("(x - 1/1000000000) * (x + 1/1000000000)", "x");
        let s_zoom = sample_curve_2d(&p_zoom, -1e-8, 1e-8, -1e-16, 1e-16, 400);
        assert_eq!(
            s_zoom.roots.len(),
            2,
            "zoomed roots must not merge or snap to 0: {:?}",
            s_zoom.roots
        );
        assert!((s_zoom.roots[0][0] + 1e-9).abs() < 1e-12);
        assert!((s_zoom.roots[1][0] - 1e-9).abs() < 1e-12);

        // #15d: Constant line `y = 3` produces non-degenerate bounds (`y_bounds[0] < y_bounds[1]`).
        let p_const = compile_1d("3", "x");
        let s_const = sample_curve_2d(&p_const, -5.0, 5.0, -5.0, 5.0, 64);
        assert!(s_const.y_bounds[0] < 3.0 && s_const.y_bounds[1] > 3.0);

        // Opus 5.5 verification #4: Outward binary exponentiation `pow_pos_int` & interval
        // `pow_odd_rat_checked` strictly enclose exact values at large exponents & extreme scales!
        {
            // (1 + 2^-20)^256 and (1.001)^1000 via high-precision Ball comparison.
            let (iv256, pole256, _) =
                Interval64::point(1.0 + f64::from(1u32) / 1_048_576.0).pow_int_checked(256);
            assert!(!pole256);
            let exact_256 = (1.0_f64 + 1.0 / 1_048_576.0).powi(256);
            assert!(
                iv256.contains(exact_256),
                "pow_int_checked(256) must enclose {exact_256}: got {iv256:?}"
            );
            // Exact rational (1001/1000)^1000 compared against 256-bit Ball:
            let p1000 = mathrix_num::Rational::from_i64_pair(1001, 1000)
                .unwrap()
                .pow_i32(1000)
                .unwrap();
            let exact_1000 =
                mathrix_num::Ball::from_rational(&p1000, mathrix_num::Precision::clamped(128))
                    .to_decimal(17)
                    .unwrap()
                    .to_canonical_string()
                    .parse::<f64>()
                    .unwrap();
            let (iv1000, _, _) =
                Interval64::new(1.001_f64.next_down(), 1.001_f64.next_up()).pow_int_checked(1000);
            assert!(
                iv1000.contains(exact_1000),
                "pow_int_checked(1000) must enclose exact (1.001)^1000={exact_1000}: got {iv1000:?}"
            );

            // Extreme odd-denominator rational powers:
            // (1e300)^(2/3) = 1e200, (1e-300)^(2/3) = 1e-200, (1e-300)^(4/5) = 1e-240, (-1e300)^(1/3) = -1e100.
            let (iv_hi, _, _) = Interval64::point(1.0e300).pow_odd_rat_checked(2, 3);
            assert!(
                iv_hi.contains(1.0e200),
                "1e300^(2/3) must enclose exact 1e200: got {iv_hi:?}"
            );
            let (iv_lo, _, _) = Interval64::point(1.0e-300).pow_odd_rat_checked(2, 3);
            assert!(
                iv_lo.contains(1.0e-200),
                "1e-300^(2/3) must enclose exact 1e-200: got {iv_lo:?}"
            );
            let (iv_45, _, _) = Interval64::point(1.0e-300).pow_odd_rat_checked(4, 5);
            assert!(
                iv_45.contains(1.0e-240),
                "1e-300^(4/5) must enclose exact 1e-240: got {iv_45:?}"
            );
            let (iv_neg, _, _) = Interval64::point(-1.0e300).pow_odd_rat_checked(1, 3);
            assert!(
                iv_neg.contains(-1.0e100),
                "(-1e300)^(1/3) must enclose exact -1e100: got {iv_neg:?}"
            );
        }
    }

    #[derive(Clone, Debug)]
    enum GenVmExpr {
        Const(i8),
        Var,
        Add(Box<GenVmExpr>, Box<GenVmExpr>),
        Sub(Box<GenVmExpr>, Box<GenVmExpr>),
        Mul(Box<GenVmExpr>, Box<GenVmExpr>),
        Div(Box<GenVmExpr>, Box<GenVmExpr>),
        Sin(Box<GenVmExpr>),
        Cos(Box<GenVmExpr>),
        Tan(Box<GenVmExpr>),
        Exp(Box<GenVmExpr>),
        Abs(Box<GenVmExpr>),
        Sqrt(Box<GenVmExpr>),
        Cbrt(Box<GenVmExpr>),
        Ln(Box<GenVmExpr>),
        Log10(Box<GenVmExpr>),
        LogBase(Box<GenVmExpr>, Box<GenVmExpr>),
        PowInt(Box<GenVmExpr>, i8),
        PowOddRat(Box<GenVmExpr>, i8, u8),
        Pow(Box<GenVmExpr>, Box<GenVmExpr>),
    }

    impl GenVmExpr {
        fn to_code(&self) -> String {
            match self {
                Self::Const(c) => format!("({c})"),
                Self::Var => "x".to_owned(),
                Self::Add(a, b) => format!("({} + {})", a.to_code(), b.to_code()),
                Self::Sub(a, b) => format!("({} - {})", a.to_code(), b.to_code()),
                Self::Mul(a, b) => format!("({} * {})", a.to_code(), b.to_code()),
                Self::Div(a, b) => format!("({} / {})", a.to_code(), b.to_code()),
                Self::Sin(a) => format!("sin({})", a.to_code()),
                Self::Cos(a) => format!("cos({})", a.to_code()),
                Self::Tan(a) => format!("tan({})", a.to_code()),
                Self::Exp(a) => format!("exp(({}) / 10)", a.to_code()),
                Self::Abs(a) => format!("abs({})", a.to_code()),
                Self::Sqrt(a) => format!("sqrt({})", a.to_code()),
                Self::Cbrt(a) => format!("cbrt({})", a.to_code()),
                Self::Ln(a) => format!("ln({})", a.to_code()),
                Self::Log10(a) => format!("log({})", a.to_code()),
                Self::LogBase(b, a) => format!("log(abs({}) + 2, {})", b.to_code(), a.to_code()),
                Self::PowInt(a, k) => format!("({})^({k})", a.to_code()),
                Self::PowOddRat(a, p, q) => format!("({})^({p}/{q})", a.to_code()),
                Self::Pow(a, b) => format!("({})^(({}) / 4)", a.to_code(), b.to_code()),
            }
        }
    }

    fn arb_vm_expr() -> impl Strategy<Value = GenVmExpr> {
        let leaf = prop_oneof![(-5i8..=5).prop_map(GenVmExpr::Const), Just(GenVmExpr::Var)];
        leaf.prop_recursive(3, 18, 2, |inner| {
            prop_oneof![
                (inner.clone(), inner.clone())
                    .prop_map(|(a, b)| GenVmExpr::Add(Box::new(a), Box::new(b))),
                (inner.clone(), inner.clone())
                    .prop_map(|(a, b)| GenVmExpr::Sub(Box::new(a), Box::new(b))),
                (inner.clone(), inner.clone())
                    .prop_map(|(a, b)| GenVmExpr::Mul(Box::new(a), Box::new(b))),
                (inner.clone(), inner.clone())
                    .prop_map(|(a, b)| GenVmExpr::Div(Box::new(a), Box::new(b))),
                inner.clone().prop_map(|a| GenVmExpr::Sin(Box::new(a))),
                inner.clone().prop_map(|a| GenVmExpr::Cos(Box::new(a))),
                inner.clone().prop_map(|a| GenVmExpr::Tan(Box::new(a))),
                inner.clone().prop_map(|a| GenVmExpr::Exp(Box::new(a))),
                inner.clone().prop_map(|a| GenVmExpr::Abs(Box::new(a))),
                inner.clone().prop_map(|a| GenVmExpr::Sqrt(Box::new(a))),
                inner.clone().prop_map(|a| GenVmExpr::Cbrt(Box::new(a))),
                inner.clone().prop_map(|a| GenVmExpr::Ln(Box::new(a))),
                inner.clone().prop_map(|a| GenVmExpr::Log10(Box::new(a))),
                (inner.clone(), inner.clone())
                    .prop_map(|(b, a)| GenVmExpr::LogBase(Box::new(b), Box::new(a))),
                (inner.clone(), -4i8..=4).prop_map(|(a, k)| GenVmExpr::PowInt(Box::new(a), k)),
                (
                    inner.clone(),
                    prop_oneof![Just(-2i8), Just(-1), Just(1), Just(2), Just(4)],
                    prop_oneof![Just(3u8), Just(5u8)],
                )
                    .prop_map(|(a, p, q)| GenVmExpr::PowOddRat(Box::new(a), p, q)),
                (inner.clone(), inner).prop_map(|(a, b)| GenVmExpr::Pow(Box::new(a), Box::new(b))),
            ]
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2048))]

        /// Fundamental enclosure property (2,048 randomized cases across ALL VM opcodes including
        /// `Pow`, `PowInt(-4..=4)`, `PowOddRat`, `Cbrt`, `Log10`, `LogBase`):
        /// whenever `eval_f64(x)` is finite, it MUST lie inside `eval_interval([lo, hi]).range`!
        #[test]
        fn prop_interval_encloses_point_evaluation(
            expr in arb_vm_expr(),
            a in -8.0f64..=8.0,
            width in 0.0f64..=3.0,
            frac in 0.0f64..=1.0,
        ) {
            let code = expr.to_code();
            let prog = compile_1d(&code, "x");
            let lo = a;
            let hi = a + width;
            let x = lo + frac * (hi - lo);

            let y = prog.eval_f64(&[x]);
            let iv_box = prog.eval_interval(&[Interval64::new(lo, hi)]);
            let iv_pt = prog.eval_interval(&[Interval64::point(x)]);

            if y.is_finite() {
                prop_assert!(
                    iv_pt.range.contains(y),
                    "point enclosure failed for `{code}` at x={x}: y={y}, iv={:?}",
                    iv_pt
                );
                prop_assert!(
                    iv_box.range.contains(y),
                    "box enclosure failed for `{code}` on [{lo}, {hi}] at x={x}: y={y}, iv={:?}",
                    iv_box
                );
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        /// 512 randomized Cartesian & Polar sampler invariant cases: every emitted point is finite,
        /// every segment has `>= 2` vertices, bounds are finite and non-degenerate, and every root
        /// lies within `[x_min, x_max]` with `y == 0.0`.
        #[test]
        fn prop_sampler_invariants_cartesian_and_polar(
            expr in arb_vm_expr(),
            x_min in -6.0f64..=2.0,
            x_span in 0.5f64..=10.0,
        ) {
            let code = expr.to_code();
            let prog = compile_1d(&code, "x");
            let x_max = x_min + x_span;

            let cart = sample_curve_2d(&prog, x_min, x_max, -10.0, 10.0, 96);
            prop_assert!(cart.x_bounds[0].is_finite() && cart.x_bounds[1].is_finite());
            prop_assert!(cart.y_bounds[0].is_finite() && cart.y_bounds[1].is_finite());
            prop_assert!(cart.x_bounds[0] < cart.x_bounds[1]);
            prop_assert!(cart.y_bounds[0] < cart.y_bounds[1]);
            for seg in &cart.polylines {
                prop_assert!(seg.len() >= 2);
                for &[px, py] in seg {
                    prop_assert!(px.is_finite() && py.is_finite());
                }
            }
            for &[rx, ry] in &cart.roots {
                prop_assert!(rx.is_finite());
                prop_assert_eq!(ry.to_bits(), 0.0_f64.to_bits());
                prop_assert!(rx >= x_min - 1e-12 && rx <= x_max + 1e-12);
            }

            let polar = sample_polar_2d(&prog, 0.0, TAU, 96);
            prop_assert!(polar.x_bounds[0].is_finite() && polar.x_bounds[1].is_finite());
            prop_assert!(polar.y_bounds[0].is_finite() && polar.y_bounds[1].is_finite());
            prop_assert!(polar.x_bounds[0] < polar.x_bounds[1]);
            prop_assert!(polar.y_bounds[0] < polar.y_bounds[1]);
            for seg in &polar.polylines {
                prop_assert!(seg.len() >= 2);
                for &[px, py] in seg {
                    prop_assert!(px.is_finite() && py.is_finite());
                }
            }
        }
    }
}
