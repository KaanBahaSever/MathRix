# MathRix Local FLINT 3 Fetch Helper (Windows PowerShell 5.1)
# Downloads prebuilt conda-forge win-64 `libflint` (FLINT 3 + Arb + qqbar) locally
# into `target/flint-win64` without MSYS2 or source compilation.
# Never run in cloud CI (local-only, ADR-0012).

param(
    [string]$DestDir = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($DestDir)) {
    $DestDir = Join-Path $RepoRoot "target\flint-win64"
}

Write-Host "==> MathRix local FLINT 3 (conda-forge win-64) fetcher" -ForegroundColor Cyan
Write-Host "    Target directory: $DestDir"

if (Get-Command "pixi" -ErrorAction SilentlyContinue) {
    Write-Host "==> Found pixi; provisioning local conda-forge libflint..." -ForegroundColor Green
    New-Item -ItemType Directory -Force -Path $DestDir | Out-Null
    Push-Location $DestDir
    try {
        if (-not (Test-Path (Join-Path $DestDir "pixi.toml"))) {
            pixi init --platform win-64
        }
        pixi add libflint
    } finally {
        Pop-Location
    }
    Write-Host "Done. Set `$env:FLINT_PREFIX = `"$DestDir\.pixi\envs\default\Library`"" -ForegroundColor Green
    exit 0
}

if (Get-Command "micromamba" -ErrorAction SilentlyContinue) {
    Write-Host "==> Found micromamba; creating isolated env with conda-forge::libflint..." -ForegroundColor Green
    micromamba create -y -p $DestDir -c conda-forge libflint
    Write-Host "Done. Set `$env:FLINT_PREFIX = `"$DestDir\Library`"" -ForegroundColor Green
    exit 0
}

if (Get-Command "conda" -ErrorAction SilentlyContinue) {
    Write-Host "==> Found conda; creating isolated env with conda-forge::libflint..." -ForegroundColor Green
    conda create -y -p $DestDir -c conda-forge libflint
    Write-Host "Done. Set `$env:FLINT_PREFIX = `"$DestDir\Library`"" -ForegroundColor Green
    exit 0
}

Write-Host ""
Write-Host "Neither pixi, micromamba, nor conda was found on PATH." -ForegroundColor Yellow
Write-Host "MathRix works 100% without FLINT via its built-in pure-Rust dashu + Ball engine."
Write-Host "To enable the optional FLINT 3 acceleration bridge later on Windows:"
Write-Host "  1. Install pixi:  winget install prefix-dev.pixi"
Write-Host "  2. Re-run:        .\tools\fetch_flint.ps1"
Write-Host "  3. Build bridge:  cmake -S bridges/mathrix-flint-bridge -B target/flint-bridge-build"
exit 0
