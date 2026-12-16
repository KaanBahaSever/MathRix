//! Embedded `en`/`tr` UI localization loader and Turkish-aware search folding (02-ui §1.2).

use std::collections::HashMap;

use mathrix_proto::LangDto;

const LOCALE_EN: &str = include_str!("../../../locales/en.toml");
const LOCALE_TR: &str = include_str!("../../../locales/tr.toml");

/// Flattened dot-key lookup table loaded from `locales/{en,tr}.toml`.
#[derive(Clone, Debug)]
pub(crate) struct UiLocale {
    strings: HashMap<String, String>,
}

impl UiLocale {
    /// Loads the embedded locale file for `lang`.
    pub(crate) fn load(lang: LangDto) -> Self {
        let raw = match lang {
            LangDto::En => LOCALE_EN,
            LangDto::Tr => LOCALE_TR,
        };
        let mut strings = HashMap::new();
        if let Ok(val) = toml::from_str::<toml::Value>(raw) {
            flatten_toml("", &val, &mut strings);
        }
        Self { strings }
    }

    /// Looks up `key` in the active locale, falling back to `fallback` if absent.
    pub(crate) fn get<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        self.strings.get(key).map_or(fallback, String::as_str)
    }

    /// Looks up a chip label key (`chips.<id>` or raw key), returning a clean localized fallback.
    pub(crate) fn chip_label<'a>(&'a self, label_key: &str, fallback: &'a str) -> &'a str {
        if let Some(s) = self.strings.get(label_key) {
            return s.as_str();
        }
        let prefixed = format!("chips.{label_key}");
        if let Some(s) = self.strings.get(&prefixed) {
            return s.as_str();
        }
        fallback
    }
}

fn flatten_toml(prefix: &str, value: &toml::Value, out: &mut HashMap<String, String>) {
    match value {
        toml::Value::String(s) => {
            if !prefix.is_empty() {
                out.insert(prefix.to_owned(), s.clone());
            }
        }
        toml::Value::Table(map) => {
            for (k, v) in map {
                let next = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                flatten_toml(&next, v, out);
            }
        }
        _ => {}
    }
}

/// Turkish-aware accent & dotted/dotless-`i` case folding for the `Ctrl+K` command palette
/// (`"İ"` does not emit combining dot `\u{0307}`; `"Türev"` matches `"turev"`).
pub(crate) fn fold_turkish_search(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            'İ' | 'I' | 'ı' | 'i' => out.push('i'),
            'Ş' | 'ş' => out.push('s'),
            'Ğ' | 'ğ' => out.push('g'),
            'Ü' | 'ü' => out.push('u'),
            'Ö' | 'ö' => out.push('o'),
            'Ç' | 'ç' => out.push('c'),
            '\u{0307}' => {} // drop combining dot above if present
            other => {
                for lc in other.to_lowercase() {
                    out.push(lc);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turkish_case_folding_handles_dotted_i_and_diacritics() {
        assert_eq!(fold_turkish_search("İstanbul"), "istanbul");
        assert_eq!(fold_turkish_search("Türev Al"), "turev al");
        assert_eq!(fold_turkish_search("Çarpanlara Ayır"), "carpanlara ayir");
        assert_eq!(fold_turkish_search("Gökyüzü"), "gokyuzu");
    }

    #[test]
    fn embedded_locales_parse_cleanly() {
        let en = UiLocale::load(LangDto::En);
        let tr = UiLocale::load(LangDto::Tr);
        assert_eq!(en.get("topbar.angle_deg", ""), "Deg (°)");
        assert_ne!(en.get("welcome.title", ""), tr.get("welcome.title", ""));
        assert!(!en.strings.is_empty());
        assert!(!tr.strings.is_empty());
    }
}
