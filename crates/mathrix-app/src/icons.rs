//! Embedded monochrome UI SVG icon set & GPUI [`AssetSource`] (zero system font fallback!).
//!
//! Eliminates Windows DirectWrite fallback mismatches for UI symbols (`⌕`, `☾`, `☀`, `⊞`, `⤢`,
//! `⋯`, `▾`, `▴`, `✕`) by rendering resolution-independent crisp monochrome SVGs tinted directly
//! by the active [`mathrix_theme::Theme`].

use std::borrow::Cow;

use gpui::{AssetSource, Hsla, Result, SharedString, Styled, Svg, px, svg};

/// Crisp monochrome 16×16 UI icons embedded at compile time.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum UiIcon {
    Search,
    Sun,
    Moon,
    Keyboard,
    Expand,
    Close,
    ChevronDown,
    ChevronUp,
    More,
    #[allow(dead_code)]
    Save,
    #[allow(dead_code)]
    FolderOpen,
}

impl UiIcon {
    pub(crate) const fn asset_path(self) -> &'static str {
        match self {
            Self::Search => "icons/ui/search.svg",
            Self::Sun => "icons/ui/sun.svg",
            Self::Moon => "icons/ui/moon.svg",
            Self::Keyboard => "icons/ui/keyboard.svg",
            Self::Expand => "icons/ui/expand.svg",
            Self::Close => "icons/ui/close.svg",
            Self::ChevronDown => "icons/ui/chevron-down.svg",
            Self::ChevronUp => "icons/ui/chevron-up.svg",
            Self::More => "icons/ui/more.svg",
            Self::Save => "icons/ui/save.svg",
            Self::FolderOpen => "icons/ui/folder-open.svg",
        }
    }
}

/// Renders a crisp monochrome SVG icon sized to `size_px` and tinted with `color`.
#[inline]
pub(crate) fn ui_icon(icon: UiIcon, size_px: f32, color: Hsla) -> Svg {
    svg()
        .path(icon.asset_path())
        .size(px(size_px))
        .text_color(color)
        .flex_shrink_0()
}

/// Compile-time embedded GPUI [`AssetSource`] serving all monochrome UI SVGs with zero disk I/O.
#[derive(Copy, Clone, Debug, Default)]
pub(crate) struct EmbeddedAssets;

impl AssetSource for EmbeddedAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let bytes: Option<&'static [u8]> = match path {
            "icons/ui/search.svg" => {
                Some(include_bytes!("../../../assets/icons/ui/search.svg").as_slice())
            }
            "icons/ui/sun.svg" => {
                Some(include_bytes!("../../../assets/icons/ui/sun.svg").as_slice())
            }
            "icons/ui/moon.svg" => {
                Some(include_bytes!("../../../assets/icons/ui/moon.svg").as_slice())
            }
            "icons/ui/keyboard.svg" => {
                Some(include_bytes!("../../../assets/icons/ui/keyboard.svg").as_slice())
            }
            "icons/ui/expand.svg" => {
                Some(include_bytes!("../../../assets/icons/ui/expand.svg").as_slice())
            }
            "icons/ui/close.svg" => {
                Some(include_bytes!("../../../assets/icons/ui/close.svg").as_slice())
            }
            "icons/ui/chevron-down.svg" => {
                Some(include_bytes!("../../../assets/icons/ui/chevron-down.svg").as_slice())
            }
            "icons/ui/chevron-up.svg" => {
                Some(include_bytes!("../../../assets/icons/ui/chevron-up.svg").as_slice())
            }
            "icons/ui/more.svg" => {
                Some(include_bytes!("../../../assets/icons/ui/more.svg").as_slice())
            }
            "icons/ui/save.svg" => {
                Some(include_bytes!("../../../assets/icons/ui/save.svg").as_slice())
            }
            "icons/ui/folder-open.svg" => {
                Some(include_bytes!("../../../assets/icons/ui/folder-open.svg").as_slice())
            }
            _ => None,
        };
        Ok(bytes.map(Cow::Borrowed))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(vec![
            "icons/ui/search.svg".into(),
            "icons/ui/sun.svg".into(),
            "icons/ui/moon.svg".into(),
            "icons/ui/keyboard.svg".into(),
            "icons/ui/expand.svg".into(),
            "icons/ui/close.svg".into(),
            "icons/ui/chevron-down.svg".into(),
            "icons/ui/chevron-up.svg".into(),
            "icons/ui/more.svg".into(),
            "icons/ui/save.svg".into(),
            "icons/ui/folder-open.svg".into(),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_embedded_ui_icons_load_valid_svg_bytes() {
        let all = [
            UiIcon::Search,
            UiIcon::Sun,
            UiIcon::Moon,
            UiIcon::Keyboard,
            UiIcon::Expand,
            UiIcon::Close,
            UiIcon::ChevronDown,
            UiIcon::ChevronUp,
            UiIcon::More,
            UiIcon::Save,
            UiIcon::FolderOpen,
        ];
        let assets = EmbeddedAssets;
        for icon in all {
            let loaded = assets
                .load(icon.asset_path())
                .expect("embedded load ok")
                .expect("asset exists");
            let text = std::str::from_utf8(&loaded).expect("valid utf-8 svg");
            assert!(
                text.contains("<svg") && text.contains("</svg>"),
                "invalid svg markup in {}",
                icon.asset_path()
            );
        }
        assert!(assets.load("icons/ui/nonexistent.svg").unwrap().is_none());
    }
}
