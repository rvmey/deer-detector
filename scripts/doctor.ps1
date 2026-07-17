<#
.SYNOPSIS
  Environment "doctor" for the Tauri build pipeline.

.DESCRIPTION
  Checks that everything the native (Windows) build pipeline depends on is
  present and correctly configured, and prints an actionable fix-it message
  for anything that's missing. This is stage 0 of scripts/pipeline.ps1 so a
  broken environment is diagnosed before wasting time on a build attempt.

  Exit code 0  = everything required is OK.
  Exit code 1  = at least one required check failed.
#>

$ErrorActionPreference = "Continue"
$script:hasFailure = $false

function Write-Ok($label, $detail) {
    Write-Host "[OK]   $label" -ForegroundColor Green -NoNewline
    if ($detail) { Write-Host "  $detail" -ForegroundColor DarkGray } else { Write-Host "" }
}

function Write-Fail($label, $detail, $fix) {
    $script:hasFailure = $true
    Write-Host "[FAIL] $label" -ForegroundColor Red -NoNewline
    if ($detail) { Write-Host "  $detail" -ForegroundColor DarkGray } else { Write-Host "" }
    Write-Host "       fix: $fix" -ForegroundColor Yellow
}

function Get-CommandVersion($exe, $versionArgs) {
    $cmd = Get-Command $exe -ErrorAction SilentlyContinue
    if (-not $cmd) { return $null }
    try {
        $out = & $exe @versionArgs 2>&1 | Select-Object -First 1
        return "$out"
    } catch {
        return "(found at $($cmd.Source), but --version failed)"
    }
}

Write-Host "== Tauri pipeline environment doctor ==" -ForegroundColor Cyan
Write-Host ""

# --- Node ---
$nodeVersion = Get-CommandVersion "node" @("--version")
if ($nodeVersion) {
    Write-Ok "Node.js" $nodeVersion
} else {
    Write-Fail "Node.js" "not found on PATH" "install from https://nodejs.org/ (LTS) or 'winget install OpenJS.NodeJS.LTS'"
}

# --- npm ---
$npmVersion = Get-CommandVersion "npm" @("--version")
if ($npmVersion) {
    Write-Ok "npm" $npmVersion
} else {
    Write-Fail "npm" "not found on PATH" "reinstall Node.js (npm ships with it)"
}

# --- Rust / Cargo ---
$rustcVersion = Get-CommandVersion "rustc" @("--version")
if ($rustcVersion) {
    Write-Ok "rustc" $rustcVersion
} else {
    Write-Fail "rustc" "not found on PATH" "install via 'winget install Rustlang.Rustup' then restart your shell"
}

$cargoVersion = Get-CommandVersion "cargo" @("--version")
if ($cargoVersion) {
    Write-Ok "cargo" $cargoVersion
} else {
    Write-Fail "cargo" "not found on PATH" "install via 'winget install Rustlang.Rustup' then restart your shell"
}

# Rust MSVC target check (Tauri on Windows needs the *-pc-windows-msvc toolchain)
if (Get-Command rustup -ErrorAction SilentlyContinue) {
    $activeToolchain = (rustup show active-toolchain 2>&1 | Select-Object -First 1)
    if ($activeToolchain -match "msvc") {
        Write-Ok "Rust toolchain" "$activeToolchain"
    } else {
        Write-Fail "Rust toolchain" "active toolchain does not look like an MSVC toolchain: $activeToolchain" "run 'rustup default stable-x86_64-pc-windows-msvc'"
    }
}

# --- Tauri CLI (project-local devDependency, preferred over a global cargo install) ---
$repoRoot = Split-Path -Parent $PSScriptRoot
$tauriCliBin = Join-Path $repoRoot "node_modules\.bin\tauri.cmd"
if (Test-Path $tauriCliBin) {
    $tauriVersion = (& $tauriCliBin --version 2>&1 | Select-Object -First 1)
    Write-Ok "@tauri-apps/cli (local)" "$tauriVersion"
} else {
    Write-Fail "@tauri-apps/cli (local)" "not found in node_modules\.bin" "run 'npm install' in $repoRoot"
}

# --- MSVC Build Tools (C++ workload required by the rustc MSVC target) ---
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (Test-Path $vswhere) {
    $vsPath = & $vswhere -latest -products '*' -property installationPath -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 2>&1
    if ($vsPath) {
        Write-Ok "MSVC Build Tools (C++ workload)" "$vsPath"
    } else {
        Write-Fail "MSVC Build Tools (C++ workload)" "vswhere found no install with the VC.Tools.x86.x64 component" "run Visual Studio Installer and add the 'Desktop development with C++' workload"
    }
} else {
    Write-Fail "MSVC Build Tools" "vswhere.exe not found (Visual Studio Installer not present)" "install 'Build Tools for Visual Studio' from https://visualstudio.microsoft.com/downloads/ with the 'Desktop development with C++' workload"
}

# --- WebView2 Runtime (required to actually render the Tauri window on Windows) ---
$webview2Key = "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
$webview2 = Get-ItemProperty -Path $webview2Key -ErrorAction SilentlyContinue
if ($webview2 -and $webview2.pv) {
    Write-Ok "WebView2 Runtime" "$($webview2.pv)"
} else {
    Write-Fail "WebView2 Runtime" "not found in registry" "install from https://developer.microsoft.com/microsoft-edge/webview2/ (Evergreen Bootstrapper)"
}

# --- git (needed for the pipeline's CI parity + version metadata, not strictly for a build) ---
$gitVersion = Get-CommandVersion "git" @("--version")
if ($gitVersion) {
    Write-Ok "git" $gitVersion
} else {
    Write-Fail "git" "not found on PATH" "install from https://git-scm.com/download/win"
}

# --- Docker (only needed for the CI-parity container stage, so a soft warning, not a hard fail) ---
$dockerVersion = Get-CommandVersion "docker" @("--version")
if ($dockerVersion) {
    Write-Ok "Docker" "$dockerVersion (optional, used by pipeline:docker)"
} else {
    Write-Host "[WARN] Docker not found - 'npm run pipeline:docker' will not work, native pipeline is unaffected" -ForegroundColor DarkYellow
}

# --- FFmpeg sidecar binary (required at build/dev time by Tauri's externalBin bundling) ---
$ffmpegSidecar = Join-Path $repoRoot "src-tauri\binaries\ffmpeg-x86_64-pc-windows-msvc.exe"
if (Test-Path $ffmpegSidecar) {
    $ffmpegBytes = (Get-Item $ffmpegSidecar).Length
    if ($ffmpegBytes -lt 1MB) {
        Write-Fail "FFmpeg sidecar binary" "found at $ffmpegSidecar but it's only $ffmpegBytes bytes - looks like the placeholder, not a real build" "download ffmpeg.exe from https://www.gyan.dev/ffmpeg/builds/ and copy it to that path (see src-tauri/binaries/README.md)"
    } else {
        Write-Ok "FFmpeg sidecar binary" "$ffmpegSidecar ($([math]::Round($ffmpegBytes / 1MB, 1)) MB)"
    }
} else {
    Write-Fail "FFmpeg sidecar binary" "not found at $ffmpegSidecar" "download ffmpeg.exe from https://www.gyan.dev/ffmpeg/builds/ and copy it to that path (see src-tauri/binaries/README.md)"
}

# --- DirectML / D3D12 support (Windows 10 1903+ or Windows 11 ship it natively) ---
$osVersion = [System.Environment]::OSVersion.Version
$directMlSupported = ($osVersion.Major -gt 10) -or ($osVersion.Major -eq 10 -and $osVersion.Build -ge 18362)
if ($directMlSupported) {
    Write-Ok "DirectML/D3D12 OS support" "Windows build $($osVersion.Build)"
} else {
    Write-Host "[WARN] Windows build $($osVersion.Build) predates the general DirectML/D3D12 baseline (Windows 10 1903+/Windows 11) - the app will fall back to CPU inference" -ForegroundColor DarkYellow
}

# --- ONNX Runtime / DirectML dylibs staged next to the last debug build (ort's copy-dylibs feature handles this for `cargo build`/`tauri dev`) ---
# Note: with the `directml` feature, `ort` statically links ONNX Runtime
# itself into the exe (confirmed by inspecting a real build - no
# onnxruntime*.dll is produced at all), so DirectML.dll is the only
# redistributable dylib actually staged here. Still check for onnxruntime*.dll
# too in case a future `ort` version/config switches back to dynamic linking.
$debugDir = Join-Path $repoRoot "src-tauri\target\debug"
if (Test-Path $debugDir) {
    $stagedDll = Get-ChildItem -Path $debugDir -Filter "DirectML*.dll" -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $stagedDll) {
        $stagedDll = Get-ChildItem -Path $debugDir -Filter "onnxruntime*.dll" -ErrorAction SilentlyContinue | Select-Object -First 1
    }
    if ($stagedDll) {
        Write-Ok "ONNX Runtime/DirectML dylib staged" "$($stagedDll.FullName)"
    } else {
        Write-Host "[WARN] No DirectML*.dll or onnxruntime*.dll found in $debugDir yet - run 'cargo build' (or 'npm run tauri dev') once to let ort's copy-dylibs feature stage it" -ForegroundColor DarkYellow
    }
} else {
    Write-Host "[WARN] $debugDir doesn't exist yet - run a build first to verify ONNX Runtime DLL staging" -ForegroundColor DarkYellow
}

Write-Host ""
if ($script:hasFailure) {
    Write-Host "One or more required checks FAILED. Fix the items above, then re-run: npm run doctor" -ForegroundColor Red
    exit 1
} else {
    Write-Host "All required checks passed." -ForegroundColor Green
    exit 0
}
