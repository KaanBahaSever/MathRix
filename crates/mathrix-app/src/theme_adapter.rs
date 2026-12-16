//! Adapter bridging GPUI-free `mathrix-theme` tokens into `gpui::Hsla` and `gpui::Global`.

use gpui::{Global, Hsla, hsla};
use mathrix_theme::{HslaColor, Theme, ThemeSpec};

/// Converts a pure-data [`HslaColor`] from `mathrix-theme` into a GPUI [`Hsla`].
#[inline]
pub(crate) fn to_gpui(c: HslaColor) -> Hsla {
    hsla(c.h, c.s, c.l, c.a)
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
