<#
.SYNOPSIS
  Native build pipeline: environment check -> install -> build -> test -> package.

.DESCRIPTION
  Runs each stage in order and stops at the first failure with a clear
  "[stage] OK/FAIL" banner, so a broken pipeline points straight at the
  stage (and underlying command output) responsible.

.PARAMETER SkipBuild
  Skip the final `tauri build` stage (useful while iterating, since it's by
  far the slowest stage).
#>

param(
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

$stages = New-Object System.Collections.ArrayList

function Run-Stage {
    param(
        [string]$Name,
        [scriptblock]$Action
    )

    Write-Host ""
    Write-Host "==> [$Name] starting..." -ForegroundColor Cyan
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    try {
        & $Action
        if ($LASTEXITCODE -ne 0 -and $null -ne $LASTEXITCODE) {
            throw "exited with code $LASTEXITCODE"
        }
        $sw.Stop()
        Write-Host "==> [$Name] OK ($([math]::Round($sw.Elapsed.TotalSeconds, 1))s)" -ForegroundColor Green
        [void]$stages.Add(@{ Name = $Name; Status = "OK"; Seconds = $sw.Elapsed.TotalSeconds })
    } catch {
        $sw.Stop()
        Write-Host "==> [$Name] FAILED: $($_.Exception.Message)" -ForegroundColor Red
        [void]$stages.Add(@{ Name = $Name; Status = "FAIL"; Seconds = $sw.Elapsed.TotalSeconds })
        Write-Summary
        exit 1
    }
}

function Write-Summary {
    Write-Host ""
    Write-Host "== Pipeline summary ==" -ForegroundColor Cyan
    foreach ($s in $stages) {
        $color = if ($s.Status -eq "OK") { "Green" } else { "Red" }
        Write-Host ("  [{0}] {1} ({2}s)" -f $s.Status, $s.Name, [math]::Round($s.Seconds, 1)) -ForegroundColor $color
    }
}

Run-Stage "doctor" { & "$PSScriptRoot\doctor.ps1"; $global:LASTEXITCODE = $LASTEXITCODE }
Run-Stage "npm ci" { npm ci }
Run-Stage "frontend build (tsc + vite)" { npm run build }
Run-Stage "cargo check" { Push-Location src-tauri; try { cargo check } finally { Pop-Location } }
Run-Stage "cargo test" { Push-Location src-tauri; try { cargo test } finally { Pop-Location } }
Run-Stage "frontend test (vitest)" { npm run test }

if (-not $SkipBuild) {
    Run-Stage "tauri build" { npm run tauri build }
} else {
    Write-Host ""
    Write-Host "==> [tauri build] skipped (-SkipBuild)" -ForegroundColor DarkYellow
}

Write-Summary
Write-Host ""
Write-Host "Pipeline completed successfully." -ForegroundColor Green
exit 0
