//! Asymptote-safe 2D Cartesian (`y = f(x)`) and Polar (`r = f(θ)`) curve samplers backed by
//! [`Interval64`] pole and domain-break detection.

use crate::interval::Interval64;
use crate::vm::Program;

/// Maximum magnitude allowed for polar radii `|r(θ)|` before treating the curve as escaping to an
/// asymptote (prevents `r = tan(θ)` / `1/cos(θ)` from blowing out plot bounds while allowing
/// large smooth polar curves like `r = 20000`).
const POLAR_RADIUS_CAP: f64 = 1.0e9;

/// Output of [`sample_curve_2d`] and [`sample_polar_2d`], ready for GPUI `PathBuilder` rendering.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlotPolylines {
    /// Connected curve segments (`[x, y]` in world coordinates). Breaks cleanly at poles,
    /// vertical asymptotes, and domain boundaries.
    pub polylines: Vec<Vec<[f64; 2]>>,
    /// Approximate real zeros `[x_root, 0.0]` refined by bisection on continuous segments
    /// (populated by [`sample_curve_2d`]).
    pub roots: Vec<[f64; 2]>,
    /// World-space `[x_min, x_max]` bounding box of emitted points.
    pub x_bounds: [f64; 2],
    /// World-space `[y_min, y_max]` bounding box of emitted points.
    pub y_bounds: [f64; 2],
    /// Number of detected pole/asymptote/domain splits.
    pub discontinuity_count: usize,
}

/// Samples a 1-variable Cartesian curve `y = f(x)` over `[x_min, x_max]`, using [`Interval64`] on
/// every sub-interval `[x_i, x_{i+1}]` to split cleanly at poles (`1/(x-1)`, `tan(x)`) and domain
/// cutoffs (`ln(x)`, `sqrt(x)`).
///
/// Guarantees:
/// - **Never** connects two points across a detected pole or asymptote.
/// - Refines continuous sign-change zeros via bisection into [`PlotPolylines::roots`].
pub fn sample_curve_2d(
    prog: &Program,
    x_min: f64,
    x_max: f64,
    y_min: f64,
    y_max: f64,
    samples: usize,
) -> PlotPolylines {
    if !x_min.is_finite()
        || !x_max.is_finite()
        || !y_min.is_finite()
        || !y_max.is_finite()
        || x_min >= x_max
        || y_min >= y_max
    {
        return PlotPolylines::default();
    }

    let n = samples.clamp(8, 16_384);
    let dx = (x_max - x_min) / ((n - 1) as f64);
    let y_span = y_max - y_min;
    // Allow modest overshoot beyond the viewport so clipped curves enter/exit cleanly without
    // drawing massive off-screen spikes.
    let y_clip_lo = y_min - 2.0 * y_span;
    let y_clip_hi = y_max + 2.0 * y_span;

    let mut polylines: Vec<Vec<[f64; 2]>> = Vec::new();
    let mut current: Vec<[f64; 2]> = Vec::new();
    let mut roots: Vec<[f64; 2]> = Vec::new();
    let mut discontinuity_count = 0usize;

    let mut prev_x = f64::NAN;
    let mut prev_y = f64::NAN;
    let mut prev_finite = false;
    let mut prev_valid = false;

    for i in 0..n {
        let x = if i + 1 == n {
            x_max
        } else {
            x_min + (i as f64) * dx
        };
        let y = prog.eval_f64(&[x]);
        let finite = y.is_finite();
        let valid = finite && y >= y_clip_lo && y <= y_clip_hi;

        if i > 0 {
            let sub = Interval64::new(prev_x, x);
            let iv = prog.eval_interval(&[sub]);

            // When `partial_domain` triggers between two finite endpoints (e.g. `sqrt(x^2 - 0.0001)`
            // straddling `(-0.01, +0.01)`), probe interior points so we never bridge a NaN gap.
            let domain_gap = iv.partial_domain
                && prev_valid
                && valid
                && has_interior_domain_gap(prog, prev_x, x);

            // Check whether connecting `prev` -> `curr` crosses an asymptote / pole / domain break
            // or viewport clip boundary.
            let broken = iv.pole
                || iv.range.is_empty()
                || !iv.range.is_finite()
                || domain_gap
                || !valid
                || !prev_valid;

            if broken {
                // Only true mathematical discontinuities count toward `discontinuity_count`;
                // off-screen viewport clipping of a smooth curve (e.g. `y = x^2`) does NOT.
                if iv.pole || domain_gap || (prev_finite != finite) {
                    discontinuity_count += 1;
                }
                flush_polyline(&mut current, &mut polylines);
                if valid {
                    // Start a fresh segment at `x` (also check if `x` is a domain boundary root
                    // like `sqrt(0) = 0`).
                    current.push([x, y]);
                    if y == 0.0 {
                        push_root_dedup(&mut roots, x, dx);
                    }
                }
            } else {
                // Continuous finite interval `[prev_x, x]`.
                if current.is_empty() {
                    current.push([prev_x, prev_y]);
                }
                current.push([x, y]);

                // Root detection & 40-step bisection refinement on continuous brackets.
                if prev_y == 0.0 {
                    push_root_dedup(&mut roots, prev_x, dx);
                } else if y == 0.0 {
                    push_root_dedup(&mut roots, x, dx);
                } else if !iv.partial_domain
                    && ((prev_y < 0.0 && y > 0.0) || (prev_y > 0.0 && y < 0.0))
                    && let Some(rx) = bisect_root(prog, prev_x, prev_y, x)
                {
                    push_root_dedup(&mut roots, rx, dx);
                }
            }
        } else if valid {
            current.push([x, y]);
            if y == 0.0 {
                push_root_dedup(&mut roots, x, dx);
            }
        }

        prev_x = x;
        prev_y = y;
        prev_finite = finite;
        prev_valid = valid;
    }

    flush_polyline(&mut current, &mut polylines);

    let (x_bounds, y_bounds) = compute_bounds(&polylines, [x_min, x_max], [y_min, y_max]);
    PlotPolylines {
        polylines,
        roots,
        x_bounds,
        y_bounds,
        discontinuity_count,
    }
}

/// Samples a polar curve `r = f(θ)` for `θ ∈ [theta_min, theta_max]` (radians), faithfully
/// handling negative radii (`x = r cos θ`, `y = r sin θ` — essential for roses `r = cos(2θ)` and
/// inner-loop limaçons) and splitting cleanly at poles (`r = tan(θ)`, `1/cos(θ)`).
pub fn sample_polar_2d(
    prog: &Program,
    theta_min: f64,
    theta_max: f64,
    samples: usize,
) -> PlotPolylines {
    if !theta_min.is_finite() || !theta_max.is_finite() || theta_min >= theta_max {
        return PlotPolylines::default();
    }

    let n = samples.clamp(16, 16_384);
    let d_theta = (theta_max - theta_min) / ((n - 1) as f64);

    let mut polylines: Vec<Vec<[f64; 2]>> = Vec::new();
    let mut current: Vec<[f64; 2]> = Vec::new();
    let mut discontinuity_count = 0usize;

    let mut prev_t = f64::NAN;
    let mut prev_pt = [f64::NAN, f64::NAN];
    let mut prev_finite = false;
    let mut prev_valid = false;

    for i in 0..n {
        let theta = if i + 1 == n {
            theta_max
        } else {
            theta_min + (i as f64) * d_theta
        };
        let r = prog.eval_f64(&[theta]);
        let finite = r.is_finite();
        let valid = finite && r.abs() <= POLAR_RADIUS_CAP;
        let pt = if valid {
            [r * theta.cos(), r * theta.sin()]
        } else {
            [f64::NAN, f64::NAN]
        };

        if i > 0 {
            let sub = Interval64::new(prev_t, theta);
            let iv = prog.eval_interval(&[sub]);
            let exceeds_cap =
                iv.range.lo.abs() > POLAR_RADIUS_CAP || iv.range.hi.abs() > POLAR_RADIUS_CAP;
            let domain_gap = iv.partial_domain
                && prev_valid
                && valid
                && has_interior_domain_gap(prog, prev_t, theta);
            let broken = iv.pole
                || iv.range.is_empty()
                || !iv.range.is_finite()
                || exceeds_cap
                || domain_gap
                || !valid
                || !prev_valid;

            if broken {
                if iv.pole || exceeds_cap || domain_gap || (prev_finite != finite) {
                    discontinuity_count += 1;
                }
                flush_polyline(&mut current, &mut polylines);
                if valid {
                    current.push(pt);
                }
            } else {
                if current.is_empty() {
                    current.push(prev_pt);
                }
                current.push(pt);
            }
        } else if valid {
            current.push(pt);
        }

        prev_t = theta;
        prev_pt = pt;
        prev_finite = finite;
        prev_valid = valid;
    }

    flush_polyline(&mut current, &mut polylines);

    let (x_bounds, y_bounds) = compute_bounds(&polylines, [-1.0, 1.0], [-1.0, 1.0]);
    PlotPolylines {
        polylines,
        roots: Vec::new(),
        x_bounds,
        y_bounds,
        discontinuity_count,
    }
}

/// Probes 15 evenly spaced interior points on `(a, b)` when `partial_domain` fired between two
/// finite endpoints, catching narrow undefined holes such as `sqrt(x^2 - 0.0001)` across `0`.
fn has_interior_domain_gap(prog: &Program, a: f64, b: f64) -> bool {
    const PROBES: usize = 16;
    let span = b - a;
    for k in 1..PROBES {
        let t = a + span * ((k as f64) / (PROBES as f64));
        if !prog.eval_f64(&[t]).is_finite() {
            return true;
        }
    }
    false
}

fn flush_polyline(current: &mut Vec<[f64; 2]>, out: &mut Vec<Vec<[f64; 2]>>) {
    if current.len() >= 2 {
        out.push(std::mem::take(current));
    } else {
        current.clear();
    }
}

fn bisect_root(prog: &Program, mut a: f64, mut fa: f64, mut b: f64) -> Option<f64> {
    for _ in 0..40 {
        let mid = f64::midpoint(a, b);
        if mid.to_bits() == a.to_bits() || mid.to_bits() == b.to_bits() {
            break;
        }
        let fm = prog.eval_f64(&[mid]);
        if !fm.is_finite() {
            return None;
        }
        if fm == 0.0 {
            return Some(mid);
        }
        if (fa < 0.0 && fm > 0.0) || (fa > 0.0 && fm < 0.0) {
            b = mid;
        } else {
            a = mid;
            fa = fm;
        }
    }
    let root = f64::midpoint(a, b);
    // Double-check the final tiny bracket is pole-free.
    let check = prog.eval_interval(&[Interval64::new(a, b)]);
    if check.pole || check.range.is_empty() {
        return None;
    }
    Some(root)
}

fn push_root_dedup(roots: &mut Vec<[f64; 2]>, x: f64, dx: f64) {
    let tol = (dx * 0.25).max(f64::MIN_POSITIVE);
    if roots.iter().any(|r| (r[0] - x).abs() <= tol) {
        return;
    }
    let snap_zero = (dx * 1e-9).max(f64::MIN_POSITIVE);
    let clean_x = if x.abs() < snap_zero { 0.0 } else { x };
    roots.push([clean_x, 0.0]);
}

fn compute_bounds(
    polylines: &[Vec<[f64; 2]>],
    fallback_x: [f64; 2],
    fallback_y: [f64; 2],
) -> ([f64; 2], [f64; 2]) {
    let mut x_lo = f64::INFINITY;
    let mut x_hi = f64::NEG_INFINITY;
    let mut y_lo = f64::INFINITY;
    let mut y_hi = f64::NEG_INFINITY;

    for seg in polylines {
        for &[x, y] in seg {
            if x.is_finite() && y.is_finite() {
                if x < x_lo {
                    x_lo = x;
                }
                if x > x_hi {
                    x_hi = x;
                }
                if y < y_lo {
                    y_lo = y;
                }
                if y > y_hi {
                    y_hi = y;
                }
            }
        }
    }

    if x_lo.is_finite() && y_lo.is_finite() {
        let xb = if x_lo.to_bits() == x_hi.to_bits() {
            [x_lo - 1.0, x_hi + 1.0]
        } else {
            [x_lo, x_hi]
        };
        let yb = if y_lo.to_bits() == y_hi.to_bits() {
            [y_lo - 1.0, y_hi + 1.0]
        } else {
            [y_lo, y_hi]
        };
        (xb, yb)
    } else {
        (fallback_x, fallback_y)
    }
}
