#!/usr/bin/env bash
# MathRix Local Verification Script (macOS / Linux)
# Runs formatting, Clippy, tests, and the two-layer cargo-deny license firewall.
# There is intentionally NO GitHub Actions / cloud CI in this repository (ADR-0012).

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

SKIP_ADVISORIES=0
if [[ "${1:-}" == "--skip-advisories" ]]; then
    SKIP_ADVISORIES=1
fi

MIT_CRATES=(
    "mathrix-num"
    "mathrix-ir"
    "mathrix-syntax"
    "mathrix-proto"
    "mathrix-mathlayout"
    "mathrix-theme"
    "mathrix-export"
    "mathrix-eval-vm"
    "mathrix-linalg"
    "mathrix-ode"
    "mathrix-units"
    "mathrix-plot"
    "mathrix-gpu"
    "mathrix-geom"
    "mathrix-lean"
)

if [[ ! -d "$REPO_ROOT/crates" ]] || [[ -z "$(ls -A "$REPO_ROOT/crates" 2>/dev/null || true)" ]]; then
    echo "No crates present under crates/ yet (Phase A foundation). Skipping cargo checks."
    exit 0
fi

echo "==> Formatting check (cargo fmt)"
cargo fmt --all -- --check

echo "==> Clippy lint check (all targets, warnings denied)"
cargo clippy --workspace --all-targets -- -D warnings

echo "==> Workspace test suite (cargo test)"
cargo test --workspace

if ! command -v cargo-deny >/dev/null 2>&1; then
    echo "ERROR: cargo-deny is not installed. Run: cargo install --locked cargo-deny" >&2
    exit 1
fi

echo "==> Root workspace license & dependency policy (deny.toml)"
if [[ "$SKIP_ADVISORIES" -eq 1 ]]; then
    cargo deny check licenses bans sources
else
    cargo deny check advisories licenses bans sources
fi

for crate in "${MIT_CRATES[@]}"; do
    manifest="$REPO_ROOT/crates/$crate/Cargo.toml"
    if [[ -f "$manifest" ]]; then
        echo "==> Strict permissive license wall: $crate (tools/deny-mit.toml)"
        cargo deny --config "$REPO_ROOT/tools/deny-mit.toml" --manifest-path "$manifest" check licenses bans sources
    fi
done

echo ""
echo "ALL LOCAL CHECKS PASSED."
