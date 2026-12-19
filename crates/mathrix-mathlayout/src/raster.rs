//! High-DPI anti-aliased `tiny-skia` vector rasterizer for [`MathBox`] using embedded
//! `STIXTwoMath-Regular.otf` Bézier glyph contours and OpenType `MATH` `GlyphVariants` /
//! `GlyphAssembly` (`MIT OR Apache-2.0`).

use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};
use ttf_parser::{GlyphId, OutlineBuilder};

use crate::box_model::{ColorRole, LayoutItem, MathBox};
use crate::stix_font::StixMathFont;

/// Straight RGBA8 color palette passed into [`render_math_box_pixmap`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct RasterPalette {
    /// Primary mathematical ink (`ColorRole::Ink`, `Exact`, `Accent`).
    pub ink: [u8; 4],
    /// Secondary / approximate muted ink (`ColorRole::Approx`, `Muted`).
    pub muted: [u8; 4],
    /// Operator, relation, rule, radical, and delimiter ink (`ColorRole::Operator`).
    pub operator: [u8; 4],
    /// Fill color inside interactive `□` placeholder slots (`LayoutItem::SlotBox`).
    pub slot_bg: [u8; 4],
    /// Border stroke color for inactive `□` placeholder slots.
    pub slot_border: [u8; 4],
}

impl RasterPalette {
    /// High-contrast publication black-on-white palette for PNG/print export.
    pub const fn publication_black() -> Self {
        Self {
            ink: [24, 24, 27, 255],
            muted: [100, 108, 120, 255],
            operator: [36, 36, 42, 255],
            slot_bg: [246, 247, 249, 255],
            slot_border: [148, 156, 168, 255],
        }
    }

    #[inline]
    fn color_for_role(&self, role: ColorRole) -> Color {
        let rgba = match role {
            ColorRole::Ink | ColorRole::Exact | ColorRole::Accent => self.ink,
            ColorRole::Approx | ColorRole::Muted => self.muted,
            ColorRole::Operator => self.operator,
        };
        Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3])
    }
}

/// Output of [`render_math_box_pixmap`] containing the premultiplied-RGBA high-DPI `Pixmap` and its
/// exact logical dimensions (including small italic/overhang padding).
#[derive(Debug)]
pub struct RasterResult {
    /// Pixel width of `pixmap` (`(logical_width * scale).ceil()`).
    pub width_px: u32,
    /// Pixel height of `pixmap` (`(logical_height * scale).ceil()`).
    pub height_px: u32,
    /// Logical width in CSS/GPUI pixels (`math_box.width + 2 * pad_x`).
    pub logical_width: f32,
    /// Logical height in CSS/GPUI pixels (`math_box.height() + 2 * pad_y`).
    pub logical_height: f32,
    /// Horizontal logical padding from image left edge to `MathBox` origin `(0, 0)`.
    pub pad_x: f32,
    /// Vertical logical padding from image top edge to `MathBox` origin `(0, 0)`.
    pub pad_y: f32,
    /// Supersampling scale factor applied during rasterization (`>= 1.0`, typically `>= 2.0`).
    pub scale: f32,
    /// Anti-aliased premultiplied RGBA `tiny-skia` pixmap.
    pub pixmap: Pixmap,
}

/// Bridges `ttf-parser`'s y-up font outline callbacks onto a `tiny_skia::PathBuilder` in y-down
/// device pixel space.
struct SkiaOutlineBridge {
    pb: PathBuilder,
    ox: f32,
    oy: f32,
    scale_px: f32,
}

impl SkiaOutlineBridge {
    #[inline]
    fn tx(&self, x_du: f32) -> f32 {
        self.ox + x_du * self.scale_px
    }

    #[inline]
    fn ty(&self, y_du: f32) -> f32 {
        self.oy - y_du * self.scale_px
    }
}

impl OutlineBuilder for SkiaOutlineBridge {
    fn move_to(&mut self, x: f32, y: f32) {
        self.pb.move_to(self.tx(x), self.ty(y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.pb.line_to(self.tx(x), self.ty(y));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.pb
            .quad_to(self.tx(x1), self.ty(y1), self.tx(x), self.ty(y));
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.pb.cubic_to(
            self.tx(x1),
            self.ty(y1),
            self.tx(x2),
            self.ty(y2),
            self.tx(x),
            self.ty(y),
        );
    }

    fn close(&mut self) {
        self.pb.close();
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_stix_glyph(
    pixmap: &mut Pixmap,
    stix: &StixMathFont,
    gid: GlyphId,
    origin_x_dev: f32,
    baseline_y_dev: f32,
    font_size_dev: f32,
    color: Color,
) {
    let mut bridge = SkiaOutlineBridge {
        pb: PathBuilder::new(),
        ox: origin_x_dev,
        oy: baseline_y_dev,
        scale_px: font_size_dev / stix.upm(),
    };
    if stix.outline_glyph(gid, &mut bridge).is_none() {
        return;
    }
    if let Some(path) = bridge.pb.finish() {
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        paint.set_color(color);
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_stix_assembly(
    pixmap: &mut Pixmap,
    stix: &StixMathFont,
    vc: &crate::stix_font::VerticalConstruction,
    origin_x_dev: f32,
    baseline_y_dev: f32,
    font_size_dev: f32,
    color: Color,
) {
    // Merge all assembly segment outlines into a single `tiny_skia::Path` filled once with
    // `FillRule::Winding` so overlapping OpenType `GlyphAssembly` connectors NEVER double-composite
    // into dark seam bands on semi-transparent antialiased edges!
    let du_to_dev = font_size_dev / stix.upm();
    let mut bridge = SkiaOutlineBridge {
        pb: PathBuilder::new(),
        ox: origin_x_dev,
        oy: baseline_y_dev,
        scale_px: du_to_dev,
    };
    let mut outlined_any = false;
    for piece in &vc.pieces {
        bridge.ox = origin_x_dev + piece.x_du * du_to_dev;
        bridge.oy = baseline_y_dev - piece.y_du * du_to_dev;
        if stix.outline_glyph(piece.glyph_id, &mut bridge).is_some() {
            outlined_any = true;
        }
    }
    if outlined_any && let Some(path) = bridge.pb.finish() {
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        paint.set_color(color);
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

/// Rasterizes a [`MathBox`] using embedded `STIXTwoMath-Regular.otf` Bézier outlines and real
/// OpenType `MATH` `GlyphVariants`/`GlyphAssembly` onto an anti-aliased high-DPI `tiny_skia::Pixmap`.
///
/// - Pass `bg = None` for transparent background (used by GPUI `MathView`).
/// - Pass `bg = Some([255, 255, 255, 255])` for opaque white PNG exports.
/// - `scale_factor` is clamped into `[1.0, 4.0]` (callers should pass `>= 2.0` for supersampled
///   KaTeX/LaTeX crispness).
pub fn render_math_box_pixmap(
    math_box: &MathBox,
    palette: &RasterPalette,
    scale_factor: f32,
    bg: Option<[u8; 4]>,
) -> Option<RasterResult> {
    if math_box.items.is_empty() {
        return None;
    }
    let scale = if scale_factor.is_finite() {
        scale_factor.clamp(1.0, 4.0)
    } else {
        2.0
    };
    let pad_x = 3.0_f32;
    let pad_y = 3.0_f32;
    let logical_w = (math_box.width + pad_x * 2.0).max(4.0);
    let logical_h = (math_box.height() + pad_y * 2.0).max(12.0);

    // Clamp device texture dimensions to stay GPU-atlas safe (max 4096 px per side) while
    // preserving exact 1:1 aspect ratio even for ultra-wide formulas (> 8192 logical px).
    let max_dim = logical_w.max(logical_h).max(1.0);
    let eff_scale = if max_dim * scale > 4096.0 {
        (4096.0 / max_dim).min(scale)
    } else {
        scale
    };
    let width_px = ((logical_w * eff_scale).ceil() as u32).clamp(1, 4096);
    let height_px = ((logical_h * eff_scale).ceil() as u32).clamp(1, 4096);

    let mut pixmap = Pixmap::new(width_px, height_px)?;
    if let Some([r, g, b, a]) = bg {
        pixmap.fill(Color::from_rgba8(r, g, b, a));
    }

    paint_math_box_onto_pixmap(&mut pixmap, math_box, palette, pad_x, pad_y, eff_scale);

    Some(RasterResult {
        width_px,
        height_px,
        logical_width: logical_w,
        logical_height: logical_h,
        pad_x,
        pad_y,
        scale: eff_scale,
        pixmap,
    })
}

/// Paints `math_box` at logical offset `(offset_x, offset_y)` onto an existing `tiny_skia::Pixmap`
/// scaled by `scale`. Used both for single-formula rendering and multi-cell worksheet PNG sheets.
pub fn paint_math_box_onto_pixmap(
    pixmap: &mut Pixmap,
    math_box: &MathBox,
    palette: &RasterPalette,
    offset_x: f32,
    offset_y: f32,
    scale: f32,
) {
    let stix = StixMathFont::global();
    let ox = offset_x * scale;
    let oy = offset_y * scale;

    for item in &math_box.items {
        match item {
            LayoutItem::GlyphRun {
                x,
                y,
                font_size,
                style,
                role,
                text,
                ..
            } => {
                if text.is_empty() {
                    continue;
                }
                let color = palette.color_for_role(*role);
                let fs_dev = *font_size * scale;
                let mut cur_x = ox + *x * scale;
                let base_y = oy + *y * scale;
                for ch in text.chars() {
                    if let Some(gid) = stix.glyph_id_for_styled(ch, *style) {
                        fill_stix_glyph(pixmap, stix, gid, cur_x, base_y, fs_dev, color);
                        cur_x += stix.glyph_advance_px(gid, fs_dev);
                    } else if ch == '\u{2009}' {
                        cur_x += 0.18 * fs_dev;
                    } else {
                        cur_x += 0.5 * fs_dev;
                    }
                }
            }
            LayoutItem::RuleRect {
                x,
                y,
                width,
                height,
                role,
            } => {
                if *width <= 0.0 || *height <= 0.0 {
                    continue;
                }
                let color = palette.color_for_role(*role);
                let rx = ox + *x * scale;
                let ry = (oy + *y * scale).round();
                let rw = (*width * scale).max(1.0);
                // Keep exact sub-pixel rule thickness when supersampled (`>= 2x`) so radical
                // overbars match `STIXTwoMath`'s `radical_rule_thickness` with zero visible step.
                let rh = (*height * scale).max(1.25);
                if let Some(rect) = Rect::from_xywh(rx, ry, rw, rh) {
                    let mut paint = Paint {
                        anti_alias: true,
                        ..Paint::default()
                    };
                    paint.set_color(color);
                    pixmap.fill_rect(rect, &paint, Transform::identity(), None);
                }
            }
            LayoutItem::RadicalPath {
                points,
                stroke_width,
                font_size,
                role,
            } => {
                if points.len() < 4 {
                    continue;
                }
                let color = palette.color_for_role(*role);
                // `points[3]` is `(hook_right, overbar_y + rule_h * 0.5)`; `points[2][1]` is bottom.
                let hook_right = points[3][0];
                let overbar_y = points[3][1] - *stroke_width * 0.5;
                let box_bot = points[2][1];
                let target_h = (box_bot - overbar_y).max(12.0);
                let base_fs = if font_size.is_finite() && *font_size > 0.0 {
                    font_size.clamp(6.0, 256.0)
                } else {
                    (*stroke_width / stix.metrics().radical_rule_thickness).clamp(6.0, 256.0)
                };

                if let Some(vc) = stix.build_vertical_glyph('\u{221A}', target_h, base_fs) {
                    let du_to_dev = (base_fs * scale) / stix.upm();
                    // Align the real STIX Two Math radical glyph's top ink edge (`y_max_du`) to
                    // the EXACT snapped `overbar_y` of the companion `RuleRect`, and tuck its right
                    // ink edge (`x_max_du`) slightly into the overbar (`+1.0` device px) for a
                    // seamless zero-gap, zero-step LaTeX join.
                    let snapped_overbar_top = (oy + overbar_y * scale).round();
                    let hook_right_dev = ox + hook_right * scale;
                    let baseline_y_dev = snapped_overbar_top + vc.y_max_du * du_to_dev;
                    let origin_x_dev = hook_right_dev - vc.x_max_du * du_to_dev + 1.0;
                    fill_stix_assembly(
                        pixmap,
                        stix,
                        &vc,
                        origin_x_dev,
                        baseline_y_dev,
                        base_fs * scale,
                        color,
                    );
                }
            }
            LayoutItem::IntegralPath {
                points,
                stroke_width,
                font_size,
                role,
            } => {
                if points.len() < 2 {
                    continue;
                }
                let color = palette.color_for_role(*role);
                let (min_x, min_y, max_x, max_y) = points_bounds(points);
                let bw = (max_x - min_x).max(8.0);
                let bh = (max_y - min_y).max(16.0);
                let base_fs = if font_size.is_finite() && *font_size > 0.0 {
                    font_size.clamp(6.0, 256.0)
                } else {
                    (*stroke_width / 0.088).clamp(6.0, 256.0)
                };

                if let Some(vc) = stix.build_vertical_glyph('\u{222B}', bh, base_fs) {
                    let du_to_dev = (base_fs * scale) / stix.upm();
                    let vc_w_dev = (vc.x_max_du - vc.x_min_du).max(vc.width_du) * du_to_dev;
                    let vc_h_dev = vc.height_du() * du_to_dev;
                    let box_cx = ox + (min_x + bw * 0.5) * scale;
                    let box_cy = oy + (min_y + bh * 0.5) * scale;
                    let origin_x_dev = box_cx - vc_w_dev * 0.5 - vc.x_min_du * du_to_dev;
                    let top_dev = box_cy - vc_h_dev * 0.5;
                    let baseline_y_dev = top_dev + vc.y_max_du * du_to_dev;
                    fill_stix_assembly(
                        pixmap,
                        stix,
                        &vc,
                        origin_x_dev,
                        baseline_y_dev,
                        base_fs * scale,
                        color,
                    );
                }
            }
            LayoutItem::StretchyDelim {
                kind,
                x,
                y,
                width,
                height,
                stroke_width,
                font_size,
                role,
            } => {
                if *width <= 0.0 || *height <= 0.0 {
                    continue;
                }
                let color = palette.color_for_role(*role);
                let base_fs = if font_size.is_finite() && *font_size > 0.0 {
                    font_size.clamp(6.0, 256.0)
                } else {
                    (*stroke_width / stix.metrics().fraction_rule_thickness).clamp(6.0, 256.0)
                };
                let ch = StixMathFont::delim_char(*kind);
                if let Some(vc) = stix.build_vertical_glyph(ch, *height, base_fs) {
                    let du_to_dev = (base_fs * scale) / stix.upm();
                    let vc_w_dev = (vc.x_max_du - vc.x_min_du).max(1.0) * du_to_dev;
                    let vc_h_dev = vc.height_du() * du_to_dev;
                    let box_cx = ox + (*x + *width * 0.5) * scale;
                    let box_cy = oy + (*y + *height * 0.5) * scale;
                    let origin_x_dev = box_cx - vc_w_dev * 0.5 - vc.x_min_du * du_to_dev;
                    let top_dev = box_cy - vc_h_dev * 0.5;
                    let baseline_y_dev = top_dev + vc.y_max_du * du_to_dev;
                    fill_stix_assembly(
                        pixmap,
                        stix,
                        &vc,
                        origin_x_dev,
                        baseline_y_dev,
                        base_fs * scale,
                        color,
                    );
                }
            }
            LayoutItem::SlotBox {
                x,
                y,
                width,
                height,
                stroke_width,
                ..
            } => {
                if *width <= 0.0 || *height <= 0.0 {
                    continue;
                }
                let rx = (ox + *x * scale).round();
                let ry = (oy + *y * scale).round();
                let rw = (*width * scale).round().max(8.0);
                let rh = (*height * scale).round().max(10.0);
                let r = (rh * 0.20).clamp(2.0 * scale, 4.0 * scale);
                if let Some(path) = rounded_rect_path(rx, ry, rw, rh, r) {
                    let mut fill_paint = Paint {
                        anti_alias: true,
                        ..Paint::default()
                    };
                    let bg = palette.slot_bg;
                    fill_paint.set_color(Color::from_rgba8(bg[0], bg[1], bg[2], bg[3]));
                    pixmap.fill_path(
                        &path,
                        &fill_paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );

                    let mut stroke_paint = Paint {
                        anti_alias: true,
                        ..Paint::default()
                    };
                    let brd = palette.slot_border;
                    stroke_paint.set_color(Color::from_rgba8(brd[0], brd[1], brd[2], brd[3]));
                    let stroke = Stroke {
                        width: (*stroke_width * scale).clamp(1.0, 3.0),
                        ..Stroke::default()
                    };
                    pixmap.stroke_path(&path, &stroke_paint, &stroke, Transform::identity(), None);
                }
            }
        }
    }
}

/// Rasterizes a [`MathBox`] directly into PNG bytes using `tiny-skia::Pixmap::encode_png()`.
pub fn render_math_box_png(
    math_box: &MathBox,
    palette: &RasterPalette,
    scale_factor: f32,
    bg: Option<[u8; 4]>,
) -> Option<Vec<u8>> {
    let res = render_math_box_pixmap(math_box, palette, scale_factor, bg)?;
    res.pixmap.encode_png().ok()
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<tiny_skia::Path> {
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.quad_to(x + w, y, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.quad_to(x + w, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.quad_to(x, y + h, x, y + h - r);
    pb.line_to(x, y + r);
    pb.quad_to(x, y, x + r, y);
    pb.close();
    pb.finish()
}

fn points_bounds(points: &[[f32; 2]]) -> (f32, f32, f32, f32) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for &[px_x, py_y] in points {
        min_x = min_x.min(px_x);
        min_y = min_y.min(py_y);
        max_x = max_x.max(px_x);
        max_y = max_y.max(py_y);
    }
    (min_x, min_y, max_x, max_y)
}
