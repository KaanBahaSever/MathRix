//! 120 FPS GPUI 0.3 read-only 2D mathematical renderer (`MathView`) and theme-independent
//! `Arc<MathBox>` cache (`MathViewCache`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use gpui::{
    App, Bounds, ContentMask, Context, Corners, Edges, Hsla, PaintQuad, Pixels, RenderImage,
    Window, canvas, div, fill, hsla, point, prelude::*, px, size,
};
use mathrix_ir::{DNode, SId, SNodeKind, Sign, SurfaceAst};
use mathrix_mathlayout::{
    ColorRole, LayoutItem, MathBox, MathMetrics, RasterPalette, layout_dnode_with_role,
    layout_equation_pair_with_role, render_math_box_pixmap,
};
use mathrix_num::{DecimalRepr, Integer};
use mathrix_syntax::{DecimalMark, ParseConfig, parse};
use mathrix_theme::{HslaColor, Theme};

/// Embedded OpenType `MATH` typography font family (`STIXTwoMath-Regular.otf`, SIL OFL-1.1).
pub const MATH_FONT_FAMILY: &str = "STIX Two Math";

/// Maximum entries retained in [`MathViewCache`] before evicting stale entries.
const MAX_CACHE_ENTRIES: usize = 1024;

/// Maximum cached high-DPI [`RenderImage`] textures retained on the UI thread.
const MAX_RENDER_IMAGE_CACHE: usize = 512;

/// Maximum recursive conversion depth from [`SurfaceAst`] to [`DNode`].
const MAX_CONVERT_DEPTH: u32 = 128;

#[inline]
fn to_gpui(c: HslaColor) -> Hsla {
    hsla(c.h, c.s, c.l, c.a)
}

/// Resolves a theme-independent [`ColorRole`] from `mathrix-mathlayout` into a concrete GPUI
/// [`Hsla`] color using `theme`.
///
/// Every mathematical formula, answer, variable, and operator uses crisp neutral ink
/// (`theme.colors.text` / `theme.colors.muted`) — never loud blue accent ink.
#[inline]
pub fn resolve_color_role(role: ColorRole, theme: &Theme) -> Hsla {
    match role {
        ColorRole::Ink | ColorRole::Exact | ColorRole::Accent => to_gpui(theme.colors.text),
        ColorRole::Approx | ColorRole::Muted => to_gpui(theme.colors.muted),
        ColorRole::Operator => to_gpui(theme.colors.text.with_alpha(0.88)),
    }
}

/// Maps Latin and lowercase Greek math variables into native Unicode Mathematical Italic
/// codepoints (`U+1D434..`, `U+1D44E..`, `U+210E`, `U+1D6FC..`) inside `Cambria Math` /
/// `STIX Two Math`'s single upright OpenType `MATH` face.
///
/// Because Windows `Cambria Math` has no separate Italic face, requesting `FontStyle::Italic`
/// via DirectWrite causes mismatched font fallback or faux oblique skew; rendering native math
/// italic codepoints with `GpuiFontStyle::Normal` keeps every glyph on one consistent font and
/// baseline.
pub fn to_math_italic(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            'A'..='Z' => char::from_u32(0x1D434 + (ch as u32 - 'A' as u32)).unwrap_or(ch),
            'h' => '\u{210E}', // PLANCK CONSTANT (canonical math italic small h)
            'a'..='z' => char::from_u32(0x1D44E + (ch as u32 - 'a' as u32)).unwrap_or(ch),
            'α'..='ω' => char::from_u32(0x1D6FC + (ch as u32 - 'α' as u32)).unwrap_or(ch),
            other => other,
        })
        .collect()
}

/// Converts a parsed [`SurfaceAst`] directly into a human-faithful [`DNode`] without lowering or
/// canonical reordering, preserving exact user term ordering, decimal literals, degree suffixes,
/// stacked fractions, and radicals.
pub fn surface_ast_to_dnode(ast: &SurfaceAst) -> DNode {
    convert_snode(ast, ast.root, 0)
}

/// Parses a MathRix code expression into a [`DNode`] suitable for 2D layout.
///
/// Returns `None` if `src` is empty/whitespace or contains parse errors.
pub fn parse_code_to_dnode(src: &str, config: &ParseConfig) -> Option<DNode> {
    let trimmed = src.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = parse(trimmed, config);
    if parsed.ast.has_errors() {
        return None;
    }
    Some(surface_ast_to_dnode(&parsed.ast))
}

fn unwrap_paren(ast: &SurfaceAst, mut id: SId) -> SId {
    let mut hops = 0u32;
    while hops < 32 {
        match ast.get(id).kind {
            SNodeKind::Paren(inner) => {
                id = inner;
                hops += 1;
            }
            _ => break,
        }
    }
    id
}

fn convert_snode(ast: &SurfaceAst, id: SId, depth: u32) -> DNode {
    if depth >= MAX_CONVERT_DEPTH {
        return DNode::Sym("…".to_owned());
    }
    let next = depth + 1;
    match &ast.get(id).kind {
        SNodeKind::IntLit(s) => {
            Integer::parse_decimal(s).map_or_else(|_| DNode::Sym(s.clone()), DNode::Int)
        }
        SNodeKind::DecimalLit(s) => {
            decimal_str_to_repr(s).map_or_else(|| DNode::Sym(s.clone()), DNode::Decimal)
        }
        SNodeKind::Ident(name) => DNode::Sym(name.clone()),
        SNodeKind::Const(c) => DNode::Const(*c),
        SNodeKind::Paren(inner) => DNode::Paren(Box::new(convert_snode(ast, *inner, next))),
        SNodeKind::Pos(inner) => convert_snode(ast, *inner, next),
        SNodeKind::Neg(inner) => DNode::Neg(Box::new(convert_snode(ast, *inner, next))),
        SNodeKind::Add(_, _) | SNodeKind::Sub(_, _) => {
            let mut terms = Vec::new();
            flatten_sum(ast, id, Sign::Plus, &mut terms, next);
            if terms.len() == 1 {
                let (sign, node) = terms.pop().unwrap();
                match sign {
                    Sign::Plus => node,
                    Sign::Minus => DNode::Neg(Box::new(node)),
                }
            } else {
                DNode::Sum(terms)
            }
        }
        SNodeKind::Mul(_, _) | SNodeKind::ImplicitMul(_, _) => {
            let mut factors = Vec::new();
            flatten_product(ast, id, &mut factors, next);
            if factors.len() == 1 {
                factors.pop().unwrap()
            } else {
                DNode::Product(factors)
            }
        }
        SNodeKind::Div(num, den) => {
            let n = convert_snode(ast, unwrap_paren(ast, *num), next);
            let d = convert_snode(ast, unwrap_paren(ast, *den), next);
            DNode::Frac(Box::new(n), Box::new(d))
        }
        SNodeKind::Pow(base, exp) => {
            let b = convert_snode(ast, *base, next);
            let e = convert_snode(ast, unwrap_paren(ast, *exp), next);
            DNode::Pow(Box::new(b), Box::new(e))
        }
        SNodeKind::Factorial(inner) => DNode::Factorial(Box::new(convert_snode(ast, *inner, next))),
        SNodeKind::Degree(inner) => {
            let base = convert_snode(ast, *inner, next);
            DNode::Product(vec![base, DNode::Sym("°".to_owned())])
        }
        SNodeKind::Sqrt { index, radicand } => DNode::Root {
            index: index.map(|idx| Box::new(convert_snode(ast, unwrap_paren(ast, idx), next))),
            radicand: Box::new(convert_snode(ast, unwrap_paren(ast, *radicand), next)),
        },
        SNodeKind::Call { name, args } => {
            let lower_name = name.to_ascii_lowercase();
            if lower_name == "sqrt" && args.len() == 1 {
                return DNode::Root {
                    index: None,
                    radicand: Box::new(convert_snode(ast, unwrap_paren(ast, args[0]), next)),
                };
            }
            if lower_name == "cbrt" && args.len() == 1 {
                return DNode::Root {
                    index: Some(Box::new(DNode::Int(Integer::from(3u32)))),
                    radicand: Box::new(convert_snode(ast, unwrap_paren(ast, args[0]), next)),
                };
            }
            if lower_name == "nthroot" && args.len() == 2 {
                return DNode::Root {
                    index: Some(Box::new(convert_snode(
                        ast,
                        unwrap_paren(ast, args[0]),
                        next,
                    ))),
                    radicand: Box::new(convert_snode(ast, unwrap_paren(ast, args[1]), next)),
                };
            }
            DNode::Apply {
                name: name.clone(),
                args: args.iter().map(|&a| convert_snode(ast, a, next)).collect(),
            }
        }
        SNodeKind::Rel { op, lhs, rhs } => DNode::Rel {
            op: *op,
            lhs: Box::new(convert_snode(ast, *lhs, next)),
            rhs: Box::new(convert_snode(ast, *rhs, next)),
        },
        SNodeKind::StrLit(s) => DNode::Str(s.clone()),
        SNodeKind::Matrix { rows } => {
            let r_cnt = rows.len();
            let c_cnt = rows.first().map_or(0, Vec::len);
            let mut entries = Vec::with_capacity(r_cnt * c_cnt);
            for row in rows {
                for &cell in row {
                    entries.push(convert_snode(ast, cell, next));
                }
            }
            DNode::Matrix {
                rows: u16::try_from(r_cnt).unwrap_or(0),
                cols: u16::try_from(c_cnt).unwrap_or(0),
                entries,
            }
        }
        SNodeKind::Error(raw) => DNode::Error(raw.clone()),
    }
}

fn flatten_sum(ast: &SurfaceAst, id: SId, sign: Sign, out: &mut Vec<(Sign, DNode)>, depth: u32) {
    if depth >= MAX_CONVERT_DEPTH {
        out.push((sign, DNode::Sym("…".to_owned())));
        return;
    }
    match &ast.get(id).kind {
        SNodeKind::Add(a, b) => {
            flatten_sum(ast, *a, sign, out, depth + 1);
            flatten_sum(ast, *b, sign, out, depth + 1);
        }
        SNodeKind::Sub(a, b) => {
            let flipped = match sign {
                Sign::Plus => Sign::Minus,
                Sign::Minus => Sign::Plus,
            };
            flatten_sum(ast, *a, sign, out, depth + 1);
            flatten_sum(ast, *b, flipped, out, depth + 1);
        }
        _ => out.push((sign, convert_snode(ast, id, depth + 1))),
    }
}

fn flatten_product(ast: &SurfaceAst, id: SId, out: &mut Vec<DNode>, depth: u32) {
    if depth >= MAX_CONVERT_DEPTH {
        out.push(DNode::Sym("…".to_owned()));
        return;
    }
    match &ast.get(id).kind {
        SNodeKind::Mul(a, b) | SNodeKind::ImplicitMul(a, b) => {
            flatten_product(ast, *a, out, depth + 1);
            flatten_product(ast, *b, out, depth + 1);
        }
        _ => out.push(convert_snode(ast, id, depth + 1)),
    }
}

fn decimal_str_to_repr(raw: &str) -> Option<DecimalRepr> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let (negative, rest) = if let Some(r) = s.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (false, r)
    } else {
        (false, s)
    };

    let (mantissa, explicit_exp) = match rest.find(['e', 'E']) {
        Some(idx) => {
            let exp: i64 = rest[idx + 1..].parse().ok()?;
            (&rest[..idx], exp)
        }
        None => (rest, 0i64),
    };

    let (int_part, frac_part) = match mantissa.find('.') {
        Some(idx) => (&mantissa[..idx], &mantissa[idx + 1..]),
        None => (mantissa, ""),
    };
    if !int_part.bytes().all(|b| b.is_ascii_digit())
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }

    let combined = format!("{int_part}{frac_part}");
    let first_nz = combined.bytes().position(|b| b != b'0');
    let Some(first_nz) = first_nz else {
        return Some(DecimalRepr::zero());
    };
    let trimmed = combined[first_nz..].trim_end_matches('0');
    let digits = if trimmed.is_empty() {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    };
    let exp10 = (int_part.len() as i64)
        .checked_sub(first_nz as i64)?
        .checked_sub(1)?
        .checked_add(explicit_exp)?;

    Some(DecimalRepr {
        negative,
        digits,
        exp10,
    })
}

/// Converts a MathRix [`Theme`] into a straight-RGBA8 [`RasterPalette`] for the embedded
/// `STIX Two Math` + `tiny-skia` rasterizer (strictly neutral ink — zero blue math text).
pub fn theme_to_raster_palette(theme: &Theme) -> RasterPalette {
    let to_rgba = |c: HslaColor| {
        let rgb = c.to_rgb();
        [rgb.r, rgb.g, rgb.b, rgb.a]
    };
    RasterPalette {
        ink: to_rgba(theme.colors.text),
        muted: to_rgba(theme.colors.muted),
        operator: to_rgba(theme.colors.text.with_alpha(0.90)),
        slot_bg: to_rgba(theme.colors.bg),
        slot_border: to_rgba(theme.colors.muted.with_alpha(0.55)),
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
struct RenderImageCacheKey {
    box_hash: u64,
    palette: RasterPalette,
    scale_pct: u16,
}

#[derive(Clone)]
struct CachedMathImage {
    image: Arc<RenderImage>,
    pad_x: f32,
    pad_y: f32,
    logical_width: f32,
    logical_height: f32,
}

thread_local! {
    static MATH_IMAGE_CACHE: RefCell<HashMap<RenderImageCacheKey, CachedMathImage>> =
        RefCell::new(HashMap::new());
}

fn hash_math_box(math_box: &MathBox) -> u64 {
    let mut h = DefaultHasher::new();
    math_box.width.to_bits().hash(&mut h);
    math_box.ascent.to_bits().hash(&mut h);
    math_box.descent.to_bits().hash(&mut h);
    math_box.items.len().hash(&mut h);
    for item in &math_box.items {
        std::mem::discriminant(item).hash(&mut h);
        match item {
            LayoutItem::GlyphRun {
                x,
                y,
                width,
                font_size,
                style,
                role,
                text,
                ..
            } => {
                x.to_bits().hash(&mut h);
                y.to_bits().hash(&mut h);
                width.to_bits().hash(&mut h);
                font_size.to_bits().hash(&mut h);
                style.hash(&mut h);
                role.hash(&mut h);
                text.hash(&mut h);
            }
            LayoutItem::RuleRect {
                x,
                y,
                width,
                height,
                role,
            } => {
                x.to_bits().hash(&mut h);
                y.to_bits().hash(&mut h);
                width.to_bits().hash(&mut h);
                height.to_bits().hash(&mut h);
                role.hash(&mut h);
            }
            LayoutItem::RadicalPath {
                points,
                stroke_width,
                font_size,
                role,
            }
            | LayoutItem::IntegralPath {
                points,
                stroke_width,
                font_size,
                role,
            } => {
                stroke_width.to_bits().hash(&mut h);
                font_size.to_bits().hash(&mut h);
                role.hash(&mut h);
                for &[px_x, py_y] in points {
                    px_x.to_bits().hash(&mut h);
                    py_y.to_bits().hash(&mut h);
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
                kind.hash(&mut h);
                x.to_bits().hash(&mut h);
                y.to_bits().hash(&mut h);
                width.to_bits().hash(&mut h);
                height.to_bits().hash(&mut h);
                stroke_width.to_bits().hash(&mut h);
                font_size.to_bits().hash(&mut h);
                role.hash(&mut h);
            }
            LayoutItem::SlotBox {
                x,
                y,
                width,
                height,
                stroke_width,
                role,
                ..
            } => {
                x.to_bits().hash(&mut h);
                y.to_bits().hash(&mut h);
                width.to_bits().hash(&mut h);
                height.to_bits().hash(&mut h);
                stroke_width.to_bits().hash(&mut h);
                role.hash(&mut h);
            }
        }
    }
    h.finish()
}

fn get_or_rasterize_math_image(
    math_box: &MathBox,
    palette: RasterPalette,
    scale: f32,
) -> Option<CachedMathImage> {
    let clamped_scale = if scale.is_finite() {
        scale.clamp(2.0, 4.0)
    } else {
        2.0
    };
    let key = RenderImageCacheKey {
        box_hash: hash_math_box(math_box),
        palette,
        scale_pct: (clamped_scale * 100.0).round() as u16,
    };

    if let Some(hit) = MATH_IMAGE_CACHE.with(|cache| cache.borrow().get(&key).cloned()) {
        return Some(hit);
    }

    let raster = render_math_box_pixmap(math_box, &palette, clamped_scale, None)?;
    // GPUI 0.3 Direct3D11 / Metal `RenderImage` expects **straight (un-premultiplied) BGRA8**
    // inside `image::RgbaImage` (shaders blend with `SRC_ALPHA / INV_SRC_ALPHA`, matching
    // `gpui::swap_rgba_pa_to_bgra`). `tiny-skia::Pixmap` emits premultiplied RGBA8, so we MUST
    // un-premultiply RGB by alpha while swapping R<->B to eliminate dark fringing halos on light
    // themes and thinned edges on dark themes!
    let mut raw = raster.pixmap.take();
    unpremultiply_rgba_to_bgra(&mut raw);
    let rgba_img = image::RgbaImage::from_raw(raster.width_px, raster.height_px, raw)?;
    let frame = image::Frame::new(rgba_img);
    let render_image = Arc::new(RenderImage::new(smallvec::smallvec![frame]));
    let entry = CachedMathImage {
        image: render_image,
        pad_x: raster.pad_x,
        pad_y: raster.pad_y,
        logical_width: raster.logical_width,
        logical_height: raster.logical_height,
    };

    MATH_IMAGE_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        if map.len() >= MAX_RENDER_IMAGE_CACHE {
            map.clear();
        }
        map.insert(key, entry.clone());
    });
    Some(entry)
}

/// Converts premultiplied RGBA8 pixels (from `tiny-skia::Pixmap`) in-place into **straight
/// (un-premultiplied) BGRA8** pixels expected by GPUI 0.3 `RenderImage` (`SRC_ALPHA / INV_SRC_ALPHA`).
pub fn unpremultiply_rgba_to_bgra(pixels: &mut [u8]) {
    for px_bytes in pixels.chunks_exact_mut(4) {
        let a = px_bytes[3];
        if a == 0 {
            px_bytes[0] = 0;
            px_bytes[1] = 0;
            px_bytes[2] = 0;
        } else if a == 255 {
            px_bytes.swap(0, 2);
        } else {
            let a_u32 = u32::from(a);
            let half = a_u32 / 2;
            let r = ((u32::from(px_bytes[0]) * 255 + half) / a_u32).min(255) as u8;
            let g = ((u32::from(px_bytes[1]) * 255 + half) / a_u32).min(255) as u8;
            let b = ((u32::from(px_bytes[2]) * 255 + half) / a_u32).min(255) as u8;
            px_bytes[0] = b;
            px_bytes[1] = g;
            px_bytes[2] = r;
        }
    }
}

/// Maps a UTF-8 byte offset `pos` within `[span_start, span_end]` to a visual fraction in `[0, 1]`,
/// respecting multi-byte UTF-8 character boundaries (Greek `π`, `θ`, Turkish `ğüşöçı`) cleanly.
fn span_offset_fraction(text: &str, span_start: usize, span_end: usize, pos: usize) -> f32 {
    if pos <= span_start || span_end <= span_start {
        return 0.0;
    }
    if pos >= span_end {
        return 1.0;
    }
    let rel_byte = pos - span_start;
    let span_bytes = span_end - span_start;
    if text.len() == span_bytes {
        let total_chars = text.chars().count().max(1);
        let chars_before = text
            .char_indices()
            .take_while(|(idx, _)| *idx < rel_byte)
            .count();
        return (chars_before as f32 / total_chars as f32).clamp(0.0, 1.0);
    }
    (rel_byte as f32 / span_bytes as f32).clamp(0.0, 1.0)
}

/// Paints a pre-laid-out [`MathBox`] directly into the GPUI `window` at `bounds.origin`.
///
/// Rasterizes embedded `STIXTwoMath-Regular.otf` Bézier contours and real OpenType `MATH`
/// `GlyphVariants` / `GlyphAssembly` constructions via `tiny-skia` at `>= 2.0x` high-DPI
/// supersampling, caching the resulting premultiplied-BGRA GPUI `Arc<RenderImage>` across frames.
pub fn paint_math_box(
    math_box: &MathBox,
    bounds: Bounds<Pixels>,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) {
    paint_math_box_interactive(math_box, bounds, theme, None, None, None, false, window, cx);
}

/// Interactive variant of [`paint_math_box`] used by the in-place 2D math input box.
///
/// - When `selection` is `Some((s0, s1))` with `s0 < s1`, paints a subtle highlight behind every
///   overlapping `GlyphRun` / `SlotBox` span.
/// - Paints the cached high-DPI `STIX Two Math` `RenderImage` onto the canvas.
/// - Highlights `active_slot` (`0`-based index among [`LayoutItem::SlotBox`] items) with a crisp
///   primary border, soft tinted fill, and live inner vertical caret.
/// - When `show_caret` is `true` and no slot is active, paints a live `2px` vertical caret at the
///   exact visual position of `cursor_offset` (falling back to the right edge of `math_box`).
#[allow(clippy::too_many_arguments)]
pub fn paint_math_box_interactive(
    math_box: &MathBox,
    bounds: Bounds<Pixels>,
    theme: &Theme,
    active_slot: Option<usize>,
    cursor_offset: Option<usize>,
    selection: Option<(usize, usize)>,
    show_caret: bool,
    window: &mut Window,
    _cx: &mut App,
) {
    if math_box.items.is_empty() {
        return;
    }
    let ox = bounds.origin.x;
    let oy = bounds.origin.y;

    // 1. Optional character-range selection highlight painted behind glyphs.
    if active_slot.is_none()
        && let Some((sel_s, sel_e)) = selection
        && sel_s < sel_e
    {
        let sel_bg = to_gpui(theme.colors.primary.with_alpha(0.18));
        for item in &math_box.items {
            match item {
                LayoutItem::GlyphRun {
                    x,
                    y,
                    width,
                    font_size,
                    text,
                    span: Some((a, b)),
                    ..
                } => {
                    let lo = sel_s.max(*a);
                    let hi = sel_e.min(*b);
                    if lo < hi {
                        let f0 = span_offset_fraction(text, *a, *b, lo);
                        let f1 = span_offset_fraction(text, *a, *b, hi);
                        let rx = (f32::from(ox) + *x + *width * f0).round();
                        let rw = ((*width) * (f1 - f0)).round().max(4.0);
                        let ry = (f32::from(oy) + *y - *font_size * 0.85).round();
                        let rh = (*font_size * 1.15).round().max(12.0);
                        window.paint_quad(fill(
                            Bounds::new(point(px(rx), px(ry)), size(px(rw), px(rh))),
                            sel_bg,
                        ));
                    }
                }
                LayoutItem::SlotBox {
                    x,
                    y,
                    width,
                    height,
                    span: Some((a, b)),
                    ..
                } if sel_s < *b && sel_e > *a => {
                    let rx = (f32::from(ox) + *x - 1.0).round();
                    let ry = (f32::from(oy) + *y - 1.0).round();
                    window.paint_quad(fill(
                        Bounds::new(
                            point(px(rx), px(ry)),
                            size(px(*width + 2.0), px(*height + 2.0)),
                        ),
                        sel_bg,
                    ));
                }
                _ => {}
            }
        }
    }

    // 2. Paint supersampled `STIX Two Math` (`tiny-skia`) image texture via GPUI atlas.
    let palette = theme_to_raster_palette(theme);
    let hi_dpi_scale = (window.scale_factor() * 2.0).clamp(2.0, 4.0);
    if let Some(cached) = get_or_rasterize_math_image(math_box, palette, hi_dpi_scale) {
        let img_bounds = Bounds::new(
            point(ox - px(cached.pad_x), oy - px(cached.pad_y)),
            size(px(cached.logical_width), px(cached.logical_height)),
        );
        let _ = window.paint_image(
            img_bounds,
            img_bounds,
            Corners::default(),
            cached.image,
            0,
            false,
        );
    }

    // 3. Active `□` placeholder slot highlight + inner caret overlay (if editing a slot).
    if let Some(target_slot) = active_slot {
        let mut slot_counter = 0usize;
        for item in &math_box.items {
            if let LayoutItem::SlotBox {
                x,
                y,
                width,
                height,
                ..
            } = item
            {
                let slot_idx = slot_counter;
                slot_counter += 1;
                if slot_idx != target_slot || *width <= 0.0 || *height <= 0.0 {
                    continue;
                }
                let rx = (f32::from(ox) + *x).round();
                let ry = (f32::from(oy) + *y).round();
                let rw = (*width).round().max(10.0);
                let rh = (*height).round().max(12.0);
                let rect = Bounds::new(point(px(rx), px(ry)), size(px(rw), px(rh)));
                let radius = (rh * 0.22).clamp(2.5, 4.0);
                window.paint_quad(PaintQuad {
                    bounds: rect,
                    corner_radii: Corners::all(px(radius)),
                    background: to_gpui(theme.colors.primary.with_alpha(0.11)).into(),
                    border_widths: Edges::all(px(1.75)),
                    border_color: to_gpui(theme.colors.primary),
                    border_style: gpui::BorderStyle::default(),
                });
                let caret_x = (rx + rw * 0.5).round() - 1.0;
                let caret_y = ry + 3.0;
                let caret_h = (rh - 6.0).max(6.0);
                window.paint_quad(fill(
                    Bounds::new(point(px(caret_x), px(caret_y)), size(px(2.0), px(caret_h))),
                    to_gpui(theme.colors.primary),
                ));
                break;
            }
        }
    }

    // 4. Live 2D character-level caret when focused and no placeholder `□` slot is active.
    if show_caret && active_slot.is_none() {
        let (caret_x, caret_y, caret_h) = resolve_caret_geometry(math_box, ox, oy, cursor_offset);
        window.paint_quad(fill(
            Bounds::new(
                point(px(caret_x.round()), px(caret_y.round())),
                size(px(2.0), px(caret_h.round().max(14.0))),
            ),
            to_gpui(theme.colors.primary),
        ));
    }
}

fn resolve_caret_geometry(
    math_box: &MathBox,
    ox: Pixels,
    oy: Pixels,
    cursor_offset: Option<usize>,
) -> (f32, f32, f32) {
    let ox_f = f32::from(ox);
    let oy_f = f32::from(oy);
    let fallback_h = (math_box.height() - 4.0).clamp(16.0, 34.0);
    let fallback_y = oy_f + (math_box.height() - fallback_h) * 0.5;
    let fallback = (ox_f + math_box.width + 2.0, fallback_y, fallback_h);

    let Some(cursor) = cursor_offset else {
        return fallback;
    };

    let mut best_inside: Option<(usize, f32, f32, f32)> = None;
    let mut best_before: Option<(usize, f32, f32, f32)> = None;
    let mut best_after: Option<(usize, f32, f32, f32)> = None;
    let mut max_end = 0usize;

    for item in &math_box.items {
        let (a, b, ix, iy_top, iw, ih, run_text) = match item {
            LayoutItem::GlyphRun {
                x,
                y,
                width,
                font_size,
                text,
                span: Some((a, b)),
                ..
            } => (
                *a,
                *b,
                ox_f + *x,
                oy_f + *y - *font_size * 0.85,
                *width,
                (*font_size * 1.15).clamp(14.0, 32.0),
                text.as_str(),
            ),
            LayoutItem::SlotBox {
                x,
                y,
                width,
                height,
                span: Some((a, b)),
                ..
            } => (
                *a,
                *b,
                ox_f + *x,
                oy_f + *y,
                *width,
                (*height).max(14.0),
                "",
            ),
            _ => continue,
        };
        max_end = max_end.max(b);
        if cursor >= a && cursor <= b {
            let span_len = b.saturating_sub(a);
            let frac = span_offset_fraction(run_text, a, b, cursor);
            let cx = ix + iw * frac;
            if best_inside.is_none_or(|(prev_len, ..)| span_len < prev_len) {
                best_inside = Some((span_len, cx, iy_top, ih));
            }
        } else if b < cursor {
            if best_before.is_none_or(|(prev_b, ..)| b >= prev_b) {
                best_before = Some((b, ix + iw + 1.0, iy_top, ih));
            }
        } else if a > cursor && best_after.is_none_or(|(prev_a, ..)| a < prev_a) {
            best_after = Some((a, ix - 1.0, iy_top, ih));
        }
    }

    if let Some((_, cx, cy, ch)) = best_inside {
        return (cx, cy, ch);
    }
    if cursor > max_end && max_end > 0 {
        return fallback;
    }
    if let Some((_, cx, cy, ch)) = best_before {
        return (cx, cy, ch);
    }
    if let Some((_, cx, cy, ch)) = best_after {
        return (cx, cy, ch);
    }
    fallback
}

/// Renders an already laid-out [`Arc<MathBox>`] as a lightweight, properly sized GPUI element
/// with a small vertical/horizontal italic-overhang safety pad matching `render_math_box_pixmap`.
///
/// Theme switches reuse the exact same `Arc<MathBox>` with **zero relayout**.
pub fn render_math_box(math_box: Arc<MathBox>, theme: &Theme) -> gpui::Div {
    let pad_x = 4.0_f32;
    let pad_y = 3.0_f32;
    let box_w = (math_box.width + pad_x * 2.0).max(4.0);
    let box_h = (math_box.height() + pad_y * 2.0).max(12.0);
    let theme_snap = theme.clone();

    div().flex_shrink_0().w(px(box_w)).h(px(box_h)).child(
        canvas(
            |bounds, _window, _cx| bounds,
            move |bounds, _, window, cx| {
                let inner = Bounds::new(
                    point(bounds.origin.x + px(pad_x), bounds.origin.y + px(pad_y)),
                    size(
                        bounds.size.width - px(pad_x * 2.0),
                        bounds.size.height - px(pad_y * 2.0),
                    ),
                );
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    paint_math_box(&math_box, inner, &theme_snap, window, cx);
                });
            },
        )
        .size_full(),
    )
}

/// Stateful 120 FPS GPUI view rendering a single 2D mathematical [`DNode`] expression.
///
/// Caches the laid-out [`Arc<MathBox>`] independently of [`Theme`] so calling [`Self::set_theme`]
/// triggers **zero relayout**.
pub struct MathView {
    dnode: Option<DNode>,
    font_size: f32,
    base_role: ColorRole,
    metrics: MathMetrics,
    theme: Theme,
    cached_box: Option<Arc<MathBox>>,
    layout_generations: u64,
}

impl std::fmt::Debug for MathView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MathView")
            .field("font_size", &self.font_size)
            .field("base_role", &self.base_role)
            .field("has_box", &self.cached_box.is_some())
            .field("layout_generations", &self.layout_generations)
            .finish_non_exhaustive()
    }
}

impl MathView {
    /// Creates a new [`MathView`] and computes its initial cached [`MathBox`] when `dnode` is
    /// `Some`.
    pub fn new(dnode: Option<DNode>, font_size: f32, base_role: ColorRole, theme: Theme) -> Self {
        let metrics = MathMetrics::stix_two_math();
        let mut view = Self {
            dnode,
            font_size,
            base_role,
            metrics,
            theme,
            cached_box: None,
            layout_generations: 0,
        };
        view.recompute_layout();
        view
    }

    /// Parses `src` with dot-decimal canonical syntax into a [`MathView`].
    pub fn from_code(src: &str, font_size: f32, base_role: ColorRole, theme: Theme) -> Self {
        let dnode = parse_code_to_dnode(src, &ParseConfig::default());
        Self::new(dnode, font_size, base_role, theme)
    }

    /// Replaces the displayed [`DNode`] and recomputes the cached [`MathBox`].
    pub fn set_dnode(&mut self, dnode: Option<DNode>, cx: &mut Context<'_, Self>) {
        if self.dnode != dnode {
            self.dnode = dnode;
            self.recompute_layout();
            cx.notify();
        }
    }

    /// Updates the font size and recomputes the cached [`MathBox`] when changed.
    pub fn set_font_size(&mut self, font_size: f32, cx: &mut Context<'_, Self>) {
        if (self.font_size - font_size).abs() > f32::EPSILON {
            self.font_size = font_size;
            self.recompute_layout();
            cx.notify();
        }
    }

    /// Updates the active theme **without** recomputing layout (`MathBox` is theme-independent).
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<'_, Self>) {
        self.theme = theme;
        cx.notify();
    }

    /// Non-GPUI theme update helper (useful for headless cache tests).
    pub fn set_theme_value(&mut self, theme: Theme) {
        self.theme = theme;
    }

    /// Returns the cached [`Arc<MathBox>`], if any.
    pub fn cached_box(&self) -> Option<&Arc<MathBox>> {
        self.cached_box.as_ref()
    }

    /// Number of times `mathrix-mathlayout` has been invoked for this view.
    pub const fn layout_generations(&self) -> u64 {
        self.layout_generations
    }

    fn recompute_layout(&mut self) {
        self.cached_box = self.dnode.as_ref().map(|node| {
            self.layout_generations = self.layout_generations.saturating_add(1);
            Arc::new(layout_dnode_with_role(
                node,
                self.font_size,
                &self.metrics,
                self.base_role,
            ))
        });
    }
}

impl Render for MathView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<'_, Self>) -> impl IntoElement {
        match &self.cached_box {
            Some(boxed) => render_math_box(Arc::clone(boxed), &self.theme),
            None => div(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
    kind: u8,
    lhs: String,
    src: String,
    decimal_comma: bool,
    font_size_tenths: u32,
    role: ColorRole,
}

/// Theme-independent cache of laid-out [`Arc<MathBox>`] values for worksheet streams.
///
/// Because [`CacheKey`] intentionally excludes [`Theme`], switching between any of the 6 palettes
/// incurs **zero** relayout work.
#[derive(Debug)]
pub struct MathViewCache {
    metrics: MathMetrics,
    entries: HashMap<CacheKey, Option<Arc<MathBox>>>,
    layout_count: u64,
}

impl Default for MathViewCache {
    fn default() -> Self {
        Self::new()
    }
}

impl MathViewCache {
    /// Creates an empty [`MathViewCache`] initialized with [`MathMetrics::stix_two_math`].
    pub fn new() -> Self {
        Self {
            metrics: MathMetrics::stix_two_math(),
            entries: HashMap::new(),
            layout_count: 0,
        }
    }

    /// Total number of fresh `mathrix-mathlayout` computations performed (cache misses).
    pub const fn layout_count(&self) -> u64 {
        self.layout_count
    }

    /// Lays out (or fetches from cache) a MathRix expression string as a 2D [`MathBox`].
    pub fn layout_code(
        &mut self,
        src: &str,
        config: &ParseConfig,
        font_size: f32,
        base_role: ColorRole,
    ) -> Option<Arc<MathBox>> {
        let safe_fs = if font_size.is_finite() {
            font_size.clamp(6.0, 256.0)
        } else {
            20.0
        };
        let key = CacheKey {
            kind: 0,
            lhs: String::new(),
            src: src.to_owned(),
            decimal_comma: config.decimal == DecimalMark::Comma,
            font_size_tenths: (safe_fs * 10.0).round() as u32,
            role: base_role,
        };
        if let Some(hit) = self.entries.get(&key) {
            return hit.clone();
        }
        if self.entries.len() >= MAX_CACHE_ENTRIES {
            self.entries.clear();
        }
        let computed = parse_code_to_dnode(src, config).map(|dnode| {
            self.layout_count = self.layout_count.saturating_add(1);
            Arc::new(layout_dnode_with_role(
                &dnode,
                safe_fs,
                &self.metrics,
                base_role,
            ))
        });
        self.entries.insert(key, computed.clone());
        computed
    }

    /// Lays out `src` scaled down cleanly to fit within `max_width` (down to `min_font_size`)
    /// so wide showcase formulas in `Ctrl+K` never overflow their card bounds.
    pub fn layout_code_fitted(
        &mut self,
        src: &str,
        config: &ParseConfig,
        max_font_size: f32,
        min_font_size: f32,
        max_width: f32,
        base_role: ColorRole,
    ) -> Option<Arc<MathBox>> {
        let initial = self.layout_code(src, config, max_font_size, base_role)?;
        if initial.width <= max_width || max_width <= 40.0 {
            return Some(initial);
        }
        let scaled_fs =
            (max_font_size * (max_width / initial.width)).clamp(min_font_size, max_font_size);
        self.layout_code(src, config, scaled_fs, base_role)
    }

    /// Lays out (or fetches from cache) a labeled equation pair such as `x₁ = (2 − √2)`.
    pub fn layout_equation_pair(
        &mut self,
        lhs_label: &str,
        rhs_code: &str,
        config: &ParseConfig,
        font_size: f32,
        base_role: ColorRole,
    ) -> Option<Arc<MathBox>> {
        let safe_fs = if font_size.is_finite() {
            font_size.clamp(6.0, 256.0)
        } else {
            20.0
        };
        let key = CacheKey {
            kind: 1,
            lhs: lhs_label.to_owned(),
            src: rhs_code.to_owned(),
            decimal_comma: config.decimal == DecimalMark::Comma,
            font_size_tenths: (safe_fs * 10.0).round() as u32,
            role: base_role,
        };
        if let Some(hit) = self.entries.get(&key) {
            return hit.clone();
        }
        if self.entries.len() >= MAX_CACHE_ENTRIES {
            self.entries.clear();
        }
        let computed = parse_code_to_dnode(rhs_code, config).map(|rhs| {
            self.layout_count = self.layout_count.saturating_add(1);
            Arc::new(layout_equation_pair_with_role(
                lhs_label,
                &rhs,
                safe_fs,
                &self.metrics,
                base_role,
            ))
        });
        self.entries.insert(key, computed.clone());
        computed
    }
}

#[cfg(test)]
mod tests {
    use mathrix_theme::ThemeSpec;

    use super::*;

    #[test]
    fn math_view_cache_survives_all_six_theme_switches_with_zero_relayout() {
        let mut view = MathView::from_code(
            "(sqrt(2) + sqrt(6)) / 4",
            24.0,
            ColorRole::Exact,
            Theme::default_theme(),
        );
        assert_eq!(view.layout_generations(), 1);
        let initial = Arc::clone(view.cached_box().expect("valid fraction must lay out"));
        assert!(initial.is_geometrically_valid());

        // Cycle through all 6 bundled themes and verify zero relayout and identical Arc pointer.
        for spec in ThemeSpec::ALL {
            view.set_theme_value(Theme::from_spec(spec));
            assert_eq!(view.layout_generations(), 1);
            let after = view.cached_box().expect("cached box preserved");
            assert!(Arc::ptr_eq(&initial, after));
        }
    }

    #[test]
    fn math_view_cache_generates_valid_2d_boxes_for_core_expressions() {
        let mut cache = MathViewCache::new();
        let cfg = ParseConfig::default();
        let samples = [
            "(sqrt(2) + sqrt(6)) / 4",
            "x^3*cos(x) + 3*x^2*sin(x)",
            "sqrt(3 + 2*sqrt(2))",
            "2^(2^30)",
            "-(sqrt(4*a))/2",
            "abs(x - 1) / (x + 2)",
            "sin(30°)",
        ];

        for expr in samples {
            let first = cache
                .layout_code(expr, &cfg, 22.0, ColorRole::Exact)
                .unwrap_or_else(|| panic!("expected valid 2D layout for `{expr}`"));
            assert!(
                first.is_geometrically_valid(),
                "invalid MathBox geometry for `{expr}`"
            );
            assert!(first.width > 0.0 && first.height() > 0.0);

            // Second lookup must hit cache with exact Arc pointer equality.
            let second = cache
                .layout_code(expr, &cfg, 22.0, ColorRole::Exact)
                .expect("cache hit");
            assert!(Arc::ptr_eq(&first, &second));
        }
        assert_eq!(cache.layout_count(), samples.len() as u64);

        // Verify stacked fraction + radical primitives appear for `(sqrt(2) + sqrt(6)) / 4`.
        let frac = cache
            .layout_code("(sqrt(2) + sqrt(6)) / 4", &cfg, 22.0, ColorRole::Exact)
            .expect("cached fraction");
        assert!(
            frac.items
                .iter()
                .any(|it| matches!(it, LayoutItem::RuleRect { .. })),
            "fraction must contain a horizontal bar RuleRect"
        );
        assert!(
            frac.items
                .iter()
                .any(|it| matches!(it, LayoutItem::RadicalPath { .. })),
            "radicals in numerator must contain RadicalPath hooks"
        );

        // Verify labeled solve root equation pair `x_1 = 2 - sqrt(2)`.
        let root_box = cache
            .layout_equation_pair("x_1", "2 - sqrt(2)", &cfg, 20.0, ColorRole::Exact)
            .expect("valid solve root pair");
        assert!(root_box.is_geometrically_valid());
        assert!(root_box.width > 0.0 && root_box.height() > 0.0);
    }

    #[test]
    fn invalid_or_empty_expressions_return_none_without_panicking() {
        let mut cache = MathViewCache::new();
        let cfg = ParseConfig::default();
        assert!(cache.layout_code("", &cfg, 20.0, ColorRole::Ink).is_none());
        assert!(
            cache
                .layout_code("   ", &cfg, 20.0, ColorRole::Ink)
                .is_none()
        );
        assert!(
            cache
                .layout_code("((1 + ", &cfg, 20.0, ColorRole::Ink)
                .is_none()
        );
    }

    #[test]
    fn neutral_ink_and_native_unicode_math_italic_mapping() {
        let theme = Theme::default_theme();
        assert_eq!(
            resolve_color_role(ColorRole::Exact, &theme),
            to_gpui(theme.colors.text),
            "exact math answers must use crisp neutral ink, never blue"
        );
        assert_eq!(
            resolve_color_role(ColorRole::Ink, &theme),
            to_gpui(theme.colors.text)
        );
        assert_eq!(to_math_italic("x"), "𝑥");
        assert_eq!(to_math_italic("h"), "ℎ");
        assert_eq!(to_math_italic("θ"), "𝜃");
        assert_eq!(to_math_italic("n"), "𝑛");
    }

    #[test]
    fn audit_straight_bgra_unpremultiply_and_nan_font_size_cache_isolation() {
        // 1. Premultiplied light-theme ink [r=10, g=10, b=10, a=128] -> straight [b=20, g=20, r=20, a=128],
        //    and premultiplied white-on-dark [128, 128, 128, 128] -> straight [255, 255, 255, 128]!
        let mut px = vec![
            128, 128, 128, 128, // 50% alpha white -> must unpremultiply to pure white 255!
            10, 20, 40, 255, // opaque RGBA -> straight BGRA [40, 20, 10, 255]
            50, 50, 50, 0, // zero alpha -> cleared RGB [0, 0, 0, 0]
        ];
        unpremultiply_rgba_to_bgra(&mut px);
        assert_eq!(&px[0..4], &[255, 255, 255, 128]);
        assert_eq!(&px[4..8], &[40, 20, 10, 255]);
        assert_eq!(&px[8..12], &[0, 0, 0, 0]);

        // 2. NaN font_size MUST normalize to 20.0px BEFORE hashing so it NEVER poisons 6.0px lookups!
        let mut cache = MathViewCache::new();
        let cfg = ParseConfig::default();
        let b_nan = cache
            .layout_code("x^2 + 1", &cfg, f32::NAN, ColorRole::Ink)
            .unwrap();
        let b_20 = cache
            .layout_code("x^2 + 1", &cfg, 20.0, ColorRole::Ink)
            .unwrap();
        let b_6 = cache
            .layout_code("x^2 + 1", &cfg, 6.0, ColorRole::Ink)
            .unwrap();
        assert!(
            Arc::ptr_eq(&b_nan, &b_20),
            "NaN font_size must map to 20.0px cache entry"
        );
        assert!(
            !Arc::ptr_eq(&b_nan, &b_6),
            "NaN font_size must NEVER poison 6.0px entry"
        );
        assert!(b_20.height() > b_6.height() * 2.0);
    }
}
