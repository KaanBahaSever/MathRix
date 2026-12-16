#![forbid(unsafe_code)]

//! Pure-data theme token model and embedded 6-palette loader for MathRix (`MIT OR Apache-2.0`).
//!
//! This crate intentionally has **zero GPUI dependency** so headless exporters (`mathrix-export`),
//! CLI plotting, and reusable plotting crates (`mathrix-plot`) can read MathRix palettes without
//! pulling in the desktop windowing stack.
//!
//! Palettes are embedded directly from `assets/themes/{defter,gokyuzu,prizma}.toml` via
//! `include_str!` and verified mathematically against WCAG 2.1 AA (`>= 4.5:1`) plus the light-mode
//! `secondary_text` rule (`>= 5.4:1`) in `cargo test -p mathrix-theme`.

pub mod color;

pub use color::{HslaColor, RgbColor, ThemeError};
use serde::Deserialize;

const DEFTER_TOML: &str = include_str!("../../../assets/themes/defter.toml");
const GOKYUZU_TOML: &str = include_str!("../../../assets/themes/gokyuzu.toml");
const PRIZMA_TOML: &str = include_str!("../../../assets/themes/prizma.toml");

/// The three MathRix visual theme families (01-brand-and-design-system.md §3).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemeId {
    /// Defter / Notebook — warm ivory paper, ink blue, coral accent (default).
    #[default]
    Defter,
    /// Gökyüzü / Sky — crisp blue clarity with sunflower accent.
    Gokyuzu,
    /// Prizma / Prism — lavender, violet, and mint.
    Prizma,
}

impl ThemeId {
    /// All three theme families in canonical UI order.
    pub const ALL: [Self; 3] = [Self::Defter, Self::Gokyuzu, Self::Prizma];

    /// Canonical lowercase identifier (`"defter"`, `"gokyuzu"`, `"prizma"`).
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Defter => "defter",
            Self::Gokyuzu => "gokyuzu",
            Self::Prizma => "prizma",
        }
    }

    /// Parses a canonical identifier into [`ThemeId`].
    pub fn parse(id: &str) -> Result<Self, ThemeError> {
        match id {
            "defter" => Ok(Self::Defter),
            "gokyuzu" => Ok(Self::Gokyuzu),
            "prizma" => Ok(Self::Prizma),
            other => Err(ThemeError::UnknownThemeId(other.to_owned())),
        }
    }

    /// English family display name.
    #[inline]
    pub const fn display_name_en(self) -> &'static str {
        match self {
            Self::Defter => "Notebook",
            Self::Gokyuzu => "Sky",
            Self::Prizma => "Prism",
        }
    }

    /// Turkish family display name.
    #[inline]
    pub const fn display_name_tr(self) -> &'static str {
        match self {
            Self::Defter => "Defter",
            Self::Gokyuzu => "Gökyüzü",
            Self::Prizma => "Prizma",
        }
    }

    /// Returns the next theme family in cyclic order.
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Defter => Self::Gokyuzu,
            Self::Gokyuzu => Self::Prizma,
            Self::Prizma => Self::Defter,
        }
    }
}

/// Light or dark palette appearance.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemeMode {
    /// Daylight appearance (default).
    #[default]
    Light,
    /// Low-glare night appearance.
    Dark,
}

impl ThemeMode {
    /// Both modes in canonical order.
    pub const ALL: [Self; 2] = [Self::Light, Self::Dark];

    /// Returns `true` for [`ThemeMode::Dark`].
    #[inline]
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }

    /// Toggles between [`ThemeMode::Light`] and [`ThemeMode::Dark`].
    #[inline]
    pub const fn toggle(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }
}

/// Identifies one of the 6 bundled MathRix palettes (`ThemeId × ThemeMode`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ThemeSpec {
    /// Theme family.
    pub id: ThemeId,
    /// Light or dark mode.
    pub mode: ThemeMode,
}

impl ThemeSpec {
    /// All 6 palettes in canonical cycle order.
    pub const ALL: [Self; 6] = [
        Self::new(ThemeId::Defter, ThemeMode::Light),
        Self::new(ThemeId::Defter, ThemeMode::Dark),
        Self::new(ThemeId::Gokyuzu, ThemeMode::Light),
        Self::new(ThemeId::Gokyuzu, ThemeMode::Dark),
        Self::new(ThemeId::Prizma, ThemeMode::Light),
        Self::new(ThemeId::Prizma, ThemeMode::Dark),
    ];

    /// Creates a [`ThemeSpec`] from family and mode.
    #[inline]
    pub const fn new(id: ThemeId, mode: ThemeMode) -> Self {
        Self { id, mode }
    }

    /// Cycles to the next of the 6 palettes.
    #[inline]
    pub const fn next(self) -> Self {
        match (self.id, self.mode) {
            (ThemeId::Defter, ThemeMode::Light) => Self::new(ThemeId::Defter, ThemeMode::Dark),
            (ThemeId::Defter, ThemeMode::Dark) => Self::new(ThemeId::Gokyuzu, ThemeMode::Light),
            (ThemeId::Gokyuzu, ThemeMode::Light) => Self::new(ThemeId::Gokyuzu, ThemeMode::Dark),
            (ThemeId::Gokyuzu, ThemeMode::Dark) => Self::new(ThemeId::Prizma, ThemeMode::Light),
            (ThemeId::Prizma, ThemeMode::Light) => Self::new(ThemeId::Prizma, ThemeMode::Dark),
            (ThemeId::Prizma, ThemeMode::Dark) => Self::new(ThemeId::Defter, ThemeMode::Light),
        }
    }
}

/// Worksheet canvas background grid pattern.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum GridKind {
    /// Notebook-style dotted grid (Defter).
    Dot,
    /// Fine ruled graph-paper lines (Gökyüzü, Prizma).
    Line,
}

/// Worksheet canvas grid geometry.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct DotGrid {
    /// Dot or ruled line pattern.
    pub kind: GridKind,
    /// Grid spacing in logical pixels (default `24`).
    pub spacing_px: u16,
}

/// Corner radii in logical pixels.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Radii {
    /// Inline math slot radius (`6 px`).
    pub slot: f32,
    /// Worksheet card radius (`14 px`).
    pub card: f32,
    /// Floating panel / drawer radius (`20 px`).
    pub panel: f32,
}

/// Elevation shadow specification (GPUI-free pure data).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ShadowSpec {
    /// Horizontal shadow offset in logical pixels.
    pub offset_x: f32,
    /// Vertical shadow offset in logical pixels.
    pub offset_y: f32,
    /// Gaussian blur radius in logical pixels.
    pub blur_radius: f32,
    /// Shadow spread radius in logical pixels.
    pub spread_radius: f32,
    /// Shadow tint with alpha.
    pub color: HslaColor,
}

/// Elevation shadow set for a light or dark theme.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ShadowSet {
    /// Subtle card elevation.
    pub card: ShadowSpec,
    /// Drawer / side-panel elevation.
    pub panel: ShadowSpec,
    /// Command palette / popover elevation.
    pub floating: ShadowSpec,
}

impl ShadowSet {
    /// Returns the default elevation shadows calibrated for `mode`.
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self {
                card: ShadowSpec {
                    offset_x: 0.0,
                    offset_y: 1.0,
                    blur_radius: 4.0,
                    spread_radius: 0.0,
                    color: HslaColor::new(0.0, 0.0, 0.05, 0.06),
                },
                panel: ShadowSpec {
                    offset_x: 0.0,
                    offset_y: 4.0,
                    blur_radius: 14.0,
                    spread_radius: 0.0,
                    color: HslaColor::new(0.0, 0.0, 0.05, 0.09),
                },
                floating: ShadowSpec {
                    offset_x: 0.0,
                    offset_y: 10.0,
                    blur_radius: 28.0,
                    spread_radius: 0.0,
                    color: HslaColor::new(0.0, 0.0, 0.05, 0.14),
                },
            },
            ThemeMode::Dark => Self {
                card: ShadowSpec {
                    offset_x: 0.0,
                    offset_y: 2.0,
                    blur_radius: 6.0,
                    spread_radius: 0.0,
                    color: HslaColor::new(0.0, 0.0, 0.0, 0.30),
                },
                panel: ShadowSpec {
                    offset_x: 0.0,
                    offset_y: 6.0,
                    blur_radius: 18.0,
                    spread_radius: 0.0,
                    color: HslaColor::new(0.0, 0.0, 0.0, 0.42),
                },
                floating: ShadowSpec {
                    offset_x: 0.0,
                    offset_y: 12.0,
                    blur_radius: 32.0,
                    spread_radius: 0.0,
                    color: HslaColor::new(0.0, 0.0, 0.0, 0.55),
                },
            },
        }
    }
}

/// Core UI chrome, surface, text, accent, chip, and slot colors.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ThemeColors {
    /// Window chrome / outer background.
    pub bg: HslaColor,
    /// Left/right sidebar surface.
    pub sidebar: HslaColor,
    /// Worksheet canvas background.
    pub canvas: HslaColor,
    /// Worksheet canvas dot/line grid tint.
    pub canvas_grid: HslaColor,
    /// Input & solution card surface.
    pub card: HslaColor,
    /// Active expression input well surface.
    pub input_well: HslaColor,
    /// Step-by-step expansion surface.
    pub step_bg: HslaColor,
    /// Hairline structural border.
    pub border: HslaColor,
    /// Primary ink text (unsolved input and body copy).
    pub text: HslaColor,
    /// Muted metadata / secondary labels.
    pub muted: HslaColor,
    /// Primary brand accent (solution stripe, focus ring, primary action).
    pub primary: HslaColor,
    /// Secondary graphic accent (icons, root dots, accent bars — NOT light-mode text!).
    pub secondary: HslaColor,
    /// Accessible secondary text/badge foreground (`>= 5.4:1` on light cards).
    pub secondary_text: HslaColor,
    /// Primary smart-chip fill.
    pub chip_primary_bg: HslaColor,
    /// Primary smart-chip foreground.
    pub chip_primary_text: HslaColor,
    /// Secondary smart-chip fill.
    pub chip_bg: HslaColor,
    /// Secondary smart-chip border.
    pub chip_border: HslaColor,
    /// Secondary smart-chip foreground.
    pub chip_text: HslaColor,
    /// Completed smart-chip fill.
    pub chip_done_bg: HslaColor,
    /// Completed smart-chip foreground.
    pub chip_done_text: HslaColor,
    /// Inactive 2D math template slot fill.
    pub slot: HslaColor,
    /// Active 2D math template slot outline/accent.
    pub slot_active: HslaColor,
}

/// Mathematical syntax, result, diagnostic, and verification verdict colors.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct MathColors {
    /// Exact symbolic result foreground.
    pub exact: HslaColor,
    /// Exact badge background pill.
    pub exact_badge: HslaColor,
    /// Guaranteed decimal approximation foreground.
    pub approx: HslaColor,
    /// Mathematical variable ink.
    pub math_var: HslaColor,
    /// Mathematical constant ink (`π`, `e`, `i`).
    pub math_const: HslaColor,
    /// Physical unit ink (`m/s`, `N`).
    pub math_unit: HslaColor,
    /// Empty slot / placeholder ink.
    pub placeholder: HslaColor,
    /// Syntax or domain error ink.
    pub error: HslaColor,
    /// `Proven` verification badge ink.
    pub verdict_proven: HslaColor,
    /// `Refuted` (counterexample) verification badge ink.
    pub verdict_refuted: HslaColor,
    /// `Unknown` (undecided) verification badge ink.
    pub verdict_unknown: HslaColor,
}

/// Complete resolved MathRix theme ready for GPUI, `mathrix-plot`, or headless exporters.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    /// Theme family identifier.
    pub id: ThemeId,
    /// Light or dark mode.
    pub mode: ThemeMode,
    /// Localized English palette name (e.g. `"Night Notebook"`).
    pub name_en: String,
    /// Localized Turkish palette name (e.g. `"Gece Defteri"`).
    pub name_tr: String,
    /// English family name (e.g. `"Notebook"`).
    pub family_name_en: String,
    /// Turkish family name (e.g. `"Defter"`).
    pub family_name_tr: String,
    /// Whether this family is the default signature theme (`Defter`).
    pub is_default: bool,
    /// Core UI surface, text, and chip colors.
    pub colors: ThemeColors,
    /// Mathematical typography and verdict colors.
    pub math: MathColors,
    /// Six colorblind-safe Okabe-Ito-based plot series colors.
    pub plot: [HslaColor; 6],
    /// Opacity applied to shaded integral areas (`0.18` light / `0.28` dark).
    pub integral_fill_opacity: f32,
    /// Corner radii.
    pub radii: Radii,
    /// Elevation shadows.
    pub shadows: ShadowSet,
    /// Worksheet canvas background grid.
    pub grid: DotGrid,
}

impl Theme {
    /// Loads one of the 6 embedded palettes (`ThemeId × ThemeMode`).
    pub fn load(id: ThemeId, mode: ThemeMode) -> Self {
        let raw = match id {
            ThemeId::Defter => DEFTER_TOML,
            ThemeId::Gokyuzu => GOKYUZU_TOML,
            ThemeId::Prizma => PRIZMA_TOML,
        };
        let (light, dark) =
            Self::parse_family_toml(raw).expect("embedded MathRix theme TOML must be valid");
        match mode {
            ThemeMode::Light => light,
            ThemeMode::Dark => dark,
        }
    }

    /// Loads the theme identified by `spec`.
    #[inline]
    pub fn from_spec(spec: ThemeSpec) -> Self {
        Self::load(spec.id, spec.mode)
    }

    /// Returns the default signature theme (`Defter` Light).
    #[inline]
    pub fn default_theme() -> Self {
        Self::load(ThemeId::Defter, ThemeMode::Light)
    }

    /// Loads all 6 bundled palettes in canonical order.
    pub fn all() -> [Self; 6] {
        ThemeSpec::ALL.map(Self::from_spec)
    }

    /// Returns the [`ThemeSpec`] identifying this palette.
    #[inline]
    pub const fn spec(&self) -> ThemeSpec {
        ThemeSpec::new(self.id, self.mode)
    }

    /// Returns the localized palette name (`tr = true` for Turkish, `false` for English).
    #[inline]
    pub fn localized_name(&self, turkish: bool) -> &str {
        if turkish {
            &self.name_tr
        } else {
            &self.name_en
        }
    }

    /// Parses a MathRix theme family TOML file into its `(Light, Dark)` pair.
    pub fn parse_family_toml(source: &str) -> Result<(Self, Self), ThemeError> {
        let raw: RawThemeFile =
            toml::from_str(source).map_err(|e| ThemeError::Toml(e.to_string()))?;
        let id = ThemeId::parse(&raw.id)?;
        let grid_kind = match raw.grid.kind.as_str() {
            "dot" => GridKind::Dot,
            "line" => GridKind::Line,
            other => return Err(ThemeError::InvalidGridKind(other.to_owned())),
        };
        let grid = DotGrid {
            kind: grid_kind,
            spacing_px: raw.grid.spacing_px,
        };
        let radii = Radii {
            slot: raw.radii.slot,
            card: raw.radii.card,
            panel: raw.radii.panel,
        };

        let light = build_variant(&raw, id, ThemeMode::Light, &raw.light, grid, radii)?;
        let dark = build_variant(&raw, id, ThemeMode::Dark, &raw.dark, grid, radii)?;
        Ok((light, dark))
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::default_theme()
    }
}

fn build_variant(
    file: &RawThemeFile,
    id: ThemeId,
    expected_mode: ThemeMode,
    v: &RawPalette,
    grid: DotGrid,
    radii: Radii,
) -> Result<Theme, ThemeError> {
    let parsed_mode = match v.appearance.as_str() {
        "light" => ThemeMode::Light,
        "dark" => ThemeMode::Dark,
        other => return Err(ThemeError::InvalidAppearance(other.to_owned())),
    };
    if parsed_mode != expected_mode {
        return Err(ThemeError::InvalidAppearance(v.appearance.clone()));
    }

    let colors = ThemeColors {
        bg: HslaColor::from_hex(&v.bg)?,
        sidebar: HslaColor::from_hex(&v.sidebar)?,
        canvas: HslaColor::from_hex(&v.canvas)?,
        canvas_grid: HslaColor::from_hex(&v.canvas_grid)?,
        card: HslaColor::from_hex(&v.card)?,
        input_well: HslaColor::from_hex(&v.input_well)?,
        step_bg: HslaColor::from_hex(&v.step_bg)?,
        border: HslaColor::from_hex(&v.border)?,
        text: HslaColor::from_hex(&v.text)?,
        muted: HslaColor::from_hex(&v.muted)?,
        primary: HslaColor::from_hex(&v.primary)?,
        secondary: HslaColor::from_hex(&v.secondary)?,
        secondary_text: HslaColor::from_hex(&v.secondary_text)?,
        chip_primary_bg: HslaColor::from_hex(&v.chip_primary_bg)?,
        chip_primary_text: HslaColor::from_hex(&v.chip_primary_text)?,
        chip_bg: HslaColor::from_hex(&v.chip_bg)?,
        chip_border: HslaColor::from_hex(&v.chip_border)?,
        chip_text: HslaColor::from_hex(&v.chip_text)?,
        chip_done_bg: HslaColor::from_hex(&v.chip_done_bg)?,
        chip_done_text: HslaColor::from_hex(&v.chip_done_text)?,
        slot: HslaColor::from_hex(&v.slot)?,
        slot_active: HslaColor::from_hex(&v.slot_active)?,
    };

    let math = MathColors {
        exact: HslaColor::from_hex(&v.exact)?,
        exact_badge: HslaColor::from_hex(&v.exact_badge)?,
        approx: HslaColor::from_hex(&v.approx)?,
        math_var: HslaColor::from_hex(&v.math_var)?,
        math_const: HslaColor::from_hex(&v.math_const)?,
        math_unit: HslaColor::from_hex(&v.math_unit)?,
        placeholder: HslaColor::from_hex(&v.placeholder)?,
        error: HslaColor::from_hex(&v.error)?,
        verdict_proven: HslaColor::from_hex(&v.verdict_proven)?,
        verdict_refuted: HslaColor::from_hex(&v.verdict_refuted)?,
        verdict_unknown: HslaColor::from_hex(&v.verdict_unknown)?,
    };

    let plot = [
        HslaColor::from_hex(&v.plot[0])?,
        HslaColor::from_hex(&v.plot[1])?,
        HslaColor::from_hex(&v.plot[2])?,
        HslaColor::from_hex(&v.plot[3])?,
        HslaColor::from_hex(&v.plot[4])?,
        HslaColor::from_hex(&v.plot[5])?,
    ];

    Ok(Theme {
        id,
        mode: expected_mode,
        name_en: v.name_en.clone(),
        name_tr: v.name_tr.clone(),
        family_name_en: file.display_name_en.clone(),
        family_name_tr: file.display_name_tr.clone(),
        is_default: file.is_default,
        colors,
        math,
        plot,
        integral_fill_opacity: v.integral_fill_opacity,
        radii,
        shadows: ShadowSet::for_mode(expected_mode),
        grid,
    })
}

#[derive(Deserialize)]
struct RawThemeFile {
    id: String,
    display_name_en: String,
    display_name_tr: String,
    is_default: bool,
    grid: RawGrid,
    radii: RawRadii,
    light: RawPalette,
    dark: RawPalette,
}

#[derive(Deserialize)]
struct RawGrid {
    kind: String,
    spacing_px: u16,
}

#[derive(Deserialize)]
struct RawRadii {
    slot: f32,
    card: f32,
    panel: f32,
}

#[derive(Deserialize)]
struct RawPalette {
    name_en: String,
    name_tr: String,
    appearance: String,
    bg: String,
    sidebar: String,
    canvas: String,
    canvas_grid: String,
    card: String,
    input_well: String,
    step_bg: String,
    border: String,
    text: String,
    muted: String,
    primary: String,
    secondary: String,
    secondary_text: String,
    exact: String,
    exact_badge: String,
    approx: String,
    chip_primary_bg: String,
    chip_primary_text: String,
    chip_bg: String,
    chip_border: String,
    chip_text: String,
    chip_done_bg: String,
    chip_done_text: String,
    slot: String,
    slot_active: String,
    math_var: String,
    math_const: String,
    math_unit: String,
    placeholder: String,
    error: String,
    verdict_proven: String,
    verdict_refuted: String,
    verdict_unknown: String,
    integral_fill_opacity: f32,
    plot: [String; 6],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_six_palettes_load_and_cycle_cleanly() {
        let all = Theme::all();
        assert_eq!(all.len(), 6);
        assert!(all[0].is_default);
        assert_eq!(all[0].id, ThemeId::Defter);
        assert_eq!(all[0].mode, ThemeMode::Light);
        assert_eq!(all[0].grid.kind, GridKind::Dot);
        assert_eq!(all[0].grid.spacing_px, 24);
        assert_eq!(all[2].grid.kind, GridKind::Line);

        // Cycling 6 times returns to the starting spec.
        let start = ThemeSpec::default();
        let mut cur = start;
        for _ in 0..6 {
            cur = cur.next();
        }
        assert_eq!(cur, start);
    }

    #[test]
    fn rgb_hex_and_hsla_roundtrip_is_exact() {
        let samples = [
            "#000000", "#FFFFFF", "#2B4ACB", "#E5553A", "#B53A22", "#EFEBE3", "#6A45F5", "#10B48A",
            "#FFB21E", "#945E00", "#0A755A", "#141311", "#EDE8DE",
        ];
        for hex in samples {
            let rgb = RgbColor::from_hex(hex).unwrap();
            assert_eq!(rgb.to_hex(), hex);
            let hsla = rgb.to_hsla();
            assert!((0.0..=1.0).contains(&hsla.h));
            assert!((0.0..=1.0).contains(&hsla.s));
            assert!((0.0..=1.0).contains(&hsla.l));
            assert_eq!(hsla.to_rgb(), rgb, "round-trip mismatch for {hex}");
        }

        // Known WCAG anchor: black vs white == 21.0.
        let black = RgbColor::rgb(0, 0, 0);
        let white = RgbColor::rgb(255, 255, 255);
        assert!((black.contrast_ratio(white) - 21.0).abs() < 1e-9);
    }

    #[test]
    fn wcag_aa_contrast_holds_across_all_six_palettes_and_secondary_text_rule() {
        let white = RgbColor::rgb(255, 255, 255).to_hsla();
        for theme in Theme::all() {
            let c = theme.colors;
            let m = theme.math;
            let label = format!("{:?}/{:?}", theme.id, theme.mode);

            let pairs: &[(&str, HslaColor, HslaColor, f64)] = &[
                ("text on bg", c.text, c.bg, 4.5),
                ("text on sidebar", c.text, c.sidebar, 4.5),
                ("text on canvas", c.text, c.canvas, 4.5),
                ("text on card", c.text, c.card, 4.5),
                ("text on input_well", c.text, c.input_well, 4.5),
                ("text on step_bg", c.text, c.step_bg, 4.5),
                ("muted on bg", c.muted, c.bg, 4.5),
                ("muted on sidebar", c.muted, c.sidebar, 4.5),
                ("muted on canvas", c.muted, c.canvas, 4.5),
                ("muted on card", c.muted, c.card, 4.5),
                ("muted on input_well", c.muted, c.input_well, 4.5),
                ("muted on step_bg", c.muted, c.step_bg, 4.5),
                ("primary on card", c.primary, c.card, 4.5),
                ("primary on canvas", c.primary, c.canvas, 4.5),
                ("secondary_text on card", c.secondary_text, c.card, 4.5),
                ("secondary_text on canvas", c.secondary_text, c.canvas, 4.5),
                ("exact on card", m.exact, c.card, 4.5),
                ("exact on exact_badge", m.exact, m.exact_badge, 4.5),
                ("approx on card", m.approx, c.card, 4.5),
                (
                    "chip_primary_text on chip_primary_bg",
                    c.chip_primary_text,
                    c.chip_primary_bg,
                    4.5,
                ),
                ("chip_text on chip_bg", c.chip_text, c.chip_bg, 4.5),
                (
                    "chip_done_text on chip_done_bg",
                    c.chip_done_text,
                    c.chip_done_bg,
                    4.5,
                ),
                ("math_var on card", m.math_var, c.card, 4.5),
                ("math_const on card", m.math_const, c.card, 4.5),
                ("math_unit on card", m.math_unit, c.card, 4.5),
                (
                    "placeholder on input_well",
                    m.placeholder,
                    c.input_well,
                    4.5,
                ),
                ("error on card", m.error, c.card, 4.5),
                ("verdict_proven on card", m.verdict_proven, c.card, 4.5),
                ("verdict_refuted on card", m.verdict_refuted, c.card, 4.5),
                ("verdict_unknown on card", m.verdict_unknown, c.card, 4.5),
            ];

            for &(pair_name, fg, bg, min_ratio) in pairs {
                let ratio = fg.contrast_ratio(bg);
                assert!(
                    ratio >= min_ratio,
                    "WCAG failure in {label} for `{pair_name}`: contrast {ratio:.2}:1 < {min_ratio:.2}:1 (fg={}, bg={})",
                    fg.to_rgb(),
                    bg.to_rgb()
                );
            }

            // Brand secondary_text rule (01-brand-and-design-system.md §3):
            // Light mode secondary_text MUST achieve >= 5.4:1 on card/white.
            if theme.mode == ThemeMode::Light {
                let on_card = c.secondary_text.contrast_ratio(c.card);
                let on_white = c.secondary_text.contrast_ratio(white);
                assert!(
                    on_card >= 5.4 && on_white >= 5.4,
                    "Light secondary_text rule violated in {label}: card={on_card:.2}:1, white={on_white:.2}:1"
                );
            }
        }
    }
}
