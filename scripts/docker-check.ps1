<#
.SYNOPSIS
  Runs the CI-parity pipeline stages (check/test/lint/frontend build) inside
  the Linux Docker container defined in docker/Dockerfile.

.DESCRIPTION
  Useful for isolating "is this a pipeline/code problem or a my-machine
  problem" - if a stage fails natively but passes here (or vice versa),
  that narrows the failure to host environment drift vs. actual code.
  Does not produce the Windows build artifact; see scripts/pipeline.ps1
  for the full native pipeline including `tauri build`.
#>

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

if (-not (Get-Command docker -ErrorAction SilentlyContinue)) {
    Write-Host "[FAIL] Docker not found on PATH. Install Docker Desktop to use the CI-parity container." -ForegroundColor Red
    exit 1
}

Write-Host "==> Building CI-parity image and running checks (docker compose)..." -ForegroundColor Cyan
docker compose build ci-check
if ($LASTEXITCODE -ne 0) { Write-Host "[FAIL] docker compose build" -ForegroundColor Red; exit 1 }

docker compose run --rm ci-check
$exitCode = $LASTEXITCODE

if ($exitCode -eq 0) {
    Write-Host "==> CI-parity checks passed." -ForegroundColor Green
} else {
    Write-Host "==> CI-parity checks FAILED (exit $exitCode)." -ForegroundColor Red
}
exit $exitCode
