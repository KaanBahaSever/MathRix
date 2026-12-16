//! Viewport transforms, nice axis ticks, polar grid geometry, pan/zoom math, and hover readouts
//! for `mathrix-plot` (`MIT OR Apache-2.0`).

use std::f64::consts::TAU;

use mathrix_ir::AngleMode;
use mathrix_proto::{PlotConfigDto, SceneKind};

/// Minimum viewport span allowed when zooming in (prevents IEEE-754 collapse).
pub const MIN_SPAN: f64 = 1e-9;

/// Maximum viewport span allowed when zooming out.
pub const MAX_SPAN: f64 = 1e9;

/// Clamps `[min, max]` to finite ordered bounds whose span stays strictly inside
/// `[MIN_SPAN.max(|center| * 1e-12), MAX_SPAN]`, preventing both `f64` ULP zero-span collapse
/// and `Inf` overflow in tick/canvas transforms.
fn clamp_axis(min: &mut f64, max: &mut f64, default_min: f64, default_max: f64) {
    if !min.is_finite() || !max.is_finite() || *max <= *min {
        *min = default_min;
        *max = default_max;
        return;
    }
    let span = *max - *min;
    if !span.is_finite() || span <= 0.0 {
        *min = default_min;
        *max = default_max;
        return;
    }
    let center = *min + 0.5 * span;
    if !center.is_finite() {
        *min = default_min;
        *max = default_max;
        return;
    }
    let min_span = MIN_SPAN.max(center.abs() * 1e-12);
    let clamped_span = span.clamp(min_span, MAX_SPAN);
    let lo = center - 0.5 * clamped_span;
    let hi = center + 0.5 * clamped_span;
    if !lo.is_finite() || !hi.is_finite() || hi <= lo || !(hi - lo).is_finite() {
        *min = default_min;
        *max = default_max;
        return;
    }
    *min = lo;
    *max = hi;
}

/// Active 2D Cartesian / `Polar2D` viewport bounds and interaction math.
#[derive(Clone, Debug, PartialEq)]
pub struct PlotViewport {
    pub kind: SceneKind,
    pub x_min: f64,
    pub x_max: f64,
    pub y_min: f64,
    pub y_max: f64,
    pub theta_min: f64,
    pub theta_max: f64,
}

impl Default for PlotViewport {
    fn default() -> Self {
        Self {
            kind: SceneKind::Curve2D,
            x_min: -10.0,
            x_max: 10.0,
            y_min: -6.0,
            y_max: 6.0,
            theta_min: 0.0,
            theta_max: TAU,
        }
    }
}

impl PlotViewport {
    /// Creates a sanitized viewport from a serialized [`PlotConfigDto`].
    pub fn from_config(cfg: &PlotConfigDto) -> Self {
        let mut vp = Self {
            kind: cfg.kind,
            x_min: cfg.x_min,
            x_max: cfg.x_max,
            y_min: cfg.y_min,
            y_max: cfg.y_max,
            theta_min: cfg.theta_min,
            theta_max: cfg.theta_max,
        };
        vp.sanitize();
        vp
    }

    /// Exports current viewport bounds back into a [`PlotConfigDto`] for `.mathrix` persistence.
    pub fn to_config(&self, expr: impl Into<String>) -> PlotConfigDto {
        PlotConfigDto {
            kind: self.kind,
            expr: expr.into(),
            x_min: self.x_min,
            x_max: self.x_max,
            y_min: self.y_min,
            y_max: self.y_max,
            theta_min: self.theta_min,
            theta_max: self.theta_max,
            ..PlotConfigDto::default()
        }
    }

    /// Resets viewport bounds to clean defaults for `kind`.
    pub fn reset_for_kind(&mut self, kind: SceneKind) {
        self.kind = kind;
        if kind == SceneKind::Polar2D {
            self.x_min = -4.0;
            self.x_max = 4.0;
            self.y_min = -4.0;
            self.y_max = 4.0;
            self.theta_min = 0.0;
            self.theta_max = TAU;
        } else {
            self.x_min = -10.0;
            self.x_max = 10.0;
            self.y_min = -6.0;
            self.y_max = 6.0;
            self.theta_min = 0.0;
            self.theta_max = TAU;
        }
    }

    /// Fits the viewport symmetrically around a polar bounding box `(min_x, max_x, min_y, max_y)`
    /// with 18% breathing room so polar curves (`cardioid`, `rose`, `spiral`, `circle`) stay
    /// visually circular and centered.
    pub fn fit_polar_bounds(&mut self, min_x: f64, max_x: f64, min_y: f64, max_y: f64) {
        if !(min_x.is_finite() && max_x.is_finite() && min_y.is_finite() && max_y.is_finite()) {
            self.reset_for_kind(SceneKind::Polar2D);
            return;
        }
        let max_abs = min_x
            .abs()
            .max(max_x.abs())
            .max(min_y.abs())
            .max(max_y.abs())
            .clamp(0.5, 1e6);
        let pad = (max_abs * 1.18).max(1.0);
        self.x_min = -pad;
        self.x_max = pad;
        self.y_min = -pad;
        self.y_max = pad;
        self.sanitize();
    }

    /// Adjusts a Cartesian viewport so all finite `roots` are visible with generous breathing room
    /// (e.g. solving `x - 50 = 0` opens centered around `x = 50` instead of a blank `[-10, 10]`).
    pub fn fit_roots(&mut self, roots: &[f64]) {
        if self.kind != SceneKind::Curve2D {
            return;
        }
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for &r in roots {
            if r.is_finite() {
                lo = lo.min(r);
                hi = hi.max(r);
            }
        }
        if !lo.is_finite() || !hi.is_finite() {
            return;
        }
        // Only adjust if any root falls outside the inner 85% of the current x-range.
        let margin = 0.075 * self.width_world();
        if lo >= self.x_min + margin && hi <= self.x_max - margin {
            return;
        }
        let span = (hi - lo).abs();
        let pad = (span * 0.35).max(5.0);
        self.x_min = lo - pad;
        self.x_max = hi + pad;
        let y_half = ((self.x_max - self.x_min) * 0.3).clamp(6.0, 1e6);
        self.y_min = -y_half;
        self.y_max = y_half;
        self.sanitize();
    }

    /// Ensures bounds are finite, strictly ordered, and clamped to representable spans.
    pub fn sanitize(&mut self) {
        let (dx_min, dx_max, dy_min, dy_max) = if self.kind == SceneKind::Polar2D {
            (-4.0, 4.0, -4.0, 4.0)
        } else {
            (-10.0, 10.0, -6.0, 6.0)
        };
        clamp_axis(&mut self.x_min, &mut self.x_max, dx_min, dx_max);
        clamp_axis(&mut self.y_min, &mut self.y_max, dy_min, dy_max);
        if !self.theta_min.is_finite()
            || !self.theta_max.is_finite()
            || self.theta_max <= self.theta_min
            || !(self.theta_max - self.theta_min).is_finite()
        {
            self.theta_min = 0.0;
            self.theta_max = TAU;
        }
    }

    /// Horizontal world span (`x_max - x_min`, guaranteed positive and finite after sanitize).
    #[inline]
    pub fn width_world(&self) -> f64 {
        (self.x_max - self.x_min).max(MIN_SPAN)
    }

    /// Vertical world span (`y_max - y_min`, guaranteed positive and finite after sanitize).
    #[inline]
    pub fn height_world(&self) -> f64 {
        (self.y_max - self.y_min).max(MIN_SPAN)
    }

    /// Computes isotropic pixel-per-world-unit transform parameters `(cx_world, cy_world, cx_px, cy_px, ppu)`
    /// for `Polar2D` so circles render as true circles regardless of drawer aspect ratio.
    #[inline]
    fn polar_metrics(&self, width: f32, height: f32) -> (f64, f64, f64, f64, f64) {
        let w = f64::from(width.max(1.0));
        let h = f64::from(height.max(1.0));
        let cx_world = self.x_min + 0.5 * self.width_world();
        let cy_world = self.y_min + 0.5 * self.height_world();
        let ppu = (w / self.width_world()).min(h / self.height_world());
        (cx_world, cy_world, 0.5 * w, 0.5 * h, ppu)
    }

    /// Maps world coordinate `(wx, wy)` to local canvas pixel `(px, py)`.
    ///
    /// For `Polar2D`, uses an isotropic scale centered in `(width, height)` so circles never
    /// distort into ellipses and 45° spokes draw at true 45°.
    #[inline]
    pub fn world_to_local(&self, wx: f64, wy: f64, width: f32, height: f32) -> (f32, f32) {
        if self.kind == SceneKind::Polar2D {
            let (cx_w, cy_w, cx_p, cy_p, ppu) = self.polar_metrics(width, height);
            let lx = cx_p + (wx - cx_w) * ppu;
            let ly = cy_p - (wy - cy_w) * ppu;
            return (lx as f32, ly as f32);
        }
        let u = (wx - self.x_min) / self.width_world();
        let v = (self.y_max - wy) / self.height_world();
        ((u as f32) * width, (v as f32) * height)
    }

    /// Maps local canvas pixel `(px, py)` back to world coordinate `(wx, wy)`.
    #[inline]
    pub fn local_to_world(&self, px: f32, py: f32, width: f32, height: f32) -> (f64, f64) {
        if self.kind == SceneKind::Polar2D {
            let (cx_w, cy_w, cx_p, cy_p, ppu) = self.polar_metrics(width, height);
            let wx = cx_w + (f64::from(px) - cx_p) / ppu;
            let wy = cy_w - (f64::from(py) - cy_p) / ppu;
            return (wx, wy);
        }
        let w = f64::from(width.max(1.0));
        let h = f64::from(height.max(1.0));
        let u = f64::from(px) / w;
        let v = f64::from(py) / h;
        let wx = self.x_min + u * self.width_world();
        let wy = self.y_max - v * self.height_world();
        (wx, wy)
    }

    /// Translates the viewport opposite to pointer drag `(dx_px, dy_px)`.
    pub fn pan_pixels(&mut self, dx_px: f32, dy_px: f32, width: f32, height: f32) {
        if width <= 1.0 || height <= 1.0 || !dx_px.is_finite() || !dy_px.is_finite() {
            return;
        }
        let (dx_world, dy_world) = if self.kind == SceneKind::Polar2D {
            let (_, _, _, _, ppu) = self.polar_metrics(width, height);
            (-f64::from(dx_px) / ppu, f64::from(dy_px) / ppu)
        } else {
            (
                -f64::from(dx_px) / f64::from(width) * self.width_world(),
                f64::from(dy_px) / f64::from(height) * self.height_world(),
            )
        };
        if !(dx_world.is_finite() && dy_world.is_finite()) {
            return;
        }
        self.x_min += dx_world;
        self.x_max += dx_world;
        self.y_min += dy_world;
        self.y_max += dy_world;
        self.sanitize();
    }

    /// Zooms the viewport around normalized cursor position `(u, v) ∈ [0, 1]^2`.
    /// `factor < 1.0` zooms in; `factor > 1.0` zooms out.
    pub fn zoom_at(&mut self, factor: f64, u: f64, v: f64) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let u = u.clamp(0.0, 1.0);
        let v = v.clamp(0.0, 1.0);
        let old_w = self.width_world();
        let old_h = self.height_world();
        let anchor_x = self.x_min + u * old_w;
        let anchor_y = self.y_max - v * old_h;
        let min_w = MIN_SPAN.max(anchor_x.abs() * 1e-12);
        let min_h = MIN_SPAN.max(anchor_y.abs() * 1e-12);
        let new_w = (old_w * factor).clamp(min_w, MAX_SPAN);
        let new_h = (old_h * factor).clamp(min_h, MAX_SPAN);
        self.x_min = anchor_x - u * new_w;
        self.x_max = self.x_min + new_w;
        self.y_max = anchor_y + v * new_h;
        self.y_min = self.y_max - new_h;
        self.sanitize();
    }

    /// Zooms around local canvas pixel `(local_x, local_y)` keeping the world point under the
    /// cursor invariant for both Cartesian and isotropic `Polar2D` viewports.
    pub fn zoom_at_local(
        &mut self,
        factor: f64,
        local_x: f32,
        local_y: f32,
        width: f32,
        height: f32,
    ) {
        if !factor.is_finite() || factor <= 0.0 || width <= 1.0 || height <= 1.0 {
            return;
        }
        if self.kind != SceneKind::Polar2D {
            let u = (f64::from(local_x) / f64::from(width)).clamp(0.0, 1.0);
            let v = (f64::from(local_y) / f64::from(height)).clamp(0.0, 1.0);
            self.zoom_at(factor, u, v);
            return;
        }
        // Isotropic Polar2D cursor-anchored zoom: scale uniform half-extent around cursor world pt.
        let (ax, ay) = self.local_to_world(local_x, local_y, width, height);
        let (cx_w, cy_w, cx_p, cy_p, old_ppu) = self.polar_metrics(width, height);
        let old_span = self.width_world().max(self.height_world());
        let min_span = MIN_SPAN.max(ax.abs().max(ay.abs()) * 1e-12);
        let new_span = (old_span * factor).clamp(min_span, MAX_SPAN);
        let scale = new_span / old_span;
        let new_ppu = old_ppu / scale;
        let new_cx = ax - (f64::from(local_x) - cx_p) / new_ppu;
        let new_cy = ay + (f64::from(local_y) - cy_p) / new_ppu;
        if new_cx.is_finite() && new_cy.is_finite() {
            let half = 0.5 * new_span;
            self.x_min = new_cx - half;
            self.x_max = new_cx + half;
            self.y_min = new_cy - half;
            self.y_max = new_cy + half;
            self.sanitize();
        } else {
            let _ = (cx_w, cy_w);
        }
    }

    /// Formats a clean hover readout for Cartesian `(x, y)` or Polar `(r, θ) · (x, y)` honoring
    /// the workspace [`AngleMode`].
    pub fn format_hover_with_angle(&self, wx: f64, wy: f64, angle: AngleMode) -> String {
        match self.kind {
            SceneKind::Polar2D => {
                let r = wx.hypot(wy);
                let theta = wy.atan2(wx).rem_euclid(TAU);
                let deg = theta.to_degrees();
                match angle {
                    AngleMode::Degree => {
                        format!("r = {r:.3}, θ = {deg:.1}° ({theta:.3} rad)  ·  ({wx:.3}, {wy:.3})")
                    }
                    AngleMode::Radian => {
                        format!("r = {r:.3}, θ = {theta:.3} rad ({deg:.1}°)  ·  ({wx:.3}, {wy:.3})")
                    }
                }
            }
            _ => format!("x = {wx:.4}, y = {wy:.4}"),
        }
    }

    /// Formats a clean hover readout (defaulting to radians-first for `Polar2D`).
    pub fn format_hover(&self, wx: f64, wy: f64) -> String {
        self.format_hover_with_angle(wx, wy, AngleMode::Radian)
    }
}

/// Computes clean 1-2-5 × 10^k tick positions strictly inside `[min, max]`.
///
/// Overflow-safe even for extreme inputs (`[-1e308, 1e308]`): returns empty instead of panicking.
pub fn nice_ticks(min: f64, max: f64, target_ticks: usize) -> Vec<f64> {
    if !(min.is_finite() && max.is_finite()) || max <= min || target_ticks == 0 {
        return Vec::new();
    }
    let span = max - min;
    if !span.is_finite() || span <= 0.0 {
        return Vec::new();
    }
    let raw_step = span / (target_ticks.max(2) as f64);
    let step = nice_step(raw_step);
    if !step.is_finite() || step <= 0.0 {
        return Vec::new();
    }
    let first_f = (min / step).ceil();
    let last_f = (max / step).floor();
    if !first_f.is_finite()
        || !last_f.is_finite()
        || first_f.abs() > 1e15
        || last_f.abs() > 1e15
        || last_f < first_f
    {
        return Vec::new();
    }
    let first = first_f as i64;
    let last = last_f as i64;
    let count = last.saturating_sub(first).saturating_add(1).clamp(0, 64) as usize;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let mut v = ((first.saturating_add(i as i64)) as f64) * step;
        if !v.is_finite() {
            continue;
        }
        if v.abs() < step * 1e-9 {
            v = 0.0;
        }
        out.push(v);
    }
    out
}

/// Computes concentric polar grid circle radii up to `max_r`.
pub fn polar_radii(max_r: f64, target_rings: usize) -> Vec<f64> {
    if !max_r.is_finite() || max_r <= 0.0 {
        return Vec::new();
    }
    let step = nice_step(max_r / (target_rings.max(2) as f64));
    if !step.is_finite() || step <= 0.0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut r = step;
    while r.is_finite() && r <= max_r * 1.001 && out.len() < 16 {
        out.push(r);
        r += step;
    }
    out
}

/// Canonical 12 polar spoke angles (every 30° = π/6) plus 45°/135°/225°/315° diagonals.
pub const POLAR_SPOKE_DEGREES: &[f64] = &[
    0.0, 30.0, 45.0, 60.0, 90.0, 120.0, 135.0, 150.0, 180.0, 210.0, 225.0, 240.0, 270.0, 300.0,
    315.0, 330.0,
];

/// Formats a compact numeric tick label (`−2`, `0`, `0.5`, `1.2e4`) using the typographic
/// minus sign `−` (`U+2212`) for clean mathematical readability.
pub fn format_tick_label(v: f64) -> String {
    if !v.is_finite() || v.abs() < 1e-12 {
        return "0".to_owned();
    }
    let sign = if v < 0.0 { "−" } else { "" };
    let mag = v.abs();
    if !(1e-3..1e5).contains(&mag) {
        return format!("{sign}{mag:.1e}");
    }
    let rounded = (mag * 1e6).round() / 1e6;
    if (rounded - rounded.round()).abs() < 1e-9 {
        format!("{sign}{}", rounded.round() as i64)
    } else {
        let s = format!("{rounded:.3}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        format!("{sign}{trimmed}")
    }
}

/// Liang-Barsky parametric segment clipping against an axis-aligned rectangle
/// `[min_x, max_x] × [min_y, max_y]`.
///
/// Prevents steep curves or vertical asymptotes (`1/(x-1)`, `tan(x)`) from projecting to huge
/// off-screen coordinates and painting outside the plot canvas over adjacent UI chrome.
#[allow(clippy::too_many_arguments)]
pub fn clip_segment_rect(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
) -> Option<(f32, f32, f32, f32)> {
    if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
        return None;
    }
    let (x0, y0, x1, y1) = (f64::from(x0), f64::from(y0), f64::from(x1), f64::from(y1));
    let (min_x, min_y, max_x, max_y) = (
        f64::from(min_x),
        f64::from(min_y),
        f64::from(max_x),
        f64::from(max_y),
    );
    let dx = x1 - x0;
    let dy = y1 - y0;
    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;

    let checks = [
        (-dx, x0 - min_x),
        (dx, max_x - x0),
        (-dy, y0 - min_y),
        (dy, max_y - y0),
    ];

    for (p, q) in checks {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return None;
                }
                if r > t0 {
                    t0 = r;
                }
            } else {
                if r < t0 {
                    return None;
                }
                if r < t1 {
                    t1 = r;
                }
            }
        }
    }

    if t0 > t1 {
        return None;
    }
    Some((
        (x0 + t0 * dx) as f32,
        (y0 + t0 * dy) as f32,
        (x0 + t1 * dx) as f32,
        (y0 + t1 * dy) as f32,
    ))
}

fn nice_step(raw: f64) -> f64 {
    if !raw.is_finite() || raw <= 0.0 {
        return 1.0;
    }
    let exp = raw.log10().floor();
    let base = 10f64.powf(exp);
    let frac = raw / base;
    let nice = if frac <= 1.5 {
        1.0
    } else if frac <= 3.0 {
        2.0
    } else if frac <= 7.0 {
        5.0
    } else {
        10.0
    };
    nice * base
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_world_local_roundtrip_and_cursor_anchored_zoom() {
        let mut vp = PlotViewport::default();
        let (px, py) = vp.world_to_local(2.5, -1.5, 500.0, 300.0);
        let (wx, wy) = vp.local_to_world(px, py, 500.0, 300.0);
        assert!((wx - 2.5).abs() < 1e-4);
        assert!((wy + 1.5).abs() < 1e-4);

        // Zooming at anchor (u=0.25, v=0.75) keeps anchor world point invariant!
        let (ax0, ay0) = vp.local_to_world(125.0, 225.0, 500.0, 300.0);
        vp.zoom_at(0.5, 0.25, 0.75);
        let (ax1, ay1) = vp.local_to_world(125.0, 225.0, 500.0, 300.0);
        assert!((ax0 - ax1).abs() < 1e-9);
        assert!((ay0 - ay1).abs() < 1e-9);
    }

    #[test]
    fn polar_viewport_maintains_isotropic_circle_aspect_ratio() {
        let mut vp = PlotViewport::default();
        vp.reset_for_kind(SceneKind::Polar2D);
        // Non-square 440×610 drawer canvas.
        let (cx, cy) = vp.world_to_local(0.0, 0.0, 440.0, 610.0);
        let (rx, ry) = vp.world_to_local(3.0, 0.0, 440.0, 610.0);
        let (tx, ty) = vp.world_to_local(0.0, 3.0, 440.0, 610.0);
        let dx_px = (rx - cx).abs();
        let dy_px = (cy - ty).abs();
        assert!(
            (dx_px - dy_px).abs() < 1e-3,
            "circle stretched: {dx_px} vs {dy_px}"
        );
        assert!((ry - cy).abs() < 1e-3);
        assert!((tx - cx).abs() < 1e-3);

        // Polar local_to_world roundtrip and cursor-anchored zoom_at_local!
        let (wx0, wy0) = vp.local_to_world(120.0, 200.0, 440.0, 610.0);
        vp.zoom_at_local(0.5, 120.0, 200.0, 440.0, 610.0);
        let (wx1, wy1) = vp.local_to_world(120.0, 200.0, 440.0, 610.0);
        assert!((wx0 - wx1).abs() < 1e-6);
        assert!((wy0 - wy1).abs() < 1e-6);
    }

    #[test]
    fn extreme_bounds_and_deep_pan_zoom_never_overflow_or_collapse() {
        // Regression for audit-ui-ux #3: [-1e308, 1e308] span = +Inf must NOT panic!
        assert!(nice_ticks(-1e308, 1e308, 8).is_empty());

        let mut vp = PlotViewport::from_config(&PlotConfigDto {
            kind: SceneKind::Curve2D,
            x_min: -1e308,
            x_max: 1e308,
            y_min: -1e308,
            y_max: 1e308,
            ..PlotConfigDto::default()
        });
        assert!(vp.width_world().is_finite() && vp.width_world() > 0.0);
        assert!(vp.height_world().is_finite() && vp.height_world() > 0.0);

        // Pan to 5e8 and zoom repeatedly: span must never collapse to 0.0!
        vp.x_min = 5e8 - 10.0;
        vp.x_max = 5e8 + 10.0;
        for _ in 0..80 {
            vp.zoom_at(0.1, 0.5, 0.5);
        }
        assert!(vp.width_world() > 0.0);
        let (lx, ly) = vp.world_to_local(5e8, 0.0, 400.0, 300.0);
        assert!(lx.is_finite() && ly.is_finite());
    }

    #[test]
    fn nice_ticks_and_polar_radii_produce_clean_intervals() {
        let ticks = nice_ticks(-10.0, 10.0, 8);
        assert!(ticks.contains(&0.0));
        assert!(ticks.len() >= 4 && ticks.len() <= 16);

        let rings = polar_radii(4.0, 4);
        assert!(!rings.is_empty());
        assert!((rings[0] - 1.0).abs() < 1e-9);
    }

    #[test]
    fn polar_hover_formats_radius_and_angle_for_deg_and_rad() {
        let mut vp = PlotViewport::default();
        vp.reset_for_kind(SceneKind::Polar2D);
        let s_rad = vp.format_hover_with_angle(0.0, 2.0, AngleMode::Radian);
        assert!(s_rad.contains("r = 2.000"));
        assert!(s_rad.contains("rad (90.0°)"));
        let s_deg = vp.format_hover_with_angle(0.0, 2.0, AngleMode::Degree);
        assert!(s_deg.contains("θ = 90.0°"));
    }

    #[test]
    fn liang_barsky_clips_steep_asymptote_segments_to_canvas_rect() {
        // Segment shooting far outside [0, 400] x [0, 300] clips cleanly to borders.
        let (x0, y0, x1, y1) =
            clip_segment_rect(200.0, -5000.0, 200.0, 5000.0, 0.0, 0.0, 400.0, 300.0)
                .expect("vertical line through center must intersect");
        assert!((x0 - 200.0).abs() < 1e-4);
        assert!((y0 - 0.0).abs() < 1e-4);
        assert!((x1 - 200.0).abs() < 1e-4);
        assert!((y1 - 300.0).abs() < 1e-4);

        // Completely outside segment is rejected.
        assert!(clip_segment_rect(-100.0, -50.0, -10.0, 400.0, 0.0, 0.0, 400.0, 300.0).is_none());
        // Non-finite coordinates are rejected safely.
        assert!(clip_segment_rect(f32::NAN, 0.0, 10.0, 10.0, 0.0, 0.0, 400.0, 300.0).is_none());
    }
}
