//! Pure-data sRGB and normalized HSLA color types with WCAG 2.1 contrast helpers.

use std::fmt;

use thiserror::Error;

/// Error returned while parsing hex colors or theme TOML files.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ThemeError {
    /// Invalid `#RRGGBB` or `#RRGGBBAA` hex color string.
    #[error("invalid hex color `{0}`")]
    InvalidHex(String),
    /// Invalid grid kind string in theme TOML.
    #[error("invalid grid kind `{0}`")]
    InvalidGridKind(String),
    /// Invalid appearance string in theme TOML.
    #[error("invalid appearance `{0}`")]
    InvalidAppearance(String),
    /// Invalid theme identifier string.
    #[error("unknown theme id `{0}`")]
    UnknownThemeId(String),
    /// TOML deserialization failure.
    #[error("theme TOML parse error: {0}")]
    Toml(String),
}

/// 8-bit sRGB color with alpha channel.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct RgbColor {
    /// Red channel (`0..=255`).
    pub r: u8,
    /// Green channel (`0..=255`).
    pub g: u8,
    /// Blue channel (`0..=255`).
    pub b: u8,
    /// Alpha channel (`0..=255`, where `255` is opaque).
    pub a: u8,
}

impl RgbColor {
    /// Creates an opaque sRGB color.
    #[inline]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// Creates an sRGB color with explicit alpha byte.
    #[inline]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Parses a `#RRGGBB` or `#RRGGBBAA` hex color string (with or without leading `#`).
    pub fn from_hex(input: &str) -> Result<Self, ThemeError> {
        let hex = input.strip_prefix('#').unwrap_or(input);
        match hex.len() {
            6 => {
                let r = parse_hex_byte(&hex[0..2], input)?;
                let g = parse_hex_byte(&hex[2..4], input)?;
                let b = parse_hex_byte(&hex[4..6], input)?;
                Ok(Self::rgb(r, g, b))
            }
            8 => {
                let r = parse_hex_byte(&hex[0..2], input)?;
                let g = parse_hex_byte(&hex[2..4], input)?;
                let b = parse_hex_byte(&hex[4..6], input)?;
                let a = parse_hex_byte(&hex[6..8], input)?;
                Ok(Self::rgba(r, g, b, a))
            }
            _ => Err(ThemeError::InvalidHex(input.to_owned())),
        }
    }

    /// Formats this color as uppercase `#RRGGBB` (or `#RRGGBBAA` if translucent).
    pub fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
        }
    }

    /// Converts this color to normalized [`HslaColor`] (`h, s, l, a` all in `0.0..=1.0`).
    pub fn to_hsla(self) -> HslaColor {
        let r = f32::from(self.r) / 255.0;
        let g = f32::from(self.g) / 255.0;
        let b = f32::from(self.b) / 255.0;
        let a = f32::from(self.a) / 255.0;

        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = f32::midpoint(max, min);
        let delta = max - min;

        if delta <= 1e-7 {
            return HslaColor {
                h: 0.0,
                s: 0.0,
                l,
                a,
            };
        }

        let s = if l > 0.5 {
            delta / (2.0 - max - min)
        } else {
            delta / (max + min)
        };

        let mut h = if (max - r).abs() <= 1e-7 {
            (g - b) / delta + if g < b { 6.0 } else { 0.0 }
        } else if (max - g).abs() <= 1e-7 {
            (b - r) / delta + 2.0
        } else {
            (r - g) / delta + 4.0
        };
        h /= 6.0;
        if h >= 1.0 {
            h -= 1.0;
        } else if h < 0.0 {
            h += 1.0;
        }

        HslaColor {
            h,
            s: s.clamp(0.0, 1.0),
            l: l.clamp(0.0, 1.0),
            a,
        }
    }

    /// Computes WCAG 2.1 relative luminance in `[0.0, 1.0]`.
    pub fn relative_luminance(self) -> f64 {
        let r = srgb_channel_to_linear(f64::from(self.r) / 255.0);
        let g = srgb_channel_to_linear(f64::from(self.g) / 255.0);
        let b = srgb_channel_to_linear(f64::from(self.b) / 255.0);
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    /// Computes WCAG 2.1 contrast ratio in `[1.0, 21.0]` between two opaque sRGB colors.
    pub fn contrast_ratio(self, other: Self) -> f64 {
        let l1 = self.relative_luminance();
        let l2 = other.relative_luminance();
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }
}

impl fmt::Display for RgbColor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// Normalized HSLA color with all channels in `0.0..=1.0`.
///
/// Field layout and `[0.0, 1.0]` scaling intentionally match `gpui::Hsla` so application crates
/// can convert via a trivial one-line `From<HslaColor> for gpui::Hsla` adapter without making
/// `mathrix-theme` depend on GPUI.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct HslaColor {
    /// Hue in `[0.0, 1.0)` (turns; multiply by `360.0` for degrees).
    pub h: f32,
    /// Saturation in `[0.0, 1.0]`.
    pub s: f32,
    /// Lightness in `[0.0, 1.0]`.
    pub l: f32,
    /// Alpha opacity in `[0.0, 1.0]`.
    pub a: f32,
}

impl HslaColor {
    /// Constructs a normalized HSLA color.
    #[inline]
    pub const fn new(h: f32, s: f32, l: f32, a: f32) -> Self {
        Self { h, s, l, a }
    }

    /// Parses `#RRGGBB` or `#RRGGBBAA` directly into [`HslaColor`].
    pub fn from_hex(input: &str) -> Result<Self, ThemeError> {
        Ok(RgbColor::from_hex(input)?.to_hsla())
    }

    /// Returns a copy with alpha replaced by `alpha.clamp(0.0, 1.0)`.
    #[inline]
    pub fn with_alpha(self, alpha: f32) -> Self {
        Self {
            a: alpha.clamp(0.0, 1.0),
            ..self
        }
    }

    /// Returns hue in degrees `[0.0, 360.0)`.
    #[inline]
    pub fn hue_degrees(self) -> f32 {
        self.h * 360.0
    }

    /// Converts back to 8-bit [`RgbColor`] (round-trips all 24-bit sRGB colors exactly).
    pub fn to_rgb(self) -> RgbColor {
        let a = (self.a.clamp(0.0, 1.0) * 255.0).round() as u8;
        if self.s <= 1e-7 {
            let v = (self.l.clamp(0.0, 1.0) * 255.0).round() as u8;
            return RgbColor::rgba(v, v, v, a);
        }

        let q = if self.l < 0.5 {
            self.l * (1.0 + self.s)
        } else {
            self.l + self.s - self.l * self.s
        };
        let p = 2.0 * self.l - q;
        let r = hue_to_rgb(p, q, self.h + 1.0 / 3.0);
        let g = hue_to_rgb(p, q, self.h);
        let b = hue_to_rgb(p, q, self.h - 1.0 / 3.0);

        RgbColor::rgba(
            (r.clamp(0.0, 1.0) * 255.0).round() as u8,
            (g.clamp(0.0, 1.0) * 255.0).round() as u8,
            (b.clamp(0.0, 1.0) * 255.0).round() as u8,
            a,
        )
    }

    /// Computes WCAG 2.1 relative luminance in `[0.0, 1.0]`.
    #[inline]
    pub fn relative_luminance(self) -> f64 {
        self.to_rgb().relative_luminance()
    }

    /// Computes WCAG 2.1 contrast ratio in `[1.0, 21.0]` against `other`.
    #[inline]
    pub fn contrast_ratio(self, other: Self) -> f64 {
        self.to_rgb().contrast_ratio(other.to_rgb())
    }
}

impl From<RgbColor> for HslaColor {
    #[inline]
    fn from(rgb: RgbColor) -> Self {
        rgb.to_hsla()
    }
}

impl From<HslaColor> for RgbColor {
    #[inline]
    fn from(hsla: HslaColor) -> Self {
        hsla.to_rgb()
    }
}

fn parse_hex_byte(pair: &str, full: &str) -> Result<u8, ThemeError> {
    u8::from_str_radix(pair, 16).map_err(|_| ThemeError::InvalidHex(full.to_owned()))
}

fn srgb_channel_to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        return p + (q - p) * 6.0 * t;
    }
    if t < 0.5 {
        return q;
    }
    if t < 2.0 / 3.0 {
        return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
    }
    p
}
