//! Isolated dynamic FFI loader (`libloading`) for the optional `mathrix_flint_bridge` shared
//! library (`bridges/mathrix-flint-bridge`).
//!
//! Every `unsafe` block in `mathrix-eval` is strictly quarantined inside this single file and
//! carries an explicit `// SAFETY:` invariant proof.

#![allow(unsafe_code)]

use std::ffi::{CStr, CString, c_char};
use std::path::Path;

use libloading::Library;

use crate::{EXPECTED_ABI_VERSION, EvalBackendError};

type AbiVersionFn = unsafe extern "C" fn() -> u32;
type VersionStrFn = unsafe extern "C" fn(*mut c_char, usize) -> i32;
type ArbPiFn = unsafe extern "C" fn(u32, *mut c_char, usize, *mut c_char, usize) -> i32;
type ArbUnaryFn =
    unsafe extern "C" fn(*const c_char, u32, *mut c_char, usize, *mut c_char, usize) -> i32;
type QqbarMinpolyFn = unsafe extern "C" fn(*const c_char, *mut c_char, usize) -> i32;
type MpolyFactorFn = unsafe extern "C" fn(*const c_char, *const c_char, *mut c_char, usize) -> i32;

/// Live handle to a dynamically loaded `mathrix_flint_bridge` shared library.
pub(crate) struct LoadedFlintLib {
    lib: Library,
    pub(crate) abi_version: u32,
    pub(crate) flint_version: String,
}

impl std::fmt::Debug for LoadedFlintLib {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoadedFlintLib")
            .field("abi_version", &self.abi_version)
            .field("flint_version", &self.flint_version)
            .finish_non_exhaustive()
    }
}

impl LoadedFlintLib {
    /// Attempts to open `path`, verify `mathrix_flint_abi_version() == EXPECTED_ABI_VERSION`,
    /// and read the linked FLINT version string.
    pub(crate) fn open(path: &Path) -> Result<Self, EvalBackendError> {
        if !path.is_file() {
            return Err(EvalBackendError::BackendUnavailable {
                reason: format!("bridge library not found at `{}`", path.display()),
            });
        }

        // SAFETY: `Library::new` loads an OS dynamic library by path. The caller verified
        // `path.is_file()` and `mathrix-eval` only loads user-specified or colocated
        // `mathrix_flint_bridge` binaries built against `flint_bridge.h`.
        let lib =
            unsafe { Library::new(path) }.map_err(|e| EvalBackendError::BackendUnavailable {
                reason: format!("failed to load `{}`: {e}", path.display()),
            })?;

        // SAFETY: `mathrix_flint_abi_version` has C signature `uint32_t (void)` per
        // `flint_bridge.h`. Symbol lookup fails cleanly with `BackendUnavailable` if missing.
        let abi_version = unsafe {
            let sym: libloading::Symbol<'_, AbiVersionFn> = lib
                .get(b"mathrix_flint_abi_version\0")
                .map_err(|e| EvalBackendError::BackendUnavailable {
                    reason: format!("missing symbol `mathrix_flint_abi_version`: {e}"),
                })?;
            sym()
        };

        if abi_version != EXPECTED_ABI_VERSION {
            return Err(EvalBackendError::BackendUnavailable {
                reason: format!(
                    "ABI mismatch in `{}`: expected v{EXPECTED_ABI_VERSION}, got v{abi_version}",
                    path.display()
                ),
            });
        }

        let mut ver_buf = [0u8; 128];
        // SAFETY: `mathrix_flint_version_string` writes a NUL-terminated UTF-8 string into
        // `ver_buf` respecting `ver_buf.len()` bytes.
        let rc = unsafe {
            let sym: libloading::Symbol<'_, VersionStrFn> = lib
                .get(b"mathrix_flint_version_string\0")
                .map_err(|e| EvalBackendError::BackendUnavailable {
                    reason: format!("missing symbol `mathrix_flint_version_string`: {e}"),
                })?;
            sym(ver_buf.as_mut_ptr().cast::<c_char>(), ver_buf.len())
        };
        let flint_version = if rc == 0 {
            c_buf_to_string(&ver_buf)
        } else {
            "unknown".to_owned()
        };

        Ok(Self {
            lib,
            abi_version,
            flint_version,
        })
    }

    pub(crate) fn arb_pi(&self, prec_bits: u32) -> Result<(String, String), EvalBackendError> {
        let prec_bits = prec_bits.clamp(64, 65_536);
        let mut mid = vec![0u8; (prec_bits as usize / 2).max(256)];
        let mut rad = vec![0u8; 128];
        // SAFETY: `mathrix_flint_arb_pi` writes bounded NUL-terminated ASCII midpoint/radius
        // strings into caller-owned mutable buffers `mid` and `rad`.
        let rc = unsafe {
            let sym: libloading::Symbol<'_, ArbPiFn> = self
                .lib
                .get(b"mathrix_flint_arb_pi\0")
                .map_err(|e| EvalBackendError::BackendUnavailable {
                    reason: format!("missing symbol `mathrix_flint_arb_pi`: {e}"),
                })?;
            sym(
                prec_bits,
                mid.as_mut_ptr().cast::<c_char>(),
                mid.len(),
                rad.as_mut_ptr().cast::<c_char>(),
                rad.len(),
            )
        };
        if rc != 0 {
            return Err(EvalBackendError::BridgeCallFailed { code: rc });
        }
        Ok((c_buf_to_string(&mid), c_buf_to_string(&rad)))
    }

    pub(crate) fn arb_unary(
        &self,
        symbol: &[u8],
        x_dec: &str,
        prec_bits: u32,
    ) -> Result<(String, String), EvalBackendError> {
        let prec_bits = prec_bits.clamp(64, 65_536);
        let c_x = CString::new(x_dec).map_err(|_| EvalBackendError::InvalidInput)?;
        let mut mid = vec![0u8; (prec_bits as usize / 2).max(256)];
        let mut rad = vec![0u8; 128];
        // SAFETY: `c_x` is a valid NUL-terminated C string; `mid` and `rad` are valid writable
        // buffers with exact lengths passed to the C ABI function.
        let rc = unsafe {
            let sym: libloading::Symbol<'_, ArbUnaryFn> =
                self.lib
                    .get(symbol)
                    .map_err(|e| EvalBackendError::BackendUnavailable {
                        reason: format!("missing bridge symbol: {e}"),
                    })?;
            sym(
                c_x.as_ptr(),
                prec_bits,
                mid.as_mut_ptr().cast::<c_char>(),
                mid.len(),
                rad.as_mut_ptr().cast::<c_char>(),
                rad.len(),
            )
        };
        if rc != 0 {
            return Err(EvalBackendError::BridgeCallFailed { code: rc });
        }
        Ok((c_buf_to_string(&mid), c_buf_to_string(&rad)))
    }

    pub(crate) fn qqbar_minpoly(&self, expr: &str) -> Result<String, EvalBackendError> {
        let c_expr = CString::new(expr).map_err(|_| EvalBackendError::InvalidInput)?;
        let mut out = vec![0u8; 4096];
        // SAFETY: `c_expr` is NUL-terminated and `out` is a writable buffer of `out.len()` bytes.
        let rc = unsafe {
            let sym: libloading::Symbol<'_, QqbarMinpolyFn> = self
                .lib
                .get(b"mathrix_flint_qqbar_minpoly\0")
                .map_err(|e| EvalBackendError::BackendUnavailable {
                    reason: format!("missing symbol `mathrix_flint_qqbar_minpoly`: {e}"),
                })?;
            sym(
                c_expr.as_ptr(),
                out.as_mut_ptr().cast::<c_char>(),
                out.len(),
            )
        };
        if rc != 0 {
            return Err(EvalBackendError::BridgeCallFailed { code: rc });
        }
        Ok(c_buf_to_string(&out))
    }

    pub(crate) fn fmpz_mpoly_factor(
        &self,
        poly: &str,
        vars_csv: &str,
    ) -> Result<String, EvalBackendError> {
        let c_poly = CString::new(poly).map_err(|_| EvalBackendError::InvalidInput)?;
        let c_vars = CString::new(vars_csv).map_err(|_| EvalBackendError::InvalidInput)?;
        let mut out = vec![0u8; 8192];
        // SAFETY: `c_poly` and `c_vars` are valid NUL-terminated C strings; `out` is a writable
        // buffer of length `out.len()`.
        let rc = unsafe {
            let sym: libloading::Symbol<'_, MpolyFactorFn> = self
                .lib
                .get(b"mathrix_flint_fmpz_mpoly_factor\0")
                .map_err(|e| EvalBackendError::BackendUnavailable {
                    reason: format!("missing symbol `mathrix_flint_fmpz_mpoly_factor`: {e}"),
                })?;
            sym(
                c_poly.as_ptr(),
                c_vars.as_ptr(),
                out.as_mut_ptr().cast::<c_char>(),
                out.len(),
            )
        };
        if rc != 0 {
            return Err(EvalBackendError::BridgeCallFailed { code: rc });
        }
        Ok(c_buf_to_string(&out))
    }
}

fn c_buf_to_string(buf: &[u8]) -> String {
    let nul_pos = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    CStr::from_bytes_with_nul(&buf[..=nul_pos.min(buf.len().saturating_sub(1))]).map_or_else(
        |_| String::from_utf8_lossy(&buf[..nul_pos]).into_owned(),
        |c| c.to_string_lossy().into_owned(),
    )
}
