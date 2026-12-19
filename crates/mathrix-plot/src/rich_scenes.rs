//! Interactive 3D & specialized mathematical scene builders and GPUI painters (`MIT OR Apache-2.0`):
//! - **`Surface3D`** (`z = f(x, y)`): orbit-draggable depth-sorted shaded 3D mesh + wireframe + axes.
//! - **`Frenet3D`** (`[x(t), y(t), z(t)]`): orbit-draggable 3D space curve with colored `(T, N, B)`
//!   Frenet–Serret triads.
//! - **`VectorField` & `PhasePortrait`** (`[P(x, y), Q(x, y)]`): 2D directional arrow grid +
//!   `mathrix-ode` RK45 integrated phase trajectories.
//! - **`DomainColoring`** (`f(z)`): `mathrix-gpu` HSV phase + modulus-contour GPU/CPU RGBA image
//!   cached as premultiplied-BGRA GPUI `Arc<RenderImage>`.
//! - **`LpPolytope`**: shaded 2D feasible convex polygon + boundary lines + corner vertices.
//! - **`ModularEC`**: finite-field elliptic curve lattice `y² ≡ x³ + a x + b (mod p)`.

use std::f64::consts::{E, PI};
use std::sync::Arc;

use gpui::{
    Bounds, Corners, Hsla, PathBuilder, Pixels, RenderImage, Window, fill, hsla, point, px, size,
};
use mathrix_gpu::{DomainColoringConfig, render_domain_coloring_rgba};
use mathrix_ir::{CancelToken, Constant, SId, SNodeKind, SurfaceAst};
use mathrix_ode::{Rk45Config, integrate_rk45_system};
use mathrix_proto::SceneKind;
use mathrix_syntax::{ParseConfig, parse};
use mathrix_theme::{HslaColor, Theme};

use crate::viewport::PlotViewport;

/// Interactive 3D spherical orbit camera for `Surface3D` and `Frenet3D`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct OrbitCamera {
    pub yaw: f64,
    pub pitch: f64,
    pub zoom: f64,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            yaw: 0.68,
            pitch: 0.48,
            zoom: 1.0,
        }
    }
}

impl OrbitCamera {
    /// Projects a normalized 3D world point `(x, y, z)` into local 2D screen `(sx, sy, depth)`.
    #[inline]
    pub fn project(self, p: [f64; 3], cx: f32, cy: f32, scale: f64) -> (f32, f32, f64) {
        let (sy, cy_a) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();

        // Rotate around Z (yaw), then tilt by pitch around screen X.
        let x1 = p[0] * cy_a - p[1] * sy;
        let y1 = p[0] * sy + p[1] * cy_a;
        let z1 = p[2];

        let y2 = y1 * cp - z1 * sp;
        let z2 = y1 * sp + z1 * cp;

        let cam_dist = 8.5 / self.zoom.clamp(0.35, 3.5);
        let persp = cam_dist / (cam_dist - y2).max(1.2);
        let sx = cx + (x1 * scale * persp) as f32;
        let sy_px = cy - (z2 * scale * persp) as f32;
        (sx, sy_px, y2)
    }
}

/// Single 3D Frenet–Serret triad `(pos, T, N, B)` sampled along a space curve.
pub type FrenetTriad3D = ([f64; 3], [f64; 3], [f64; 3], [f64; 3]);

/// Compiled & sampled data for any rich 3D / Field / Complex / LP / `ModularEC` scene.
#[derive(Clone, Debug)]
pub enum RichSceneData {
    Surface3D {
        expr: String,
        grid_n: usize,
        verts: Vec<[f64; 3]>,
        z_min: f64,
        z_max: f64,
    },
    Frenet3D {
        expr: String,
        curve: Vec<[f64; 3]>,
        /// `(pos, tangent, normal, binormal)` frames sampled along the 3D space curve.
        frames: Vec<FrenetTriad3D>,
        radius: f64,
    },
    VectorField {
        expr: String,
        is_phase: bool,
        /// `(origin, delta_dir, magnitude)`
        arrows: Vec<([f64; 2], [f64; 2], f64)>,
        streamlines: Vec<Vec<[f64; 2]>>,
    },
    DomainColoring {
        expr: String,
        image: Arc<RenderImage>,
        re_min: f64,
        re_max: f64,
        im_min: f64,
        im_max: f64,
    },
    LpPolytope {
        expr: String,
        /// `(a, b, c)` representing `a*x + b*y <= c`
        constraints: Vec<(f64, f64, f64)>,
        polygon: Vec<(f64, f64)>,
        optimum: Option<(f64, f64)>,
    },
    ModularEC {
        p: u64,
        a: i64,
        b: i64,
        points: Vec<(u64, u64)>,
        order: usize,
    },
}

impl RichSceneData {
    /// Returns `true` for interactive orbit-draggable 3D scenes (`Surface3D`, `Frenet3D`).
    #[inline]
    pub const fn is_3d(&self) -> bool {
        matches!(self, Self::Surface3D { .. } | Self::Frenet3D { .. })
    }

    /// Returns the corresponding [`SceneKind`].
    #[inline]
    pub const fn kind(&self) -> SceneKind {
        match self {
            Self::Surface3D { .. } => SceneKind::Surface3D,
            Self::Frenet3D { .. } => SceneKind::Frenet3D,
            Self::VectorField { is_phase: true, .. } => SceneKind::PhasePortrait,
            Self::VectorField {
                is_phase: false, ..
            } => SceneKind::VectorField,
            Self::DomainColoring { .. } => SceneKind::DomainColoring,
            Self::LpPolytope { .. } => SceneKind::LpPolytope,
            Self::ModularEC { .. } => SceneKind::ModularEC,
        }
    }
}

/// Compiles & samples a rich mathematical scene from its canonical expression and viewport.
pub fn compile_rich_scene(
    kind: SceneKind,
    expr: &str,
    viewport: &PlotViewport,
) -> Result<RichSceneData, String> {
    match kind {
        SceneKind::Surface3D => build_surface_3d(expr),
        SceneKind::Frenet3D => build_frenet_3d(expr),
        SceneKind::VectorField => build_vector_field(expr, viewport, false),
        SceneKind::PhasePortrait => build_vector_field(expr, viewport, true),
        SceneKind::DomainColoring => build_domain_coloring(expr, viewport),
        SceneKind::LpPolytope => Ok(build_lp_polytope(expr)),
        SceneKind::ModularEC => Ok(build_modular_ec(expr)),
        _ => Err(format!("scene kind `{kind:?}` is not a rich scene")),
    }
}

fn eval_snode_env(ast: &SurfaceAst, id: SId, vars: &[(&str, f64)], depth: u32) -> f64 {
    if depth >= 64 {
        return f64::NAN;
    }
    let next = depth + 1;
    match &ast.get(id).kind {
        SNodeKind::IntLit(s) | SNodeKind::DecimalLit(s) => s.parse::<f64>().unwrap_or(f64::NAN),
        SNodeKind::Ident(name) => {
            for &(k, v) in vars {
                if name == k {
                    return v;
                }
            }
            match name.as_str() {
                "pi" | "π" => PI,
                "e" => E,
                _ => f64::NAN,
            }
        }
        SNodeKind::Const(c) => match c {
            Constant::Pi => PI,
            Constant::E => E,
            Constant::EulerGamma => 0.577_215_664_901_532_9,
            _ => f64::NAN,
        },
        SNodeKind::Paren(i) | SNodeKind::Pos(i) => eval_snode_env(ast, *i, vars, next),
        SNodeKind::Neg(i) => -eval_snode_env(ast, *i, vars, next),
        SNodeKind::Add(a, b) => {
            eval_snode_env(ast, *a, vars, next) + eval_snode_env(ast, *b, vars, next)
        }
        SNodeKind::Sub(a, b) => {
            eval_snode_env(ast, *a, vars, next) - eval_snode_env(ast, *b, vars, next)
        }
        SNodeKind::Mul(a, b) | SNodeKind::ImplicitMul(a, b) => {
            eval_snode_env(ast, *a, vars, next) * eval_snode_env(ast, *b, vars, next)
        }
        SNodeKind::Div(a, b) => {
            eval_snode_env(ast, *a, vars, next) / eval_snode_env(ast, *b, vars, next)
        }
        SNodeKind::Pow(a, b) => {
            eval_snode_env(ast, *a, vars, next).powf(eval_snode_env(ast, *b, vars, next))
        }
        SNodeKind::Sqrt { radicand, .. } => eval_snode_env(ast, *radicand, vars, next).sqrt(),
        SNodeKind::Call { name, args } if args.len() == 1 => {
            let v = eval_snode_env(ast, args[0], vars, next);
            match name.to_ascii_lowercase().as_str() {
                "sin" => v.sin(),
                "cos" => v.cos(),
                "tan" => v.tan(),
                "asin" => v.asin(),
                "acos" => v.acos(),
                "atan" => v.atan(),
                "sinh" => v.sinh(),
                "cosh" => v.cosh(),
                "tanh" => v.tanh(),
                "exp" => v.exp(),
                "ln" => v.ln(),
                "log" => v.log10(),
                "sqrt" => v.sqrt(),
                "abs" => v.abs(),
                _ => f64::NAN,
            }
        }
        SNodeKind::Rel { rhs, .. } => eval_snode_env(ast, *rhs, vars, next),
        _ => f64::NAN,
    }
}

fn build_surface_3d(expr: &str) -> Result<RichSceneData, String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return Err("empty 3D surface expression".to_owned());
    }
    let parsed = parse(trimmed, &ParseConfig::default());
    if parsed.ast.has_errors() {
        return Err(
            "invalid 3D surface syntax (use e.g. `x^2 - y^2` or `sin(sqrt(x^2 + y^2))`)".to_owned(),
        );
    }

    let grid_n = 24usize;
    let bound = 2.6_f64;
    let mut verts = Vec::with_capacity((grid_n + 1) * (grid_n + 1));
    let mut z_min = f64::INFINITY;
    let mut z_max = f64::NEG_INFINITY;

    for iy in 0..=grid_n {
        let y = -bound + 2.0 * bound * (iy as f64) / (grid_n as f64);
        for ix in 0..=grid_n {
            let x = -bound + 2.0 * bound * (ix as f64) / (grid_n as f64);
            let z = eval_snode_env(&parsed.ast, parsed.ast.root, &[("x", x), ("y", y)], 0);
            let z_clamped = if z.is_finite() {
                z.clamp(-8.0, 8.0)
            } else {
                0.0
            };
            if z.is_finite() {
                z_min = z_min.min(z_clamped);
                z_max = z_max.max(z_clamped);
            }
            verts.push([x, y, z_clamped]);
        }
    }
    if !z_min.is_finite() || !z_max.is_finite() {
        return Err("surface produced no finite points".to_owned());
    }
    Ok(RichSceneData::Surface3D {
        expr: trimmed.to_owned(),
        grid_n,
        verts,
        z_min,
        z_max,
    })
}

fn build_frenet_3d(expr: &str) -> Result<RichSceneData, String> {
    let trimmed = expr.trim();
    let parsed = parse(trimmed, &ParseConfig::default());
    if parsed.ast.has_errors() {
        return Err("invalid 3D curve syntax (use `[cos(t), sin(t), t/3]`)".to_owned());
    }
    let comps: [SId; 3] = match &parsed.ast.get(parsed.ast.root).kind {
        SNodeKind::Matrix { rows } if rows.len() == 1 && rows[0].len() == 3 => {
            [rows[0][0], rows[0][1], rows[0][2]]
        }
        SNodeKind::Call { args, .. } if args.len() == 3 => [args[0], args[1], args[2]],
        _ => {
            return Err(
                "3D Frenet curve expects a 3-component vector `[x(t), y(t), z(t)]`".to_owned(),
            );
        }
    };

    let sample_at = |t: f64| -> [f64; 3] {
        [
            eval_snode_env(&parsed.ast, comps[0], &[("t", t), ("x", t)], 0),
            eval_snode_env(&parsed.ast, comps[1], &[("t", t), ("x", t)], 0),
            eval_snode_env(&parsed.ast, comps[2], &[("t", t), ("x", t)], 0),
        ]
    };

    let n = 160usize;
    let t_min = -2.0 * PI;
    let t_max = 2.0 * PI;
    let mut curve = Vec::with_capacity(n + 1);
    let mut radius = 1.0_f64;
    for i in 0..=n {
        let t = t_min + (t_max - t_min) * (i as f64) / (n as f64);
        let p = sample_at(t);
        if p.iter().all(|v| v.is_finite()) {
            radius = radius.max(p[0].abs().max(p[1].abs()).max(p[2].abs()));
            curve.push(p);
        }
    }
    if curve.len() < 4 {
        return Err("3D curve produced too few finite samples".to_owned());
    }

    // Compute finite-difference Frenet triads (T, N, B) at 7 evenly spaced points along curve.
    let h = 1e-3_f64;
    let mut frames = Vec::new();
    for k in 1..=7 {
        let t = t_min + (t_max - t_min) * f64::from(k) / 8.0;
        let p = sample_at(t);
        let p_plus = sample_at(t + h);
        let p_minus = sample_at(t - h);
        let r1 = [
            (p_plus[0] - p_minus[0]) / (2.0 * h),
            (p_plus[1] - p_minus[1]) / (2.0 * h),
            (p_plus[2] - p_minus[2]) / (2.0 * h),
        ];
        let r2 = [
            (p_plus[0] - 2.0 * p[0] + p_minus[0]) / (h * h),
            (p_plus[1] - 2.0 * p[1] + p_minus[1]) / (h * h),
            (p_plus[2] - 2.0 * p[2] + p_minus[2]) / (h * h),
        ];
        let t_vec = norm3(r1);
        let b_raw = cross3(r1, r2);
        let b_vec = norm3(b_raw);
        let n_vec = norm3(cross3(b_vec, t_vec));
        frames.push((p, t_vec, n_vec, b_vec));
    }

    Ok(RichSceneData::Frenet3D {
        expr: trimmed.to_owned(),
        curve,
        frames,
        radius,
    })
}

fn build_vector_field(
    expr: &str,
    viewport: &PlotViewport,
    is_phase: bool,
) -> Result<RichSceneData, String> {
    let trimmed = expr.trim();
    let parsed = parse(trimmed, &ParseConfig::default());
    if parsed.ast.has_errors() {
        return Err(
            "invalid 2D vector field (use `[P(x, y), Q(x, y)]`, e.g. `[-y, x]`)".to_owned(),
        );
    }
    let (p_id, q_id) = match &parsed.ast.get(parsed.ast.root).kind {
        SNodeKind::Matrix { rows } if rows.len() == 1 && rows[0].len() == 2 => {
            (rows[0][0], rows[0][1])
        }
        SNodeKind::Call { args, .. } if args.len() == 2 => (args[0], args[1]),
        _ => {
            return Err("vector field expects `[P(x, y), Q(x, y)]`".to_owned());
        }
    };

    let nx = 15usize;
    let ny = 15usize;
    let dx_grid = (viewport.x_max - viewport.x_min) / (nx as f64);
    let dy_grid = (viewport.y_max - viewport.y_min) / (ny as f64);
    let arrow_scale = dx_grid.min(dy_grid) * 0.42;

    let mut arrows = Vec::with_capacity(nx * ny);
    for iy in 0..ny {
        let y = viewport.y_min + (iy as f64 + 0.5) * dy_grid;
        for ix in 0..nx {
            let x = viewport.x_min + (ix as f64 + 0.5) * dx_grid;
            let vx = eval_snode_env(&parsed.ast, p_id, &[("x", x), ("y", y)], 0);
            let vy = eval_snode_env(&parsed.ast, q_id, &[("x", x), ("y", y)], 0);
            if vx.is_finite() && vy.is_finite() {
                let mag = vx.hypot(vy);
                if mag > 1e-9 {
                    let len = arrow_scale * (mag / (1.0 + mag)).clamp(0.35, 1.0);
                    arrows.push(([x, y], [vx / mag * len, vy / mag * len], mag));
                }
            }
        }
    }

    let mut streamlines = Vec::new();
    if is_phase {
        let cancel = CancelToken::new();
        let opts = Rk45Config {
            rtol: 1e-4,
            atol: 1e-6,
            h_init: Some(0.05),
            h_min: 1e-5,
            h_max: 0.2,
            max_steps: 240,
        };
        let seeds_x = 4usize;
        let seeds_y = 3usize;
        for sy in 0..seeds_y {
            let y0 = viewport.y_min
                + (viewport.y_max - viewport.y_min) * ((sy as f64 + 0.5) / (seeds_y as f64));
            for sx in 0..seeds_x {
                let x0 = viewport.x_min
                    + (viewport.x_max - viewport.x_min) * ((sx as f64 + 0.5) / (seeds_x as f64));
                let res = integrate_rk45_system(
                    |_t, state, out| {
                        out[0] = eval_snode_env(
                            &parsed.ast,
                            p_id,
                            &[("x", state[0]), ("y", state[1])],
                            0,
                        );
                        out[1] = eval_snode_env(
                            &parsed.ast,
                            q_id,
                            &[("x", state[0]), ("y", state[1])],
                            0,
                        );
                        Ok(())
                    },
                    0.0,
                    &[x0, y0],
                    4.0,
                    &opts,
                    &cancel,
                );
                if let Ok(sol) = res {
                    let pts: Vec<[f64; 2]> = sol
                        .steps
                        .into_iter()
                        .filter(|s| s.y.len() == 2 && s.y[0].is_finite() && s.y[1].is_finite())
                        .map(|s| [s.y[0], s.y[1]])
                        .collect();
                    if pts.len() >= 2 {
                        streamlines.push(pts);
                    }
                }
            }
        }
    }

    Ok(RichSceneData::VectorField {
        expr: trimmed.to_owned(),
        is_phase,
        arrows,
        streamlines,
    })
}

fn build_domain_coloring(expr: &str, viewport: &PlotViewport) -> Result<RichSceneData, String> {
    let cfg = DomainColoringConfig {
        width: 280,
        height: 280,
        re_min: viewport.x_min,
        re_max: viewport.x_max,
        im_min: viewport.y_min,
        im_max: viewport.y_max,
        magnitude_contours: true,
    };
    let img = render_domain_coloring_rgba(expr, &cfg).map_err(|e| e.to_string())?;
    let mut bgra = img.rgba;
    // GPUI 0.3 `RenderImage` expects premultiplied BGRA8 (alpha is 255 everywhere so swap(0,2) is exact).
    for px_b in bgra.chunks_exact_mut(4) {
        px_b.swap(0, 2);
    }
    let rgba_buf = image::RgbaImage::from_raw(img.width, img.height, bgra)
        .ok_or_else(|| "failed to assemble domain coloring image".to_owned())?;
    let frame = image::Frame::new(rgba_buf);
    let render_image = Arc::new(RenderImage::new(smallvec::smallvec![frame]));
    Ok(RichSceneData::DomainColoring {
        expr: expr.trim().to_owned(),
        image: render_image,
        re_min: cfg.re_min,
        re_max: cfg.re_max,
        im_min: cfg.im_min,
        im_max: cfg.im_max,
    })
}

fn build_lp_polytope(expr: &str) -> RichSceneData {
    // Parse semicolon/comma separated triples `a,b,c` or matrix `[[a1,b1,c1],[a2,b2,c2]]`
    // representing `a*x + b*y <= c` (with `x >= 0, y >= 0`). Default demo if bare `lp` passed.
    let trimmed = expr.trim();
    let parsed = parse(trimmed, &ParseConfig::default());
    let mut constraints: Vec<(f64, f64, f64)> = Vec::new();
    if !parsed.ast.has_errors()
        && let SNodeKind::Matrix { rows } = &parsed.ast.get(parsed.ast.root).kind
    {
        for row in rows {
            if row.len() == 3 {
                let a = eval_snode_env(&parsed.ast, row[0], &[], 0);
                let b = eval_snode_env(&parsed.ast, row[1], &[], 0);
                let c = eval_snode_env(&parsed.ast, row[2], &[], 0);
                if a.is_finite() && b.is_finite() && c.is_finite() {
                    constraints.push((a, b, c));
                }
            }
        }
    }
    if constraints.is_empty() {
        // Default textbook LP polytope: x <= 4, 2y <= 12, 3x + 2y <= 18
        constraints = vec![(1.0, 0.0, 4.0), (0.0, 2.0, 12.0), (3.0, 2.0, 18.0)];
    }

    let mut lines = vec![(-1.0, 0.0, 0.0), (0.0, -1.0, 0.0)];
    lines.extend_from_slice(&constraints);

    let mut pts: Vec<(f64, f64)> = Vec::new();
    for i in 0..lines.len() {
        for j in (i + 1)..lines.len() {
            let (a1, b1, c1) = lines[i];
            let (a2, b2, c2) = lines[j];
            let det = a1 * b2 - a2 * b1;
            if det.abs() < 1e-12 {
                continue;
            }
            let x = (c1 * b2 - c2 * b1) / det;
            let y = (a1 * c2 - a2 * c1) / det;
            if x.is_finite()
                && y.is_finite()
                && lines
                    .iter()
                    .all(|&(ai, bi, ci)| ai * x + bi * y <= ci + 1e-7)
                && !pts.iter().any(|&(px, py)| (px - x).hypot(py - y) < 1e-6)
            {
                pts.push((x, y));
            }
        }
    }
    if pts.len() >= 3 {
        let cx = pts.iter().map(|p| p.0).sum::<f64>() / (pts.len() as f64);
        let cy = pts.iter().map(|p| p.1).sum::<f64>() / (pts.len() as f64);
        pts.sort_by(|a, b| {
            (a.1 - cy)
                .atan2(a.0 - cx)
                .total_cmp(&(b.1 - cy).atan2(b.0 - cx))
        });
    }
    let optimum = pts
        .iter()
        .copied()
        .max_by(|a, b| (3.0 * a.0 + 5.0 * a.1).total_cmp(&(3.0 * b.0 + 5.0 * b.1)));

    RichSceneData::LpPolytope {
        expr: trimmed.to_owned(),
        constraints,
        polygon: pts,
        optimum,
    }
}

fn build_modular_ec(expr: &str) -> RichSceneData {
    // Accepts `[p, a, b]` or `"17, 2, 2"` (defaults to E(F_17): y^2 = x^3 + 2x + 2).
    let nums: Vec<i64> = expr
        .split(|c: char| !c.is_ascii_digit() && c != '-')
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<i64>().ok())
        .collect();
    let (p, a, b) = if nums.len() >= 3 && nums[0] >= 5 && nums[0] <= 257 {
        (nums[0] as u64, nums[1], nums[2])
    } else {
        (17u64, 2i64, 2i64)
    };
    let a_m = a.rem_euclid(p as i64) as u64;
    let b_m = b.rem_euclid(p as i64) as u64;
    let mut sq: Vec<Vec<u64>> = vec![Vec::new(); p as usize];
    for y in 0..p {
        sq[((y * y) % p) as usize].push(y);
    }
    let mut points = Vec::new();
    for x in 0..p {
        let rhs = ((x * x % p) * x % p + (a_m * x) % p + b_m) % p;
        for &y in &sq[rhs as usize] {
            points.push((x, y));
        }
    }
    let order = points.len() + 1;
    RichSceneData::ModularEC {
        p,
        a,
        b,
        points,
        order,
    }
}

#[inline]
fn to_gpui(c: HslaColor) -> Hsla {
    hsla(c.h, c.s, c.l, c.a)
}

fn norm3(v: [f64; 3]) -> [f64; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l < 1e-12 {
        [0.0, 0.0, 0.0]
    } else {
        [v[0] / l, v[1] / l, v[2] / l]
    }
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn stroke_line(window: &mut Window, x0: f32, y0: f32, x1: f32, y1: f32, w: f32, color: Hsla) {
    let mut pb = PathBuilder::stroke(px(w));
    pb.move_to(point(px(x0), px(y0)));
    pb.line_to(point(px(x1), px(y1)));
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

type DepthQuad = (f64, [(f32, f32); 4], f64);

/// Paints any [`RichSceneData`] into `bounds` inside the GPUI `window`.
pub fn paint_rich_scene(
    scene: &RichSceneData,
    cam: OrbitCamera,
    viewport: &PlotViewport,
    bounds: Bounds<Pixels>,
    theme: &Theme,
    window: &mut Window,
) {
    let ox = f32::from(bounds.origin.x);
    let oy = f32::from(bounds.origin.y);
    let w = f32::from(bounds.size.width).max(1.0);
    let h = f32::from(bounds.size.height).max(1.0);
    let cx = ox + w * 0.5;
    let cy = oy + h * 0.5;

    match scene {
        RichSceneData::Surface3D {
            grid_n,
            verts,
            z_min,
            z_max,
            ..
        } => {
            let scale = f64::from(w.min(h)) * 0.145;
            let z_span = (z_max - z_min).max(1e-6);
            let z_mid = 0.5 * (z_min + z_max);
            let z_norm_scale = 1.6 / z_span.max(1.0);
            let stride = grid_n + 1;

            // Paint 3D reference axes first
            let axis_col = to_gpui(theme.colors.muted.with_alpha(0.50));
            let o3 = cam.project([0.0, 0.0, 0.0], cx, cy, scale);
            for end in [[3.0, 0.0, 0.0], [0.0, 3.0, 0.0], [0.0, 0.0, 2.2]] {
                let p = cam.project(end, cx, cy, scale);
                stroke_line(window, o3.0, o3.1, p.0, p.1, 1.2, axis_col);
            }

            // Collect depth-sorted quads for painter's algorithm
            let mut quads: Vec<DepthQuad> = Vec::with_capacity((*grid_n) * (*grid_n));
            for iy in 0..*grid_n {
                for ix in 0..*grid_n {
                    let i00 = iy * stride + ix;
                    let i10 = i00 + 1;
                    let i11 = i00 + stride + 1;
                    let i01 = i00 + stride;
                    let raw = [verts[i00], verts[i10], verts[i11], verts[i01]];
                    let avg_z = 0.25 * (raw[0][2] + raw[1][2] + raw[2][2] + raw[3][2]);
                    let t_col = ((avg_z - z_min) / z_span).clamp(0.0, 1.0);
                    let mut proj = [(0.0f32, 0.0f32); 4];
                    let mut depth = 0.0;
                    for (k, p) in raw.iter().enumerate() {
                        let np = [p[0], p[1], (p[2] - z_mid) * z_norm_scale];
                        let (sx, sy, d) = cam.project(np, cx, cy, scale);
                        proj[k] = (sx, sy);
                        depth += d;
                    }
                    quads.push((depth * 0.25, proj, t_col));
                }
            }
            quads.sort_by(|a, b| a.0.total_cmp(&b.0));

            let wire_col = to_gpui(theme.colors.text.with_alpha(0.24));
            for (_, pts, t_col) in quads {
                // Cool indigo -> teal -> warm coral elevation colormap
                let hue = (0.64 - 0.56 * t_col) as f32;
                let fill_col = hsla(hue, 0.62, 0.52, 0.84);
                let mut pb = PathBuilder::fill();
                pb.move_to(point(px(pts[0].0), px(pts[0].1)));
                pb.line_to(point(px(pts[1].0), px(pts[1].1)));
                pb.line_to(point(px(pts[2].0), px(pts[2].1)));
                pb.line_to(point(px(pts[3].0), px(pts[3].1)));
                pb.close();
                if let Ok(path) = pb.build() {
                    window.paint_path(path, fill_col);
                }
                stroke_line(
                    window, pts[0].0, pts[0].1, pts[1].0, pts[1].1, 0.8, wire_col,
                );
                stroke_line(
                    window, pts[1].0, pts[1].1, pts[2].0, pts[2].1, 0.8, wire_col,
                );
            }
        }
        RichSceneData::Frenet3D {
            curve,
            frames,
            radius,
            ..
        } => {
            let norm_r = radius.max(1.0);
            let scale = f64::from(w.min(h)) * 0.34;
            let axis_col = to_gpui(theme.colors.muted.with_alpha(0.45));
            let o3 = cam.project([0.0, 0.0, 0.0], cx, cy, scale);
            for end in [[1.2, 0.0, 0.0], [0.0, 1.2, 0.0], [0.0, 0.0, 1.2]] {
                let p = cam.project(end, cx, cy, scale);
                stroke_line(window, o3.0, o3.1, p.0, p.1, 1.1, axis_col);
            }

            let curve_col = to_gpui(theme.plot[0]);
            let mut pb = PathBuilder::stroke(px(2.4));
            for (idx, p) in curve.iter().enumerate() {
                let np = [p[0] / norm_r, p[1] / norm_r, p[2] / norm_r];
                let (sx, sy, _) = cam.project(np, cx, cy, scale);
                if idx == 0 {
                    pb.move_to(point(px(sx), px(sy)));
                } else {
                    pb.line_to(point(px(sx), px(sy)));
                }
            }
            if let Ok(path) = pb.build() {
                window.paint_path(path, curve_col);
            }

            // Paint colored Frenet (T = coral, N = teal, B = violet) triad arrows
            let arrow_len = 0.24_f64;
            let t_col = hsla(0.03, 0.85, 0.56, 0.95);
            let n_col = hsla(0.46, 0.78, 0.42, 0.95);
            let b_col = hsla(0.76, 0.75, 0.58, 0.95);
            for &(p, tv, nv, bv) in frames {
                let np = [p[0] / norm_r, p[1] / norm_r, p[2] / norm_r];
                let (x0, y0, _) = cam.project(np, cx, cy, scale);
                for (vec, col) in [(tv, t_col), (nv, n_col), (bv, b_col)] {
                    let tip = [
                        np[0] + vec[0] * arrow_len,
                        np[1] + vec[1] * arrow_len,
                        np[2] + vec[2] * arrow_len,
                    ];
                    let (x1, y1, _) = cam.project(tip, cx, cy, scale);
                    stroke_line(window, x0, y0, x1, y1, 2.0, col);
                }
            }
        }
        RichSceneData::VectorField {
            arrows,
            streamlines,
            ..
        } => {
            let axis_col = to_gpui(theme.colors.muted.with_alpha(0.55));
            let (ax, ay) = viewport.world_to_local(0.0, 0.0, w, h);
            if ay >= 0.0 && ay <= h {
                stroke_line(window, ox, oy + ay, ox + w, oy + ay, 1.2, axis_col);
            }
            if ax >= 0.0 && ax <= w {
                stroke_line(window, ox + ax, oy, ox + ax, oy + h, 1.2, axis_col);
            }

            let arrow_col = to_gpui(theme.plot[0].with_alpha(0.75));
            for &(orig, dir, _) in arrows {
                let (x0, y0) = viewport.world_to_local(orig[0], orig[1], w, h);
                let (x1, y1) = viewport.world_to_local(orig[0] + dir[0], orig[1] + dir[1], w, h);
                let sx0 = ox + x0;
                let sy0 = oy + y0;
                let sx1 = ox + x1;
                let sy1 = oy + y1;
                stroke_line(window, sx0, sy0, sx1, sy1, 1.4, arrow_col);
                // Small V arrowhead
                let dx = sx1 - sx0;
                let dy = sy1 - sy0;
                let len = dx.hypot(dy).max(1.0);
                let ux = dx / len;
                let uy = dy / len;
                let head = 4.5_f32;
                let lx = sx1 - head * (ux * 0.85 - uy * 0.5);
                let ly = sy1 - head * (uy * 0.85 + ux * 0.5);
                let rx = sx1 - head * (ux * 0.85 + uy * 0.5);
                let ry = sy1 - head * (uy * 0.85 - ux * 0.5);
                stroke_line(window, sx1, sy1, lx, ly, 1.3, arrow_col);
                stroke_line(window, sx1, sy1, rx, ry, 1.3, arrow_col);
            }

            let traj_col = to_gpui(theme.plot[1]);
            for line in streamlines {
                if line.len() < 2 {
                    continue;
                }
                let mut pb = PathBuilder::stroke(px(2.0));
                for (i, &[wx, wy]) in line.iter().enumerate() {
                    let (lx, ly) = viewport.world_to_local(wx, wy, w, h);
                    if i == 0 {
                        pb.move_to(point(px(ox + lx), px(oy + ly)));
                    } else {
                        pb.line_to(point(px(ox + lx), px(oy + ly)));
                    }
                }
                if let Ok(path) = pb.build() {
                    window.paint_path(path, traj_col);
                }
            }
        }
        RichSceneData::DomainColoring { image, .. } => {
            let _ = window.paint_image(
                bounds,
                bounds,
                Corners::default(),
                Arc::clone(image),
                0,
                false,
            );
            // Subtle white hairline Re/Im axes over the complex plane
            let axis_col = hsla(0.0, 0.0, 1.0, 0.45);
            let (ax, ay) = viewport.world_to_local(0.0, 0.0, w, h);
            if ay >= 0.0 && ay <= h {
                stroke_line(window, ox, oy + ay, ox + w, oy + ay, 1.1, axis_col);
            }
            if ax >= 0.0 && ax <= w {
                stroke_line(window, ox + ax, oy, ox + ax, oy + h, 1.1, axis_col);
            }
        }
        RichSceneData::LpPolytope {
            polygon, optimum, ..
        } => {
            let mut max_x = 6.0_f64;
            let mut max_y = 6.0_f64;
            for &(px_v, py_v) in polygon {
                max_x = max_x.max(px_v * 1.25);
                max_y = max_y.max(py_v * 1.25);
            }
            let vp = PlotViewport {
                kind: SceneKind::LpPolytope,
                x_min: -max_x * 0.12,
                x_max: max_x,
                y_min: -max_y * 0.12,
                y_max: max_y,
                theta_min: 0.0,
                theta_max: std::f64::consts::TAU,
            };
            let axis_col = to_gpui(theme.colors.muted.with_alpha(0.6));
            let (ax, ay) = vp.world_to_local(0.0, 0.0, w, h);
            stroke_line(window, ox, oy + ay, ox + w, oy + ay, 1.3, axis_col);
            stroke_line(window, ox + ax, oy, ox + ax, oy + h, 1.3, axis_col);

            if polygon.len() >= 3 {
                let mut pb = PathBuilder::fill();
                for (i, &(vx, vy)) in polygon.iter().enumerate() {
                    let (lx, ly) = vp.world_to_local(vx, vy, w, h);
                    if i == 0 {
                        pb.move_to(point(px(ox + lx), px(oy + ly)));
                    } else {
                        pb.line_to(point(px(ox + lx), px(oy + ly)));
                    }
                }
                pb.close();
                if let Ok(path) = pb.build() {
                    window.paint_path(path, to_gpui(theme.plot[0].with_alpha(0.28)));
                }
                let border_col = to_gpui(theme.plot[0]);
                for i in 0..polygon.len() {
                    let a = polygon[i];
                    let b = polygon[(i + 1) % polygon.len()];
                    let (x0, y0) = vp.world_to_local(a.0, a.1, w, h);
                    let (x1, y1) = vp.world_to_local(b.0, b.1, w, h);
                    stroke_line(window, ox + x0, oy + y0, ox + x1, oy + y1, 2.2, border_col);
                }
                for &(vx, vy) in polygon {
                    let (lx, ly) = vp.world_to_local(vx, vy, w, h);
                    window.paint_quad(fill(
                        Bounds::new(
                            point(px(ox + lx - 4.0), px(oy + ly - 4.0)),
                            size(px(8.0), px(8.0)),
                        ),
                        border_col,
                    ));
                }
            }
            if let Some((ox_v, oy_v)) = optimum {
                let (lx, ly) = vp.world_to_local(*ox_v, *oy_v, w, h);
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(ox + lx - 6.0), px(oy + ly - 6.0)),
                        size(px(12.0), px(12.0)),
                    ),
                    to_gpui(theme.plot[1]),
                ));
            }
        }
        RichSceneData::ModularEC { p, points, .. } => {
            let pad = 28.0_f32;
            let uw = (w - 2.0 * pad).max(40.0);
            let uh = (h - 2.0 * pad).max(40.0);
            let side = uw.min(uh);
            let gx0 = ox + (w - side) * 0.5;
            let gy0 = oy + (h - side) * 0.5;
            let pf = (*p as f32).max(2.0);
            let grid_col = to_gpui(theme.colors.text.with_alpha(0.10));

            let step = if *p <= 29 { 1 } else { (*p / 16).max(1) };
            let mut k = 0u64;
            while k <= *p {
                let f = (k as f32) / pf;
                stroke_line(
                    window,
                    gx0 + f * side,
                    gy0,
                    gx0 + f * side,
                    gy0 + side,
                    1.0,
                    grid_col,
                );
                stroke_line(
                    window,
                    gx0,
                    gy0 + f * side,
                    gx0 + side,
                    gy0 + f * side,
                    1.0,
                    grid_col,
                );
                k += step;
            }
            // Horizontal symmetry axis y = p / 2
            let sym_y = gy0 + side * 0.5;
            stroke_line(
                window,
                gx0,
                sym_y,
                gx0 + side,
                sym_y,
                1.3,
                to_gpui(theme.plot[1].with_alpha(0.45)),
            );

            let dot_col = to_gpui(theme.plot[0]);
            let dot_r = if *p <= 29 { 5.0_f32 } else { 3.0_f32 };
            for &(x_i, y_i) in points {
                let px_x = gx0 + ((x_i as f32 + 0.5) / pf) * side;
                let px_y = gy0 + side - ((y_i as f32 + 0.5) / pf) * side;
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(px_x - dot_r), px(px_y - dot_r)),
                        size(px(dot_r * 2.0), px(dot_r * 2.0)),
                    ),
                    dot_col,
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_rich_scenes_compile_all_six_sprint12_modes() {
        let vp = PlotViewport::default();
        assert!(matches!(
            compile_rich_scene(SceneKind::Surface3D, "x^2 - y^2", &vp).unwrap(),
            RichSceneData::Surface3D { .. }
        ));
        assert!(matches!(
            compile_rich_scene(SceneKind::Frenet3D, "[cos(t), sin(t), t/3]", &vp).unwrap(),
            RichSceneData::Frenet3D { .. }
        ));
        assert!(matches!(
            compile_rich_scene(SceneKind::VectorField, "[-y, x]", &vp).unwrap(),
            RichSceneData::VectorField {
                is_phase: false,
                ..
            }
        ));
        let phase = compile_rich_scene(SceneKind::PhasePortrait, "[y, -sin(x)]", &vp).unwrap();
        match phase {
            RichSceneData::VectorField {
                is_phase,
                streamlines,
                ..
            } => {
                assert!(is_phase && !streamlines.is_empty());
            }
            _ => panic!("expected PhasePortrait"),
        }
        assert!(matches!(
            compile_rich_scene(SceneKind::DomainColoring, "(z^2 - 1)/(z^2 + 1)", &vp).unwrap(),
            RichSceneData::DomainColoring { .. }
        ));
        let lp = compile_rich_scene(
            SceneKind::LpPolytope,
            "[[1, 0, 4], [0, 2, 12], [3, 2, 18]]",
            &vp,
        )
        .unwrap();
        match lp {
            RichSceneData::LpPolytope { polygon, .. } => assert_eq!(polygon.len(), 5),
            _ => panic!("expected LpPolytope"),
        }
        let ec = compile_rich_scene(SceneKind::ModularEC, "17, 2, 2", &vp).unwrap();
        match ec {
            RichSceneData::ModularEC { order, .. } => assert_eq!(order, 19),
            _ => panic!("expected ModularEC"),
        }
    }
}
