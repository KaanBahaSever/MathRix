# `mathrix-flint-bridge` — Optional Dynamic FLINT 3 / Arb / `qqbar` C-ABI Bridge

This directory builds an **optional** runtime shared library (`mathrix_flint_bridge.dll` / `libmathrix_flint_bridge.so` / `libmathrix_flint_bridge.dylib`) loaded dynamically at runtime by `crates/mathrix-eval` via `libloading` (`ADR-0001`, `ADR-0002`).

## Why Dynamic Loading (Zero Build Breakage)?
- Pure-Rust `cargo build` and `.\tools\check_local.ps1` **never** require FLINT, GMP, MPFR, CMake, or MSYS2.
- If `mathrix_flint_bridge.{dll,so,dylib}` is absent at runtime, `mathrix-eval::FlintBackend::probe()` returns a clean `BackendUnavailable` status and MathRix seamlessly executes on its built-in pure-Rust `dashu` + `Ball` engine.
- Because `libflint` (LGPL-3.0-or-later) is loaded dynamically only by the GPL-3.0-or-later worker side, all 13 MIT/Apache reusable crates remain 100% copyleft-free.

## Local Windows Setup (Prebuilt `conda-forge` `win-64`, No MSYS2 Required)
```powershell
# 1. Fetch prebuilt conda-forge win-64 libflint locally into target/flint-win64
.\tools\fetch_flint.ps1

# 2. Build the C11 shared bridge with local MSVC + CMake
cmake -S bridges/mathrix-flint-bridge -B target/flint-bridge-build -DFLINT_PREFIX="$PWD/target/flint-win64/Library"
cmake --build target/flint-bridge-build --config Release

# 3. Point MathRix to the bridge DLL and verify
$env:MATHRIX_FLINT_BRIDGE = "$PWD\target\flint-bridge-build\Release\mathrix_flint_bridge.dll"
cargo run -p mathrix-cli -- flint-status
```

## Exported C11 ABI (`MATHRIX_FLINT_BRIDGE_ABI_VERSION = 1`)
- `mathrix_flint_abi_version()`
- `mathrix_flint_version_string(buf, cap)`
- `mathrix_flint_arb_pi(prec_bits, out_mid, mid_cap, out_rad, rad_cap)`
- `mathrix_flint_arb_sin/cos/exp(x_dec, prec_bits, out_mid, mid_cap, out_rad, rad_cap)`
- `mathrix_flint_qqbar_minpoly(expr_utf8, out_poly, cap)`
- `mathrix_flint_fmpz_mpoly_factor(poly_utf8, vars_csv, out_factors, cap)`
