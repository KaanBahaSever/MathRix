//! Embedded OFL-1.1 `STIXTwoMath-Regular.otf` OpenType `MATH` font loader, exact glyph metric
//! reader, and `GlyphVariants` / `GlyphAssembly` vertical stretcher (`MIT OR Apache-2.0`).

use std::sync::OnceLock;

use ttf_parser::{Face, GlyphId, OutlineBuilder, Rect};

use crate::box_model::{DelimKind, FontStyle};
use crate::metrics::MathMetrics;

/// Official SIL OFL-1.1 `STIXTwoMath-Regular.otf` embedded directly so MathRix produces
/// identical publication-grade LaTeX/KaTeX mathematical typography on Windows, macOS, and Linux
/// with zero OS font fallback drift.
pub const STIX_TWO_MATH_OTF: &[u8] =
    include_bytes!("../../../assets/fonts/STIXTwoMath-Regular.otf");

/// A single positioned `STIX Two Math` glyph inside a vertical variant or `GlyphAssembly`.
///
/// Coordinates are in font design units (y-up, origin at glyph's own baseline).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PlacedGlyph {
    /// OpenType glyph index in `STIXTwoMath-Regular.otf`.
    pub glyph_id: GlyphId,
    /// Horizontal offset in design units.
    pub x_du: f32,
    /// Vertical baseline offset in design units (y-up).
    pub y_du: f32,
}

/// Complete vertical construction (either a single optical `GlyphVariant` or a multi-part
/// `GlyphAssembly`) in font design units (y-up).
#[derive(Clone, Debug, PartialEq)]
pub struct VerticalConstruction {
    /// Ordered pieces to outline and fill.
    pub pieces: Vec<PlacedGlyph>,
    /// Horizontal advance width in design units.
    pub width_du: f32,
    /// Lowest ink coordinate (y-up, design units).
    pub y_min_du: f32,
    /// Highest ink coordinate (y-up, design units).
    pub y_max_du: f32,
    /// Leftmost ink coordinate (design units).
    pub x_min_du: f32,
    /// Rightmost ink coordinate (design units).
    pub x_max_du: f32,
}

impl VerticalConstruction {
    /// Total vertical ink span in design units.
    #[inline]
    pub fn height_du(&self) -> f32 {
        (self.y_max_du - self.y_min_du).max(1.0)
    }
}

/// Cached parsed handle to the embedded `STIXTwoMath-Regular.otf` OpenType `MATH` face.
pub struct StixMathFont {
    face: Face<'static>,
    upm: f32,
    metrics: MathMetrics,
}

impl std::fmt::Debug for StixMathFont {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StixMathFont")
            .field("upm", &self.upm)
            .field("metrics", &self.metrics)
            .finish_non_exhaustive()
    }
}

static GLOBAL_STIX: OnceLock<StixMathFont> = OnceLock::new();

impl StixMathFont {
    /// Returns the process-wide cached `STIX Two Math` OpenType `MATH` font instance.
    pub fn global() -> &'static Self {
        GLOBAL_STIX.get_or_init(|| {
            let face = Face::parse(STIX_TWO_MATH_OTF, 0)
                .expect("embedded STIXTwoMath-Regular.otf must parse cleanly");
            let upm = f32::from(face.units_per_em()).max(1.0);
            let metrics = MathMetrics::from_opentype_bytes(STIX_TWO_MATH_OTF)
                .unwrap_or_else(|_| MathMetrics::default_tex());
            Self { face, upm, metrics }
        })
    }

    /// Underlying `ttf-parser` face (for outline extraction into `tiny-skia` or PDF vector paths).
    #[inline]
    pub fn face(&self) -> &Face<'static> {
        &self.face
    }

    /// Font units per em (`1000.0` for STIX Two Math).
    #[inline]
    pub const fn upm(&self) -> f32 {
        self.upm
    }

    /// OpenType `MATH` constants extracted directly from `STIXTwoMath-Regular.otf`.
    #[inline]
    pub const fn metrics(&self) -> MathMetrics {
        self.metrics
    }

    /// Maps a display character + [`FontStyle`] into its exact Unicode mathematical codepoint in
    /// `STIXTwoMath-Regular.otf`.
    #[inline]
    pub fn map_styled_char(ch: char, style: FontStyle) -> char {
        match style {
            FontStyle::Italic => match ch {
                'A'..='Z' => char::from_u32(0x1D434 + (ch as u32 - 'A' as u32)).unwrap_or(ch),
                'h' => '\u{210E}',
                'a'..='z' => char::from_u32(0x1D44E + (ch as u32 - 'a' as u32)).unwrap_or(ch),
                'α'..='ω' => char::from_u32(0x1D6FC + (ch as u32 - 'α' as u32)).unwrap_or(ch),
                '\'' => '\u{2032}', // mathematical prime ′
                other => other,
            },
            FontStyle::Bold => match ch {
                'A'..='Z' => char::from_u32(0x1D400 + (ch as u32 - 'A' as u32)).unwrap_or(ch),
                'a'..='z' => char::from_u32(0x1D41A + (ch as u32 - 'a' as u32)).unwrap_or(ch),
                '0'..='9' => char::from_u32(0x1D7CE + (ch as u32 - '0' as u32)).unwrap_or(ch),
                '-' => '\u{2212}',
                '\'' => '\u{2032}',
                other => other,
            },
            FontStyle::Roman => match ch {
                '-' => '\u{2212}',
                '\'' => '\u{2032}',
                other => other,
            },
        }
    }

    /// Resolves a character and style to a `STIXTwoMath-Regular.otf` [`GlyphId`].
    pub fn glyph_id_for_styled(&self, ch: char, style: FontStyle) -> Option<GlyphId> {
        let mapped = Self::map_styled_char(ch, style);
        self.face
            .glyph_index(mapped)
            .or_else(|| self.face.glyph_index(ch))
    }

    /// Returns the horizontal advance width (in pixels at `font_size`) of a single glyph.
    #[inline]
    pub fn glyph_advance_px(&self, gid: GlyphId, font_size: f32) -> f32 {
        let adv = self.face.glyph_hor_advance(gid).unwrap_or(500);
        (f32::from(adv) / self.upm) * font_size
    }

    /// Returns the tight ink bounding box (in font design units, y-up) of `gid`.
    #[inline]
    pub fn glyph_bbox_du(&self, gid: GlyphId) -> Option<Rect> {
        self.face.glyph_bounding_box(gid)
    }

    /// Measures exact horizontal advance width (in pixels) for `text` in `STIX Two Math`.
    pub fn measure_text_px(&self, text: &str, font_size: f32, style: FontStyle) -> f32 {
        let mut total_du = 0.0_f32;
        let mut last_gid = None;
        for ch in text.chars() {
            let gid = self.glyph_id_for_styled(ch, style);
            if let Some(g) = gid {
                total_du += f32::from(self.face.glyph_hor_advance(g).unwrap_or(500));
                last_gid = Some(g);
            } else if ch == '\u{2009}' {
                total_du += 180.0;
                last_gid = None;
            } else {
                total_du += 500.0;
                last_gid = None;
            }
        }
        // Apply OpenType `MATH` italic correction on the trailing italic glyph so slanted
        // variables (`f`, `x`, `y`) never collide with adjacent parentheses or superscripts.
        if style == FontStyle::Italic
            && let Some(gid) = last_gid
            && let Some(ic) = self.italic_correction_du(gid)
        {
            total_du += ic;
        }
        (total_du / self.upm) * font_size
    }

    /// Returns the OpenType `MATH` italic correction (in design units) for `gid`, if present.
    pub fn italic_correction_du(&self, gid: GlyphId) -> Option<f32> {
        let math = self.face.tables().math?;
        let ic = math.glyph_info?.italic_corrections?.get(gid)?;
        let v = f32::from(ic.value);
        (v > 0.0).then_some(v)
    }

    /// Outlines `gid` into `builder` using `ttf-parser`.
    #[inline]
    pub fn outline_glyph(&self, gid: GlyphId, builder: &mut dyn OutlineBuilder) -> Option<Rect> {
        self.face.outline_glyph(gid, builder)
    }

    /// Maps a [`DelimKind`] to its canonical Unicode character in `STIX Two Math`.
    #[inline]
    pub const fn delim_char(kind: DelimKind) -> char {
        match kind {
            DelimKind::LParen => '(',
            DelimKind::RParen => ')',
            DelimKind::Pipe => '|',
            DelimKind::LBracket => '[',
            DelimKind::RBracket => ']',
            DelimKind::LBrace => '{',
            DelimKind::RBrace => '}',
        }
    }

    /// Returns the single base glyph construction for `base_ch` (with exact font ink bounds).
    pub fn base_glyph_construction(&self, base_ch: char) -> Option<VerticalConstruction> {
        let base_gid = self.face.glyph_index(base_ch)?;
        Some(self.single_glyph_construction(base_gid))
    }

    /// Builds an exact OpenType `MATH` vertical glyph (`GlyphVariants` first, then full
    /// `GlyphAssembly` when taller than the largest pre-designed optical size variant!) for any
    /// extensible operator or delimiter (`(`, `)`, `[`, `]`, `{`, `}`, `|`, `∫`, `√`).
    pub fn build_vertical_glyph(
        &self,
        base_ch: char,
        target_height_px: f32,
        font_size: f32,
    ) -> Option<VerticalConstruction> {
        let base_gid = self.face.glyph_index(base_ch)?;
        let scale_inv = self.upm / font_size.max(6.0);
        let target_du = (target_height_px * scale_inv).max(100.0);

        let base_vc = self.single_glyph_construction(base_gid);
        if base_vc.height_du() >= target_du * 0.96 {
            return Some(base_vc);
        }

        let math = self.face.tables().math?;
        let variants_tbl = math.variants?;
        let Some(construction) = variants_tbl.vertical_constructions.get(base_gid) else {
            return Some(base_vc);
        };

        // 1. Check optical size variants first (hand-hinted by STIX type designers!).
        let mut largest_variant: Option<GlyphId> = None;
        let mut largest_adv: f32 = 0.0;
        for variant in construction.variants {
            let gid = variant.variant_glyph;
            let adv_du = f32::from(variant.advance_measurement);
            let bbox_h = self
                .face
                .glyph_bounding_box(gid)
                .map_or(adv_du, |b| f32::from(b.y_max) - f32::from(b.y_min));
            let effective_h = adv_du.max(bbox_h);
            if effective_h >= largest_adv {
                largest_adv = effective_h;
                largest_variant = Some(gid);
            }
            if effective_h >= target_du * 0.96 {
                return Some(self.single_glyph_construction(gid));
            }
        }

        // 2. Taller than all fixed optical variants -> build exact OpenType `MATH` GlyphAssembly!
        if let Some(assembly) = construction.assembly {
            let parts: Vec<_> = assembly.parts.into_iter().collect();
            if !parts.is_empty() {
                let min_overlap = f32::from(variants_tbl.min_connector_overlap);
                if let Some(assembled) =
                    self.assemble_vertical_parts(&parts, min_overlap, target_du)
                {
                    return Some(assembled);
                }
            }
        }

        // 3. Fallback to largest optical variant (or base glyph).
        Some(self.single_glyph_construction(largest_variant.unwrap_or(base_gid)))
    }

    fn single_glyph_construction(&self, gid: GlyphId) -> VerticalConstruction {
        let adv_x = f32::from(self.face.glyph_hor_advance(gid).unwrap_or(500));
        let (x_min, y_min, x_max, y_max) = match self.face.glyph_bounding_box(gid) {
            Some(b) => (
                f32::from(b.x_min),
                f32::from(b.y_min),
                f32::from(b.x_max),
                f32::from(b.y_max),
            ),
            None => (0.0, -200.0, adv_x, 800.0),
        };
        VerticalConstruction {
            pieces: vec![PlacedGlyph {
                glyph_id: gid,
                x_du: 0.0,
                y_du: 0.0,
            }],
            width_du: adv_x.max(x_max),
            y_min_du: y_min,
            y_max_du: y_max,
            x_min_du: x_min,
            x_max_du: x_max,
        }
    }

    /// Assembles OpenType `MATH` vertical `GlyphPart`s from bottom to top according to the
    /// Microsoft OpenType `MATH` specification (`GlyphAssembly`).
    fn assemble_vertical_parts(
        &self,
        parts: &[ttf_parser::math::GlyphPart],
        min_overlap: f32,
        target_du: f32,
    ) -> Option<VerticalConstruction> {
        let has_extender = parts.iter().any(|p| p.part_flags.extender());
        let max_repeats: usize = if has_extender { 64 } else { 0 };

        // Pick the smallest extender repetition count `k` whose maximum possible assembled span
        // (using `min_overlap` at every junction) reaches `target_du`.
        let mut chosen_seq: Vec<ttf_parser::math::GlyphPart> = Vec::new();
        for repeats in 0..=max_repeats {
            let mut seq = Vec::with_capacity(parts.len() + repeats * 2);
            for &p in parts {
                if p.part_flags.extender() {
                    for _ in 0..repeats {
                        seq.push(p);
                    }
                } else {
                    seq.push(p);
                }
            }
            if seq.is_empty() {
                continue;
            }
            let max_span = compute_assembly_span(&seq, min_overlap);
            chosen_seq = seq;
            if max_span >= target_du || !has_extender {
                break;
            }
        }
        if chosen_seq.is_empty() {
            return None;
        }

        // Compute the tightest safe overlap per junction to match `target_du` smoothly without
        // ever exceeding any adjacent part's connector length.
        let junctions = chosen_seq.len().saturating_sub(1);
        let mut max_overlaps = Vec::with_capacity(junctions);
        for w in chosen_seq.windows(2) {
            let max_ov = f32::from(w[0].end_connector_length.min(w[1].start_connector_length))
                .max(min_overlap);
            max_overlaps.push(max_ov);
        }

        let sum_adv: f32 = chosen_seq.iter().map(|p| f32::from(p.full_advance)).sum();
        let min_total_ov = min_overlap * (junctions as f32);
        let max_total_ov: f32 = max_overlaps.iter().sum();
        let desired_total_ov = (sum_adv - target_du).clamp(min_total_ov, max_total_ov);
        let extra_available = (max_total_ov - min_total_ov).max(0.0);
        let t = if extra_available > 1e-3 {
            ((desired_total_ov - min_total_ov) / extra_available).clamp(0.0, 1.0)
        } else {
            0.0
        };

        // Place glyphs sequentially from bottom (`y = 0`) upward.
        let mut pieces = Vec::with_capacity(chosen_seq.len());
        let mut cur_y = 0.0_f32;
        let mut x_min_all = f32::INFINITY;
        let mut x_max_all = f32::NEG_INFINITY;
        let mut y_min_all = f32::INFINITY;
        let mut y_max_all = f32::NEG_INFINITY;
        let mut max_adv_x = 0.0_f32;

        for (i, part) in chosen_seq.iter().enumerate() {
            if i > 0 {
                let ov = min_overlap + t * (max_overlaps[i - 1] - min_overlap);
                cur_y -= ov;
            }
            let gid = part.glyph_id;
            pieces.push(PlacedGlyph {
                glyph_id: gid,
                x_du: 0.0,
                y_du: cur_y,
            });
            let adv_x = f32::from(self.face.glyph_hor_advance(gid).unwrap_or(500));
            max_adv_x = max_adv_x.max(adv_x);
            if let Some(b) = self.face.glyph_bounding_box(gid) {
                x_min_all = x_min_all.min(f32::from(b.x_min));
                x_max_all = x_max_all.max(f32::from(b.x_max));
                y_min_all = y_min_all.min(cur_y + f32::from(b.y_min));
                y_max_all = y_max_all.max(cur_y + f32::from(b.y_max));
            }
            cur_y += f32::from(part.full_advance);
        }

        if !y_min_all.is_finite() || !y_max_all.is_finite() {
            y_min_all = 0.0;
            y_max_all = cur_y.max(100.0);
        }
        if !x_min_all.is_finite() || !x_max_all.is_finite() {
            x_min_all = 0.0;
            x_max_all = max_adv_x;
        }

        Some(VerticalConstruction {
            pieces,
            width_du: max_adv_x.max(x_max_all),
            y_min_du: y_min_all,
            y_max_du: y_max_all,
            x_min_du: x_min_all,
            x_max_du: x_max_all,
        })
    }
}

fn compute_assembly_span(parts: &[ttf_parser::math::GlyphPart], min_overlap: f32) -> f32 {
    if parts.is_empty() {
        return 0.0;
    }
    let sum_adv: f32 = parts.iter().map(|p| f32::from(p.full_advance)).sum();
    sum_adv - min_overlap * ((parts.len() - 1) as f32)
}
