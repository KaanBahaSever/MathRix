//! `TeX` and OpenType `MATH` typography metrics for 2D mathematical box layout.
//!
//! All metric ratios are stored as dimensionless multiples of the active font size (`em` units)
//! so a single [`MathMetrics`] instance scales cleanly to any pixel size.

use thiserror::Error;

/// Error returned while reading OpenType `MATH` table parameters from font bytes.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum LayoutError {
    /// Font binary could not be parsed by `ttf-parser`.
    #[error("failed to parse OpenType font bytes: {0}")]
    InvalidFont(String),
    /// Font parsed cleanly but does not contain an OpenType `MATH` table.
    #[error("font does not contain an OpenType MATH table")]
    MissingMathTable,
    /// Font's `MATH` table did not provide a `MathConstants` subtable.
    #[error("OpenType MATH table is missing MathConstants")]
    MissingMathConstants,
    /// Font reported zero `units_per_em`.
    #[error("font reported zero units_per_em")]
    ZeroUnitsPerEm,
}

/// Dimensionless `TeX` / OpenType `MATH` layout parameters (expressed in `em` units relative to
/// `font_size`, except percentage scale factors).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct MathMetrics {
    /// Height of the mathematical axis (fraction bar & operator center) above the baseline.
    pub axis_height: f32,
    /// Thickness of a horizontal fraction bar (`vinculum`).
    pub fraction_rule_thickness: f32,
    /// Minimum baseline shift up for a numerator in display/text style.
    pub fraction_num_shift_up: f32,
    /// Minimum baseline shift down for a denominator in display/text style.
    pub fraction_den_shift_down: f32,
    /// Minimum clear vertical gap between the fraction bar and numerator/denominator ink.
    pub fraction_gap_min: f32,
    /// Thickness of the radical overbar and main stem stroke.
    pub radical_rule_thickness: f32,
    /// Minimum vertical gap between the radicand top and the radical overbar.
    pub radical_vertical_gap: f32,
    /// Extra vertical ascender padding above the radical overbar.
    pub radical_extra_ascender: f32,
    /// Scale factor from `Display`/`Text` to `Script` style (typically `0.72`).
    pub script_scale: f32,
    /// Scale factor from `Display`/`Text` to `ScriptScript` style (typically `0.55`).
    pub script_script_scale: f32,
    /// Standard upward shift of a superscript baseline relative to the base baseline.
    pub sup_shift_up: f32,
    /// Standard downward shift of a subscript baseline relative to the base baseline.
    pub sub_shift_down: f32,
    /// Thin horizontal math space (`3mu ≈ 0.167em`).
    pub thin_space: f32,
    /// Medium horizontal math space around binary operators (`4mu ≈ 0.222em`).
    pub med_space: f32,
    /// Thick horizontal math space around relation operators (`5mu ≈ 0.278em`).
    pub thick_space: f32,
    /// Nominal glyph ascender above baseline (`em`).
    pub glyph_ascent: f32,
    /// Nominal glyph descender below baseline (`em`).
    pub glyph_descent: f32,
    /// Extra horizontal overhang on each side of a fraction bar (`em`).
    pub fraction_padding_x: f32,
}

impl Default for MathMetrics {
    fn default() -> Self {
        Self::default_tex()
    }
}

impl MathMetrics {
    /// Clean `TeX` / STIX Two Math / Cambria Math standard typography ratios.
    pub const fn default_tex() -> Self {
        Self {
            axis_height: 0.26,
            fraction_rule_thickness: 0.055,
            fraction_num_shift_up: 0.54,
            fraction_den_shift_down: 0.56,
            fraction_gap_min: 0.14,
            radical_rule_thickness: 0.064,
            radical_vertical_gap: 0.13,
            radical_extra_ascender: 0.06,
            script_scale: 0.78,
            script_script_scale: 0.64,
            sup_shift_up: 0.45,
            sub_shift_down: 0.23,
            thin_space: 0.167,
            med_space: 0.222,
            thick_space: 0.278,
            glyph_ascent: 0.76,
            glyph_descent: 0.24,
            fraction_padding_x: 0.10,
        }
    }

    /// Reads real OpenType `MATH` table constants from raw `.otf` / `.ttf` / `.ttc` font bytes,
    /// scanning font collections (e.g. Windows `cambria.ttc` where Cambria Math is face `1`) to
    /// locate the first face containing an OpenType `MATH` table.
    ///
    /// Falls back to [`Self::default_tex`] only for metrics not present in the `MATH` table
    /// (such as `TeX` inter-atom spacing).
    pub fn from_opentype_bytes(font_bytes: &[u8]) -> Result<Self, LayoutError> {
        let count = ttf_parser::fonts_in_collection(font_bytes).unwrap_or(1);
        let mut parsed_any = false;
        let mut last_err = None;
        let mut selected_face = None;

        for idx in 0..count {
            match ttf_parser::Face::parse(font_bytes, idx) {
                Ok(face) => {
                    parsed_any = true;
                    if face.tables().math.is_some() {
                        selected_face = Some(face);
                        break;
                    }
                }
                Err(e) => last_err = Some(e),
            }
        }

        let face = match selected_face {
            Some(f) => f,
            None if !parsed_any => {
                let msg = last_err.map_or_else(|| "invalid font".to_owned(), |e| e.to_string());
                return Err(LayoutError::InvalidFont(msg));
            }
            None => return Err(LayoutError::MissingMathTable),
        };
        let upm = f32::from(face.units_per_em());
        if upm <= 0.0 || !upm.is_finite() {
            return Err(LayoutError::ZeroUnitsPerEm);
        }

        let math = face.tables().math.ok_or(LayoutError::MissingMathTable)?;
        let c = math.constants.ok_or(LayoutError::MissingMathConstants)?;

        let norm = |v: i16, fallback: f32, min_v: f32, max_v: f32| -> f32 {
            let ratio = f32::from(v) / upm;
            if ratio.is_finite() && ratio > 0.0 {
                ratio.clamp(min_v, max_v)
            } else {
                fallback
            }
        };

        let mut m = Self::default_tex();
        m.axis_height = norm(c.axis_height().value, m.axis_height, 0.10, 0.50);
        m.fraction_rule_thickness = norm(
            c.fraction_rule_thickness().value,
            m.fraction_rule_thickness,
            0.03,
            0.14,
        );
        m.fraction_num_shift_up = norm(
            c.fraction_numerator_display_style_shift_up().value,
            m.fraction_num_shift_up,
            0.25,
            1.20,
        );
        m.fraction_den_shift_down = norm(
            c.fraction_denominator_display_style_shift_down().value,
            m.fraction_den_shift_down,
            0.25,
            1.20,
        );
        let num_gap = norm(
            c.fraction_num_display_style_gap_min().value,
            m.fraction_gap_min,
            0.06,
            0.40,
        );
        let den_gap = norm(
            c.fraction_denom_display_style_gap_min().value,
            m.fraction_gap_min,
            0.06,
            0.40,
        );
        m.fraction_gap_min = num_gap.max(den_gap);

        m.radical_rule_thickness = norm(
            c.radical_rule_thickness().value,
            m.radical_rule_thickness,
            0.03,
            0.14,
        );
        m.radical_vertical_gap = norm(
            c.radical_display_style_vertical_gap().value,
            m.radical_vertical_gap,
            0.05,
            0.40,
        );
        m.radical_extra_ascender = norm(
            c.radical_extra_ascender().value,
            m.radical_extra_ascender,
            0.02,
            0.25,
        );

        let sp = f32::from(c.script_percent_scale_down()) / 100.0;
        if sp.is_finite() && (0.45..=0.90).contains(&sp) {
            m.script_scale = sp;
        }
        let ssp = f32::from(c.script_script_percent_scale_down()) / 100.0;
        if ssp.is_finite() && (0.35..=0.80).contains(&ssp) {
            m.script_script_scale = ssp.min(m.script_scale);
        }

        m.sup_shift_up = norm(c.superscript_shift_up().value, m.sup_shift_up, 0.20, 0.90);
        m.sub_shift_down = norm(c.subscript_shift_down().value, m.sub_shift_down, 0.10, 0.60);

        let asc = f32::from(face.ascender()) / upm;
        let desc = (-f32::from(face.descender())) / upm;
        if asc.is_finite() && (0.50..=1.20).contains(&asc) {
            m.glyph_ascent = asc;
        }
        if desc.is_finite() && (0.10..=0.50).contains(&desc) {
            m.glyph_descent = desc;
        }

        Ok(m)
    }

    /// Estimates the horizontal advance width (in pixels) of `text` at `font_size`, taking into
    /// account Latin, Greek, digits, operators, thin spaces, and italic slight widening so glyph
    /// runs never clip or overlap across Cambria Math / STIX Two Math.
    pub fn measure_text_width(&self, text: &str, font_size: f32, italic: bool) -> f32 {
        let fs = sanitize_font_size(font_size);
        let mut ems = 0.0_f32;
        for ch in text.chars() {
            ems += char_advance_em(ch);
        }
        if italic && !text.is_empty() {
            // Account for italic overhang so subsequent operators/delimiters never collide.
            ems += 0.05;
        }
        ems * fs
    }

    /// Vertical ascender in pixels for a single glyph run at `font_size`.
    #[inline]
    pub fn run_ascent(&self, font_size: f32) -> f32 {
        sanitize_font_size(font_size) * self.glyph_ascent
    }

    /// Vertical descender in pixels for a single glyph run at `font_size`.
    #[inline]
    pub fn run_descent(&self, font_size: f32) -> f32 {
        sanitize_font_size(font_size) * self.glyph_descent
    }
}

/// Clamps any caller-provided `font_size` into a safe finite positive range `[6.0, 256.0]`.
#[inline]
pub(crate) fn sanitize_font_size(font_size: f32) -> f32 {
    if font_size.is_finite() {
        font_size.clamp(6.0, 256.0)
    } else {
        20.0
    }
}

/// Conservative per-character advance table (in `em` units) calibrated to Cambria Math / STIX Two
/// Math metrics.
fn char_advance_em(ch: char) -> f32 {
    match ch {
        '\u{2009}' => 0.18, // THIN SPACE (thousands grouping)
        ' ' => 0.26,        // ASCII space
        '.' | ',' | ':' | ';' | '!' | '\'' | '|' => 0.29,
        'i' | 'l' | 'j' | 'I' => 0.34,
        'f' | 'r' | 't' | '(' | ')' | '[' | ']' => 0.38,
        '1' => 0.50,
        '0'..='9' => 0.56,
        'm' | 'w' | 'M' | 'W' => 0.84,
        'A'..='Z' => 0.68,
        'a'..='z' => 0.54,
        '+' | '−' | '-' | '=' | '<' | '>' | '≤' | '≥' | '≠' | '≈' | '×' | 'Δ' | 'Σ' | 'Π' | 'Ω'
        | 'Φ' | 'Θ' | 'Λ' => 0.72,
        '·' => 0.32,
        '∞' => 0.88,
        'π' | 'θ' | 'φ' | 'α' | 'β' | 'γ' | 'δ' | 'λ' | 'μ' | 'ρ' | 'σ' | 'ω' => 0.60,
        '°' | '₀'..='₉' => 0.42,
        _ => 0.62,
    }
}
