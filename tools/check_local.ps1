# MathRix Local Verification Script (Windows PowerShell 5.1 compatible)
# Runs formatting, Clippy, tests, and the two-layer cargo-deny license firewall.
# There is intentionally NO GitHub Actions / cloud CI in this repository (ADR-0012).

param(
    [switch]$SkipAdvisories
)

$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $RepoRoot

function Invoke-Step {
    param(
        [string]$Label,
        [scriptblock]$Action
    )
    Write-Host ""
    Write-Host "==> $Label" -ForegroundColor Cyan
    & $Action
    if ($LASTEXITCODE -ne 0) {
        Write-Host "FAILED: $Label (exit code $LASTEXITCODE)" -ForegroundColor Red
        exit $LASTEXITCODE
    }
}

# Reusable infrastructure crates that MUST stay strictly MIT OR Apache-2.0 (ADR-0002).
$MitCrates = @(
    "mathrix-num",
    "mathrix-ir",
    "mathrix-syntax",
    "mathrix-proto",
    "mathrix-mathlayout",
    "mathrix-theme",
    "mathrix-export",
    "mathrix-eval-vm",
    "mathrix-linalg",
    "mathrix-ode",
    "mathrix-units",
    "mathrix-plot",
    "mathrix-gpu",
    "mathrix-geom",
    "mathrix-lean"
)

$ExistingCrateDirs = @()
if (Test-Path (Join-Path $RepoRoot "crates")) {
    $ExistingCrateDirs = Get-ChildItem -Path (Join-Path $RepoRoot "crates") -Directory | ForEach-Object { $_.Name }
}

if ($ExistingCrateDirs.Count -eq 0) {
    Write-Host "No crates present under crates/ yet (Phase A foundation). Skipping cargo checks." -ForegroundColor Yellow
    exit 0
}

Invoke-Step "Formatting check (cargo fmt)" {
    cargo fmt --all -- --check
}

Invoke-Step "Clippy lint check (all targets, warnings denied)" {
    cargo clippy --workspace --all-targets -- -D warnings
}

Invoke-Step "Workspace test suite (cargo test)" {
    cargo test --workspace
}

if (-not (Get-Command "cargo-deny" -ErrorAction SilentlyContinue)) {
    Write-Host "ERROR: cargo-deny is not installed. Run: cargo install --locked cargo-deny" -ForegroundColor Red
    exit 1
}

$RootDenyChecks = @("licenses", "bans", "sources")
if (-not $SkipAdvisories) {
    $RootDenyChecks = @("advisories") + $RootDenyChecks
}

Invoke-Step "Root workspace license & dependency policy (deny.toml)" {
    cargo deny check @RootDenyChecks
}

foreach ($CrateName in $MitCrates) {
    $ManifestPath = Join-Path $RepoRoot "crates\$CrateName\Cargo.toml"
    if (Test-Path $ManifestPath) {
        Invoke-Step "Strict permissive license wall: $CrateName (tools/deny-mit.toml)" {
            cargo deny --config (Join-Path $RepoRoot "tools\deny-mit.toml") --manifest-path $ManifestPath check licenses bans sources
        }
    }
}

Write-Host ""
Write-Host "ALL LOCAL CHECKS PASSED." -ForegroundColor Green
