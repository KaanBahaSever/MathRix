//! Binary & 3D mesh exporters (`MIT OR Apache-2.0`):
//! - High-DPI anti-aliased `STIX Two Math` **PNG** (`export_expr_png`, `export_worksheet_png`)
//! - Pure-Rust infinite-zoom vector **PDF 1.4** (`export_expr_pdf`, `export_worksheet_pdf`)
//! - 3D surface **Wavefront OBJ** & **STL** (ASCII & binary) (`export_surface_obj`,
//!   `export_surface_stl`, `export_surface_stl_binary`)
//! - Compressed **`*.mathrixz`** worksheet bundle (`export_mathrixz`, `import_mathrixz`).

use std::fmt::Write as _;
use std::io::{Read, Write};

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::{GzEncoder, ZlibEncoder};
use mathrix_ir::{
    Arena, BuiltinFn, Constant, DNode, EvalContext, ExprId, Func, Node, RelOp, SId, SNodeKind,
    Sign, SurfaceAst, SymbolId, SymbolTable, lower,
};
use mathrix_mathlayout::{
    ColorRole, FontStyle, LayoutItem, MathBox, MathMetrics, RasterPalette, StixMathFont,
    layout_dnode, layout_dnode_with_role, paint_math_box_onto_pixmap, render_math_box_png,
};
use mathrix_num::{DecimalRepr, Integer};
use mathrix_proto::{CellKindDto, MAX_CELL_CACHE_BYTES, WorksheetDoc, hash_cell_input};
use mathrix_syntax::{ParseConfig, parse};
use tiny_skia::{Color, Pixmap};
use ttf_parser::{GlyphId, OutlineBuilder};

use crate::ExportError;

/// Maximum uncompressed byte limit when loading a `*.mathrixz` archive (64 `MiB` zip-bomb guard).
const MAX_MATHRIXZ_BYTES: u64 = 64 * 1024 * 1024;

/// Sampling grid configuration for 3D surface mesh exports `z = f(x, y)` (OBJ / STL).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SurfaceGridConfig {
    /// Minimum `x` bound (default `-3.0`).
    pub x_min: f64,
    /// Maximum `x` bound (default `3.0`).
    pub x_max: f64,
    /// Minimum `y` bound (default `-3.0`).
    pub y_min: f64,
    /// Maximum `y` bound (default `3.0`).
    pub y_max: f64,
    /// Grid subdivisions along `x` (`>= 2`, clamped to `<= 256`).
    pub nx: usize,
    /// Grid subdivisions along `y` (`>= 2`, clamped to `<= 256`).
    pub ny: usize,
}

impl Default for SurfaceGridConfig {
    fn default() -> Self {
        Self {
            x_min: -3.0,
            x_max: 3.0,
            y_min: -3.0,
            y_max: 3.0,
            nx: 32,
            ny: 32,
        }
    }
}

/// Parses a MathRix expression directly into a human-faithful [`DNode`] without canonical
/// algebraic reordering, preserving exact term ordering (`1/(1+x^2)`, `pi/2`, `(1+1/x)^x`,
/// matrices, integrals, radicals, and limits) for PNG and Vector PDF rendering.
fn parse_surface_dnode(code: &str) -> Result<DNode, ExportError> {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return Err(ExportError::Parse("empty expression".to_owned()));
    }
    let parsed = parse(trimmed, &ParseConfig::default());
    if parsed.ast.has_errors() {
        let msg = parsed
            .diagnostics
            .first()
            .map_or_else(|| "invalid syntax".to_owned(), |d| d.message.clone());
        return Err(ExportError::Parse(msg));
    }
    Ok(convert_snode(&parsed.ast, parsed.ast.root, 0))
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
    if depth >= 128 {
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
    if depth >= 128 {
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
    if depth >= 128 {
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

/// Exports a single MathRix expression as a supersampled anti-aliased `STIX Two Math` **PNG**.
pub fn export_expr_png(code: &str, font_size: f32, scale: f32) -> Result<Vec<u8>, ExportError> {
    let dnode = parse_surface_dnode(code)?;
    let metrics = MathMetrics::stix_two_math();
    let mbox = layout_dnode(&dnode, font_size.clamp(10.0, 96.0), &metrics);
    let eff_scale = if scale.is_finite() {
        scale.clamp(1.0, 4.0)
    } else {
        2.5
    };
    render_math_box_png(
        &mbox,
        &RasterPalette::publication_black(),
        eff_scale,
        Some([255, 255, 255, 255]),
    )
    .ok_or_else(|| ExportError::Serialize("failed to rasterize expression PNG".to_owned()))
}

/// Word-wraps Markdown/plain note text into clean display lines of at most `max_chars` characters.
fn wrap_note_lines(raw: &str, max_chars: usize) -> Vec<String> {
    let limit = max_chars.max(16);
    let mut lines = Vec::new();
    for para in raw.replace("\r\n", "\n").split('\n') {
        let trimmed = para.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut cur = String::new();
        let mut cur_chars = 0usize;
        for word in trimmed.split_whitespace() {
            let w_chars = word.chars().count();
            if cur_chars > 0 && cur_chars + 1 + w_chars > limit {
                lines.push(std::mem::take(&mut cur));
                cur_chars = 0;
            }
            if w_chars > limit && cur.is_empty() {
                let mut chunk = String::new();
                for ch in word.chars() {
                    chunk.push(ch);
                    if chunk.chars().count() >= limit {
                        lines.push(std::mem::take(&mut chunk));
                    }
                }
                if !chunk.is_empty() {
                    cur_chars = chunk.chars().count();
                    cur = chunk;
                }
                continue;
            }
            if cur_chars > 0 {
                cur.push(' ');
                cur_chars += 1;
            }
            cur.push_str(word);
            cur_chars += w_chars;
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
    }
    lines
}

/// Lays out a single upright-Roman note line as a [`MathBox`] using real `STIX Two Math` advances.
fn layout_note_line(line: &str, font_size: f32) -> MathBox {
    let stix = StixMathFont::global();
    let mut width = 0.0_f32;
    for ch in line.chars() {
        if let Some(gid) = stix.glyph_id_for_styled(ch, FontStyle::Roman) {
            width += stix.glyph_advance_px(gid, font_size);
        } else if ch == ' ' {
            width += 0.28 * font_size;
        } else {
            width += 0.5 * font_size;
        }
    }
    let ascent = font_size * 0.85;
    let descent = font_size * 0.25;
    MathBox {
        width: width.max(1.0),
        ascent,
        descent,
        items: vec![LayoutItem::GlyphRun {
            x: 0.0,
            y: ascent,
            width: width.max(1.0),
            font_size,
            style: FontStyle::Roman,
            role: ColorRole::Muted,
            text: line.to_owned(),
            span: None,
        }],
    }
}

/// Exports an entire [`WorksheetDoc`] as a crisp high-DPI white-page `STIX Two Math` **PNG** sheet.
pub fn export_worksheet_png(doc: &WorksheetDoc) -> Result<Vec<u8>, ExportError> {
    let metrics = MathMetrics::stix_two_math();
    let palette = RasterPalette::publication_black();
    let scale = 2.0_f32;
    let margin = 28.0_f32;
    let row_gap = 18.0_f32;
    let ans_gap = 8.0_f32;

    let mut boxes: Vec<(f32, MathBox)> = Vec::new();
    let mut y_cur = margin;
    let mut max_w = 240.0_f32;

    for cell in &doc.cells {
        if cell.kind == CellKindDto::Note {
            let note = cell.note_markdown.as_deref().unwrap_or(&cell.input_code);
            let lines = wrap_note_lines(note, 72);
            if !lines.is_empty() {
                for line in lines {
                    let b = layout_note_line(&line, 15.0);
                    max_w = max_w.max(b.width);
                    let h = b.height();
                    boxes.push((y_cur, b));
                    y_cur += h + 5.0;
                }
                y_cur += row_gap * 0.6;
            }
            continue;
        }
        let inp_trimmed = cell.input_code.trim();
        if !inp_trimmed.is_empty()
            && let Ok(dn) = parse_surface_dnode(inp_trimmed)
        {
            let b = layout_dnode_with_role(&dn, 18.0, &metrics, ColorRole::Ink);
            max_w = max_w.max(b.width);
            let h = b.height();
            boxes.push((y_cur, b));
            y_cur += h + ans_gap;
        }
        if let Some(cache) = &cell.cache
            && let Some(exact) = &cache.exact_code
            && !exact.trim().is_empty()
            && let Ok(dn) = parse_surface_dnode(exact)
        {
            let b = layout_dnode_with_role(&dn, 22.0, &metrics, ColorRole::Exact);
            max_w = max_w.max(b.width + 18.0);
            let h = b.height();
            boxes.push((y_cur, b));
            y_cur += h + row_gap;
        } else {
            y_cur += row_gap * 0.5;
        }
    }

    if boxes.is_empty() {
        let empty_dn = mathrix_ir::DNode::Sym("MathRix".to_owned());
        let b = layout_dnode(&empty_dn, 20.0, &metrics);
        max_w = max_w.max(b.width);
        let h = b.height();
        boxes.push((y_cur, b));
        y_cur += h + margin;
    } else {
        y_cur += margin;
    }

    let logical_w = (max_w + margin * 2.0).clamp(160.0, 2048.0);
    let logical_h = y_cur.clamp(80.0, 4096.0);
    let px_w = ((logical_w * scale).ceil() as u32).clamp(1, 4096);
    let px_h = ((logical_h * scale).ceil() as u32).clamp(1, 8192);

    let mut pixmap = Pixmap::new(px_w, px_h)
        .ok_or_else(|| ExportError::Serialize("failed to allocate worksheet PNG".to_owned()))?;
    pixmap.fill(Color::WHITE);

    for (y_pos, mbox) in &boxes {
        paint_math_box_onto_pixmap(&mut pixmap, mbox, &palette, margin, *y_pos, scale);
    }

    pixmap
        .encode_png()
        .map_err(|e| ExportError::Serialize(format!("PNG encoding failed: {e}")))
}

/// Bridges `ttf-parser`'s y-up font outline into pure-vector PDF 1.4 path operators (`m`/`l`/`c`/`h`).
struct PdfOutlineBridge<'a> {
    out: &'a mut String,
    ox: f32,
    oy: f32,
    scale: f32,
    cur_x: f32,
    cur_y: f32,
    has_ops: bool,
}

impl PdfOutlineBridge<'_> {
    #[inline]
    fn tx(&self, x_du: f32) -> f32 {
        self.ox + x_du * self.scale
    }

    #[inline]
    fn ty(&self, y_du: f32) -> f32 {
        // PDF coordinate space is y-up (matching OpenType font design units!).
        self.oy + y_du * self.scale
    }
}

impl OutlineBuilder for PdfOutlineBridge<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let px = self.tx(x);
        let py = self.ty(y);
        let _ = writeln!(self.out, "{px:.3} {py:.3} m");
        self.cur_x = px;
        self.cur_y = py;
        self.has_ops = true;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let px = self.tx(x);
        let py = self.ty(y);
        let _ = writeln!(self.out, "{px:.3} {py:.3} l");
        self.cur_x = px;
        self.cur_y = py;
        self.has_ops = true;
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        // Exact degree elevation from quadratic Bezier (p0, p1, p2) to PDF cubic Bezier (c1, c2, p2).
        let qx = self.tx(x1);
        let qy = self.ty(y1);
        let px = self.tx(x);
        let py = self.ty(y);
        let c1x = self.cur_x + (2.0 / 3.0) * (qx - self.cur_x);
        let c1y = self.cur_y + (2.0 / 3.0) * (qy - self.cur_y);
        let c2x = px + (2.0 / 3.0) * (qx - px);
        let c2y = py + (2.0 / 3.0) * (qy - py);
        let _ = writeln!(
            self.out,
            "{c1x:.3} {c1y:.3} {c2x:.3} {c2y:.3} {px:.3} {py:.3} c"
        );
        self.cur_x = px;
        self.cur_y = py;
        self.has_ops = true;
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let c1x = self.tx(x1);
        let c1y = self.ty(y1);
        let c2x = self.tx(x2);
        let c2y = self.ty(y2);
        let px = self.tx(x);
        let py = self.ty(y);
        let _ = writeln!(
            self.out,
            "{c1x:.3} {c1y:.3} {c2x:.3} {c2y:.3} {px:.3} {py:.3} c"
        );
        self.cur_x = px;
        self.cur_y = py;
        self.has_ops = true;
    }

    fn close(&mut self) {
        self.out.push_str("h\n");
    }
}

fn emit_pdf_glyph(
    out: &mut String,
    stix: &StixMathFont,
    gid: GlyphId,
    ox_pt: f32,
    baseline_y_pt: f32,
    fs_pt: f32,
) {
    let mut bridge = PdfOutlineBridge {
        out,
        ox: ox_pt,
        oy: baseline_y_pt,
        scale: fs_pt / stix.upm(),
        cur_x: ox_pt,
        cur_y: baseline_y_pt,
        has_ops: false,
    };
    if stix.outline_glyph(gid, &mut bridge).is_some() && bridge.has_ops {
        out.push_str("f\n");
    }
}

/// Emits pure infinite-zoom PDF 1.4 vector commands for a [`MathBox`] placed with its top-left at
/// `(origin_x_pt, top_y_pt)` in standard PDF y-up coordinates.
fn emit_math_box_pdf_ops(out: &mut String, math_box: &MathBox, origin_x_pt: f32, top_y_pt: f32) {
    let stix = StixMathFont::global();
    out.push_str("q\n0.094 0.094 0.106 rg\n");

    for item in &math_box.items {
        match item {
            LayoutItem::GlyphRun {
                x,
                y,
                font_size,
                style,
                text,
                ..
            } => {
                let mut cx = origin_x_pt + *x;
                let base_y = top_y_pt - *y;
                for ch in text.chars() {
                    if let Some(gid) = stix.glyph_id_for_styled(ch, *style) {
                        emit_pdf_glyph(out, stix, gid, cx, base_y, *font_size);
                        cx += stix.glyph_advance_px(gid, *font_size);
                    } else if ch == '\u{2009}' {
                        cx += 0.18 * *font_size;
                    } else {
                        cx += 0.5 * *font_size;
                    }
                }
            }
            LayoutItem::RuleRect {
                x,
                y,
                width,
                height,
                ..
            } => {
                if *width > 0.0 && *height > 0.0 {
                    let rx = origin_x_pt + *x;
                    let rh = (*height).max(0.8);
                    let ry = top_y_pt - *y - rh;
                    let _ = writeln!(out, "{rx:.3} {ry:.3} {width:.3} {rh:.3} re f");
                }
            }
            LayoutItem::RadicalPath {
                points,
                stroke_width,
                font_size,
                ..
            } if points.len() >= 4 => {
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
                    let du_to_pt = base_fs / stix.upm();
                    let overbar_top_pt = top_y_pt - overbar_y;
                    let baseline_y_pt = overbar_top_pt - vc.y_max_du * du_to_pt;
                    let ox_pt = origin_x_pt + hook_right - vc.x_max_du * du_to_pt + 0.3;
                    for piece in &vc.pieces {
                        emit_pdf_glyph(
                            out,
                            stix,
                            piece.glyph_id,
                            ox_pt + piece.x_du * du_to_pt,
                            baseline_y_pt + piece.y_du * du_to_pt,
                            base_fs,
                        );
                    }
                }
            }
            LayoutItem::IntegralPath {
                points,
                stroke_width,
                font_size,
                ..
            } if points.len() >= 2 => {
                let mut min_x = f32::INFINITY;
                let mut min_y = f32::INFINITY;
                let mut max_x = f32::NEG_INFINITY;
                let mut max_y = f32::NEG_INFINITY;
                for &[px, py] in points {
                    min_x = min_x.min(px);
                    min_y = min_y.min(py);
                    max_x = max_x.max(px);
                    max_y = max_y.max(py);
                }
                let bw = (max_x - min_x).max(8.0);
                let bh = (max_y - min_y).max(16.0);
                let base_fs = if font_size.is_finite() && *font_size > 0.0 {
                    font_size.clamp(6.0, 256.0)
                } else {
                    (*stroke_width / 0.088).clamp(6.0, 256.0)
                };
                if let Some(vc) = stix.build_vertical_glyph('\u{222B}', bh, base_fs) {
                    let du_to_pt = base_fs / stix.upm();
                    let vc_w = (vc.x_max_du - vc.x_min_du).max(vc.width_du) * du_to_pt;
                    let vc_h = vc.height_du() * du_to_pt;
                    let cx_pt = origin_x_pt + min_x + bw * 0.5;
                    let cy_pt = top_y_pt - (min_y + bh * 0.5);
                    let ox_pt = cx_pt - vc_w * 0.5 - vc.x_min_du * du_to_pt;
                    let top_ink_pt = cy_pt + vc_h * 0.5;
                    let baseline_y_pt = top_ink_pt - vc.y_max_du * du_to_pt;
                    for piece in &vc.pieces {
                        emit_pdf_glyph(
                            out,
                            stix,
                            piece.glyph_id,
                            ox_pt + piece.x_du * du_to_pt,
                            baseline_y_pt + piece.y_du * du_to_pt,
                            base_fs,
                        );
                    }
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
                ..
            } if *width > 0.0 && *height > 0.0 => {
                let base_fs = if font_size.is_finite() && *font_size > 0.0 {
                    font_size.clamp(6.0, 256.0)
                } else {
                    (*stroke_width / stix.metrics().fraction_rule_thickness).clamp(6.0, 256.0)
                };
                let ch = StixMathFont::delim_char(*kind);
                if let Some(vc) = stix.build_vertical_glyph(ch, *height, base_fs) {
                    let du_to_pt = base_fs / stix.upm();
                    let vc_w = (vc.x_max_du - vc.x_min_du).max(1.0) * du_to_pt;
                    let vc_h = vc.height_du() * du_to_pt;
                    let cx_pt = origin_x_pt + *x + *width * 0.5;
                    let cy_pt = top_y_pt - (*y + *height * 0.5);
                    let ox_pt = cx_pt - vc_w * 0.5 - vc.x_min_du * du_to_pt;
                    let top_ink_pt = cy_pt + vc_h * 0.5;
                    let baseline_y_pt = top_ink_pt - vc.y_max_du * du_to_pt;
                    for piece in &vc.pieces {
                        emit_pdf_glyph(
                            out,
                            stix,
                            piece.glyph_id,
                            ox_pt + piece.x_du * du_to_pt,
                            baseline_y_pt + piece.y_du * du_to_pt,
                            base_fs,
                        );
                    }
                }
            }
            LayoutItem::SlotBox {
                x,
                y,
                width,
                height,
                ..
            } if *width > 0.0 && *height > 0.0 => {
                let rx = origin_x_pt + *x;
                let ry = top_y_pt - *y - *height;
                let _ = writeln!(
                    out,
                    "0.58 0.61 0.66 RG 0.8 w {rx:.3} {ry:.3} {width:.3} {height:.3} re S"
                );
            }
            _ => {}
        }
    }

    out.push_str("Q\n");
}

/// Assembles a minimal, standards-compliant `%PDF-1.4` binary document from `(width_pt, height_pt,
/// content_ops)` pages with `/FlateDecode` compression and exact `xref` byte offsets.
fn build_pdf_1_4(pages: &[(f32, f32, String)]) -> Result<Vec<u8>, ExportError> {
    if pages.is_empty() {
        return Err(ExportError::Serialize(
            "PDF requires at least one page".to_owned(),
        ));
    }
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    buf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    // Object numbering:
    // 1: Catalog, 2: Pages, then per page i: (3 + 2*i) = Page, (4 + 2*i) = Content stream.
    let total_objs = 2 + pages.len() * 2;
    let mut offsets: Vec<usize> = vec![0; total_objs + 1];

    // Obj 1: Catalog
    offsets[1] = buf.len();
    buf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    // Obj 2: Pages
    offsets[2] = buf.len();
    let mut kids = String::new();
    for i in 0..pages.len() {
        let page_obj = 3 + i * 2;
        let _ = write!(kids, "{page_obj} 0 R ");
    }
    let pages_str = format!(
        "2 0 obj\n<< /Type /Pages /Kids [ {kids}] /Count {} >>\nendobj\n",
        pages.len()
    );
    buf.extend_from_slice(pages_str.as_bytes());

    for (i, (w_pt, h_pt, ops)) in pages.iter().enumerate() {
        let page_obj = 3 + i * 2;
        let stream_obj = 4 + i * 2;

        // Compress PDF content stream with zlib (/FlateDecode).
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(ops.as_bytes())
            .map_err(|e| ExportError::Serialize(e.to_string()))?;
        let compressed = enc
            .finish()
            .map_err(|e| ExportError::Serialize(e.to_string()))?;

        offsets[page_obj] = buf.len();
        let page_dict = format!(
            "{page_obj} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w_pt:.2} {h_pt:.2}] /Contents {stream_obj} 0 R /Resources << >> >>\nendobj\n"
        );
        buf.extend_from_slice(page_dict.as_bytes());

        offsets[stream_obj] = buf.len();
        let header = format!(
            "{stream_obj} 0 obj\n<< /Length {} /Filter /FlateDecode >>\nstream\n",
            compressed.len()
        );
        buf.extend_from_slice(header.as_bytes());
        buf.extend_from_slice(&compressed);
        buf.extend_from_slice(b"\nendstream\nendobj\n");
    }

    let xref_offset = buf.len();
    let _ = writeln!(buf_fmt(&mut buf), "xref\n0 {}", total_objs + 1);
    buf.extend_from_slice(b"0000000000 65535 f \n");
    for off in &offsets[1..] {
        let entry = format!("{off:010} 00000 n \n");
        buf.extend_from_slice(entry.as_bytes());
    }
    let trailer = format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
        total_objs + 1
    );
    buf.extend_from_slice(trailer.as_bytes());
    Ok(buf)
}

fn buf_fmt(v: &mut Vec<u8>) -> &mut Vec<u8> {
    v
}

/// Exports a single MathRix expression as a cropped, infinite-zoom pure-vector **PDF 1.4**.
pub fn export_expr_pdf(code: &str, font_size: f32) -> Result<Vec<u8>, ExportError> {
    let dnode = parse_surface_dnode(code)?;
    let metrics = MathMetrics::stix_two_math();
    let mbox = layout_dnode(&dnode, font_size.clamp(10.0, 96.0), &metrics);
    let pad = 20.0_f32;
    let w_pt = (mbox.width + pad * 2.0).max(40.0);
    let h_pt = (mbox.height() + pad * 2.0).max(32.0);
    let mut ops = String::new();
    emit_math_box_pdf_ops(&mut ops, &mbox, pad, h_pt - pad);
    build_pdf_1_4(&[(w_pt, h_pt, ops)])
}

/// Exports a full [`WorksheetDoc`] as a paginated A4 (`595 × 842 pt`) pure-vector **PDF 1.4**.
pub fn export_worksheet_pdf(doc: &WorksheetDoc) -> Result<Vec<u8>, ExportError> {
    const PAGE_W: f32 = 595.28;
    const PAGE_H: f32 = 841.89;
    const MARGIN: f32 = 48.0;

    let metrics = MathMetrics::stix_two_math();
    let mut pages: Vec<(f32, f32, String)> = Vec::new();
    let mut ops = String::new();
    let mut cursor_top = PAGE_H - MARGIN;

    let mut push_box = |mbox: &MathBox, indent: f32, gap_after: f32| {
        let avail_w = (PAGE_W - 2.0 * MARGIN - indent).max(40.0);
        let fit_scale = if mbox.width > avail_w && mbox.width > 0.0 {
            (avail_w / mbox.width).clamp(0.25, 1.0)
        } else {
            1.0
        };
        let h = mbox.height() * fit_scale;
        if cursor_top - h < MARGIN && !ops.is_empty() {
            pages.push((PAGE_W, PAGE_H, std::mem::take(&mut ops)));
            cursor_top = PAGE_H - MARGIN;
        }
        let ox = MARGIN + indent;
        if fit_scale < 0.9999 {
            let _ = writeln!(
                ops,
                "q\n{fit_scale:.4} 0 0 {fit_scale:.4} {ox:.3} {cursor_top:.3} cm"
            );
            emit_math_box_pdf_ops(&mut ops, mbox, 0.0, 0.0);
            ops.push_str("Q\n");
        } else {
            emit_math_box_pdf_ops(&mut ops, mbox, ox, cursor_top);
        }
        cursor_top -= h + gap_after;
    };

    for cell in &doc.cells {
        if cell.kind == CellKindDto::Note {
            let note = cell.note_markdown.as_deref().unwrap_or(&cell.input_code);
            let lines = wrap_note_lines(note, 72);
            let total = lines.len();
            for (idx, line) in lines.into_iter().enumerate() {
                let b = layout_note_line(&line, 12.5);
                let gap = if idx + 1 == total { 14.0 } else { 4.5 };
                push_box(&b, 0.0, gap);
            }
            continue;
        }
        if !cell.input_code.trim().is_empty()
            && let Ok(dn) = parse_surface_dnode(&cell.input_code)
        {
            let b = layout_dnode(&dn, 16.0, &metrics);
            push_box(&b, 0.0, 8.0);
        }
        if let Some(cache) = &cell.cache
            && let Some(exact) = &cache.exact_code
            && !exact.trim().is_empty()
            && let Ok(dn) = parse_surface_dnode(exact)
        {
            let b = layout_dnode(&dn, 19.0, &metrics);
            push_box(&b, 14.0, 20.0);
        }
    }

    if ops.is_empty() && pages.is_empty() {
        let fallback = layout_dnode(
            &mathrix_ir::DNode::Sym("MathRix".to_owned()),
            18.0,
            &metrics,
        );
        emit_math_box_pdf_ops(&mut ops, &fallback, MARGIN, PAGE_H - MARGIN);
    }
    if !ops.is_empty() {
        pages.push((PAGE_W, PAGE_H, ops));
    }

    build_pdf_1_4(&pages)
}

/// Evaluates `z = f(x, y)` on a regular grid and returns `(vertices, triangle_indices)`.
/// Vertices `(x, y, z)` and 0-based triangle index triples produced by [`sample_surface_mesh`].
type SurfaceMesh = (Vec<[f64; 3]>, Vec<[usize; 3]>);

fn sample_surface_mesh(code: &str, cfg: &SurfaceGridConfig) -> Result<SurfaceMesh, ExportError> {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return Err(ExportError::Parse("empty surface expression".to_owned()));
    }
    let parsed = parse(trimmed, &ParseConfig::default());
    if parsed.ast.has_errors() {
        return Err(ExportError::Parse("invalid 3D surface syntax".to_owned()));
    }
    let mut syms = SymbolTable::new();
    let mut arena = Arena::default();
    let id = lower(&parsed.ast, &mut arena, &mut syms, &EvalContext::default())
        .map_err(|e| ExportError::Lower(e.to_string()))?;
    let x_sym = syms.intern("x");
    let y_sym = syms.intern("y");

    let nx = cfg.nx.clamp(2, 256);
    let ny = cfg.ny.clamp(2, 256);
    if !cfg.x_min.is_finite()
        || !cfg.x_max.is_finite()
        || !cfg.y_min.is_finite()
        || !cfg.y_max.is_finite()
        || cfg.x_max <= cfg.x_min
        || cfg.y_max <= cfg.y_min
    {
        return Err(ExportError::Sample("invalid 3D domain bounds".to_owned()));
    }

    let dx = (cfg.x_max - cfg.x_min) / (nx as f64);
    let dy = (cfg.y_max - cfg.y_min) / (ny as f64);
    let mut grid_idx: Vec<Option<usize>> = Vec::with_capacity((nx + 1) * (ny + 1));
    let mut verts: Vec<[f64; 3]> = Vec::new();

    for j in 0..=ny {
        let y = cfg.y_min + (j as f64) * dy;
        for i in 0..=nx {
            let x = cfg.x_min + (i as f64) * dx;
            if let Some(z) = eval_2d_f64(&arena, &syms, id, x_sym, x, y_sym, y, 0)
                && z.is_finite()
                && z.abs() < 1e6
            {
                let idx = verts.len();
                verts.push([x, y, z]);
                grid_idx.push(Some(idx));
            } else {
                grid_idx.push(None);
            }
        }
    }

    let stride = nx + 1;
    let mut tris: Vec<[usize; 3]> = Vec::new();
    for j in 0..ny {
        for i in 0..nx {
            let p00 = grid_idx[j * stride + i];
            let p10 = grid_idx[j * stride + i + 1];
            let p01 = grid_idx[(j + 1) * stride + i];
            let p11 = grid_idx[(j + 1) * stride + i + 1];
            if let (Some(a), Some(b), Some(c), Some(d)) = (p00, p10, p11, p01) {
                tris.push([a, b, c]);
                tris.push([a, c, d]);
            }
        }
    }

    if tris.is_empty() {
        return Err(ExportError::Sample(
            "surface produced zero finite triangles on the specified grid".to_owned(),
        ));
    }
    Ok((verts, tris))
}

/// Exports a 3D surface `z = f(x, y)` as a valid **Wavefront OBJ** triangle mesh.
pub fn export_surface_obj(code: &str, cfg: &SurfaceGridConfig) -> Result<String, ExportError> {
    let (verts, tris) = sample_surface_mesh(code, cfg)?;
    let safe_comment: String = code
        .trim()
        .chars()
        .map(|ch| if ch == '\r' || ch == '\n' { ' ' } else { ch })
        .collect();
    let mut out = String::with_capacity(verts.len() * 32 + tris.len() * 24);
    let _ = writeln!(out, "# MathRix 3D Surface Mesh (Wavefront OBJ)");
    let _ = writeln!(out, "# z = {safe_comment}");
    let _ = writeln!(out, "o mathrix_surface");
    for &[x, y, z] in &verts {
        let _ = writeln!(out, "v {x:.6} {y:.6} {z:.6}");
    }
    for &[a, b, c] in &tris {
        let _ = writeln!(out, "f {} {} {}", a + 1, b + 1, c + 1);
    }
    Ok(out)
}

/// Exports a 3D surface `z = f(x, y)` as a valid **ASCII STL** triangle mesh.
pub fn export_surface_stl(code: &str, cfg: &SurfaceGridConfig) -> Result<String, ExportError> {
    let (verts, tris) = sample_surface_mesh(code, cfg)?;
    let mut out = String::with_capacity(tris.len() * 160);
    out.push_str("solid mathrix_surface\n");
    for &[a, b, c] in &tris {
        let va = verts[a];
        let vb = verts[b];
        let vc = verts[c];
        let n = tri_normal(va, vb, vc);
        let _ = writeln!(out, "  facet normal {:.6} {:.6} {:.6}", n[0], n[1], n[2]);
        out.push_str("    outer loop\n");
        let _ = writeln!(out, "      vertex {:.6} {:.6} {:.6}", va[0], va[1], va[2]);
        let _ = writeln!(out, "      vertex {:.6} {:.6} {:.6}", vb[0], vb[1], vb[2]);
        let _ = writeln!(out, "      vertex {:.6} {:.6} {:.6}", vc[0], vc[1], vc[2]);
        out.push_str("    endloop\n  endfacet\n");
    }
    out.push_str("endsolid mathrix_surface\n");
    Ok(out)
}

/// Exports a 3D surface `z = f(x, y)` as a standard **binary STL** triangle mesh.
pub fn export_surface_stl_binary(
    code: &str,
    cfg: &SurfaceGridConfig,
) -> Result<Vec<u8>, ExportError> {
    let (verts, tris) = sample_surface_mesh(code, cfg)?;
    let count = u32::try_from(tris.len())
        .map_err(|_| ExportError::Serialize("STL triangle count overflow".to_owned()))?;
    let mut out = Vec::with_capacity(84 + tris.len() * 50);
    let mut header = [0u8; 80];
    let tag = b"MathRix 3D Surface Binary STL";
    header[..tag.len()].copy_from_slice(tag);
    out.extend_from_slice(&header);
    out.extend_from_slice(&count.to_le_bytes());
    for &[a, b, c] in &tris {
        let va = verts[a];
        let vb = verts[b];
        let vc = verts[c];
        let n = tri_normal(va, vb, vc);
        for v in [n, va, vb, vc] {
            for comp in v {
                out.extend_from_slice(&(comp as f32).to_le_bytes());
            }
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    Ok(out)
}

fn tri_normal(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> [f64; 3] {
    let ux = b[0] - a[0];
    let uy = b[1] - a[1];
    let uz = b[2] - a[2];
    let vx = c[0] - a[0];
    let vy = c[1] - a[1];
    let vz = c[2] - a[2];
    let nx = uy * vz - uz * vy;
    let ny = uz * vx - ux * vz;
    let nz = ux * vy - uy * vx;
    let len = (nx * nx + ny * ny + nz * nz).sqrt();
    if len > 1e-15 {
        [nx / len, ny / len, nz / len]
    } else {
        [0.0, 0.0, 1.0]
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_2d_f64(
    arena: &Arena,
    syms: &SymbolTable,
    id: ExprId,
    x_sym: SymbolId,
    x: f64,
    y_sym: SymbolId,
    y: f64,
    depth: u32,
) -> Option<f64> {
    if depth > 96 {
        return None;
    }
    let d = depth + 1;
    let v = match arena.get(id) {
        Node::Rel(RelOp::Eq, lhs, rhs) => {
            // Support explicit surface equations `z = f(x, y)` as well as `f(x, y) = z`.
            let target = match (arena.get(*lhs), arena.get(*rhs)) {
                (Node::Symbol(s), _) if syms.name(*s).eq_ignore_ascii_case("z") => *rhs,
                (_, Node::Symbol(s)) if syms.name(*s).eq_ignore_ascii_case("z") => *lhs,
                _ => *rhs,
            };
            return eval_2d_f64(arena, syms, target, x_sym, x, y_sym, y, d);
        }
        Node::Integer(n) => mathrix_num::Rational::from_integer(n.clone()).to_f64_lossy(),
        Node::Rational(r) => r.to_f64_lossy(),
        Node::Constant(Constant::Pi) => std::f64::consts::PI,
        Node::Constant(Constant::E) => std::f64::consts::E,
        Node::Symbol(s) if *s == x_sym => x,
        Node::Symbol(s) if *s == y_sym => y,
        Node::Add(xs) => {
            let mut acc = 0.0;
            for &c in xs {
                acc += eval_2d_f64(arena, syms, c, x_sym, x, y_sym, y, d)?;
            }
            acc
        }
        Node::Mul(xs) => {
            let mut acc = 1.0;
            for &c in xs {
                acc *= eval_2d_f64(arena, syms, c, x_sym, x, y_sym, y, d)?;
            }
            acc
        }
        Node::Pow(b, e) => {
            let bv = eval_2d_f64(arena, syms, *b, x_sym, x, y_sym, y, d)?;
            let ev = eval_2d_f64(arena, syms, *e, x_sym, x, y_sym, y, d)?;
            if bv < 0.0 && (ev - ev.round()).abs() < 1e-12 {
                bv.powi(ev.round() as i32)
            } else {
                bv.powf(ev)
            }
        }
        Node::Apply(Func::Builtin(func), args) if !args.is_empty() => {
            let a0 = eval_2d_f64(arena, syms, args[0], x_sym, x, y_sym, y, d)?;
            match func {
                BuiltinFn::Abs => a0.abs(),
                BuiltinFn::Sin => a0.sin(),
                BuiltinFn::Cos => a0.cos(),
                BuiltinFn::Tan => a0.tan(),
                BuiltinFn::Cot => 1.0 / a0.tan(),
                BuiltinFn::Sinh => a0.sinh(),
                BuiltinFn::Cosh => a0.cosh(),
                BuiltinFn::Tanh => a0.tanh(),
                BuiltinFn::Exp => a0.exp(),
                BuiltinFn::Ln => a0.ln(),
                BuiltinFn::Log10 => a0.log10(),
                BuiltinFn::LogBase if args.len() == 2 => {
                    let a1 = eval_2d_f64(arena, syms, args[1], x_sym, x, y_sym, y, d)?;
                    a1.ln() / a0.ln()
                }
                BuiltinFn::Atan => a0.atan(),
                BuiltinFn::Asin => a0.asin(),
                BuiltinFn::Acos => a0.acos(),
                _ => return None,
            }
        }
        Node::Apply(Func::User(sym), args) if !args.is_empty() => {
            let a0 = eval_2d_f64(arena, syms, args[0], x_sym, x, y_sym, y, d)?;
            match syms.name(*sym).to_ascii_lowercase().as_str() {
                "floor" if args.len() == 1 => a0.floor(),
                "ceil" if args.len() == 1 => a0.ceil(),
                "round" if args.len() == 1 => a0.round(),
                "sqrt" if args.len() == 1 => a0.sqrt(),
                "cbrt" if args.len() == 1 => a0.cbrt(),
                "sec" if args.len() == 1 => 1.0 / a0.cos(),
                "csc" if args.len() == 1 => 1.0 / a0.sin(),
                "min" if args.len() == 2 => {
                    let a1 = eval_2d_f64(arena, syms, args[1], x_sym, x, y_sym, y, d)?;
                    a0.min(a1)
                }
                "max" if args.len() == 2 => {
                    let a1 = eval_2d_f64(arena, syms, args[1], x_sym, x, y_sym, y, d)?;
                    a0.max(a1)
                }
                "atan2" if args.len() == 2 => {
                    let a1 = eval_2d_f64(arena, syms, args[1], x_sym, x, y_sym, y, d)?;
                    a0.atan2(a1)
                }
                _ => return None,
            }
        }
        _ => return None,
    };
    v.is_finite().then_some(v)
}

/// Exports a [`WorksheetDoc`] into a compressed **`*.mathrixz`** (gzip-enveloped canonical UTF-8
/// JSON) archive.
pub fn export_mathrixz(doc: &WorksheetDoc) -> Result<Vec<u8>, ExportError> {
    let json = doc
        .to_canonical_json()
        .map_err(|e| ExportError::Serialize(e.to_string()))?;
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(json.as_bytes())
        .map_err(|e| ExportError::Serialize(e.to_string()))?;
    enc.finish()
        .map_err(|e| ExportError::Serialize(e.to_string()))
}

/// Imports a compressed **`*.mathrixz`** archive back into a [`WorksheetDoc`] with a strict
/// 64 `MiB` decompression ceiling, `format`/`format_version` validation, and untrusted cache
/// sanitization (`ADR-0013`).
pub fn import_mathrixz(bytes: &[u8]) -> Result<WorksheetDoc, ExportError> {
    let decoder = GzDecoder::new(bytes);
    let mut limited = decoder.take(MAX_MATHRIXZ_BYTES + 1);
    let mut raw = Vec::new();
    limited
        .read_to_end(&mut raw)
        .map_err(|e| ExportError::Serialize(format!("invalid .mathrixz archive: {e}")))?;
    if raw.len() as u64 > MAX_MATHRIXZ_BYTES {
        return Err(ExportError::Serialize(
            ".mathrixz archive exceeds 64 MiB safety limit".to_owned(),
        ));
    }
    let text = String::from_utf8(raw)
        .map_err(|e| ExportError::Serialize(format!("invalid UTF-8 in .mathrixz: {e}")))?;
    let mut parsed = WorksheetDoc::from_json_str(&text)
        .map_err(|e| ExportError::Serialize(format!("invalid worksheet in .mathrixz: {e}")))?;
    for cell in &mut parsed.doc.cells {
        if let Some(cache) = &cell.cache
            && (cache.display_bytes() > MAX_CELL_CACHE_BYTES
                || cache.input_hash != hash_cell_input(&cell.input_code))
        {
            cell.cache = None;
        }
    }
    Ok(parsed.doc)
}
