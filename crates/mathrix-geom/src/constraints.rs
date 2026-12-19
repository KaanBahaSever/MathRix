//! 2D/3D geometric constraint solver via analytic-Jacobian Levenberg–Marquardt.

use crate::GeomError;

/// 2D point coordinate.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Point2 {
    pub x: f64,
    pub y: f64,
}

impl Point2 {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// 3D point coordinate.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Point3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Point3 {
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }
}

/// Geometric constraint applied to point indices inside a [`ConstraintSystem`].
#[derive(Clone, Debug, PartialEq)]
pub enum Constraint {
    /// Pin 2D point `p` to `(x, y)`.
    Fixed2 { p: usize, x: f64, y: f64 },
    /// Pin 3D point `p` to `(x, y, z)`.
    Fixed3 { p: usize, x: f64, y: f64, z: f64 },
    /// Euclidean distance between 2D points `a` and `b` equals `dist`.
    Distance2 { a: usize, b: usize, dist: f64 },
    /// Euclidean distance between 3D points `a` and `b` equals `dist`.
    Distance3 { a: usize, b: usize, dist: f64 },
    /// Interior angle `∠abc` (radians in `[0, π]`) equals `rad`.
    Angle2 {
        a: usize,
        b: usize,
        c: usize,
        rad: f64,
    },
    /// Segments `ab` and `cd` are perpendicular (`(b - a) · (d - c) = 0`).
    Perpendicular2 {
        a: usize,
        b: usize,
        c: usize,
        d: usize,
    },
    /// Segments `ab` and `cd` are parallel (`(b - a) × (d - c) = 0`).
    Parallel2 {
        a: usize,
        b: usize,
        c: usize,
        d: usize,
    },
    /// Point `p` lies on the line through `a` and `b`.
    PointOnLine2 { p: usize, a: usize, b: usize },
    /// Point `p` lies on the circle centered at `center` with `radius`.
    PointOnCircle2 {
        p: usize,
        center: usize,
        radius: f64,
    },
    /// Circle `(center, radius)` is tangent to the line through `a` and `b`.
    CircleTangentLine2 {
        center: usize,
        radius: f64,
        a: usize,
        b: usize,
    },
    /// Circle `(c1, r1)` is tangent to circle `(c2, r2)` (`external = true` ⇒ `r1 + r2`, else `|r1 - r2|`).
    CircleTangentCircle2 {
        c1: usize,
        r1: f64,
        c2: usize,
        r2: f64,
        external: bool,
    },
}

impl Constraint {
    const fn residual_count(&self) -> usize {
        match self {
            Self::Fixed2 { .. } => 2,
            Self::Fixed3 { .. } => 3,
            Self::Distance2 { .. }
            | Self::Distance3 { .. }
            | Self::Angle2 { .. }
            | Self::Perpendicular2 { .. }
            | Self::Parallel2 { .. }
            | Self::PointOnLine2 { .. }
            | Self::PointOnCircle2 { .. }
            | Self::CircleTangentLine2 { .. }
            | Self::CircleTangentCircle2 { .. } => 1,
        }
    }
}

/// Configuration for the Levenberg–Marquardt solver.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct LmOptions {
    pub max_iter: usize,
    pub tol: f64,
    pub initial_lambda: f64,
}

impl Default for LmOptions {
    fn default() -> Self {
        Self {
            max_iter: 200,
            tol: 1e-12,
            initial_lambda: 1e-3,
        }
    }
}

/// Solution returned by [`ConstraintSystem::solve_lm`].
#[derive(Clone, Debug, PartialEq)]
pub struct LmSolution {
    pub dim: usize,
    pub coords: Vec<f64>,
    pub residual_norm: f64,
    pub iterations: usize,
    pub converged: bool,
}

impl LmSolution {
    /// Extracts solved 2D points (for 2D systems).
    pub fn points2(&self) -> Vec<Point2> {
        self.coords
            .chunks_exact(2)
            .map(|c| Point2::new(c[0], c[1]))
            .collect()
    }

    /// Extracts solved 3D points (for 3D systems).
    pub fn points3(&self) -> Vec<Point3> {
        self.coords
            .chunks_exact(3)
            .map(|c| Point3::new(c[0], c[1], c[2]))
            .collect()
    }
}

/// 2D or 3D geometric constraint system.
#[derive(Clone, Debug)]
pub struct ConstraintSystem {
    dim: usize,
    num_points: usize,
    initial: Vec<f64>,
    constraints: Vec<Constraint>,
}

impl ConstraintSystem {
    /// Creates a new 2D constraint system initialized at `points`.
    pub fn new_2d(points: &[Point2]) -> Self {
        let mut initial = Vec::with_capacity(points.len() * 2);
        for p in points {
            initial.push(p.x);
            initial.push(p.y);
        }
        Self {
            dim: 2,
            num_points: points.len(),
            initial,
            constraints: Vec::new(),
        }
    }

    /// Creates a new 3D constraint system initialized at `points`.
    pub fn new_3d(points: &[Point3]) -> Self {
        let mut initial = Vec::with_capacity(points.len() * 3);
        for p in points {
            initial.push(p.x);
            initial.push(p.y);
            initial.push(p.z);
        }
        Self {
            dim: 3,
            num_points: points.len(),
            initial,
            constraints: Vec::new(),
        }
    }

    /// Adds a constraint to the system.
    pub fn add_constraint(&mut self, c: Constraint) -> Result<(), GeomError> {
        self.validate_constraint(&c)?;
        self.constraints.push(c);
        Ok(())
    }

    fn validate_point(&self, idx: usize) -> Result<(), GeomError> {
        if idx >= self.num_points {
            return Err(GeomError::InvalidConstraint(format!(
                "point index {idx} out of range (num_points = {})",
                self.num_points
            )));
        }
        Ok(())
    }

    fn validate_constraint(&self, c: &Constraint) -> Result<(), GeomError> {
        match *c {
            Constraint::Fixed2 { p, x, y } => {
                if self.dim != 2 {
                    return Err(GeomError::InvalidConstraint(
                        "Fixed2 requires a 2D system".to_owned(),
                    ));
                }
                if !x.is_finite() || !y.is_finite() {
                    return Err(GeomError::InvalidConstraint(
                        "coordinates must be finite".to_owned(),
                    ));
                }
                self.validate_point(p)
            }
            Constraint::Fixed3 { p, x, y, z } => {
                if self.dim != 3 {
                    return Err(GeomError::InvalidConstraint(
                        "Fixed3 requires a 3D system".to_owned(),
                    ));
                }
                if !x.is_finite() || !y.is_finite() || !z.is_finite() {
                    return Err(GeomError::InvalidConstraint(
                        "coordinates must be finite".to_owned(),
                    ));
                }
                self.validate_point(p)
            }
            Constraint::Distance2 { a, b, dist } => {
                if self.dim != 2 || !dist.is_finite() || dist < 0.0 {
                    return Err(GeomError::InvalidConstraint(
                        "Distance2 requires a 2D system and finite non-negative distance"
                            .to_owned(),
                    ));
                }
                self.validate_point(a)?;
                self.validate_point(b)
            }
            Constraint::Distance3 { a, b, dist } => {
                if self.dim != 3 || !dist.is_finite() || dist < 0.0 {
                    return Err(GeomError::InvalidConstraint(
                        "Distance3 requires a 3D system and finite non-negative distance"
                            .to_owned(),
                    ));
                }
                self.validate_point(a)?;
                self.validate_point(b)
            }
            Constraint::Angle2 { a, b, c, rad } => {
                if self.dim != 2 || !rad.is_finite() {
                    return Err(GeomError::InvalidConstraint(
                        "Angle2 requires a 2D system and finite angle".to_owned(),
                    ));
                }
                self.validate_point(a)?;
                self.validate_point(b)?;
                self.validate_point(c)
            }
            Constraint::Perpendicular2 { a, b, c, d } | Constraint::Parallel2 { a, b, c, d } => {
                if self.dim != 2 {
                    return Err(GeomError::InvalidConstraint(
                        "2D segment constraint requires a 2D system".to_owned(),
                    ));
                }
                self.validate_point(a)?;
                self.validate_point(b)?;
                self.validate_point(c)?;
                self.validate_point(d)
            }
            Constraint::PointOnLine2 { p, a, b } => {
                if self.dim != 2 {
                    return Err(GeomError::InvalidConstraint(
                        "PointOnLine2 requires a 2D system".to_owned(),
                    ));
                }
                self.validate_point(p)?;
                self.validate_point(a)?;
                self.validate_point(b)
            }
            Constraint::PointOnCircle2 { p, center, radius } => {
                if self.dim != 2 || !radius.is_finite() || radius < 0.0 {
                    return Err(GeomError::InvalidConstraint(
                        "PointOnCircle2 requires a 2D system and non-negative radius".to_owned(),
                    ));
                }
                self.validate_point(p)?;
                self.validate_point(center)
            }
            Constraint::CircleTangentLine2 {
                center,
                radius,
                a,
                b,
            } => {
                if self.dim != 2 || !radius.is_finite() || radius < 0.0 {
                    return Err(GeomError::InvalidConstraint(
                        "CircleTangentLine2 requires a 2D system and non-negative radius"
                            .to_owned(),
                    ));
                }
                self.validate_point(center)?;
                self.validate_point(a)?;
                self.validate_point(b)
            }
            Constraint::CircleTangentCircle2 {
                c1,
                r1,
                c2,
                r2,
                external: _,
            } => {
                if self.dim != 2 || !r1.is_finite() || !r2.is_finite() || r1 < 0.0 || r2 < 0.0 {
                    return Err(GeomError::InvalidConstraint(
                        "CircleTangentCircle2 requires a 2D system and non-negative radii"
                            .to_owned(),
                    ));
                }
                self.validate_point(c1)?;
                self.validate_point(c2)
            }
        }
    }

    /// Evaluates residual vector `r(x)` and dense row-major analytic Jacobian `J(x)` (`m × n`).
    pub fn eval_residuals_and_jacobian(&self, x: &[f64]) -> (Vec<f64>, Vec<f64>) {
        let n = x.len();
        let m: usize = self
            .constraints
            .iter()
            .map(Constraint::residual_count)
            .sum();
        let mut r = vec![0.0; m];
        let mut j = vec![0.0; m * n];
        let mut row = 0usize;

        for c in &self.constraints {
            match *c {
                Constraint::Fixed2 { p, x: tx, y: ty } => {
                    let i = p * 2;
                    r[row] = x[i] - tx;
                    j[row * n + i] = 1.0;
                    row += 1;
                    r[row] = x[i + 1] - ty;
                    j[row * n + i + 1] = 1.0;
                    row += 1;
                }
                Constraint::Fixed3 {
                    p,
                    x: tx,
                    y: ty,
                    z: tz,
                } => {
                    let i = p * 3;
                    r[row] = x[i] - tx;
                    j[row * n + i] = 1.0;
                    row += 1;
                    r[row] = x[i + 1] - ty;
                    j[row * n + i + 1] = 1.0;
                    row += 1;
                    r[row] = x[i + 2] - tz;
                    j[row * n + i + 2] = 1.0;
                    row += 1;
                }
                Constraint::Distance2 { a, b, dist } => {
                    eval_dist2(x, a, b, dist, n, row, &mut r, &mut j);
                    row += 1;
                }
                Constraint::Distance3 { a, b, dist } => {
                    let ia = a * 3;
                    let ib = b * 3;
                    let dx = x[ib] - x[ia];
                    let dy = x[ib + 1] - x[ia + 1];
                    let dz = x[ib + 2] - x[ia + 2];
                    let len = (dx * dx + dy * dy + dz * dz).sqrt();
                    if len > 1e-14 {
                        r[row] = len - dist;
                        let inv = 1.0 / len;
                        j[row * n + ia] = -dx * inv;
                        j[row * n + ia + 1] = -dy * inv;
                        j[row * n + ia + 2] = -dz * inv;
                        j[row * n + ib] = dx * inv;
                        j[row * n + ib + 1] = dy * inv;
                        j[row * n + ib + 2] = dz * inv;
                    } else {
                        r[row] = -dist;
                    }
                    row += 1;
                }
                Constraint::Angle2 { a, b, c, rad } => {
                    let ia = a * 2;
                    let ib = b * 2;
                    let ic = c * 2;
                    let ux = x[ia] - x[ib];
                    let uy = x[ia + 1] - x[ib + 1];
                    let vx = x[ic] - x[ib];
                    let vy = x[ic + 1] - x[ib + 1];
                    let lu2 = ux * ux + uy * uy;
                    let lv2 = vx * vx + vy * vy;
                    let lu = lu2.sqrt();
                    let lv = lv2.sqrt();
                    if lu > 1e-14 && lv > 1e-14 {
                        let dot = ux * vx + uy * vy;
                        let denom = lu * lv;
                        r[row] = dot / denom - rad.cos();
                        let dux = (vx - (dot / lu2) * ux) / denom;
                        let duy = (vy - (dot / lu2) * uy) / denom;
                        let dvx = (ux - (dot / lv2) * vx) / denom;
                        let dvy = (uy - (dot / lv2) * vy) / denom;
                        j[row * n + ia] += dux;
                        j[row * n + ia + 1] += duy;
                        j[row * n + ic] += dvx;
                        j[row * n + ic + 1] += dvy;
                        j[row * n + ib] -= dux + dvx;
                        j[row * n + ib + 1] -= duy + dvy;
                    } else {
                        // Degenerate coincident ray: return strictly non-zero penalty so
                        // coincident points NEVER masquerade as a 0-residual solution (e.g. `rad = pi/2`)!
                        r[row] = 1.0 + rad.cos().abs();
                    }
                    row += 1;
                }
                Constraint::Perpendicular2 { a, b, c, d } => {
                    let ia = a * 2;
                    let ib = b * 2;
                    let ic = c * 2;
                    let id = d * 2;
                    let ux = x[ib] - x[ia];
                    let uy = x[ib + 1] - x[ia + 1];
                    let vx = x[id] - x[ic];
                    let vy = x[id + 1] - x[ic + 1];
                    r[row] = ux * vx + uy * vy;
                    j[row * n + ia] -= vx;
                    j[row * n + ia + 1] -= vy;
                    j[row * n + ib] += vx;
                    j[row * n + ib + 1] += vy;
                    j[row * n + ic] -= ux;
                    j[row * n + ic + 1] -= uy;
                    j[row * n + id] += ux;
                    j[row * n + id + 1] += uy;
                    row += 1;
                }
                Constraint::Parallel2 { a, b, c, d } => {
                    let ia = a * 2;
                    let ib = b * 2;
                    let ic = c * 2;
                    let id = d * 2;
                    let ux = x[ib] - x[ia];
                    let uy = x[ib + 1] - x[ia + 1];
                    let vx = x[id] - x[ic];
                    let vy = x[id + 1] - x[ic + 1];
                    r[row] = ux * vy - uy * vx;
                    j[row * n + ia] -= vy;
                    j[row * n + ia + 1] += vx;
                    j[row * n + ib] += vy;
                    j[row * n + ib + 1] -= vx;
                    j[row * n + ic] += uy;
                    j[row * n + ic + 1] -= ux;
                    j[row * n + id] -= uy;
                    j[row * n + id + 1] += ux;
                    row += 1;
                }
                Constraint::PointOnLine2 { p, a, b } => {
                    let ip = p * 2;
                    let ia = a * 2;
                    let ib = b * 2;
                    let ux = x[ip] - x[ia];
                    let uy = x[ip + 1] - x[ia + 1];
                    let vx = x[ib] - x[ia];
                    let vy = x[ib + 1] - x[ia + 1];
                    r[row] = ux * vy - uy * vx;
                    j[row * n + ip] += vy;
                    j[row * n + ip + 1] -= vx;
                    j[row * n + ib] -= uy;
                    j[row * n + ib + 1] += ux;
                    j[row * n + ia] += uy - vy;
                    j[row * n + ia + 1] += vx - ux;
                    row += 1;
                }
                Constraint::PointOnCircle2 { p, center, radius } => {
                    eval_dist2(x, center, p, radius, n, row, &mut r, &mut j);
                    row += 1;
                }
                Constraint::CircleTangentLine2 {
                    center,
                    radius,
                    a,
                    b,
                } => {
                    // `d^2 - radius^2 = cross^2 / len^2 - radius^2 = 0` where
                    // `cross = (cx - ax)(by - ay) - (cy - ay)(bx - ax)`, `len^2 = dx^2 + dy^2`.
                    let ic = center * 2;
                    let ia = a * 2;
                    let ib = b * 2;
                    let ux = x[ic] - x[ia];
                    let uy = x[ic + 1] - x[ia + 1];
                    let dx = x[ib] - x[ia];
                    let dy = x[ib + 1] - x[ia + 1];
                    let len2 = dx * dx + dy * dy;
                    if len2 > 1e-24 {
                        let cross = ux * dy - uy * dx;
                        let len = len2.sqrt();
                        let sign = if cross >= 0.0 { 1.0 } else { -1.0 };
                        // Signed perpendicular distance residual: `sign * cross / len - radius`.
                        r[row] = sign * cross / len - radius;
                        let d_dcross = sign / len;
                        let d_ddx_len = -sign * cross * dx / (len2 * len);
                        let d_ddy_len = -sign * cross * dy / (len2 * len);

                        // ∂cross/∂c = (dy, -dx)
                        j[row * n + ic] += d_dcross * dy;
                        j[row * n + ic + 1] += d_dcross * (-dx);
                        // ∂cross/∂b = (-uy, ux), plus length derivative
                        j[row * n + ib] += d_dcross * (-uy) + d_ddx_len;
                        j[row * n + ib + 1] += d_dcross * ux + d_ddy_len;
                        // ∂cross/∂a = (uy - dy, dx - ux), minus length derivative
                        j[row * n + ia] += d_dcross * (uy - dy) - d_ddx_len;
                        j[row * n + ia + 1] += d_dcross * (dx - ux) - d_ddy_len;
                    } else {
                        r[row] = -radius;
                    }
                    row += 1;
                }
                Constraint::CircleTangentCircle2 {
                    c1,
                    r1,
                    c2,
                    r2,
                    external,
                } => {
                    let target = if external { r1 + r2 } else { (r1 - r2).abs() };
                    eval_dist2(x, c1, c2, target, n, row, &mut r, &mut j);
                    row += 1;
                }
            }
        }
        (r, j)
    }

    /// Solves the geometric constraint system using Levenberg–Marquardt with analytic Jacobians.
    pub fn solve_lm(&self, opts: LmOptions) -> Result<LmSolution, GeomError> {
        let n = self.initial.len();
        if n == 0 || self.constraints.is_empty() {
            return Err(GeomError::InvalidConstraint(
                "constraint system must contain at least one point and one constraint".to_owned(),
            ));
        }

        let sol = self.run_lm_from(&self.initial, opts);
        if sol.converged || !self.has_coincident_points(&self.initial) {
            return Ok(sol);
        }

        // Coincident starting points can sit on a zero-Jacobian saddle (e.g. `dist(0, 1, 5)` from
        // `[[0, 0], [0, 0]]`); retry once from a tiny deterministic perturbation!
        let mut perturbed = self.initial.clone();
        for (k, v) in perturbed.iter_mut().enumerate() {
            let phase = ((k + 1) as f64) * 1.618_033_988_749_895;
            *v += 1e-3 * phase.sin() + 1e-4 * phase.cos();
        }
        let retry = self.run_lm_from(&perturbed, opts);
        if retry.residual_norm < sol.residual_norm {
            Ok(retry)
        } else {
            Ok(sol)
        }
    }

    fn has_coincident_points(&self, coords: &[f64]) -> bool {
        let d = self.dim;
        for i in 0..self.num_points {
            for j in (i + 1)..self.num_points {
                let mut dist2 = 0.0;
                for c in 0..d {
                    let delta = coords[i * d + c] - coords[j * d + c];
                    dist2 += delta * delta;
                }
                if dist2 < 1e-24 {
                    return true;
                }
            }
        }
        false
    }

    fn run_lm_from(&self, start: &[f64], opts: LmOptions) -> LmSolution {
        let n = start.len();
        let mut x = start.to_vec();
        let (mut r, mut j) = self.eval_residuals_and_jacobian(&x);
        let mut norm = l2_norm(&r);
        let mut lambda = opts.initial_lambda;

        if norm <= opts.tol {
            return LmSolution {
                dim: self.dim,
                coords: x,
                residual_norm: norm,
                iterations: 0,
                converged: true,
            };
        }

        let mut iter = 0usize;
        while iter < opts.max_iter {
            iter += 1;
            let m = r.len();
            // Form `A = J^T J` and `g = -J^T r`.
            let mut jtj = vec![0.0; n * n];
            let mut rhs = vec![0.0; n];
            for (row, &rv) in r.iter().enumerate().take(m) {
                let row_off = row * n;
                for col_i in 0..n {
                    let ji = j[row_off + col_i];
                    if ji == 0.0 {
                        continue;
                    }
                    rhs[col_i] -= ji * rv;
                    for col_k in col_i..n {
                        jtj[col_i * n + col_k] += ji * j[row_off + col_k];
                    }
                }
            }
            for col_i in 0..n {
                for col_k in 0..col_i {
                    jtj[col_i * n + col_k] = jtj[col_k * n + col_i];
                }
            }

            let mut accepted = false;
            for _attempt in 0..16 {
                let mut a_mat = jtj.clone();
                for d in 0..n {
                    let diag = a_mat[d * n + d].abs().max(1.0);
                    a_mat[d * n + d] += lambda * diag;
                }
                let Some(dx) = solve_dense_linear(&mut a_mat, &rhs, n) else {
                    lambda = (lambda * 10.0).min(1e12);
                    continue;
                };
                let mut cand = x.clone();
                for k in 0..n {
                    cand[k] += dx[k];
                }
                let (cand_r, cand_j) = self.eval_residuals_and_jacobian(&cand);
                let cand_norm = l2_norm(&cand_r);
                if cand_norm.is_finite() && cand_norm < norm {
                    let step_norm = l2_norm(&dx);
                    x = cand;
                    r = cand_r;
                    j = cand_j;
                    norm = cand_norm;
                    lambda = (lambda * 0.3).max(1e-14);
                    accepted = true;
                    if norm <= opts.tol || step_norm <= 1e-15 {
                        return LmSolution {
                            dim: self.dim,
                            coords: x,
                            residual_norm: norm,
                            iterations: iter,
                            converged: norm <= opts.tol.max(1e-10),
                        };
                    }
                    break;
                }
                lambda = (lambda * 5.0).min(1e12);
            }
            if !accepted {
                break;
            }
        }

        LmSolution {
            dim: self.dim,
            coords: x,
            residual_norm: norm,
            iterations: iter,
            converged: norm <= opts.tol.max(1e-10),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_dist2(
    x: &[f64],
    a: usize,
    b: usize,
    dist: f64,
    n: usize,
    row: usize,
    r: &mut [f64],
    j: &mut [f64],
) {
    let ia = a * 2;
    let ib = b * 2;
    let dx = x[ib] - x[ia];
    let dy = x[ib + 1] - x[ia + 1];
    let len = dx.hypot(dy);
    if len > 1e-14 {
        r[row] = len - dist;
        let inv = 1.0 / len;
        j[row * n + ia] -= dx * inv;
        j[row * n + ia + 1] -= dy * inv;
        j[row * n + ib] += dx * inv;
        j[row * n + ib + 1] += dy * inv;
    } else {
        r[row] = -dist;
    }
}

fn l2_norm(v: &[f64]) -> f64 {
    v.iter().map(|x| x * x).sum::<f64>().sqrt()
}

/// Dense Gaussian elimination with partial pivoting (`A x = b`).
fn solve_dense_linear(a: &mut [f64], b: &[f64], n: usize) -> Option<Vec<f64>> {
    let mut rhs = b.to_vec();
    for col in 0..n {
        let mut pivot_row = col;
        let mut pivot_abs = a[col * n + col].abs();
        for row in (col + 1)..n {
            let v = a[row * n + col].abs();
            if v > pivot_abs {
                pivot_abs = v;
                pivot_row = row;
            }
        }
        if !pivot_abs.is_finite() || pivot_abs < 1e-15 {
            return None;
        }
        if pivot_row != col {
            for k in col..n {
                a.swap(col * n + k, pivot_row * n + k);
            }
            rhs.swap(col, pivot_row);
        }
        let piv = a[col * n + col];
        for row in (col + 1)..n {
            let factor = a[row * n + col] / piv;
            if factor == 0.0 {
                continue;
            }
            a[row * n + col] = 0.0;
            for k in (col + 1)..n {
                a[row * n + k] -= factor * a[col * n + k];
            }
            rhs[row] -= factor * rhs[col];
        }
    }
    let mut sol = vec![0.0; n];
    for row in (0..n).rev() {
        let mut sum = rhs[row];
        for col in (row + 1)..n {
            sum -= a[row * n + col] * sol[col];
        }
        let val = sum / a[row * n + row];
        if !val.is_finite() {
            return None;
        }
        sol[row] = val;
    }
    Some(sol)
}
