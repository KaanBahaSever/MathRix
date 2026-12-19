//! Crash-safe local application preferences persistence (`ADR-0013`, pure Rust + `serde_json`,
//! zero C/SQLite dependency).
//!
//! Persists user preferences atomically (sibling temp file + `sync_all` + rename) to:
//! - Windows: `%LOCALAPPDATA%\MathRix\state.json`
//! - macOS:   `~/Library/Application Support/MathRix/state.json`
//! - Linux:   `$XDG_DATA_HOME/mathrix/state.json` (fallback `~/.local/share/mathrix/state.json`)
//!
//! Missing or corrupted files silently fall back to clean defaults so the app never fails to start.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use mathrix_proto::{AngleDto, DomainDto, LangDto};
use mathrix_theme::{ThemeId, ThemeMode, ThemeSpec};
use serde::{Deserialize, Serialize};

const MAX_PREFS_BYTES: usize = 256 * 1024;
const MAX_RECENT_WORKSHEETS: usize = 10;
static PREF_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Persisted decimal separator setting (`Auto | Dot | Comma`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PrefDecimalMark {
    #[default]
    Auto,
    Dot,
    Comma,
}

/// Persisted top-level page (`Worksheet | Graphing | Solvers | Proofs`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PrefPage {
    #[default]
    Worksheet,
    Graphing,
    Solvers,
    Proofs,
}

/// Persisted UI theme family (`Defter | Gokyuzu | Prizma`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PrefThemeFamily {
    #[default]
    Defter,
    Gokyuzu,
    Prizma,
}

impl PrefThemeFamily {
    pub(crate) const fn from_theme_id(id: ThemeId) -> Self {
        match id {
            ThemeId::Defter => Self::Defter,
            ThemeId::Gokyuzu => Self::Gokyuzu,
            ThemeId::Prizma => Self::Prizma,
        }
    }

    pub(crate) const fn to_theme_id(self) -> ThemeId {
        match self {
            Self::Defter => ThemeId::Defter,
            Self::Gokyuzu => ThemeId::Gokyuzu,
            Self::Prizma => ThemeId::Prizma,
        }
    }
}

/// Application preferences stored in `state.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct AppPrefs {
    pub(crate) schema_version: u32,
    pub(crate) theme_family: PrefThemeFamily,
    pub(crate) theme_dark: bool,
    pub(crate) lang: LangDto,
    pub(crate) angle: AngleDto,
    pub(crate) domain: DomainDto,
    pub(crate) decimal_mark: PrefDecimalMark,
    pub(crate) active_page: PrefPage,
    pub(crate) recent_worksheets: Vec<String>,
}

impl Default for AppPrefs {
    fn default() -> Self {
        Self {
            schema_version: 1,
            theme_family: PrefThemeFamily::Defter,
            theme_dark: false,
            lang: LangDto::En,
            angle: AngleDto::Deg,
            domain: DomainDto::Real,
            decimal_mark: PrefDecimalMark::Auto,
            active_page: PrefPage::Worksheet,
            recent_worksheets: Vec::new(),
        }
    }
}

impl AppPrefs {
    pub(crate) const fn theme_spec(&self) -> ThemeSpec {
        ThemeSpec::new(
            self.theme_family.to_theme_id(),
            if self.theme_dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
        )
    }

    pub(crate) fn set_theme_spec(&mut self, spec: ThemeSpec) {
        self.theme_family = PrefThemeFamily::from_theme_id(spec.id);
        self.theme_dark = spec.mode.is_dark();
    }

    /// Inserts `path` at the front of `recent_worksheets`, deduplicating and capping length.
    pub(crate) fn record_recent_worksheet(&mut self, path: &Path) {
        let s = path.to_string_lossy().into_owned();
        if s.is_empty() {
            return;
        }
        self.recent_worksheets.retain(|p| p != &s);
        self.recent_worksheets.insert(0, s);
        self.recent_worksheets.truncate(MAX_RECENT_WORKSHEETS);
    }
}

/// Resolves the OS-local preference file path (`%LOCALAPPDATA%\MathRix\state.json` on Windows,
/// `~/.local/share/mathrix/state.json` on Linux, `~/Library/Application Support/MathRix/state.json`
/// on macOS).
pub(crate) fn default_state_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA")
            .filter(|s| !s.is_empty())
            .map(|dir| PathBuf::from(dir).join("MathRix").join("state.json"))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").filter(|s| !s.is_empty()).map(|h| {
            PathBuf::from(h)
                .join("Library")
                .join("Application Support")
                .join("MathRix")
                .join("state.json")
        })
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|s| !s.is_empty()) {
            return Some(PathBuf::from(xdg).join("mathrix").join("state.json"));
        }
        std::env::var_os("HOME").filter(|s| !s.is_empty()).map(|h| {
            PathBuf::from(h)
                .join(".local")
                .join("share")
                .join("mathrix")
                .join("state.json")
        })
    }
}

/// Loads [`AppPrefs`] from `path`, silently returning [`AppPrefs::default()`] if the file is
/// missing, oversized, unreadable, or contains invalid JSON.
pub(crate) fn load_prefs_from(path: &Path) -> AppPrefs {
    let Ok(file) = File::open(path) else {
        return AppPrefs::default();
    };
    let Ok(meta) = file.metadata() else {
        return AppPrefs::default();
    };
    if !meta.is_file() || meta.len() > MAX_PREFS_BYTES as u64 {
        return AppPrefs::default();
    }
    let mut raw = String::new();
    if file
        .take((MAX_PREFS_BYTES as u64).saturating_add(1))
        .read_to_string(&mut raw)
        .is_err()
        || raw.len() > MAX_PREFS_BYTES
    {
        return AppPrefs::default();
    }
    serde_json::from_str::<AppPrefs>(&raw).unwrap_or_default()
}

/// Loads [`AppPrefs`] from the OS-default state path (falling back to defaults on error).
pub(crate) fn load_default_prefs() -> AppPrefs {
    default_state_path().map_or_else(AppPrefs::default, |p| load_prefs_from(&p))
}

/// Atomically writes [`AppPrefs`] to `path` via a unique sibling temp file + `sync_all` + rename.
pub(crate) fn save_prefs_atomic(path: &Path, prefs: &AppPrefs) -> io::Result<()> {
    let json = serde_json::to_string_pretty(prefs)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let pid = std::process::id();
    let seq = PREF_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".state.{pid}.{seq}.tmp"));

    let mut tmp = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)?;
    let write_res = (|| -> io::Result<()> {
        tmp.write_all(json.as_bytes())?;
        tmp.write_all(b"\n")?;
        tmp.sync_all()?;
        Ok(())
    })();
    drop(tmp);

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        // Windows: `fs::rename` replaces existing files cleanly on Rust 1.86+, fall back cleanly if locked.
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

/// Best-effort save to the OS-default state file (silently ignores I/O failures).
pub(crate) fn save_default_prefs(prefs: &AppPrefs) {
    if let Some(path) = default_state_path() {
        let _ = save_prefs_atomic(&path, prefs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_state_path(tag: &str) -> PathBuf {
        let seq = PREF_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!(
                "mathrix_prefs_test_{}_{tag}_{seq}",
                std::process::id()
            ))
            .join("state.json")
    }

    #[test]
    fn atomic_save_and_load_round_trip_and_recent_cap() {
        let path = temp_state_path("roundtrip");
        let mut prefs = AppPrefs {
            theme_family: PrefThemeFamily::Prizma,
            theme_dark: true,
            lang: LangDto::Tr,
            angle: AngleDto::Rad,
            domain: DomainDto::Complex,
            decimal_mark: PrefDecimalMark::Comma,
            active_page: PrefPage::Graphing,
            ..AppPrefs::default()
        };
        for i in 0..14 {
            prefs.record_recent_worksheet(Path::new(&format!("C:/tmp/book_{i}.mathrix")));
        }
        prefs.record_recent_worksheet(Path::new("C:/tmp/book_5.mathrix"));
        assert_eq!(prefs.recent_worksheets.len(), MAX_RECENT_WORKSHEETS);
        assert_eq!(prefs.recent_worksheets[0], "C:/tmp/book_5.mathrix");

        save_prefs_atomic(&path, &prefs).expect("atomic save must succeed");
        let loaded = load_prefs_from(&path);
        assert_eq!(loaded, prefs);

        // No stray `.tmp` files left in directory.
        let parent = path.parent().unwrap();
        let leftover_tmp = fs::read_dir(parent)
            .unwrap()
            .filter_map(Result::ok)
            .any(|e| e.file_name().to_string_lossy().ends_with(".tmp"));
        assert!(!leftover_tmp, "leftover .tmp file after atomic save");

        let _ = fs::remove_dir_all(parent);
    }

    #[test]
    fn missing_or_corrupt_state_file_silently_falls_back_to_defaults() {
        let missing = temp_state_path("missing");
        assert_eq!(load_prefs_from(&missing), AppPrefs::default());

        let corrupt = temp_state_path("corrupt");
        let parent = corrupt.parent().unwrap();
        fs::create_dir_all(parent).unwrap();
        fs::write(&corrupt, "{ this is not valid json !!!").unwrap();
        assert_eq!(load_prefs_from(&corrupt), AppPrefs::default());

        let _ = fs::remove_dir_all(parent);
    }
}
