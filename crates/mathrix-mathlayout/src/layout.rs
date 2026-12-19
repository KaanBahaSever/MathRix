//! `TeX`-style 2D box layout engine mapping [`DNode`] trees to [`MathBox`] display lists, plus
//! hit testing and dependency-free SVG serialization.

use std::fmt::Write as _;

use mathrix_ir::{Constant, DNode, RelOp, SId, SNodeKind, Sign, SurfaceAst};
use mathrix_syntax::{NumberFormat, format_decimal_str};

use crate::box_model::{
    ColorRole, DelimKind, FontStyle, LayoutItem, MathBox, MathStyle, hbox, kern,
};
use crate::metrics::{MathMetrics, sanitize_font_size};

/// Maximum recursion depth before gracefully clamping to an inline ellipsis box (guards against
/// pathological deeply nested trees).
const MAX_LAYOUT_DEPTH: u32 = 128;

// Precedence levels matching `mathrix-syntax` for automatic parenthesization inside 2D boxes.
const P_REL: u8 = 10;
const P_SUM: u8 = 20;
const P_PROD: u8 = 30;
const P_UNARY: u8 = 40;
const P_POW: u8 = 50;
const P_POST: u8 = 60;

/// Lays out `dnode` at display `font_size` (pixels) using `metrics` and [`ColorRole::Ink`].
pub fn layout_dnode(dnode: &DNode, font_size: f32, metrics: &MathMetrics) -> MathBox {
    layout_dnode_with_role(dnode, font_size, metrics, ColorRole::Ink)
}

/// Lays out `dnode` at display `font_size` (pixels) using `metrics`, tinting primary value tokens
/// with `base_role` (e.g. [`ColorRole::Exact`] for exact results or [`ColorRole::Ink`] for input)
/// while keeping operators and structural bars in [`ColorRole::Operator`].
pub fn layout_dnode_with_role(
    dnode: &DNode,
    font_size: f32,
    metrics: &MathMetrics,
    base_role: ColorRole,
) -> MathBox {
    let fs = sanitize_font_size(font_size);
    let ctx = LayoutCtx {
        root_font_size: fs,
        metrics,
        base_role,
    };
    ctx.layout_node(dnode, MathStyle::Display, 0, 0)
}

/// Lays out a labeled equation pair such as `x₁ = (2 − √2)` (useful for Solve root lists and
/// `y = ...` / `r = ...` headers), automatically parsing subscript suffixes like `x_1`, `x1`, or
/// Unicode subscripts `x₁`.
pub fn layout_equation_pair(
    lhs_label: &str,
    rhs: &DNode,
    font_size: f32,
    metrics: &MathMetrics,
) -> MathBox {
    layout_equation_pair_with_role(lhs_label, rhs, font_size, metrics, ColorRole::Exact)
}

/// Like [`layout_equation_pair`], allowing callers to specify the primary [`ColorRole`].
pub fn layout_equation_pair_with_role(
    lhs_label: &str,
    rhs: &DNode,
    font_size: f32,
    metrics: &MathMetrics,
    base_role: ColorRole,
) -> MathBox {
    let fs = sanitize_font_size(font_size);
    let ctx = LayoutCtx {
        root_font_size: fs,
        metrics,
        base_role,
    };
    let lhs_box = ctx.layout_symbol_name(lhs_label, MathStyle::Display);
    let sp = kern(fs * metrics.thick_space);
    let eq_box = ctx.glyph(
        "=",
        MathStyle::Display,
        FontStyle::Roman,
        ColorRole::Operator,
    );
    let rhs_box = ctx.layout_node(rhs, MathStyle::Display, 0, 0);
    hbox(vec![lhs_box, sp.clone(), eq_box, sp, rhs_box])
}

/// Returns the index into `math_box.items` of the closest leaf item to `(x, y)` (in box-local
/// pixel coordinates), or `None` if `math_box.items` is empty.
///
/// Prefers items whose bounding box strictly contains `(x, y)` (favoring smaller/inner leaf runs
/// over enclosing delimiters), falling back to Euclidean distance to item bounding boxes.
pub fn hit_test(math_box: &MathBox, x: f32, y: f32) -> Option<usize> {
    if math_box.items.is_empty() || !x.is_finite() || !y.is_finite() {
        return None;
    }

    let mut best_inside: Option<(usize, f32)> = None;
    let mut best_dist: Option<(usize, f32)> = None;

    for (idx, item) in math_box.items.iter().enumerate() {
        let [x0, y0, x1, y1] = item.bounds();
        let dx = if x < x0 {
            x0 - x
        } else if x > x1 {
            x - x1
        } else {
            0.0
        };
        let dy = if y < y0 {
            y0 - y
        } else if y > y1 {
            y - y1
        } else {
            0.0
        };
        let dist_sq = dx * dx + dy * dy;

        if dist_sq == 0.0 {
            let area = (x1 - x0).max(1.0) * (y1 - y0).max(1.0);
            // Prefer GlyphRuns over enclosing bars/delimiters when both contain the point.
            let penalty = if matches!(item, LayoutItem::GlyphRun { .. }) {
                area
            } else {
                area + 10_000.0
            };
            if best_inside.is_none_or(|(_, best_p)| penalty < best_p) {
                best_inside = Some((idx, penalty));
            }
        } else if best_dist.is_none_or(|(_, best_d)| dist_sq < best_d) {
            best_dist = Some((idx, dist_sq));
        }
    }

    best_inside.or(best_dist).map(|(idx, _)| idx)
}

/// Serializes `math_box` into a standalone, zero-dependency `<svg>` string using `fg_hex` for
/// primary mathematical ink and `op_hex` for operators, rules, and delimiters.
pub fn to_svg(math_box: &MathBox, fg_hex: &str, op_hex: &str) -> String {
    let pad = 4.0_f32;
    let w = (math_box.width + 2.0 * pad).max(1.0);
    let h = (math_box.height() + 2.0 * pad).max(1.0);

    let mut out = String::with_capacity(256 + math_box.items.len() * 96);
    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.2}" height="{h:.2}" viewBox="0 0 {w:.2} {h:.2}">"#
    );

    let resolve_color = |role: ColorRole| -> &str {
        match role {
            ColorRole::Operator | ColorRole::Muted => op_hex,
            ColorRole::Ink | ColorRole::Exact | ColorRole::Approx | ColorRole::Accent => fg_hex,
        }
    };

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
                let color = resolve_color(*role);
                let style_attr = match style {
                    FontStyle::Roman => r#"font-style="normal" font-weight="400""#,
                    FontStyle::Italic => r#"font-style="italic" font-weight="400""#,
                    FontStyle::Bold => r#"font-style="normal" font-weight="700""#,
                };
                let px = x + pad;
                let py = y + pad;
                let escaped = escape_xml(text);
                let _ = writeln!(
                    out,
                    r#"  <text x="{px:.2}" y="{py:.2}" font-family="STIX Two Math, Cambria Math, serif" font-size="{font_size:.2}" fill="{color}" {style_attr}>{escaped}</text>"#
                );
            }
            LayoutItem::RuleRect {
                x,
                y,
                width,
                height,
                role,
            } => {
                let color = resolve_color(*role);
                let px = x + pad;
                let py = y + pad;
                let _ = writeln!(
                    out,
                    r#"  <rect x="{px:.2}" y="{py:.2}" width="{width:.2}" height="{height:.2}" fill="{color}"/>"#
                );
            }
            LayoutItem::RadicalPath {
                points,
                stroke_width,
                role,
                ..
            }
            | LayoutItem::IntegralPath {
                points,
                stroke_width,
                role,
                ..
            } => {
                if points.len() >= 2 {
                    let color = resolve_color(*role);
                    let mut d = String::with_capacity(points.len() * 18);
                    for (idx, &[px, py]) in points.iter().enumerate() {
                        let cmd = if idx == 0 { 'M' } else { 'L' };
                        let _ = write!(d, "{cmd}{:.2} {:.2} ", px + pad, py + pad);
                    }
                    let _ = writeln!(
                        out,
                        r#"  <path d="{}" fill="none" stroke="{color}" stroke-width="{stroke_width:.2}" stroke-linecap="round" stroke-linejoin="round"/>"#,
                        d.trim_end()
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
                role,
                ..
            } => {
                let color = resolve_color(*role);
                let px = x + pad;
                let py = y + pad;
                let d = delim_svg_path(*kind, px, py, *width, *height);
                let _ = writeln!(
                    out,
                    r#"  <path d="{d}" fill="none" stroke="{color}" stroke-width="{stroke_width:.2}" stroke-linecap="round" stroke-linejoin="round"/>"#
                );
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
                let color = resolve_color(*role);
                let px = x + pad;
                let py = y + pad;
                let _ = writeln!(
                    out,
                    r#"  <rect x="{px:.2}" y="{py:.2}" width="{width:.2}" height="{height:.2}" rx="2.5" fill="none" stroke="{color}" stroke-width="{stroke_width:.2}" stroke-dasharray="2.2 1.6"/>"#
                );
            }
        }
    }

    out.push_str("</svg>");
    out
}

fn delim_svg_path(kind: DelimKind, x: f32, y: f32, w: f32, h: f32) -> String {
    let x_mid = x + w * 0.5;
    let y_mid = y + h * 0.5;
    let y_bot = y + h;
    match kind {
        DelimKind::LParen => {
            let x_r = x + w * 0.82;
            let x_l = x + w * 0.16;
            format!("M{x_r:.2} {y:.2} Q{x_l:.2} {y_mid:.2} {x_r:.2} {y_bot:.2}")
        }
        DelimKind::RParen => {
            let x_l = x + w * 0.18;
            let x_r = x + w * 0.84;
            format!("M{x_l:.2} {y:.2} Q{x_r:.2} {y_mid:.2} {x_l:.2} {y_bot:.2}")
        }
        DelimKind::Pipe => {
            format!("M{x_mid:.2} {y:.2} L{x_mid:.2} {y_bot:.2}")
        }
        DelimKind::LBracket => {
            let x_r = x + w * 0.84;
            let x_l = x + w * 0.24;
            format!("M{x_r:.2} {y:.2} L{x_l:.2} {y:.2} L{x_l:.2} {y_bot:.2} L{x_r:.2} {y_bot:.2}")
        }
        DelimKind::RBracket => {
            let x_l = x + w * 0.16;
            let x_r = x + w * 0.76;
            format!("M{x_l:.2} {y:.2} L{x_r:.2} {y:.2} L{x_r:.2} {y_bot:.2} L{x_l:.2} {y_bot:.2}")
        }
        DelimKind::LBrace => {
            let x_r = x + w * 0.84;
            let x_l = x + w * 0.16;
            format!(
                "M{x_r:.2} {y:.2} Q{x_mid:.2} {y:.2} {x_mid:.2} {y_mid:.2} L{x_l:.2} {y_mid:.2} L{x_mid:.2} {y_mid:.2} Q{x_mid:.2} {y_bot:.2} {x_r:.2} {y_bot:.2}"
            )
        }
        DelimKind::RBrace => {
            let x_l = x + w * 0.16;
            let x_r = x + w * 0.84;
            format!(
                "M{x_l:.2} {y:.2} Q{x_mid:.2} {y:.2} {x_mid:.2} {y_mid:.2} L{x_r:.2} {y_mid:.2} L{x_mid:.2} {y_mid:.2} Q{x_mid:.2} {y_bot:.2} {x_l:.2} {y_bot:.2}"
            )
        }
    }
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

struct LayoutCtx<'a> {
    root_font_size: f32,
    metrics: &'a MathMetrics,
    base_role: ColorRole,
}

impl LayoutCtx<'_> {
    #[inline]
    fn style_fs(&self, style: MathStyle) -> f32 {
        let scale = style.scale(self.metrics.script_scale, self.metrics.script_script_scale);
        let floor = (self.root_font_size * 0.62).max(11.0_f32.min(self.root_font_size));
        (self.root_font_size * scale).max(floor).max(6.0)
    }

    fn glyph(
        &self,
        text: impl Into<String>,
        style: MathStyle,
        font_style: FontStyle,
        role: ColorRole,
    ) -> MathBox {
        let text = text.into();
        let fs = self.style_fs(style);
        let width = self
            .metrics
            .measure_text_width_styled(&text, fs, font_style);
        let ascent = self.metrics.run_ascent(fs);
        let descent = self.metrics.run_descent(fs);
        MathBox {
            width,
            ascent,
            descent,
            items: vec![LayoutItem::GlyphRun {
                x: 0.0,
                y: ascent,
                width,
                font_size: fs,
                style: font_style,
                role,
                text,
                span: None,
            }],
        }
    }

    fn layout_node(&self, node: &DNode, style: MathStyle, parent_prec: u8, depth: u32) -> MathBox {
        if depth >= MAX_LAYOUT_DEPTH {
            return self.glyph("…", style, FontStyle::Roman, ColorRole::Muted);
        }
        let next = depth + 1;

        match node {
            DNode::Int(i) => {
                let raw = i.to_string();
                let formatted = format_grouped_integer(&raw);
                let b = self.glyph(formatted, style, FontStyle::Roman, self.base_role);
                if i.is_negative() && parent_prec >= P_POW {
                    self.wrap_delims(b, DelimKind::LParen, DelimKind::RParen, style)
                } else {
                    b
                }
            }
            DNode::Rat(r) => {
                let neg = r.is_negative();
                let abs_r = r.abs();
                let num_node = DNode::Int(abs_r.numer());
                let den_node = DNode::Int(abs_r.denom());
                let frac = self.layout_fraction(&num_node, &den_node, style, next);
                let signed = if neg {
                    let minus = self.glyph("−", style, FontStyle::Roman, ColorRole::Operator);
                    hbox(vec![minus, frac])
                } else {
                    frac
                };
                if parent_prec >= P_POW {
                    self.wrap_delims(signed, DelimKind::LParen, DelimKind::RParen, style)
                } else {
                    signed
                }
            }
            DNode::Decimal(d) => {
                let formatted =
                    format_decimal_str(&d.to_canonical_string(), &NumberFormat::default())
                        .replace('-', "−");
                self.glyph(formatted, style, FontStyle::Roman, self.base_role)
            }
            DNode::Sym(name) => self.layout_symbol_name(name, style),
            DNode::Const(c) => self.layout_constant(*c, style),
            DNode::Neg(inner) => {
                let need_paren = parent_prec > P_UNARY;
                let minus = self.glyph("−", style, FontStyle::Roman, ColorRole::Operator);
                let inner_prec = match inner.as_ref() {
                    DNode::Sum(_) | DNode::Neg(_) => P_UNARY + 1,
                    _ => P_UNARY,
                };
                let body = self.layout_node(inner, style, inner_prec, next);
                let combined = hbox(vec![minus, body]);
                if need_paren {
                    self.wrap_delims(combined, DelimKind::LParen, DelimKind::RParen, style)
                } else {
                    combined
                }
            }
            DNode::Sum(terms) => {
                let need_paren = parent_prec > P_SUM;
                let fs = self.style_fs(style);
                let sp = kern(fs * self.metrics.med_space);
                let mut parts = Vec::with_capacity(terms.len() * 4);
                for (idx, (sign, term)) in terms.iter().enumerate() {
                    if idx == 0 {
                        if *sign == Sign::Minus {
                            parts.push(self.glyph(
                                "−",
                                style,
                                FontStyle::Roman,
                                ColorRole::Operator,
                            ));
                            parts.push(self.layout_node(term, style, P_UNARY, next));
                        } else {
                            parts.push(self.layout_node(term, style, P_SUM, next));
                        }
                    } else {
                        let op_str = match sign {
                            Sign::Plus => "+",
                            Sign::Minus => "−",
                        };
                        parts.push(sp.clone());
                        parts.push(self.glyph(
                            op_str,
                            style,
                            FontStyle::Roman,
                            ColorRole::Operator,
                        ));
                        parts.push(sp.clone());
                        let rhs_prec = if *sign == Sign::Minus {
                            P_SUM + 1
                        } else {
                            P_SUM
                        };
                        parts.push(self.layout_node(term, style, rhs_prec, next));
                    }
                }
                let combined = hbox(parts);
                if need_paren {
                    self.wrap_delims(combined, DelimKind::LParen, DelimKind::RParen, style)
                } else {
                    combined
                }
            }
            DNode::Product(factors) => {
                let need_paren = parent_prec > P_PROD;
                let fs = self.style_fs(style);
                let thin = kern(fs * self.metrics.thin_space);
                let med = kern(fs * self.metrics.med_space * 0.7);
                let mut parts = Vec::with_capacity(factors.len() * 3);

                for (idx, f) in factors.iter().enumerate() {
                    if idx > 0 {
                        let prev = &factors[idx - 1];
                        if needs_explicit_dot(prev, f) {
                            parts.push(med.clone());
                            parts.push(self.glyph(
                                "·",
                                style,
                                FontStyle::Roman,
                                ColorRole::Operator,
                            ));
                            parts.push(med.clone());
                        } else {
                            parts.push(thin.clone());
                        }
                    }
                    let f_prec = if idx > 0 && matches!(f, DNode::Neg(_)) {
                        P_UNARY + 1
                    } else {
                        P_PROD
                    };
                    parts.push(self.layout_node(f, style, f_prec, next));
                }
                let combined = hbox(parts);
                if need_paren {
                    self.wrap_delims(combined, DelimKind::LParen, DelimKind::RParen, style)
                } else {
                    combined
                }
            }
            DNode::Frac(num, den) => {
                let frac = self.layout_fraction(num, den, style, next);
                if parent_prec >= P_POW {
                    self.wrap_delims(frac, DelimKind::LParen, DelimKind::RParen, style)
                } else {
                    frac
                }
            }
            DNode::Root { index, radicand } => {
                let rad = self.layout_radical(index.as_deref(), radicand, style, next);
                if parent_prec > P_POW {
                    self.wrap_delims(rad, DelimKind::LParen, DelimKind::RParen, style)
                } else {
                    rad
                }
            }
            DNode::Pow(base, exp) => {
                // Recognize un-simplified `x^(1/n)` lowered from `nthroot(n, x)` as a real 2D root!
                if let DNode::Frac(num, den) = exp.as_ref()
                    && matches!(num.as_ref(), DNode::Int(k) if k.is_one())
                {
                    let idx_opt = match den.as_ref() {
                        DNode::Int(n) if *n == 2i64 => None,
                        other => Some(other),
                    };
                    let rad = self.layout_radical(idx_opt, base, style, next);
                    return if parent_prec > P_POW {
                        self.wrap_delims(rad, DelimKind::LParen, DelimKind::RParen, style)
                    } else {
                        rad
                    };
                }
                let pow_box = self.layout_power(base, exp, style, next);
                if parent_prec > P_POW {
                    self.wrap_delims(pow_box, DelimKind::LParen, DelimKind::RParen, style)
                } else {
                    pow_box
                }
            }
            DNode::Paren(inner) => {
                let child = self.layout_node(inner, style, 0, next);
                self.wrap_delims(child, DelimKind::LParen, DelimKind::RParen, style)
            }
            DNode::Apply { name, args } => self.layout_apply(name, args, style, next),
            DNode::Factorial(inner) => {
                let child = self.layout_node(inner, style, P_POST, next);
                let bang = self.glyph("!", style, FontStyle::Roman, ColorRole::Operator);
                hbox(vec![child, bang])
            }
            DNode::Rel { op, lhs, rhs } => {
                let fs = self.style_fs(style);
                let sp = kern(fs * self.metrics.thick_space);
                let l = self.layout_node(lhs, style, P_REL, next);
                let r = self.layout_node(rhs, style, P_REL, next);
                let op_sym = match op {
                    RelOp::Eq => "=",
                    RelOp::Ne => "≠",
                    RelOp::Lt => "<",
                    RelOp::Le => "≤",
                    RelOp::Gt => ">",
                    RelOp::Ge => "≥",
                };
                let op_box = self.glyph(op_sym, style, FontStyle::Roman, ColorRole::Operator);
                hbox(vec![l, sp.clone(), op_box, sp, r])
            }
            DNode::Matrix {
                rows,
                cols,
                entries,
            } => self.layout_matrix(*rows, *cols, entries, style, next),
            DNode::Str(s) => {
                self.glyph(format!("\"{s}\""), style, FontStyle::Roman, self.base_role)
            }
            DNode::Error(raw) => {
                self.glyph(raw.clone(), style, FontStyle::Roman, ColorRole::Accent)
            }
        }
    }

    fn layout_symbol_name(&self, name: &str, style: MathStyle) -> MathBox {
        // Render fillable placeholder slot `□` (U+25A1) as a crisp accented template box so both
        // live 2D previews and 2D keypad buttons display publication-grade empty slots.
        if name == "\u{25A1}" {
            let fs = self.style_fs(style);
            let box_w = (fs * 0.62).max(7.0);
            let box_h = (fs * 0.68).max(8.0);
            let ascent = (box_h * 0.90).max(6.0);
            let descent = (box_h - ascent).max(0.08 * fs);
            let pad_x = (fs * 0.08).max(1.0);
            let stroke_w = (fs * 0.065).max(1.0);
            return MathBox {
                width: box_w + pad_x * 2.0,
                ascent,
                descent,
                items: vec![LayoutItem::SlotBox {
                    x: pad_x,
                    y: 0.0,
                    width: box_w,
                    height: box_h,
                    stroke_width: stroke_w,
                    role: ColorRole::Accent,
                    span: None,
                }],
            };
        }

        // Handle explicit `base_sub` notation (e.g. `x_1`, `v_0`, `theta_2`) as real lowered
        // subscripts, as well as Greek display aliases (`theta` -> `θ`, `alpha` -> `α`, etc.).
        if let Some((base_raw, sub_raw)) = name.split_once('_')
            && !base_raw.is_empty()
            && !sub_raw.is_empty()
            && !sub_raw.contains('_')
        {
            let base_disp = greek_or_ident(base_raw);
            let base_box = self.glyph(base_disp, style, FontStyle::Italic, self.base_role);
            let sub_style = style.script_child();
            let sub_is_num = sub_raw.chars().all(|c| c.is_ascii_digit());
            let sub_font = if sub_is_num {
                FontStyle::Roman
            } else {
                FontStyle::Italic
            };
            let sub_box = self.glyph(sub_raw.to_owned(), sub_style, sub_font, self.base_role);
            return self.attach_subscript(base_box, sub_box, style);
        }

        // Convert trailing Unicode subscript digits (e.g. `x₁`, `t₂`) into real script-sized
        // subscripts so root labels look publication-grade!
        if let Some(sub_start) = name.find(|c: char| ('₀'..='₉').contains(&c))
            && sub_start > 0
            && name[sub_start..].chars().all(|c| ('₀'..='₉').contains(&c))
        {
            let base_raw = &name[..sub_start];
            let sub_ascii: String = name[sub_start..]
                .chars()
                .map(|c| char::from(b'0' + (c as u32 - '₀' as u32) as u8))
                .collect();
            let base_box = self.glyph(
                greek_or_ident(base_raw),
                style,
                FontStyle::Italic,
                self.base_role,
            );
            let sub_box = self.glyph(
                sub_ascii,
                style.script_child(),
                FontStyle::Roman,
                self.base_role,
            );
            return self.attach_subscript(base_box, sub_box, style);
        }

        let disp = greek_or_ident(name);
        self.glyph(disp, style, FontStyle::Italic, self.base_role)
    }

    fn layout_constant(&self, c: Constant, style: MathStyle) -> MathBox {
        match c {
            Constant::Pi => self.glyph("π", style, FontStyle::Roman, self.base_role),
            Constant::E => self.glyph("e", style, FontStyle::Italic, self.base_role),
            Constant::I => self.glyph("i", style, FontStyle::Italic, self.base_role),
            Constant::EulerGamma => self.glyph("γ", style, FontStyle::Italic, self.base_role),
            Constant::Infinity => self.glyph("∞", style, FontStyle::Roman, self.base_role),
            Constant::Undefined => {
                self.glyph("undefined", style, FontStyle::Roman, ColorRole::Accent)
            }
            Constant::True => self.glyph("true", style, FontStyle::Roman, self.base_role),
            Constant::False => self.glyph("false", style, FontStyle::Roman, self.base_role),
        }
    }

    /// `TeX` Appendix G Rule 15 stacked fraction layout:
    /// - Numerator and denominator are laid out in `style.fraction_child()`,
    /// - Horizontal bar (`RuleRect`) sits cleanly centered on `axis_height`,
    /// - Strict vertical separation guarantees `num_bottom < rule_top` and `rule_bottom < den_top`.
    fn layout_fraction(&self, num: &DNode, den: &DNode, style: MathStyle, depth: u32) -> MathBox {
        let fs = self.style_fs(style);
        let child_style = style.fraction_child();

        let num_box = self.layout_node(num, child_style, 0, depth);
        let den_box = self.layout_node(den, child_style, 0, depth);

        let axis = fs * self.metrics.axis_height;
        let rule_h = (fs * self.metrics.fraction_rule_thickness).max(1.0);
        let gap = (fs * self.metrics.fraction_gap_min).max(1.5);
        let pad_x = fs * self.metrics.fraction_padding_x;

        // Distance of numerator baseline above outer baseline.
        let min_num_shift = axis + 0.5 * rule_h + gap + num_box.descent;
        let num_shift = (fs * self.metrics.fraction_num_shift_up).max(min_num_shift);

        // Distance of denominator baseline below outer baseline.
        let min_den_shift = (0.5 * rule_h + gap + den_box.ascent) - axis;
        let den_shift = (fs * self.metrics.fraction_den_shift_down).max(min_den_shift);

        let ascent = (num_shift + num_box.ascent).max(axis + 0.5 * rule_h);
        let descent = (den_shift + den_box.descent).max((0.5 * rule_h - axis).max(0.0));

        let inner_w = num_box.width.max(den_box.width);
        let bar_w = inner_w + 2.0 * pad_x;
        let outer_pad = fs * 0.08;
        let total_w = bar_w + 2.0 * outer_pad;

        let num_x = outer_pad + (bar_w - num_box.width) * 0.5;
        let den_x = outer_pad + (bar_w - den_box.width) * 0.5;

        // Baseline of outer box sits at `y = ascent`.
        let num_y_top = (ascent - num_shift) - num_box.ascent;
        let den_y_top = (ascent + den_shift) - den_box.ascent;
        let rule_y_top = ascent - axis - 0.5 * rule_h;

        let mut items = Vec::with_capacity(num_box.items.len() + den_box.items.len() + 1);
        for mut it in num_box.items {
            it.translate(num_x, num_y_top);
            items.push(it);
        }
        items.push(LayoutItem::RuleRect {
            x: outer_pad,
            y: rule_y_top,
            width: bar_w,
            height: rule_h,
            role: ColorRole::Operator,
        });
        for mut it in den_box.items {
            it.translate(den_x, den_y_top);
            items.push(it);
        }

        MathBox {
            width: total_w,
            ascent,
            descent,
            items,
        }
    }

    /// `TeX` Appendix G Rule 11 radical layout (`√radicand` and `ⁿ√radicand`):
    /// - Draws a crisp vector hook (`RadicalPath`) whose bottom tip reaches the radicand's full
    ///   depth and whose diagonal stroke rises cleanly to the overbar (`RuleRect`) spanning the
    ///   full radicand width,
    /// - Optional index `n` is tucked above the left hook in `ScriptScript` style.
    fn layout_radical(
        &self,
        index: Option<&DNode>,
        radicand: &DNode,
        style: MathStyle,
        depth: u32,
    ) -> MathBox {
        let fs = self.style_fs(style);
        let rad_box = self.layout_node(radicand, style, 0, depth);

        let rule_h = (fs * self.metrics.radical_rule_thickness).max(0.8);
        let v_gap = (fs * self.metrics.radical_vertical_gap).max(1.6);
        let extra_asc = (fs * self.metrics.radical_extra_ascender).max(1.2);
        let rad_pad_l = fs * 0.04;
        let rad_pad_r = fs * 0.10;

        let stix = crate::stix_font::StixMathFont::global();
        let base_vc = stix.base_glyph_construction('\u{221A}');
        let (base_rad_w, base_rad_h, base_y_max_px) =
            base_vc
                .as_ref()
                .map_or(((fs * 0.66).max(9.0), fs * 0.98, fs * 0.92), |vc| {
                    let w = ((vc.x_max_du - vc.x_min_du).max(vc.width_du) / stix.upm() * fs)
                        .max(fs * 0.54);
                    let h = (vc.height_du() / stix.upm() * fs).max(fs * 0.90);
                    let y_max = (vc.y_max_du / stix.upm() * fs).max(fs * 0.80);
                    (w, h, y_max)
                });

        // Single-line normal radicands (`√8`, `√x`, `√(x+1)`) MUST keep the optical base `√` glyph
        // aligned cleanly to the baseline (tip never droops > 1–2 px below baseline!). Only truly
        // tall radicands (stacked fractions, matrices, nested radicals, tall powers) step up to
        // OpenType `MATH` GlyphVariants / GlyphAssembly.
        let compact_top = rad_box.ascent + v_gap * 0.45 + rule_h;
        let is_single_line =
            compact_top <= base_y_max_px + fs * 0.08 && rad_box.descent <= fs * 0.36;

        let (mut overbar_y_above_base, hook_w, actual_rad_h) = if is_single_line {
            let overbar = compact_top.max(base_y_max_px);
            (overbar, base_rad_w, base_rad_h)
        } else {
            let overbar = rad_box.ascent + v_gap + rule_h;
            let desired_rad_h = (overbar + rad_box.descent + fs * 0.04).max(base_rad_h);
            let (w, h) = stix
                .build_vertical_glyph('\u{221A}', desired_rad_h, fs)
                .map_or(((fs * 0.66).max(9.0), desired_rad_h), |vc| {
                    let w = ((vc.x_max_du - vc.x_min_du).max(vc.width_du) / stix.upm() * fs)
                        .max(fs * 0.54);
                    let h = (vc.height_du() / stix.upm() * fs).max(desired_rad_h);
                    (w, h)
                });
            let excess = (h - desired_rad_h).max(0.0);
            (overbar + excess * 0.45, w, h)
        };
        if is_single_line {
            // Keep the base radical's bottom tip cleanly anchored near the baseline (never > ~2 px droop).
            let max_overbar = base_rad_h + fs * 0.04;
            if overbar_y_above_base > max_overbar {
                overbar_y_above_base = max_overbar;
            }
        }

        let idx_box = index.map(|idx| self.layout_node(idx, MathStyle::ScriptScript, 0, depth));
        let idx_kern_x = idx_box
            .as_ref()
            .map_or(0.0, |ib| (ib.width - hook_w * 0.22).max(0.0) + fs * 0.14);

        let base_ascent = overbar_y_above_base + extra_asc;
        let tip_below_base = (actual_rad_h - overbar_y_above_base).max(0.0);
        let base_descent = if is_single_line {
            rad_box.descent.max(tip_below_base + fs * 0.03)
        } else {
            (rad_box.descent + fs * 0.04).max(tip_below_base + fs * 0.04)
        };

        // If the optional root index rises taller than the overbar, raise total ascent cleanly.
        let idx_raise_from_bottom = (base_ascent + base_descent) * 0.62;
        let idx_top_above_base = idx_box.as_ref().map_or(0.0, |ib| {
            (idx_raise_from_bottom - base_descent) + ib.height() + fs * 0.06
        });
        let ascent = base_ascent.max(idx_top_above_base);
        let descent = base_descent;

        let overbar_y = ascent - overbar_y_above_base;
        let hook_left = idx_kern_x;
        let hook_right = hook_left + hook_w;
        let rad_x = hook_right + rad_pad_l;
        let rad_y_top = ascent - rad_box.ascent;
        let overbar_end_x = rad_x + rad_box.width + rad_pad_r;
        let total_w = overbar_end_x + fs * 0.06;

        // Exact radical geometry anchor points (`points[3]` joins `RuleRect` at `(hook_right, overbar_y)`):
        let box_bot = overbar_y + actual_rad_h;
        let mid_y = overbar_y + (box_bot - overbar_y) * 0.55;
        let peak_y = overbar_y + rule_h * 0.5;
        let points = vec![
            [hook_left + hook_w * 0.02, mid_y + fs * 0.07],
            [hook_left + hook_w * 0.22, mid_y],
            [hook_left + hook_w * 0.50, box_bot],
            [hook_right, peak_y],
            [overbar_end_x, peak_y],
        ];

        let mut items = Vec::with_capacity(
            rad_box.items.len() + idx_box.as_ref().map_or(0, |b| b.items.len()) + 2,
        );

        if let Some(ib) = idx_box {
            let ix = (hook_left + hook_w * 0.20 - ib.width - fs * 0.04).max(0.0);
            let iy = (mid_y - ib.height() - fs * 0.16).max(0.0);
            for mut it in ib.items {
                it.translate(ix, iy);
                items.push(it);
            }
        }

        items.push(LayoutItem::RadicalPath {
            points,
            stroke_width: rule_h,
            font_size: fs,
            role: ColorRole::Operator,
        });
        items.push(LayoutItem::RuleRect {
            x: hook_right,
            y: overbar_y,
            width: (overbar_end_x - hook_right).max(1.0),
            height: rule_h,
            role: ColorRole::Operator,
        });

        for mut it in rad_box.items {
            it.translate(rad_x, rad_y_top);
            items.push(it);
        }

        MathBox {
            width: total_w,
            ascent,
            descent,
            items,
        }
    }

    /// `TeX` Appendix G Rule 18 superscript layout (`base^exp`).
    fn layout_power(&self, base: &DNode, exp: &DNode, style: MathStyle, depth: u32) -> MathBox {
        let base_box = self.layout_node(base, style, P_POW + 1, depth);
        let exp_box = self.layout_node(exp, style.script_child(), 0, depth);
        self.attach_superscript(base_box, exp_box, style)
    }

    fn attach_superscript(&self, base_box: MathBox, exp_box: MathBox, style: MathStyle) -> MathBox {
        let fs = self.style_fs(style);
        // Shift superscript baseline upward enough to clear tall bases (e.g. fractions or nested powers).
        let base_shift = fs * self.metrics.sup_shift_up;
        let tall_shift = (base_box.ascent - fs * 0.28).max(0.0) + exp_box.descent;
        let sup_shift = base_shift.max(tall_shift);

        let ascent = base_box.ascent.max(sup_shift + exp_box.ascent);
        let descent = base_box.descent;
        let gap_x = fs * 0.04;
        let exp_x = base_box.width + gap_x;
        let total_w = exp_x + exp_box.width + fs * 0.04;

        let base_y_top = ascent - base_box.ascent;
        let exp_y_top = (ascent - sup_shift) - exp_box.ascent;

        let mut items = Vec::with_capacity(base_box.items.len() + exp_box.items.len());
        for mut it in base_box.items {
            it.translate(0.0, base_y_top);
            items.push(it);
        }
        for mut it in exp_box.items {
            it.translate(exp_x, exp_y_top);
            items.push(it);
        }

        MathBox {
            width: total_w,
            ascent,
            descent,
            items,
        }
    }

    fn attach_subscript(&self, base_box: MathBox, sub_box: MathBox, style: MathStyle) -> MathBox {
        let fs = self.style_fs(style);
        let sub_shift = (fs * self.metrics.sub_shift_down).max(base_box.descent + fs * 0.06);
        let ascent = base_box.ascent.max((sub_box.ascent - sub_shift).max(0.0));
        let descent = base_box.descent.max(sub_shift + sub_box.descent);

        let sub_x = base_box.width + fs * 0.02;
        let total_w = sub_x + sub_box.width + fs * 0.04;

        let base_y_top = ascent - base_box.ascent;
        let sub_y_top = (ascent + sub_shift) - sub_box.ascent;

        let mut items = Vec::with_capacity(base_box.items.len() + sub_box.items.len());
        for mut it in base_box.items {
            it.translate(0.0, base_y_top);
            items.push(it);
        }
        for mut it in sub_box.items {
            it.translate(sub_x, sub_y_top);
            items.push(it);
        }

        MathBox {
            width: total_w,
            ascent,
            descent,
            items,
        }
    }

    /// Lays out indefinite `∫ f(x) dx` or definite `∫_a^b f(x) dx` with a smooth tall vector `∫`
    /// rendered strictly in neutral operator ink (`ColorRole::Operator`).
    fn layout_integral(&self, args: &[DNode], style: MathStyle, depth: u32) -> MathBox {
        let fs = self.style_fs(style);
        let body_raw = self.layout_node(&args[0], style, P_PROD, depth);
        let body = if matches!(args[0], DNode::Sum(_)) {
            self.wrap_delims(body_raw, DelimKind::LParen, DelimKind::RParen, style)
        } else {
            body_raw
        };
        let var_box = self.layout_node(&args[1], style, 0, depth);
        let d_box = self.glyph("d", style, FontStyle::Roman, ColorRole::Operator);

        // Tall balanced integral sign centered around the mathematical axis using STIX Two Math's
        // real OpenType `MATH` display-style variant / vertical assembly dimensions.
        let axis = fs * self.metrics.axis_height;
        let min_h = fs * 2.05;
        let target_h = (body.height() + fs * 0.40).max(min_h);
        let stix = crate::stix_font::StixMathFont::global();
        let (stix_w, stix_h, stix_ic) = stix.build_vertical_glyph('\u{222B}', target_h, fs).map_or(
            ((fs * 0.68).max(12.0), target_h, fs * 0.16),
            |vc| {
                let w =
                    ((vc.x_max_du - vc.x_min_du).max(vc.width_du) / stix.upm() * fs).max(fs * 0.58);
                let h = (vc.height_du() / stix.upm() * fs).max(target_h);
                let ic = vc
                    .pieces
                    .first()
                    .and_then(|p| stix.italic_correction_du(p.glyph_id))
                    .map_or(fs * 0.16, |v| (v / stix.upm()) * fs);
                (w, h, ic)
            },
        );
        let half_h = stix_h * 0.5;
        let int_ascent = (axis + half_h).max(body.ascent + fs * 0.2);
        let int_descent = (half_h - axis).max(body.descent + fs * 0.2);
        let int_h = int_ascent + int_descent;
        let int_w = stix_w;
        let stroke_w = (fs * 0.088).max(0.8);

        // Smooth 24-segment vector S-curve for `∫`: top hook curls right, diagonal stem, bottom hook curls left.
        let x0 = int_w * 0.08;
        let x1 = int_w * 0.92;
        let y_top = stroke_w * 0.6;
        let y_bot = int_h - stroke_w * 0.6;
        let hook_h = (int_h * 0.14).clamp(4.0, fs * 0.38);

        let mut pts = Vec::with_capacity(25);
        // Top hook (6 points curling right-to-center)
        for i in 0..=6 {
            let t = i as f32 / 6.0;
            let angle = std::f32::consts::PI * (0.12 + 0.88 * t);
            let cx = int_w * 0.68;
            let rx = x1 - cx;
            let px = cx + rx * angle.cos();
            let py = y_top + hook_h * (1.0 - angle.sin());
            pts.push([px, py]);
        }
        // Main gently slanted stem (11 points)
        let stem_top_x = pts.last().map_or(int_w * 0.56, |p| p[0]);
        let stem_top_y = pts.last().map_or(y_top + hook_h, |p| p[1]);
        let stem_bot_x = int_w * 0.44;
        let stem_bot_y = y_bot - hook_h;
        for i in 1..=10 {
            let t = i as f32 / 10.0;
            let px = stem_top_x + (stem_bot_x - stem_top_x) * t;
            let py = stem_top_y + (stem_bot_y - stem_top_y) * t;
            pts.push([px, py]);
        }
        // Bottom hook (6 points curling center-to-left)
        for i in 1..=6 {
            let t = i as f32 / 6.0;
            let angle = std::f32::consts::PI * (0.88 * t);
            let cx = int_w * 0.30;
            let rx = stem_bot_x - cx;
            let px = cx + rx * angle.cos().clamp(-1.0, 1.0);
            let py = (y_bot - hook_h) + hook_h * angle.sin();
            pts.push([px.max(x0), py.min(y_bot)]);
        }

        let mut sign_box = MathBox {
            width: int_w,
            ascent: int_ascent,
            descent: int_descent,
            items: vec![LayoutItem::IntegralPath {
                points: pts,
                stroke_width: stroke_w,
                font_size: fs,
                role: ColorRole::Operator,
            }],
        };

        // Definite integral limits `a` (bottom) and `b` (top) to the right of `∫`.
        if args.len() == 4 {
            let lim_style = style.script_child();
            let lower_box = self.layout_node(&args[2], lim_style, 0, depth);
            let upper_box = self.layout_node(&args[3], lim_style, 0, depth);

            let lim_x_top = int_w + fs * 0.06;
            let lim_x_bot = (int_w - stix_ic * 0.65).max(int_w * 0.55);
            let upper_top_y = -upper_box.ascent * 0.12;
            let lift = (-upper_top_y).max(0.0);
            let new_ascent = sign_box.ascent + lift;

            let lower_y_top = (new_ascent + sign_box.descent) - lower_box.height() * 0.72;
            let new_descent = sign_box
                .descent
                .max(lower_y_top + lower_box.height() - new_ascent);

            let mut items = Vec::with_capacity(
                sign_box.items.len() + upper_box.items.len() + lower_box.items.len(),
            );
            for mut it in sign_box.items {
                it.translate(0.0, lift);
                items.push(it);
            }
            for mut it in upper_box.items {
                it.translate(lim_x_top, upper_top_y + lift);
                items.push(it);
            }
            for mut it in lower_box.items {
                it.translate(lim_x_bot.max(0.0), lower_y_top);
                items.push(it);
            }
            let total_w = int_w
                .max(lim_x_top + upper_box.width)
                .max(lim_x_bot.max(0.0) + lower_box.width)
                + fs * 0.06;
            sign_box = MathBox {
                width: total_w,
                ascent: new_ascent,
                descent: new_descent,
                items,
            };
        }

        hbox(vec![
            sign_box,
            kern(fs * self.metrics.thin_space * 1.4),
            body,
            kern(fs * self.metrics.med_space * 0.8),
            d_box,
            kern(fs * 0.04),
            var_box,
        ])
    }

    /// Centers `under_box` directly beneath `op_box` (used for `\lim_{x \to a}`).
    fn stack_underscript(&self, op_box: MathBox, under_box: MathBox, style: MathStyle) -> MathBox {
        let fs = self.style_fs(style);
        let gap = (fs * 0.10).max(1.5);
        let width = op_box.width.max(under_box.width);
        let op_x = (width - op_box.width) * 0.5;
        let under_x = (width - under_box.width) * 0.5;

        let ascent = op_box.ascent;
        let descent = op_box.descent + gap + under_box.height();
        let under_y_top = op_box.ascent + op_box.descent + gap;

        let mut items = Vec::with_capacity(op_box.items.len() + under_box.items.len());
        for mut it in op_box.items {
            it.translate(op_x, 0.0);
            items.push(it);
        }
        for mut it in under_box.items {
            it.translate(under_x, under_y_top);
            items.push(it);
        }

        MathBox {
            width,
            ascent,
            descent,
            items,
        }
    }

    /// Renders an aligned 2D matrix or row-vector inside crisp neutral-ink stretchy `[ ... ]` brackets.
    fn layout_matrix(
        &self,
        rows: u16,
        cols: u16,
        entries: &[DNode],
        style: MathStyle,
        depth: u32,
    ) -> MathBox {
        let r_cnt = usize::from(rows);
        let c_cnt = usize::from(cols);
        if r_cnt == 0 || c_cnt == 0 || entries.len() != r_cnt * c_cnt {
            return self.glyph("[]", style, FontStyle::Roman, ColorRole::Operator);
        }

        let fs = self.style_fs(style);
        let cell_style = if r_cnt > 1 {
            style.fraction_child()
        } else {
            style
        };

        let mut cell_boxes: Vec<MathBox> = Vec::with_capacity(entries.len());
        let mut col_w = vec![0.0f32; c_cnt];
        let mut row_asc = vec![0.0f32; r_cnt];
        let mut row_desc = vec![0.0f32; r_cnt];

        for r in 0..r_cnt {
            for c in 0..c_cnt {
                let b = self.layout_node(&entries[r * c_cnt + c], cell_style, 0, depth);
                col_w[c] = col_w[c].max(b.width);
                row_asc[r] = row_asc[r].max(b.ascent);
                row_desc[r] = row_desc[r].max(b.descent);
                cell_boxes.push(b);
            }
        }

        let col_gap = fs * 0.72;
        let row_gap = fs * 0.34;
        let pad_x = fs * 0.16;

        let mut col_x = vec![0.0f32; c_cnt];
        let mut cur_x = pad_x;
        for c in 0..c_cnt {
            col_x[c] = cur_x;
            cur_x += col_w[c] + if c + 1 < c_cnt { col_gap } else { pad_x };
        }
        let grid_w = cur_x;

        let mut total_h = 0.0f32;
        let mut row_top = vec![0.0f32; r_cnt];
        for r in 0..r_cnt {
            row_top[r] = total_h;
            total_h += row_asc[r] + row_desc[r];
            if r + 1 < r_cnt {
                total_h += row_gap;
            }
        }

        let mut items = Vec::new();
        for r in 0..r_cnt {
            let baseline_y = row_top[r] + row_asc[r];
            for c in 0..c_cnt {
                let b = &cell_boxes[r * c_cnt + c];
                let dx = col_x[c] + 0.5 * (col_w[c] - b.width);
                let dy = baseline_y - b.ascent;
                for it in &b.items {
                    let mut moved = it.clone();
                    moved.translate(dx, dy);
                    items.push(moved);
                }
            }
        }

        let axis = fs * self.metrics.axis_height;
        let (ascent, descent) = if r_cnt == 1 {
            (row_asc[0], row_desc[0])
        } else {
            let half = 0.5 * total_h;
            (axis + half, (half - axis).max(0.0))
        };

        let inner = MathBox {
            width: grid_w,
            ascent,
            descent,
            items,
        };
        self.wrap_delims(inner, DelimKind::LBracket, DelimKind::RBracket, style)
    }

    fn layout_apply(&self, name: &str, args: &[DNode], style: MathStyle, depth: u32) -> MathBox {
        // First-class 2D absolute value `|x|` with auto-stretching vertical bars!
        if name.eq_ignore_ascii_case("abs") && args.len() == 1 {
            let inner = self.layout_node(&args[0], style, 0, depth);
            return self.wrap_delims(inner, DelimKind::Pipe, DelimKind::Pipe, style);
        }
        // First-class 2D list `[a, b, ...]` with stretchy square brackets.
        if name.eq_ignore_ascii_case("list") {
            let fs = self.style_fs(style);
            let mut arg_parts = Vec::with_capacity(args.len() * 3);
            for (idx, arg) in args.iter().enumerate() {
                if idx > 0 {
                    arg_parts.push(self.glyph(",", style, FontStyle::Roman, ColorRole::Operator));
                    arg_parts.push(kern(fs * self.metrics.thin_space));
                }
                arg_parts.push(self.layout_node(arg, style, 0, depth));
            }
            let inner = hbox(arg_parts);
            return self.wrap_delims(inner, DelimKind::LBracket, DelimKind::RBracket, style);
        }
        // Publication-grade 2D `\int f(x) dx` and `\int_a^b f(x) dx` with crisp vector `∫`!
        if (name.eq_ignore_ascii_case("integrate") || name.eq_ignore_ascii_case("int"))
            && (args.len() == 2 || args.len() == 4)
        {
            return self.layout_integral(args, style, depth);
        }
        // Publication-grade 2D `\lim_{x \to a} f(x)` with stacked underscript!
        if (name.eq_ignore_ascii_case("limit") || name.eq_ignore_ascii_case("lim"))
            && (args.len() == 3 || args.len() == 4)
        {
            let fs = self.style_fs(style);
            let lim_box = self.glyph("lim", style, FontStyle::Roman, self.base_role);
            let sub_style = style.script_child();
            let sub_fs = self.style_fs(sub_style);
            let var_box = self.layout_node(&args[1], sub_style, 0, depth);
            let arrow = self.glyph("→", sub_style, FontStyle::Roman, ColorRole::Operator);
            let pt_base = self.layout_node(&args[2], sub_style, 0, depth);
            let pt_box = if let Some(dir_node) = args.get(3) {
                if let Some(sign) = limit_dir_glyph(dir_node) {
                    let sign_box = self.glyph(
                        sign,
                        sub_style.script_child(),
                        FontStyle::Roman,
                        ColorRole::Operator,
                    );
                    self.attach_superscript(pt_base, sign_box, sub_style)
                } else {
                    pt_base
                }
            } else {
                pt_base
            };
            let under_box = hbox(vec![
                var_box,
                kern(sub_fs * 0.14),
                arrow,
                kern(sub_fs * 0.14),
                pt_box,
            ]);
            let op_box = self.stack_underscript(lim_box, under_box, style);
            let body = self.layout_node(&args[0], style, P_PROD, depth);
            return hbox(vec![op_box, kern(fs * self.metrics.med_space * 0.8), body]);
        }
        // Handle `log(b, x)` as `log_b(x)` with true 2D subscript base!
        if name.eq_ignore_ascii_case("log") && args.len() == 2 {
            let fs = self.style_fs(style);
            let log_box = self.glyph("log", style, FontStyle::Roman, self.base_role);
            let base_box = self.layout_node(&args[0], style.script_child(), 0, depth);
            let head = self.attach_subscript(log_box, base_box, style);
            let arg_box = self.layout_node(&args[1], style, 0, depth);
            let wrapped = self.wrap_delims(arg_box, DelimKind::LParen, DelimKind::RParen, style);
            return hbox(vec![head, kern(fs * 0.06), wrapped]);
        }

        // Standard upright Roman mathematical operator names (`sin`, `cos`, `ln`, `diff`, `solve`, ...)
        let fn_style = if is_roman_operator_name(name) {
            FontStyle::Roman
        } else {
            FontStyle::Italic
        };
        let fn_box = self.glyph(name.to_owned(), style, fn_style, self.base_role);

        let fs = self.style_fs(style);
        let mut arg_parts = Vec::with_capacity(args.len() * 3);
        for (idx, arg) in args.iter().enumerate() {
            if idx > 0 {
                arg_parts.push(self.glyph(",", style, FontStyle::Roman, ColorRole::Operator));
                arg_parts.push(kern(fs * self.metrics.thin_space));
            }
            arg_parts.push(self.layout_node(arg, style, 0, depth));
        }
        let inner = hbox(arg_parts);
        let wrapped = self.wrap_delims(inner, DelimKind::LParen, DelimKind::RParen, style);
        hbox(vec![fn_box, kern(fs * 0.06), wrapped])
    }

    /// Wraps `inner` with matching left and right delimiters:
    /// - Single-line expressions (`sin(x)`, `diff(x³ sin(x), x)`, `x² + 1`) stay strictly on the
    ///   formula baseline with crisp base-size glyphs (matching TeX/LaTeX).
    /// - Genuinely tall multi-line constructs (stacked fractions, matrices, integrals, limits)
    ///   stretch symmetrically about the mathematical axis via OpenType `MATH` variants/assembly.
    fn wrap_delims(
        &self,
        inner: MathBox,
        left: DelimKind,
        right: DelimKind,
        style: MathStyle,
    ) -> MathBox {
        let fs = self.style_fs(style);
        let is_single_line = inner.ascent + inner.descent <= fs * 1.75
            && inner.descent <= fs * 0.55
            && inner.ascent <= fs * 1.35;
        if is_single_line {
            let l_str = crate::stix_font::StixMathFont::delim_char(left).to_string();
            let r_str = crate::stix_font::StixMathFont::delim_char(right).to_string();
            let l_box = self.glyph(l_str, style, FontStyle::Roman, ColorRole::Operator);
            let r_box = self.glyph(r_str, style, FontStyle::Roman, ColorRole::Operator);
            let pad = kern(fs * 0.025);
            return hbox(vec![l_box, pad.clone(), inner, pad, r_box]);
        }

        let axis = fs * self.metrics.axis_height;
        let min_asc = self.metrics.run_ascent(fs);
        let min_desc = self.metrics.run_descent(fs);

        let pad_y = fs * 0.06;
        let raw_asc = inner.ascent.max(min_asc) + pad_y;
        let raw_desc = inner.descent.max(min_desc) + pad_y;

        // Keep stretchy delimiters balanced around the mathematical axis when enclosing tall boxes.
        let half_above = (raw_asc - axis).max(0.0);
        let half_below = raw_desc + axis;
        let sym_half = half_above.max(half_below);
        let (ascent, descent) = if inner.height() > fs * 1.25 {
            (axis + sym_half, (sym_half - axis).max(raw_desc))
        } else {
            (raw_asc, raw_desc)
        };

        let delim_h = (ascent + descent).max(inner.height()).max(fs);
        let stroke_w = (fs * self.metrics.fraction_rule_thickness).max(0.5);
        let stix = crate::stix_font::StixMathFont::global();
        let stix_delim_w = stix
            .build_vertical_glyph(
                crate::stix_font::StixMathFont::delim_char(left),
                delim_h,
                fs,
            )
            .map(|vc| (vc.x_max_du - vc.x_min_du).max(vc.width_du) / stix.upm() * fs);
        let delim_w = match left {
            DelimKind::Pipe => stix_delim_w.unwrap_or(fs * 0.28).max(fs * 0.24),
            DelimKind::LParen
            | DelimKind::RParen
            | DelimKind::LBracket
            | DelimKind::RBracket
            | DelimKind::LBrace
            | DelimKind::RBrace => stix_delim_w
                .unwrap_or_else(|| {
                    (fs * 0.34 + (delim_h - fs).max(0.0) * 0.06).clamp(fs * 0.32, fs * 0.58)
                })
                .clamp(fs * 0.28, fs * 0.85),
        };
        let inner_pad = fs * 0.06;

        let inner_x = delim_w + inner_pad;
        let right_x = inner_x + inner.width + inner_pad;
        let total_w = right_x + delim_w;
        let inner_y_top = ascent - inner.ascent;

        let mut items = Vec::with_capacity(inner.items.len() + 2);
        items.push(LayoutItem::StretchyDelim {
            kind: left,
            x: 0.0,
            y: 0.0,
            width: delim_w,
            height: delim_h,
            stroke_width: stroke_w,
            font_size: fs,
            role: ColorRole::Operator,
        });
        for mut it in inner.items {
            it.translate(inner_x, inner_y_top);
            items.push(it);
        }
        items.push(LayoutItem::StretchyDelim {
            kind: right,
            x: right_x,
            y: 0.0,
            width: delim_w,
            height: delim_h,
            stroke_width: stroke_w,
            font_size: fs,
            role: ColorRole::Operator,
        });

        MathBox {
            width: total_w,
            ascent,
            descent,
            items,
        }
    }
}

/// Inserts U+2009 THIN SPACE thousands grouping for integers longer than 12 digits (ADR-0008 §1.3).
fn format_grouped_integer(raw: &str) -> String {
    let (neg, digits) = if let Some(rest) = raw.strip_prefix('-') {
        (true, rest)
    } else {
        (false, raw)
    };
    let mut out = String::with_capacity(raw.len() + raw.len() / 3);
    if neg {
        out.push('−');
    }
    if digits.len() > 12 {
        let len = digits.len();
        for (i, ch) in digits.chars().enumerate() {
            if i > 0 && (len - i) % 3 == 0 {
                out.push('\u{2009}');
            }
            out.push(ch);
        }
    } else {
        out.push_str(digits);
    }
    out
}

/// Decides when to insert an explicit center dot `·` between adjacent product factors (`2 · 3`,
/// `x · 2`, `2 · 3^x`) versus clean implicit juxtaposition (`2x`, `2√2`, `3x² sin(x)`).
fn needs_explicit_dot(prev: &DNode, next: &DNode) -> bool {
    let next_starts_with_num = matches!(
        next,
        DNode::Int(_) | DNode::Rat(_) | DNode::Decimal(_) | DNode::Frac(_, _)
    ) || matches!(
        next,
        DNode::Pow(base, _) if matches!(base.as_ref(), DNode::Int(_) | DNode::Rat(_) | DNode::Decimal(_))
    );
    if next_starts_with_num {
        return true;
    }
    matches!(prev, DNode::Apply { .. })
        && matches!(next, DNode::Sym(_) | DNode::Const(_) | DNode::Apply { .. })
}

fn is_roman_operator_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "sin"
            | "cos"
            | "tan"
            | "cot"
            | "sec"
            | "csc"
            | "asin"
            | "acos"
            | "atan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "ln"
            | "log"
            | "exp"
            | "min"
            | "max"
            | "gcd"
            | "lcm"
            | "det"
            | "inv"
            | "transpose"
            | "trans"
            | "trace"
            | "tr"
            | "rank"
            | "rref"
            | "eig"
            | "eigenvalues"
            | "nullspace"
            | "ker"
            | "kernel"
            | "lu"
            | "qr"
            | "svd"
            | "dot"
            | "cross"
            | "norm"
            | "matsolve"
            | "linsolve"
            | "convert"
            | "lim"
            | "limit"
            | "diff"
            | "integrate"
            | "int"
            | "solve"
            | "expand"
            | "simplify"
            | "factor"
            | "isprime"
            | "egcd"
            | "modpow"
            | "modinv"
            | "totient"
            | "phi"
            | "divisors"
            | "crt"
            | "jacobi"
            | "comb"
            | "perm"
            | "polar_slope"
            | "arcsin"
            | "arccos"
            | "arctan"
            | "dsolve"
            | "rk45"
            | "residue"
            | "mean"
            | "stddev"
            | "linreg"
            | "normal_cdf"
            | "markov"
            | "tautology"
            | "sat"
            | "measure"
            | "cantor"
            | "fat_cantor"
            | "sqrt"
            | "cbrt"
            | "nthroot"
    )
}

fn limit_dir_glyph(node: &DNode) -> Option<&'static str> {
    match node {
        DNode::Sym(s) | DNode::Str(s)
            if matches!(s.to_ascii_lowercase().as_str(), "plus" | "right" | "+") =>
        {
            Some("+")
        }
        DNode::Sym(s) | DNode::Str(s)
            if matches!(s.to_ascii_lowercase().as_str(), "minus" | "left" | "-") =>
        {
            Some("−")
        }
        DNode::Int(i) if i.is_positive() => Some("+"),
        DNode::Neg(inner) if matches!(inner.as_ref(), DNode::Int(i) if i.is_positive()) => {
            Some("−")
        }
        _ => None,
    }
}

fn greek_or_ident(name: &str) -> String {
    match name {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "rho" => "ρ",
        "sigma" => "σ",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Delta" => "Δ",
        "Gamma" => "Γ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        other => other,
    }
    .to_owned()
}

/// Source-order leaf token extracted from a [`SurfaceAst`] in exact 2D visual layout order so
/// interactive 2D editors can map any UTF-8 byte cursor/selection directly onto rendered glyphs.
#[derive(Copy, Clone, Debug)]
enum SpanToken {
    Slot(usize, usize),
    Leaf(usize, usize),
}

/// Attaches UTF-8 byte spans `(start, end)` from `ast` onto every matching [`LayoutItem::SlotBox`]
/// and [`LayoutItem::GlyphRun`] inside `math_box` (in-place).
pub fn attach_source_spans(ast: &SurfaceAst, math_box: &mut MathBox) {
    let mut tokens = Vec::new();
    collect_visual_span_tokens(ast, ast.root, &mut tokens, 0);

    let mut slot_spans = tokens.iter().filter_map(|t| match *t {
        SpanToken::Slot(a, b) => Some((a, b)),
        SpanToken::Leaf(_, _) => None,
    });
    let mut leaf_spans = tokens.iter().filter_map(|t| match *t {
        SpanToken::Leaf(a, b) => Some((a, b)),
        SpanToken::Slot(_, _) => None,
    });

    // Pass 1: attach exact leaf and slot spans in visual emission order.
    for item in &mut math_box.items {
        match item {
            LayoutItem::SlotBox { span, .. } => {
                *span = slot_spans.next();
            }
            LayoutItem::GlyphRun {
                text,
                style,
                role,
                span,
                ..
            } if !is_synthetic_punctuation(text, *style, *role) => {
                *span = leaf_spans.next();
            }
            _ => {}
        }
    }

    // Pass 2: interpolate operator spans between adjacent spanned runs so cursor stops cleanly
    // around `+`, `−`, `=`, `·`, `,`, etc.
    let n = math_box.items.len();
    for i in 0..n {
        let is_unspanned_glyph =
            matches!(math_box.items[i], LayoutItem::GlyphRun { span: None, .. });
        if !is_unspanned_glyph {
            continue;
        }
        let prev_end = (0..i)
            .rev()
            .find_map(|j| item_span(&math_box.items[j]).map(|(_, b)| b));
        let next_start = (i + 1..n).find_map(|j| item_span(&math_box.items[j]).map(|(a, _)| a));
        if let (Some(pe), Some(ns)) = (prev_end, next_start)
            && pe <= ns
            && let LayoutItem::GlyphRun { span, .. } = &mut math_box.items[i]
        {
            *span = Some((pe, ns));
        }
    }
}

fn item_span(item: &LayoutItem) -> Option<(usize, usize)> {
    match item {
        LayoutItem::GlyphRun { span, .. } | LayoutItem::SlotBox { span, .. } => *span,
        _ => None,
    }
}

fn is_synthetic_punctuation(text: &str, style: FontStyle, role: ColorRole) -> bool {
    // Only skip differential `"d"` emitted as upright Roman Operator inside `∫ ... dx`,
    // NEVER skip ordinary math variable `d` (Italic) or user function `d(x)` (Ink).
    if text == "d" {
        return style == FontStyle::Roman && role == ColorRole::Operator;
    }
    matches!(
        text,
        "+" | "−"
            | "-"
            | "·"
            | "="
            | "≠"
            | "<"
            | "≤"
            | ">"
            | "≥"
            | ","
            | "→"
            | "!"
            | "°"
            | "…"
            | "[]"
            | "("
            | ")"
            | "["
            | "]"
            | "{"
            | "}"
            | "|"
    )
}

fn unwrap_surface_parens(ast: &SurfaceAst, mut id: SId) -> SId {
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

fn collect_visual_span_tokens(ast: &SurfaceAst, id: SId, out: &mut Vec<SpanToken>, depth: u32) {
    if depth >= MAX_LAYOUT_DEPTH {
        return;
    }
    let next = depth + 1;
    let node = ast.get(id);
    let s0 = node.span.start as usize;
    let s1 = node.span.end as usize;

    match &node.kind {
        SNodeKind::IntLit(_)
        | SNodeKind::DecimalLit(_)
        | SNodeKind::Const(_)
        | SNodeKind::StrLit(_) => {
            out.push(SpanToken::Leaf(s0, s1));
        }
        SNodeKind::Ident(name) => {
            if name == "\u{25A1}" {
                out.push(SpanToken::Slot(s0, s1));
            } else if let Some((base, sub)) = name.split_once('_')
                && !base.is_empty()
                && !sub.is_empty()
                && !sub.contains('_')
            {
                let mid = (s0 + base.len()).min(s1);
                out.push(SpanToken::Leaf(s0, mid));
                out.push(SpanToken::Leaf((mid + 1).min(s1), s1));
            } else if let Some(sub_start) = name.find(|c: char| ('₀'..='₉').contains(&c))
                && sub_start > 0
                && name[sub_start..].chars().all(|c| ('₀'..='₉').contains(&c))
            {
                // Matches `layout_symbol_name`'s two-run split for Unicode subscripts like `x₁`.
                let mid = (s0 + sub_start).min(s1);
                out.push(SpanToken::Leaf(s0, mid));
                out.push(SpanToken::Leaf(mid, s1));
            } else {
                out.push(SpanToken::Leaf(s0, s1));
            }
        }
        SNodeKind::Paren(inner)
        | SNodeKind::Pos(inner)
        | SNodeKind::Neg(inner)
        | SNodeKind::Factorial(inner)
        | SNodeKind::Degree(inner) => {
            collect_visual_span_tokens(ast, *inner, out, next);
        }
        SNodeKind::Add(a, b)
        | SNodeKind::Sub(a, b)
        | SNodeKind::Mul(a, b)
        | SNodeKind::ImplicitMul(a, b)
        | SNodeKind::Rel { lhs: a, rhs: b, .. } => {
            collect_visual_span_tokens(ast, *a, out, next);
            collect_visual_span_tokens(ast, *b, out, next);
        }
        SNodeKind::Div(a, b) => {
            collect_visual_span_tokens(ast, unwrap_surface_parens(ast, *a), out, next);
            collect_visual_span_tokens(ast, unwrap_surface_parens(ast, *b), out, next);
        }
        SNodeKind::Pow(a, b) => {
            // Mirror `layout_node`'s `x^(1/n) -> nthroot(n, x)` visual order (`index` then `base`).
            let exp_unwrapped = unwrap_surface_parens(ast, *b);
            if let SNodeKind::Div(num, den) = ast.get(exp_unwrapped).kind
                && matches!(&ast.get(unwrap_surface_parens(ast, num)).kind, SNodeKind::IntLit(s) if s == "1")
            {
                let den_unwrapped = unwrap_surface_parens(ast, den);
                let is_sqrt =
                    matches!(&ast.get(den_unwrapped).kind, SNodeKind::IntLit(s) if s == "2");
                if !is_sqrt {
                    collect_visual_span_tokens(ast, den_unwrapped, out, next);
                }
                collect_visual_span_tokens(ast, *a, out, next);
                return;
            }
            collect_visual_span_tokens(ast, *a, out, next);
            collect_visual_span_tokens(ast, exp_unwrapped, out, next);
        }
        SNodeKind::Sqrt { index, radicand } => {
            if let Some(i) = index {
                collect_visual_span_tokens(ast, unwrap_surface_parens(ast, *i), out, next);
            }
            collect_visual_span_tokens(ast, unwrap_surface_parens(ast, *radicand), out, next);
        }
        SNodeKind::Matrix { rows } => {
            for row in rows {
                for &cell in row {
                    collect_visual_span_tokens(ast, cell, out, next);
                }
            }
        }
        SNodeKind::Call { name, args } => {
            let lower = name.to_ascii_lowercase();
            if lower == "sqrt" && args.len() == 1 {
                collect_visual_span_tokens(ast, unwrap_surface_parens(ast, args[0]), out, next);
            } else if lower == "cbrt" && args.len() == 1 {
                // Synthetic index `3` emitted before radicand.
                out.push(SpanToken::Leaf(s0, (s0 + 4).min(s1)));
                collect_visual_span_tokens(ast, unwrap_surface_parens(ast, args[0]), out, next);
            } else if lower == "nthroot" && args.len() == 2 {
                collect_visual_span_tokens(ast, unwrap_surface_parens(ast, args[0]), out, next);
                collect_visual_span_tokens(ast, unwrap_surface_parens(ast, args[1]), out, next);
            } else if lower == "abs" && args.len() == 1 {
                collect_visual_span_tokens(ast, args[0], out, next);
            } else if lower == "list" {
                for &a in args {
                    collect_visual_span_tokens(ast, a, out, next);
                }
            } else if (lower == "integrate" || lower == "int") && args.len() == 2 {
                collect_visual_span_tokens(ast, args[0], out, next);
                collect_visual_span_tokens(ast, args[1], out, next);
            } else if (lower == "integrate" || lower == "int") && args.len() == 4 {
                for idx in [3, 2, 0, 1] {
                    collect_visual_span_tokens(ast, args[idx], out, next);
                }
            } else if (lower == "limit" || lower == "lim") && (args.len() == 3 || args.len() == 4) {
                let fn_end = (s0 + name.len()).min(s1);
                out.push(SpanToken::Leaf(s0, fn_end));
                for idx in [1, 2, 0] {
                    collect_visual_span_tokens(ast, args[idx], out, next);
                }
            } else {
                let fn_end = (s0 + name.len()).min(s1);
                out.push(SpanToken::Leaf(s0, fn_end));
                for &a in args {
                    collect_visual_span_tokens(ast, a, out, next);
                }
            }
        }
        SNodeKind::Error(_) => out.push(SpanToken::Leaf(s0, s1)),
    }
}
