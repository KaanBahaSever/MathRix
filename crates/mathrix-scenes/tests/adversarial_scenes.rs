use mathrix_ir::{
    Arena, Budget, CancelToken, DisplayOptions, EvalContext, SymbolTable, lower, to_display,
};
use mathrix_num::Rational;
use mathrix_rules::RewriteCtx;
use mathrix_scenes::{conic_classify, eval_scene_calls};
use mathrix_steps::NoopSink;
use mathrix_syntax::{ParseConfig, parse, print_code};

fn eval_scene_str(src: &str) -> String {
    let parsed = parse(src, &ParseConfig::default());
    assert!(!parsed.ast.has_errors(), "parse error on `{src}`");
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let eval_ctx = EvalContext::default();
    let id = lower(&parsed.ast, &mut arena, &mut syms, &eval_ctx).unwrap();
    let budget = Budget::default();
    let cancel = CancelToken::new();
    let mut sink = NoopSink;
    let mut rctx = RewriteCtx::new(&mut arena, &syms, &eval_ctx, &budget, &cancel, &mut sink);
    let out = eval_scene_calls(&mut rctx, id).expect("scene eval failed");
    let disp = to_display(&arena, &syms, out, &DisplayOptions::default());
    print_code(&disp)
}

#[test]
fn adv_conic_imaginary_circle_and_imaginary_ellipse() {
    let r = |n: i64| Rational::from_i64_pair(n, 1).unwrap();
    // x^2 + y^2 + 1 = 0 -> no real locus -> imaginary_circle
    let c1 = conic_classify(&r(1), &r(0), &r(1), &r(0), &r(0), &r(1));
    assert_eq!(c1.kind, "imaginary_circle");

    // 2*x^2 + 3*y^2 + 5 = 0 -> no real locus -> imaginary_ellipse
    let c2 = conic_classify(&r(2), &r(0), &r(3), &r(0), &r(0), &r(5));
    assert_eq!(c2.kind, "imaginary_ellipse");

    // -2*x^2 - 3*y^2 - 5 = 0 (negated equation) -> also imaginary_ellipse!
    let c3 = conic_classify(&r(-2), &r(0), &r(-3), &r(0), &r(0), &r(-5));
    assert_eq!(c3.kind, "imaginary_ellipse");
}

#[test]
fn adv_residue_cot_and_tan_second_order_poles_are_zero() {
    // cot(z)/z = 1/z^2 - 1/3 - ... has residue 0 at z = 0!
    assert_eq!(eval_scene_str("residue(cot(z)/z, z, 0)"), "0");
    // tan(z)/(z - pi/2) = -1/(z - pi/2)^2 + ... has residue 0 at z = pi/2!
    assert_eq!(eval_scene_str("residue(tan(z)/(z - pi/2), z, pi/2)"), "0");
}

#[test]
fn adv_residue_higher_order_pole_matches_laurent_series() {
    // exp(z)/z^3 = 1/z^3 + 1/z^2 + (1/2)/z + ... => Res = 1/2
    assert_eq!(eval_scene_str("residue(exp(z)/z^3, z, 0)"), "1/2");
    // 1/((z - 1)*(z - 2)) at z = 1 => -1
    assert_eq!(eval_scene_str("residue(1/((z - 1)*(z - 2)), z, 1)"), "-1");
}

#[test]
fn adv_straight_line_frenet_has_zero_curvature_and_undefined_n_b_tau() {
    let out = eval_scene_str("frenet([t, 2*t, 3*t], t)");
    assert!(
        out.starts_with("list(0, undefined,"),
        "straight line Frenet must have kappa=0 and tau=undefined, got: {out}"
    );
    assert!(
        out.contains("undefined"),
        "straight line normal/binormal must be undefined, got: {out}"
    );
}

#[test]
fn adv_degenerate_and_parabola_conics_never_panic() {
    let r = |n: i64| Rational::from_i64_pair(n, 1).unwrap();
    // x^2 - y^2 = 0 -> degenerate intersecting lines
    let deg = conic_classify(&r(1), &r(0), &r(-1), &r(0), &r(0), &r(0));
    assert!(deg.kind.contains("degenerate"));
    // y^2 - 4*x = 0 -> parabola (center None)
    let para = conic_classify(&r(0), &r(0), &r(1), &r(-4), &r(0), &r(0));
    assert_eq!(para.kind, "parabola");
    assert!(para.center.is_none());
}
