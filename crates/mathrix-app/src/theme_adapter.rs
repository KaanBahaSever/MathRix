//! Adapter bridging GPUI-free `mathrix-theme` tokens into `gpui::Hsla`, `gpui::BoxShadow`,
//! platform font families, and `gpui::Global`.

use gpui::{BoxShadow, Global, Hsla, hsla, point, px};
use mathrix_theme::{HslaColor, ShadowSpec, Theme, ThemeSpec};

/// Platform UI sans-serif font stack.
#[cfg(windows)]
pub(crate) const UI_FONT_FAMILY: &str = "Segoe UI";
#[cfg(target_os = "macos")]
pub(crate) const UI_FONT_FAMILY: &str = ".SystemUIFont";
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) const UI_FONT_FAMILY: &str = "sans-serif";

/// Platform Unicode math display font (`√`, `∫`, `π`, `θ`, `ℝ`, `ℂ`, `∅`, `∀`, `∈`, `≈`).
#[cfg(windows)]
pub(crate) const MATH_FONT_FAMILY: &str = "Cambria Math";
#[cfg(target_os = "macos")]
pub(crate) const MATH_FONT_FAMILY: &str = "STIX Two Math";
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) const MATH_FONT_FAMILY: &str = "serif";

/// Platform monospace font for canonical expression input and code.
#[cfg(windows)]
pub(crate) const CODE_FONT_FAMILY: &str = "Consolas";
#[cfg(target_os = "macos")]
pub(crate) const CODE_FONT_FAMILY: &str = "Menlo";
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) const CODE_FONT_FAMILY: &str = "monospace";

/// Converts a pure-data [`HslaColor`] from `mathrix-theme` into a GPUI [`Hsla`].
#[inline]
pub(crate) fn to_gpui(c: HslaColor) -> Hsla {
    hsla(c.h, c.s, c.l, c.a)
}

/// Converts a [`ShadowSpec`] from `mathrix-theme` into a single-entry GPUI [`BoxShadow`] list.
#[inline]
pub(crate) fn to_box_shadow(s: ShadowSpec) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: to_gpui(s.color),
        offset: point(px(s.offset_x), px(s.offset_y)),
        blur_radius: px(s.blur_radius),
        spread_radius: px(s.spread_radius),
        inset: false,
    }]
}

/// Soft modern card elevation shadow calibrated for light/dark themes.
pub(crate) fn card_shadow(theme: &Theme) -> Vec<BoxShadow> {
    to_box_shadow(theme.shadows.card)
}

/// Application-wide GPUI global holding the active [`Theme`].
#[derive(Clone, Debug)]
pub(crate) struct AppTheme {
    pub(crate) theme: Theme,
}

impl Global for AppTheme {}

impl AppTheme {
    /// Creates the default signature theme (`Defter` Light).
    pub(crate) fn default_theme() -> Self {
        Self {
            theme: Theme::default_theme(),
        }
    }

    /// Loads an explicit [`ThemeSpec`] palette (`ThemeId × ThemeMode`).
    pub(crate) fn set_spec(&mut self, spec: ThemeSpec) {
        self.theme = Theme::from_spec(spec);
    }

    /// Cycles cleanly across all 6 WCAG-verified palettes:
    /// Defter Light/Dark → Gökyüzü Light/Dark → Prizma Light/Dark.
    pub(crate) fn cycle_next(&mut self) {
        let next = self.theme.spec().next();
        self.theme = Theme::from_spec(next);
    }
}
