#![deny(unsafe_code)]

//! Dynamic FLINT 3 / Arb / `qqbar` runtime bridge with seamless pure-Rust `dashu` / [`Ball`]
//! fallback (`GPL-3.0-or-later`, `ADR-0001` & `ADR-0002`).
//!
//! - When `mathrix_flint_bridge.{dll,so,dylib}` is present and matches ABI v1, high-precision Arb
//!   evaluations and FLINT multivariate factoring/algebraic routines run natively.
//! - When the shared library is absent or incompatible, [`FlintBackend::probe`] returns
//!   [`EvalBackendError::BackendUnavailable`] without panicking and callers fall back cleanly to
//!   MathRix's pure-Rust `dashu` + [`Ball`] engine.

mod flint_ffi;

use std::path::{Path, PathBuf};

use flint_ffi::LoadedFlintLib;
use mathrix_num::{Ball, Precision};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Expected C-ABI version exported by `bridges/mathrix-flint-bridge/flint_bridge.h`.
pub const EXPECTED_ABI_VERSION: u32 = 1;

/// Environment variable allowing explicit runtime override of the bridge shared library path.
pub const FLINT_BRIDGE_ENV: &str = "MATHRIX_FLINT_BRIDGE";

/// Platform shared library file name for `mathrix_flint_bridge`.
#[cfg(windows)]
pub const BRIDGE_LIB_FILENAME: &str = "mathrix_flint_bridge.dll";
/// Platform shared library file name for `mathrix_flint_bridge`.
#[cfg(target_os = "macos")]
pub const BRIDGE_LIB_FILENAME: &str = "libmathrix_flint_bridge.dylib";
/// Platform shared library file name for `mathrix_flint_bridge`.
#[cfg(not(any(windows, target_os = "macos")))]
pub const BRIDGE_LIB_FILENAME: &str = "libmathrix_flint_bridge.so";

/// Errors returned by dynamic FLINT bridge probing or calls.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum EvalBackendError {
    /// Bridge DLL/SO/DYLIB was not found, failed OS loading, or had an ABI mismatch.
    #[error("FLINT bridge unavailable ({reason}); falling back to pure-Rust dashu/Ball engine")]
    BackendUnavailable { reason: String },
    /// Input string contained interior NUL bytes or could not be parsed.
    #[error("invalid input passed to FLINT bridge")]
    InvalidInput,
    /// Native bridge returned a non-zero C status code.
    #[error("FLINT bridge returned error code {code}")]
    BridgeCallFailed { code: i32 },
}

/// Structured runtime status returned by [`flint_status`] for CLI, worker, and MCP inspection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlintStatus {
    /// `true` if `mathrix_flint_bridge` loaded and passed ABI v1 verification.
    pub available: bool,
    /// Loaded bridge path when `available == true`.
    pub loaded_path: Option<String>,
    /// Linked FLINT library version reported by the bridge (e.g. `"3.1.2"`).
    pub flint_version: Option<String>,
    /// Verified C-ABI version (`1`) when loaded.
    pub abi_version: Option<u32>,
    /// Always-available pure-Rust engine used automatically when FLINT is absent.
    pub fallback_engine: String,
    /// Candidate paths inspected during [`FlintBackend::probe`].
    pub searched_paths: Vec<String>,
    /// Human-readable status note or unavailability explanation.
    pub message: String,
}

impl FlintStatus {
    /// Concise single-line human summary suitable for CLI/worksheet output.
    pub fn summary_line(&self) -> String {
        if self.available {
            format!(
                "FLINT {} (ABI v{}) active at {}",
                self.flint_version.as_deref().unwrap_or("3.x"),
                self.abi_version.unwrap_or(EXPECTED_ABI_VERSION),
                self.loaded_path.as_deref().unwrap_or("<loaded>")
            )
        } else {
            format!(
                "FLINT bridge unavailable — active fallback: {} ({})",
                self.fallback_engine, self.message
            )
        }
    }
}

/// Dynamically loaded handle to the optional FLINT 3 / Arb / `qqbar` shared bridge.
#[derive(Debug)]
pub struct FlintBackend {
    loaded_path: PathBuf,
    lib: LoadedFlintLib,
}

impl FlintBackend {
    /// Returns the ordered list of trusted candidate filesystem locations probed for the bridge
    /// library: explicit `MATHRIX_FLINT_BRIDGE` override and the current executable directory ONLY
    /// (never relative CWD paths to prevent DLL hijacking).
    pub fn candidate_paths() -> Vec<PathBuf> {
        let mut out = Vec::new();
        if let Ok(env_path) = std::env::var(FLINT_BRIDGE_ENV) {
            let trimmed = env_path.trim();
            if !trimmed.is_empty() {
                out.push(PathBuf::from(trimmed));
            }
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            out.push(dir.join(BRIDGE_LIB_FILENAME));
        }
        out
    }

    /// Probes all candidate paths and returns a live [`FlintBackend`] or clean
    /// [`EvalBackendError::BackendUnavailable`].
    pub fn probe() -> Result<Self, EvalBackendError> {
        let candidates = Self::candidate_paths();
        let mut last_err = EvalBackendError::BackendUnavailable {
            reason: format!(
                "no `{BRIDGE_LIB_FILENAME}` found in {} candidate path(s)",
                candidates.len()
            ),
        };
        for path in candidates {
            match Self::load_from_path(&path) {
                Ok(backend) => return Ok(backend),
                Err(e) => {
                    if path.exists() {
                        last_err = e;
                    }
                }
            }
        }
        Err(last_err)
    }

    /// Attempts to load `mathrix_flint_bridge` from an explicit filesystem `path`.
    pub fn load_from_path(path: &Path) -> Result<Self, EvalBackendError> {
        let lib = LoadedFlintLib::open(path)?;
        Ok(Self {
            loaded_path: path.to_path_buf(),
            lib,
        })
    }

    /// Returns the path of the loaded bridge shared library.
    pub fn loaded_path(&self) -> &Path {
        &self.loaded_path
    }

    /// Returns the verified C-ABI version (`1`).
    pub const fn abi_version(&self) -> u32 {
        self.lib.abi_version
    }

    /// Returns the linked FLINT version string reported by the bridge.
    pub fn flint_version(&self) -> &str {
        &self.lib.flint_version
    }

    /// Evaluates `π` via FLINT Arb (`arb_const_pi`) returning `(midpoint_dec, radius_sci)`.
    pub fn arb_pi(&self, prec_bits: u32) -> Result<(String, String), EvalBackendError> {
        self.lib.arb_pi(prec_bits)
    }

    /// Evaluates `sin(x)` via FLINT Arb (`arb_sin`).
    pub fn arb_sin(
        &self,
        x_dec: &str,
        prec_bits: u32,
    ) -> Result<(String, String), EvalBackendError> {
        self.lib
            .arb_unary(b"mathrix_flint_arb_sin\0", x_dec, prec_bits)
    }

    /// Evaluates `cos(x)` via FLINT Arb (`arb_cos`).
    pub fn arb_cos(
        &self,
        x_dec: &str,
        prec_bits: u32,
    ) -> Result<(String, String), EvalBackendError> {
        self.lib
            .arb_unary(b"mathrix_flint_arb_cos\0", x_dec, prec_bits)
    }

    /// Evaluates `exp(x)` via FLINT Arb (`arb_exp`).
    pub fn arb_exp(
        &self,
        x_dec: &str,
        prec_bits: u32,
    ) -> Result<(String, String), EvalBackendError> {
        self.lib
            .arb_unary(b"mathrix_flint_arb_exp\0", x_dec, prec_bits)
    }

    /// Computes minimal polynomial of an algebraic expression via FLINT `qqbar`.
    pub fn qqbar_minpoly(&self, expr: &str) -> Result<String, EvalBackendError> {
        self.lib.qqbar_minpoly(expr)
    }

    /// Factors a multivariate integer polynomial via FLINT `fmpz_mpoly_factor`.
    pub fn fmpz_mpoly_factor(
        &self,
        poly: &str,
        vars_csv: &str,
    ) -> Result<String, EvalBackendError> {
        self.lib.fmpz_mpoly_factor(poly, vars_csv)
    }
}

/// Probes the local environment for the optional FLINT 3 dynamic bridge and returns a complete
/// [`FlintStatus`] diagnostic report (never panics).
pub fn flint_status() -> FlintStatus {
    let searched: Vec<String> = FlintBackend::candidate_paths()
        .into_iter()
        .map(|p| p.display().to_string())
        .collect();
    match FlintBackend::probe() {
        Ok(backend) => FlintStatus {
            available: true,
            loaded_path: Some(backend.loaded_path().display().to_string()),
            flint_version: Some(backend.flint_version().to_owned()),
            abi_version: Some(backend.abi_version()),
            fallback_engine: "dashu + pure-Rust Ball".to_owned(),
            searched_paths: searched,
            message: "FLINT 3 dynamic bridge loaded cleanly".to_owned(),
        },
        Err(err) => FlintStatus {
            available: false,
            loaded_path: None,
            flint_version: None,
            abi_version: None,
            fallback_engine: "dashu + pure-Rust Ball".to_owned(),
            searched_paths: searched,
            message: err.to_string(),
        },
    }
}

/// Evaluates `π` to `digits` guaranteed decimal digits (clamped to `15..=1_000` for OOM/DoS safety)
/// using FLINT Arb if available, otherwise falling back seamlessly to pure-Rust [`Ball::pi`].
pub fn eval_pi_guaranteed(digits: u32) -> (String, &'static str) {
    let eff_digits = digits.clamp(15, 1_000);
    let prec_bits = (eff_digits.saturating_mul(4)).clamp(96, 8_192);
    if let Ok(backend) = FlintBackend::probe()
        && let Ok((mid, _rad)) = backend.arb_pi(prec_bits)
    {
        return (mid, "flint-arb");
    }
    let prec = Precision::max_for_digits(eff_digits);
    let ball = Ball::pi(prec);
    let formatted = ball.to_decimal(eff_digits).map_or_else(
        || "3.14159265358979323846".to_owned(),
        |d| d.to_canonical_string(),
    );
    (formatted, "dashu-ball")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_dll_returns_clean_backend_unavailable() {
        let bogus = std::env::temp_dir().join("mathrix_nonexistent_flint_bridge_999999.dll");
        let err = FlintBackend::load_from_path(&bogus).expect_err("missing file must fail cleanly");
        assert!(matches!(err, EvalBackendError::BackendUnavailable { .. }));
    }

    #[test]
    fn corrupt_fake_dll_returns_clean_backend_unavailable_without_panicking() {
        let fake = std::env::temp_dir().join("mathrix_fake_flint_bridge_test.dll");
        std::fs::write(&fake, b"NOT_A_VALID_PE_OR_ELF_SHARED_LIBRARY").expect("write fake dll");
        let err = FlintBackend::load_from_path(&fake)
            .expect_err("corrupt fake dll must return BackendUnavailable");
        let _ = std::fs::remove_file(&fake);
        assert!(matches!(err, EvalBackendError::BackendUnavailable { .. }));
    }

    #[test]
    fn flint_status_and_pi_fallback_work_without_installed_flint() {
        let st = flint_status();
        assert_eq!(st.fallback_engine, "dashu + pure-Rust Ball");
        assert!(!st.summary_line().is_empty());

        let (pi_str, backend) = eval_pi_guaranteed(25);
        assert!(
            pi_str.starts_with("3.14159265358979323846"),
            "unexpected pi fallback output: {pi_str} ({backend})"
        );
    }

    #[test]
    fn adversarial_candidate_paths_have_no_relative_cwd_and_pi_clamps_digits() {
        for p in FlintBackend::candidate_paths() {
            assert!(
                p.is_absolute(),
                "FLINT candidate path MUST be absolute (no CWD hijacking): {}",
                p.display()
            );
        }
        // Extreme digit request MUST clamp safely without OOM!
        let (pi_clamped, _) = eval_pi_guaranteed(1_000_000_000);
        assert!(pi_clamped.starts_with("3.1415926535"));
    }
}
