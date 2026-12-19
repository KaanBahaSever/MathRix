//! Differential & analytic geometry (`frenet`, `surface_curvature`, `conic_classify`,
//! `isometry_2d`) and complex residue calculus (`residue`).

use mathrix_calculus::{LimitDir, diff, diff_nth, limit};
use mathrix_ir::{Arena, BuiltinFn, Constant, ExprId, Func, Node, SymbolId, SymbolTable};
use mathrix_num::{Integer, Rational};
use mathrix_rules::RewriteCtx;
use mathrix_simplify::{SimplifyGoal, simplify, substitute_symbols};
use rustc_hash::FxHashMap;

use crate::SceneError;

/// Exact symbolic Frenet–Serret frame, curvature `κ(t)`, and torsion `τ(t)`.
#[derive(Clone, Debug)]
pub struct FrenetResult {
    pub tangent: [ExprId; 3],
    pub normal: [ExprId; 3],
    pub binormal: [ExprId; 3],
    pub curvature: ExprId,
    pub torsion: ExprId,
}

/// Exact symbolic First/Second Fundamental Forms and Gaussian (`K`) / Mean (`H`) curvatures.
#[derive(Clone, Debug)]
pub struct SurfaceCurvatureResult {
    pub e_form: ExprId,
    pub f_form: ExprId,
    pub g_form: ExprId,
    pub l_form: ExprId,
    pub m_form: ExprId,
    pub n_form: ExprId,
    pub gaussian_k: ExprId,
    pub mean_h: ExprId,
}

/// Exact rational classification of a general conic `A x² + B x y + C y² + D x + E y + F = 0`.
#[derive(Clone, Debug, PartialEq)]
pub struct ConicClassification {
    pub kind: &'static str,
    pub discriminant: Rational,
    pub det_3x3: Rational,
    pub center: Option<(Rational, Rational)>,
    pub eccentricity: Option<f64>,
}

fn simp(ctx: &mut RewriteCtx<'_>, id: ExprId) -> Result<ExprId, SceneError> {
    let s = simplify(ctx, id, SimplifyGoal::Auto)
        .map_err(|_| SceneError::Domain("simplification interrupted".to_owned()))?;
    simplify_pythagorean(ctx, s)
}

/// Simplifies `a*sin(u)^2 + a*cos(u)^2 -> a` inside sums (essential for helix/circle Frenet &
/// sphere/torus surface curvature!).
fn simplify_pythagorean(ctx: &mut RewriteCtx<'_>, expr: ExprId) -> Result<ExprId, SceneError> {
    match ctx.arena.get(expr).clone() {
        Node::Add(terms) => {
            let mut simplified: Vec<ExprId> = Vec::with_capacity(terms.len());
            for t in terms.iter().copied() {
                simplified.push(simplify_pythagorean(ctx, t)?);
            }
            let mut used = vec![false; simplified.len()];
            let mut out = Vec::with_capacity(simplified.len());
            for i in 0..simplified.len() {
                if used[i] {
                    continue;
                }
                if let Some((coeff_i, is_sin_i, arg_i)) = extract_trig_sq(ctx.arena, simplified[i])
                {
                    let mut matched = None;
                    for j in (i + 1)..simplified.len() {
                        if used[j] {
                            continue;
                        }
                        if let Some((coeff_j, is_sin_j, arg_j)) =
                            extract_trig_sq(ctx.arena, simplified[j])
                            && is_sin_i != is_sin_j
                            && arg_i == arg_j
                            && coeff_i == coeff_j
                        {
                            matched = Some(j);
                            break;
                        }
                    }
                    if let Some(j) = matched {
                        used[i] = true;
                        used[j] = true;
                        out.push(coeff_i);
                        continue;
                    }
                }
                out.push(simplified[i]);
            }
            let sum = ctx
                .arena
                .add(out)
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            simplify(ctx, sum, SimplifyGoal::Auto)
                .map_err(|_| SceneError::Domain("simplification interrupted".to_owned()))
        }
        Node::Mul(factors) => {
            let mut out = Vec::with_capacity(factors.len());
            for f in factors.iter().copied() {
                out.push(simplify_pythagorean(ctx, f)?);
            }
            let p = ctx
                .arena
                .mul(out)
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            simplify(ctx, p, SimplifyGoal::Auto)
                .map_err(|_| SceneError::Domain("simplification interrupted".to_owned()))
        }
        Node::Pow(b, e) => {
            let b2 = simplify_pythagorean(ctx, b)?;
            let e2 = simplify_pythagorean(ctx, e)?;
            let p = ctx
                .arena
                .pow(b2, e2)
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            simplify(ctx, p, SimplifyGoal::Auto)
                .map_err(|_| SceneError::Domain("simplification interrupted".to_owned()))
        }
        _ => Ok(expr),
    }
}

/// Extracts `(coeff_expr, is_sin, trig_arg)` if `expr` is `c * sin(u)^2` or `c * cos(u)^2`.
fn extract_trig_sq(arena: &mut Arena, expr: ExprId) -> Option<(ExprId, bool, ExprId)> {
    let check_pow = |arena: &Arena, id: ExprId| -> Option<(bool, ExprId)> {
        if let Node::Pow(base, exp) = arena.get(id)
            && matches!(arena.get(*exp), Node::Integer(n) if *n == 2i64)
            && let Node::Apply(Func::Builtin(bf), args) = arena.get(*base)
            && args.len() == 1
        {
            return match bf {
                BuiltinFn::Sin => Some((true, args[0])),
                BuiltinFn::Cos => Some((false, args[0])),
                _ => None,
            };
        }
        None
    };

    if let Some((is_sin, arg)) = check_pow(arena, expr) {
        let one = arena.int(1i64).ok()?;
        return Some((one, is_sin, arg));
    }
    if let Node::Mul(factors) = arena.get(expr).clone() {
        for (idx, &f) in factors.iter().enumerate() {
            if let Some((is_sin, arg)) = check_pow(arena, f) {
                let rest: Vec<ExprId> = factors
                    .iter()
                    .enumerate()
                    .filter_map(|(k, &v)| if k == idx { None } else { Some(v) })
                    .collect();
                let coeff = arena.mul(rest).ok()?;
                return Some((coeff, is_sin, arg));
            }
        }
    }
    None
}

fn vec_dot(ctx: &mut RewriteCtx<'_>, u: [ExprId; 3], v: [ExprId; 3]) -> Result<ExprId, SceneError> {
    let mut terms = Vec::with_capacity(3);
    for i in 0..3 {
        let p = ctx
            .arena
            .mul(vec![u[i], v[i]])
            .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
        terms.push(p);
    }
    let s = ctx
        .arena
        .add(terms)
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    simp(ctx, s)
}

fn vec_cross(
    ctx: &mut RewriteCtx<'_>,
    u: [ExprId; 3],
    v: [ExprId; 3],
) -> Result<[ExprId; 3], SceneError> {
    let neg1 = ctx
        .arena
        .int(-1i64)
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let mut sub_prod = |a: ExprId, b: ExprId, c: ExprId, d: ExprId| -> Result<ExprId, SceneError> {
        let ab = ctx
            .arena
            .mul(vec![a, b])
            .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
        let neg_cd = ctx
            .arena
            .mul(vec![neg1, c, d])
            .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
        let s = ctx
            .arena
            .add(vec![ab, neg_cd])
            .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
        simp(ctx, s)
    };
    Ok([
        sub_prod(u[1], v[2], u[2], v[1])?,
        sub_prod(u[2], v[0], u[0], v[2])?,
        sub_prod(u[0], v[1], u[1], v[0])?,
    ])
}

fn vec_norm_sq(ctx: &mut RewriteCtx<'_>, u: [ExprId; 3]) -> Result<ExprId, SceneError> {
    vec_dot(ctx, u, u)
}

fn expr_sqrt(ctx: &mut RewriteCtx<'_>, x: ExprId) -> Result<ExprId, SceneError> {
    let half = ctx
        .arena
        .rat(Rational::from_i64_pair(1, 2).unwrap())
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let p = ctx
        .arena
        .pow(x, half)
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    simp(ctx, p)
}

fn expr_div(ctx: &mut RewriteCtx<'_>, num: ExprId, den: ExprId) -> Result<ExprId, SceneError> {
    let neg1 = ctx
        .arena
        .int(-1i64)
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let inv = ctx
        .arena
        .pow(den, neg1)
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let q = ctx
        .arena
        .mul(vec![num, inv])
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    simp(ctx, q)
}

fn vec_scale_div(
    ctx: &mut RewriteCtx<'_>,
    v: [ExprId; 3],
    denom: ExprId,
) -> Result<[ExprId; 3], SceneError> {
    Ok([
        expr_div(ctx, v[0], denom)?,
        expr_div(ctx, v[1], denom)?,
        expr_div(ctx, v[2], denom)?,
    ])
}

/// Computes the exact symbolic Frenet–Serret frame `(T, N, B)`, curvature `κ(t)`, and torsion
/// `τ(t)` for a 3D parametric space curve `r(t) = [x(t), y(t), z(t)]`.
pub fn compute_frenet(
    ctx: &mut RewriteCtx<'_>,
    r: [ExprId; 3],
    var: SymbolId,
) -> Result<FrenetResult, SceneError> {
    let mut r1 = [r[0]; 3];
    let mut r2 = [r[0]; 3];
    let mut r3 = [r[0]; 3];
    for i in 0..3 {
        let d1 = diff(ctx, r[i], var)
            .map_err(|e| SceneError::Domain(format!("failed r' differentiation: {e:?}")))?;
        r1[i] = simp(ctx, d1)?;
        let d2 = diff(ctx, r1[i], var)
            .map_err(|e| SceneError::Domain(format!("failed r'' differentiation: {e:?}")))?;
        r2[i] = simp(ctx, d2)?;
        let d3 = diff(ctx, r2[i], var)
            .map_err(|e| SceneError::Domain(format!("failed r''' differentiation: {e:?}")))?;
        r3[i] = simp(ctx, d3)?;
    }

    let speed_sq = vec_norm_sq(ctx, r1)?;
    if matches!(ctx.arena.get(speed_sq), Node::Integer(n) if n.is_zero()) {
        return Err(SceneError::Domain(
            "curve velocity r'(t) is identically zero".to_owned(),
        ));
    }
    let speed = expr_sqrt(ctx, speed_sq)?;
    let tangent = vec_scale_div(ctx, r1, speed)?;

    let cross12 = vec_cross(ctx, r1, r2)?;
    let cross_sq = vec_norm_sq(ctx, cross12)?;
    let cross_norm = expr_sqrt(ctx, cross_sq)?;

    let three_halves = ctx
        .arena
        .rat(Rational::from_i64_pair(3, 2).unwrap())
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let speed_cubed_raw = ctx
        .arena
        .pow(speed_sq, three_halves)
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let speed_cubed = simp(ctx, speed_cubed_raw)?;
    let curvature = expr_div(ctx, cross_norm, speed_cubed)?;

    let undef = ctx
        .arena
        .constant(Constant::Undefined)
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let (binormal, normal, torsion) = if matches!(ctx.arena.get(cross_sq), Node::Integer(n) if n.is_zero())
    {
        // Straight line (`κ = 0`): principal normal N, binormal B, and torsion τ are geometrically undefined.
        ([undef, undef, undef], [undef, undef, undef], undef)
    } else {
        let b_vec = vec_scale_div(ctx, cross12, cross_norm)?;
        let n_vec = vec_cross(ctx, b_vec, tangent)?;
        let triple = vec_dot(ctx, cross12, r3)?;
        let tau = expr_div(ctx, triple, cross_sq)?;
        (b_vec, n_vec, tau)
    };

    Ok(FrenetResult {
        tangent,
        normal,
        binormal,
        curvature,
        torsion,
    })
}

/// Computes the exact symbolic First Fundamental Form `(E, F, G)`, Second Fundamental Form
/// `(L, M, N)`, Gaussian curvature `K`, and Mean curvature `H` for a parametric surface
/// `r(u, v) = [x(u, v), y(u, v), z(u, v)]`.
pub fn compute_surface_curvature(
    ctx: &mut RewriteCtx<'_>,
    r: [ExprId; 3],
    u: SymbolId,
    v: SymbolId,
) -> Result<SurfaceCurvatureResult, SceneError> {
    let mut ru = [r[0]; 3];
    let mut rv = [r[0]; 3];
    let mut ruu = [r[0]; 3];
    let mut ruv = [r[0]; 3];
    let mut rvv = [r[0]; 3];

    for i in 0..3 {
        let du = diff(ctx, r[i], u).map_err(|_| SceneError::Domain("failed ∂r/∂u".to_owned()))?;
        ru[i] = simp(ctx, du)?;
        let dv = diff(ctx, r[i], v).map_err(|_| SceneError::Domain("failed ∂r/∂v".to_owned()))?;
        rv[i] = simp(ctx, dv)?;
        let duu =
            diff(ctx, ru[i], u).map_err(|_| SceneError::Domain("failed ∂²r/∂u²".to_owned()))?;
        ruu[i] = simp(ctx, duu)?;
        let duv =
            diff(ctx, ru[i], v).map_err(|_| SceneError::Domain("failed ∂²r/∂u∂v".to_owned()))?;
        ruv[i] = simp(ctx, duv)?;
        let dvv =
            diff(ctx, rv[i], v).map_err(|_| SceneError::Domain("failed ∂²r/∂v²".to_owned()))?;
        rvv[i] = simp(ctx, dvv)?;
    }

    let e_form = vec_dot(ctx, ru, ru)?;
    let f_form = vec_dot(ctx, ru, rv)?;
    let g_form = vec_dot(ctx, rv, rv)?;

    let normal_raw = vec_cross(ctx, ru, rv)?;
    let normal_sq = vec_norm_sq(ctx, normal_raw)?;
    if matches!(ctx.arena.get(normal_sq), Node::Integer(n) if n.is_zero()) {
        return Err(SceneError::Domain(
            "surface parametrization is degenerate (r_u × r_v = 0)".to_owned(),
        ));
    }
    let normal_len = expr_sqrt(ctx, normal_sq)?;
    let unit_n = vec_scale_div(ctx, normal_raw, normal_len)?;

    let l_form = vec_dot(ctx, ruu, unit_n)?;
    let m_form = vec_dot(ctx, ruv, unit_n)?;
    let n_form = vec_dot(ctx, rvv, unit_n)?;

    let neg1 = ctx
        .arena
        .int(-1i64)
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let two = ctx
        .arena
        .int(2i64)
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let neg2 = ctx
        .arena
        .int(-2i64)
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;

    let eg = ctx
        .arena
        .mul(vec![e_form, g_form])
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let f2 = ctx
        .arena
        .mul(vec![neg1, f_form, f_form])
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let denom_raw = ctx
        .arena
        .add(vec![eg, f2])
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let denom_exp = simplify(ctx, denom_raw, SimplifyGoal::Expand)
        .map_err(|_| SceneError::Domain("simplification interrupted".to_owned()))?;
    let denom_i = simp(ctx, denom_exp)?;

    let ln = ctx
        .arena
        .mul(vec![l_form, n_form])
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let m2 = ctx
        .arena
        .mul(vec![neg1, m_form, m_form])
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let num_k_raw = ctx
        .arena
        .add(vec![ln, m2])
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let num_k = simp(ctx, num_k_raw)?;
    let gaussian_k = expr_div(ctx, num_k, denom_i)?;

    let en = ctx
        .arena
        .mul(vec![e_form, n_form])
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let neg_2fm = ctx
        .arena
        .mul(vec![neg2, f_form, m_form])
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let gl = ctx
        .arena
        .mul(vec![g_form, l_form])
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let num_h_raw = ctx
        .arena
        .add(vec![en, neg_2fm, gl])
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let num_h = simp(ctx, num_h_raw)?;
    let two_denom_raw = ctx
        .arena
        .mul(vec![two, denom_i])
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let two_denom_i = simp(ctx, two_denom_raw)?;
    let mean_h = expr_div(ctx, num_h, two_denom_i)?;

    Ok(SurfaceCurvatureResult {
        e_form,
        f_form,
        g_form,
        l_form,
        m_form,
        n_form,
        gaussian_k,
        mean_h,
    })
}

/// Classifies the general conic `A x² + B x y + C y² + D x + E y + F = 0` in exact rational
/// arithmetic `ℚ`.
pub fn conic_classify(
    a: &Rational,
    b: &Rational,
    c: &Rational,
    d: &Rational,
    e: &Rational,
    f: &Rational,
) -> ConicClassification {
    let four = Rational::from_integer(Integer::from(4u32));
    let two = Rational::from_integer(Integer::from(2u32));
    let disc = b.clone() * b.clone() - four * a.clone() * c.clone();

    // 3x3 homogeneous matrix M = [[A, B/2, D/2], [B/2, C, E/2], [D/2, E/2, F]]
    let b2 = b.checked_div(&two).unwrap();
    let d2 = d.checked_div(&two).unwrap();
    let e2 = e.checked_div(&two).unwrap();
    let det = a.clone() * (c.clone() * f.clone() - e2.clone() * e2.clone())
        - b2.clone() * (b2.clone() * f.clone() - d2.clone() * e2.clone())
        + d2.clone() * (b2 * e2 - c.clone() * d2);

    let center = if disc.is_zero() {
        None
    } else {
        // Solve 2Ax + By + D = 0, Bx + 2Cy + E = 0 => det = 4AC - B^2 = -disc
        let neg_disc = -disc.clone();
        let h_num = b.clone() * e.clone() - two.clone() * c.clone() * d.clone();
        let k_num = b.clone() * d.clone() - two * a.clone() * e.clone();
        let h = h_num
            .checked_div(&neg_disc)
            .unwrap_or_else(|_| Rational::zero());
        let k = k_num
            .checked_div(&neg_disc)
            .unwrap_or_else(|_| Rational::zero());
        Some((h, k))
    };

    if det.is_zero() {
        return ConicClassification {
            kind: "degenerate",
            discriminant: disc,
            det_3x3: det,
            center,
            eccentricity: None,
        };
    }

    let kind = if disc.is_zero() {
        "parabola"
    } else if disc.is_positive() {
        "hyperbola"
    } else {
        // When `disc < 0` and `det != 0`, the conic is empty over `ℝ²` iff `(A + C) * det > 0`
        // (e.g. `x^2 + y^2 + 1 = 0` has `A+C=2, det=1 -> +2 > 0`).
        let real_sign = (a.clone() + c.clone()) * det.clone();
        if real_sign.is_positive() {
            if b.is_zero() && a == c {
                "imaginary_circle"
            } else {
                "imaginary_ellipse"
            }
        } else if b.is_zero() && a == c {
            "circle"
        } else {
            "ellipse"
        }
    };

    let eccentricity = if matches!(kind, "imaginary_circle" | "imaginary_ellipse") {
        None
    } else if kind == "parabola" {
        Some(1.0)
    } else if kind == "circle" {
        Some(0.0)
    } else {
        let af = a.to_f64_lossy();
        let bf = b.to_f64_lossy();
        let cf = c.to_f64_lossy();
        let det_f = det.to_f64_lossy();
        let eta = if det_f > 0.0 { -1.0 } else { 1.0 };
        let r = ((af - cf).hypot(bf)).abs();
        let num = 2.0 * r;
        let den = eta * (af + cf) + r;
        if den.abs() > 1e-14 && (num / den) >= 0.0 {
            Some((num / den).sqrt())
        } else {
            None
        }
    };

    ConicClassification {
        kind,
        discriminant: disc,
        det_3x3: det,
        center,
        eccentricity,
    }
}

/// Applies an exact 2D Euclidean isometry (`"translate"`, `"rotate"`, `"reflect"`) to `(x, y)`.
pub fn apply_isometry_2d(
    ctx: &mut RewriteCtx<'_>,
    kind: &str,
    params: &[ExprId],
    px: ExprId,
    py: ExprId,
) -> Result<(ExprId, ExprId), SceneError> {
    let neg1 = ctx
        .arena
        .int(-1i64)
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    match kind.to_ascii_lowercase().as_str() {
        "translate" | "translation" => {
            if params.len() != 2 {
                return Err(SceneError::Domain(
                    "translate isometry expects [dx, dy]".to_owned(),
                ));
            }
            let x2_raw = ctx
                .arena
                .add(vec![px, params[0]])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let y2_raw = ctx
                .arena
                .add(vec![py, params[1]])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let x2 = simp(ctx, x2_raw)?;
            let y2 = simp(ctx, y2_raw)?;
            Ok((x2, y2))
        }
        "rotate" | "rotation" => {
            if params.len() != 1 {
                return Err(SceneError::Domain(
                    "rotate isometry expects [theta]".to_owned(),
                ));
            }
            let theta = params[0];
            let cos_t = ctx
                .arena
                .apply_builtin(BuiltinFn::Cos, vec![theta])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let sin_t = ctx
                .arena
                .apply_builtin(BuiltinFn::Sin, vec![theta])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let x_cos = ctx
                .arena
                .mul(vec![px, cos_t])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let neg_y_sin = ctx
                .arena
                .mul(vec![neg1, py, sin_t])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let x_sin = ctx
                .arena
                .mul(vec![px, sin_t])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let y_cos = ctx
                .arena
                .mul(vec![py, cos_t])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let x2_raw = ctx
                .arena
                .add(vec![x_cos, neg_y_sin])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let y2_raw = ctx
                .arena
                .add(vec![x_sin, y_cos])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let x2 = simp(ctx, x2_raw)?;
            let y2 = simp(ctx, y2_raw)?;
            Ok((x2, y2))
        }
        "reflect" | "reflection" => {
            if params.len() != 1 {
                return Err(SceneError::Domain(
                    "reflect isometry expects [theta] (angle of reflection line through origin)"
                        .to_owned(),
                ));
            }
            let two = ctx
                .arena
                .int(2i64)
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let two_t_raw = ctx
                .arena
                .mul(vec![two, params[0]])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let two_t = simp(ctx, two_t_raw)?;
            let cos_2t = ctx
                .arena
                .apply_builtin(BuiltinFn::Cos, vec![two_t])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let sin_2t = ctx
                .arena
                .apply_builtin(BuiltinFn::Sin, vec![two_t])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let x_cos = ctx
                .arena
                .mul(vec![px, cos_2t])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let y_sin = ctx
                .arena
                .mul(vec![py, sin_2t])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let x_sin = ctx
                .arena
                .mul(vec![px, sin_2t])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let neg_y_cos = ctx
                .arena
                .mul(vec![neg1, py, cos_2t])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let x2_raw = ctx
                .arena
                .add(vec![x_cos, y_sin])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let y2_raw = ctx
                .arena
                .add(vec![x_sin, neg_y_cos])
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
            let x2 = simp(ctx, x2_raw)?;
            let y2 = simp(ctx, y2_raw)?;
            Ok((x2, y2))
        }
        other => Err(SceneError::Domain(format!(
            "unknown 2D isometry `{other}` (use \"translate\", \"rotate\", or \"reflect\")"
        ))),
    }
}

/// Computes the exact complex residue `Res(f, z0)` at an isolated pole `z0` (up to pole order 6)
/// using exact algebraic pole factoring, L'Hôpital / derivative limit formula
/// `Res(f, z0) = 1/(m-1)! * lim_{z -> z0} d^{m-1}/dz^{m-1} [ (z - z0)^m f(z) ]`.
pub fn compute_residue(
    ctx: &mut RewriteCtx<'_>,
    expr: ExprId,
    var: SymbolId,
    z0: ExprId,
) -> Result<ExprId, SceneError> {
    // Rewrite `tan(u) -> sin(u)/cos(u)` and `cot(u) -> cos(u)/sin(u)` so denominator poles of
    // `tan`/`cot` are explicit for both simple-pole factoring and L'Hôpital higher-order limits!
    let expr_norm = rewrite_tan_cot(ctx.arena, expr)?;
    let expr = simp(ctx, expr_norm)?;

    let z_node = ctx
        .arena
        .sym(var)
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let neg1 = ctx
        .arena
        .int(-1i64)
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let neg_z0 = ctx
        .arena
        .mul(vec![neg1, z0])
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let z_minus_z0_raw = ctx
        .arena
        .add(vec![z_node, neg_z0])
        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
    let z_minus_z0 = simp(ctx, z_minus_z0_raw)?;

    // Fast path for rational/meromorphic functions P(z)/Q(z) with a genuine simple pole at z0:
    // ONLY valid when Q(z0) == 0, Q'(z0) != 0, AND P(z0) is finite/analytic at z0!
    // If P(z0) itself is singular (e.g. `tan(z)/(z - pi/2)` or `cot(z)/z`), fall through to the
    // general higher-order-pole path!
    if let Some((num, den)) = split_fraction(ctx.arena, expr) {
        let mut sub_map = FxHashMap::default();
        sub_map.insert(var, z0);
        let q_at_z0 = substitute_symbols(ctx.arena, den, &sub_map)
            .and_then(|e| simplify(ctx, e, SimplifyGoal::Auto));
        if let Ok(qz) = q_at_z0
            && is_zero_node(ctx.arena, qz)
            && let Ok(q_prime) = diff(ctx, den, var)
            && let Ok(qp_at_z0) = substitute_symbols(ctx.arena, q_prime, &sub_map)
                .and_then(|e| simplify(ctx, e, SimplifyGoal::Auto))
            && !is_zero_node(ctx.arena, qp_at_z0)
            && !is_inf_or_undef(ctx.arena, qp_at_z0)
            && let Ok(p_at_z0) = substitute_symbols(ctx.arena, num, &sub_map)
                .and_then(|e| simplify(ctx, e, SimplifyGoal::Auto))
            && !is_inf_or_undef(ctx.arena, p_at_z0)
            && !has_unreduced_pole(ctx.arena, p_at_z0)
        {
            return expr_div(ctx, p_at_z0, qp_at_z0);
        }
    }

    // General pole order search m = 1..=6 via limit((z - z0)^m * f(z), z, z0)
    for m in 1u32..=6 {
        let m_id = ctx
            .arena
            .int(Integer::from(m))
            .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
        let factor = ctx
            .arena
            .pow(z_minus_z0, m_id)
            .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
        let phi_raw = ctx
            .arena
            .mul(vec![factor, expr])
            .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
        let phi = simp(ctx, phi_raw)?;
        if let Ok(lim_val) = limit(ctx, phi, var, z0, LimitDir::Both) {
            let lim_s = simp(ctx, lim_val)?;
            if !is_inf_or_undef(ctx.arena, lim_s) && !has_unreduced_pole(ctx.arena, lim_s) {
                if m == 1 {
                    return Ok(lim_s);
                }
                // Higher-order pole m >= 2: 1/(m-1)! * lim_{z->z0} d^{m-1}/dz^{m-1} phi(z)
                let deriv = diff_nth(ctx, phi, var, m - 1)
                    .map_err(|_| SceneError::Domain("residue differentiation failed".to_owned()))?;
                let deriv_lim = limit(ctx, deriv, var, z0, LimitDir::Both)
                    .map_err(|_| SceneError::Domain("residue limit failed".to_owned()))?;
                let fact: u64 = (1..=u64::from(m - 1)).product();
                let fact_id = ctx
                    .arena
                    .int(Integer::from(fact))
                    .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
                return expr_div(ctx, deriv_lim, fact_id);
            }
        }
    }

    Err(SceneError::Domain(
        "could not determine finite pole order (m <= 6) for residue".to_owned(),
    ))
}

fn rewrite_tan_cot(arena: &mut Arena, id: ExprId) -> Result<ExprId, SceneError> {
    let ar = |_| SceneError::Domain("arena budget exceeded".to_owned());
    match arena.get(id).clone() {
        Node::Add(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for x in xs {
                out.push(rewrite_tan_cot(arena, x)?);
            }
            arena.add(out).map_err(ar)
        }
        Node::Mul(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for x in xs {
                out.push(rewrite_tan_cot(arena, x)?);
            }
            arena.mul(out).map_err(ar)
        }
        Node::Pow(b, e) => {
            let nb = rewrite_tan_cot(arena, b)?;
            let ne = rewrite_tan_cot(arena, e)?;
            arena.pow(nb, ne).map_err(ar)
        }
        Node::Apply(Func::Builtin(BuiltinFn::Tan), args) if args.len() == 1 => {
            let u = rewrite_tan_cot(arena, args[0])?;
            let s = arena.apply_builtin(BuiltinFn::Sin, vec![u]).map_err(ar)?;
            let c = arena.apply_builtin(BuiltinFn::Cos, vec![u]).map_err(ar)?;
            arena.div(s, c).map_err(ar)
        }
        Node::Apply(Func::Builtin(BuiltinFn::Cot), args) if args.len() == 1 => {
            let u = rewrite_tan_cot(arena, args[0])?;
            let c = arena.apply_builtin(BuiltinFn::Cos, vec![u]).map_err(ar)?;
            let s = arena.apply_builtin(BuiltinFn::Sin, vec![u]).map_err(ar)?;
            arena.div(c, s).map_err(ar)
        }
        Node::Apply(f, args) => {
            let mut out = Vec::with_capacity(args.len());
            for a in args {
                out.push(rewrite_tan_cot(arena, a)?);
            }
            arena
                .intern(Node::Apply(f, out.into_boxed_slice()))
                .map_err(ar)
        }
        _ => Ok(id),
    }
}

fn split_fraction(arena: &mut Arena, expr: ExprId) -> Option<(ExprId, ExprId)> {
    match arena.get(expr).clone() {
        Node::Pow(base, exp) => {
            if let Node::Integer(n) = arena.get(exp)
                && *n == -1i64
            {
                let one = arena.int(1i64).ok()?;
                return Some((one, base));
            }
            None
        }
        Node::Mul(factors) => {
            let mut nums = Vec::new();
            let mut dens = Vec::new();
            for f in factors.iter().copied() {
                if let Node::Pow(base, exp) = arena.get(f).clone()
                    && let Node::Integer(n) = arena.get(exp)
                    && n.is_negative()
                {
                    let pos = -n.clone();
                    let p = if pos.is_one() {
                        base
                    } else {
                        let e_id = arena.int(pos).ok()?;
                        arena.pow(base, e_id).ok()?
                    };
                    dens.push(p);
                } else {
                    nums.push(f);
                }
            }
            if dens.is_empty() {
                return None;
            }
            let num = arena.mul(nums).ok()?;
            let den = arena.mul(dens).ok()?;
            Some((num, den))
        }
        _ => None,
    }
}

fn is_zero_node(arena: &Arena, id: ExprId) -> bool {
    matches!(arena.get(id), Node::Integer(n) if n.is_zero())
}

fn is_inf_or_undef(arena: &Arena, id: ExprId) -> bool {
    match arena.get(id) {
        Node::Constant(Constant::Infinity | Constant::Undefined) => true,
        Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => {
            xs.iter().any(|&x| is_inf_or_undef(arena, x))
        }
        Node::Pow(a, b) => is_inf_or_undef(arena, *a) || is_inf_or_undef(arena, *b),
        _ => false,
    }
}

/// Detects unevaluated pole expressions like `cot(0)` or `tan(pi/2)` or `0^(-k)` inside a
/// substituted numerator so the simple-pole fast path never treats a double pole as simple!
fn has_unreduced_pole(arena: &Arena, id: ExprId) -> bool {
    match arena.get(id) {
        Node::Apply(Func::Builtin(BuiltinFn::Cot), args) if args.len() == 1 => {
            is_zero_node(arena, args[0]) || has_unreduced_pole(arena, args[0])
        }
        Node::Apply(Func::Builtin(BuiltinFn::Tan), args) if args.len() == 1 => {
            let is_half_pi = matches!(arena.get(args[0]), Node::Mul(xs) if xs.len() == 2
                && xs.iter().any(|&x| matches!(arena.get(x), Node::Constant(Constant::Pi)))
                && xs.iter().any(|&x| matches!(arena.get(x), Node::Rational(r) if r.denom() == 2i64)));
            is_half_pi || has_unreduced_pole(arena, args[0])
        }
        Node::Pow(b, e) => {
            let zero_neg = is_zero_node(arena, *b)
                && matches!(arena.get(*e), Node::Integer(k) if k.is_negative());
            zero_neg || has_unreduced_pole(arena, *b) || has_unreduced_pole(arena, *e)
        }
        Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => {
            xs.iter().any(|&x| has_unreduced_pole(arena, x))
        }
        _ => false,
    }
}

/// Evaluates `frenet`, `surface_curvature`, `conic_classify`, `isometry_2d`, and `residue` calls
/// inside a `CoreIR` expression tree.
pub fn eval_scene_calls(ctx: &mut RewriteCtx<'_>, expr: ExprId) -> Result<ExprId, SceneError> {
    if ctx.cancel.is_cancelled() {
        return Err(SceneError::Cancelled);
    }
    match ctx.arena.get(expr).clone() {
        Node::Add(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for x in xs.iter().copied() {
                out.push(eval_scene_calls(ctx, x)?);
            }
            ctx.arena
                .add(out)
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))
        }
        Node::Mul(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for x in xs.iter().copied() {
                out.push(eval_scene_calls(ctx, x)?);
            }
            ctx.arena
                .mul(out)
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))
        }
        Node::Pow(b, e) => {
            let b2 = eval_scene_calls(ctx, b)?;
            let e2 = eval_scene_calls(ctx, e)?;
            ctx.arena
                .pow(b2, e2)
                .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))
        }
        Node::Apply(Func::Builtin(bf), args) => match bf {
            BuiltinFn::Frenet => {
                if args.len() != 2 {
                    return Err(SceneError::Domain(
                        "frenet expects ([x(t), y(t), z(t)], t)".to_owned(),
                    ));
                }
                let r = extract_vec3(ctx.arena, args[0])?;
                let var = extract_sym(ctx.arena, args[1])?;
                let res = compute_frenet(ctx, r, var)?;
                let t_vec = ctx
                    .arena
                    .matrix(1, 3, res.tangent.to_vec())
                    .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
                let n_vec = ctx
                    .arena
                    .matrix(1, 3, res.normal.to_vec())
                    .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
                let b_vec = ctx
                    .arena
                    .matrix(1, 3, res.binormal.to_vec())
                    .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
                ctx.arena
                    .apply_builtin(
                        BuiltinFn::List,
                        vec![res.curvature, res.torsion, t_vec, n_vec, b_vec],
                    )
                    .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))
            }
            BuiltinFn::SurfaceCurvature => {
                if args.len() != 3 {
                    return Err(SceneError::Domain(
                        "surface_curvature expects ([x(u,v), y(u,v), z(u,v)], u, v)".to_owned(),
                    ));
                }
                let r = extract_vec3(ctx.arena, args[0])?;
                let u = extract_sym(ctx.arena, args[1])?;
                let v = extract_sym(ctx.arena, args[2])?;
                let res = compute_surface_curvature(ctx, r, u, v)?;
                let ff1 = ctx
                    .arena
                    .matrix(1, 3, vec![res.e_form, res.f_form, res.g_form])
                    .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
                let ff2 = ctx
                    .arena
                    .matrix(1, 3, vec![res.l_form, res.m_form, res.n_form])
                    .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
                ctx.arena
                    .apply_builtin(BuiltinFn::List, vec![res.gaussian_k, res.mean_h, ff1, ff2])
                    .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))
            }
            BuiltinFn::ConicClassify => {
                if args.len() != 6 {
                    return Err(SceneError::Domain(
                        "conic_classify expects (A, B, C, D, E, F)".to_owned(),
                    ));
                }
                let a = extract_rat(ctx.arena, args[0])?;
                let b = extract_rat(ctx.arena, args[1])?;
                let c = extract_rat(ctx.arena, args[2])?;
                let d = extract_rat(ctx.arena, args[3])?;
                let e = extract_rat(ctx.arena, args[4])?;
                let f = extract_rat(ctx.arena, args[5])?;
                let cls = conic_classify(&a, &b, &c, &d, &e, &f);
                let kind_id = ctx
                    .arena
                    .str_lit(cls.kind)
                    .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
                let disc_id = ctx
                    .arena
                    .rat(cls.discriminant)
                    .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
                let mut out = vec![kind_id, disc_id];
                if let Some((h, k)) = cls.center {
                    let h_id = ctx
                        .arena
                        .rat(h)
                        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
                    let k_id = ctx
                        .arena
                        .rat(k)
                        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
                    let center_mat = ctx
                        .arena
                        .matrix(1, 2, vec![h_id, k_id])
                        .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))?;
                    out.push(center_mat);
                }
                ctx.arena
                    .apply_builtin(BuiltinFn::List, out)
                    .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))
            }
            BuiltinFn::Isometry2D => {
                if args.len() != 3 {
                    return Err(SceneError::Domain(
                        "isometry_2d expects (\"translate\"|\"rotate\"|\"reflect\", params, [x, y])"
                            .to_owned(),
                    ));
                }
                let kind = match ctx.arena.get(args[0]) {
                    Node::Str(s) => s.to_string(),
                    Node::Symbol(sym) => ctx.syms.name(*sym).to_owned(),
                    _ => {
                        return Err(SceneError::Domain(
                            "isometry_2d first arg must be a string (e.g. \"rotate\")".to_owned(),
                        ));
                    }
                };
                let params = extract_vec_any(ctx.arena, args[1]);
                let pt = extract_vec2(ctx.arena, args[2])?;
                let (x2, y2) = apply_isometry_2d(ctx, &kind, &params, pt[0], pt[1])?;
                ctx.arena
                    .matrix(1, 2, vec![x2, y2])
                    .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))
            }
            BuiltinFn::Residue => {
                if args.len() != 3 {
                    return Err(SceneError::Domain(
                        "residue expects (expr, z, z0)".to_owned(),
                    ));
                }
                let var = extract_sym(ctx.arena, args[1])?;
                compute_residue(ctx, args[0], var, args[2])
            }
            _ => {
                let mut eval_args = Vec::with_capacity(args.len());
                for a in args.iter().copied() {
                    eval_args.push(eval_scene_calls(ctx, a)?);
                }
                ctx.arena
                    .apply_builtin(bf, eval_args)
                    .map_err(|_| SceneError::Domain("arena budget exceeded".to_owned()))
            }
        },
        _ => Ok(expr),
    }
}

fn extract_vec3(arena: &Arena, id: ExprId) -> Result<[ExprId; 3], SceneError> {
    match arena.get(id) {
        Node::Matrix { entries, .. } if entries.len() == 3 => {
            Ok([entries[0], entries[1], entries[2]])
        }
        Node::Apply(Func::Builtin(BuiltinFn::List), args) if args.len() == 3 => {
            Ok([args[0], args[1], args[2]])
        }
        _ => Err(SceneError::Domain(
            "expected 3D vector `[x, y, z]`".to_owned(),
        )),
    }
}

fn extract_vec2(arena: &Arena, id: ExprId) -> Result<[ExprId; 2], SceneError> {
    match arena.get(id) {
        Node::Matrix { entries, .. } if entries.len() == 2 => Ok([entries[0], entries[1]]),
        Node::Apply(Func::Builtin(BuiltinFn::List), args) if args.len() == 2 => {
            Ok([args[0], args[1]])
        }
        _ => Err(SceneError::Domain("expected 2D point `[x, y]`".to_owned())),
    }
}

fn extract_vec_any(arena: &Arena, id: ExprId) -> Vec<ExprId> {
    match arena.get(id) {
        Node::Matrix { entries, .. } => entries.to_vec(),
        Node::Apply(Func::Builtin(BuiltinFn::List), args) => args.to_vec(),
        _ => vec![id],
    }
}

fn extract_sym(arena: &Arena, id: ExprId) -> Result<SymbolId, SceneError> {
    match arena.get(id) {
        Node::Symbol(s) => Ok(*s),
        _ => Err(SceneError::Domain("expected variable symbol".to_owned())),
    }
}

fn extract_rat(arena: &Arena, id: ExprId) -> Result<Rational, SceneError> {
    match arena.get(id) {
        Node::Integer(i) => Ok(Rational::from_integer(i.clone())),
        Node::Rational(r) => Ok(r.clone()),
        _ => Err(SceneError::Domain(
            "conic_classify requires exact rational/integer coefficients".to_owned(),
        )),
    }
}

/// Ensures `SymbolTable` import stays live for callers inspecting helper names.
#[allow(dead_code)]
fn _sym_name(syms: &SymbolTable, s: SymbolId) -> &str {
    syms.name(s)
}
