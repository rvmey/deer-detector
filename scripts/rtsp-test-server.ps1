<#
.SYNOPSIS
  Starts/stops a local RTSP server that loops a test video, for exercising
  Live RTSP mode without a real camera.

.DESCRIPTION
  "start" runs a mediamtx RTSP server in Docker (container name
  deer-rtsp-server, port 8554) and publishes a video file to it on an
  infinite loop via the bundled ffmpeg sidecar binary, so
  rtsp://127.0.0.1:8554/deer behaves like a live camera stream. "stop" tears
  both down. "status" reports whether they're currently running.

  The publisher's PID is tracked in scripts/.rtsp-publisher.pid so "stop" can
  find and kill it; its ffmpeg output is logged to scripts/.rtsp-publisher.log.

.PARAMETER Action
  start | stop | status

.PARAMETER VideoPath
  Video file to loop-publish. Defaults to test-videos/deer.mp4.

.EXAMPLE
  scripts/rtsp-test-server.ps1 start
  scripts/rtsp-test-server.ps1 start -VideoPath test-videos/basement1.mp4
  scripts/rtsp-test-server.ps1 stop
#>

param(
    [Parameter(Position = 0)]
    [ValidateSet("start", "stop", "status")]
    [string]$Action = "status",

    [string]$VideoPath = "test-videos/deer.mp4"
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

$ContainerName = "deer-rtsp-server"
$RtspUrl = "rtsp://127.0.0.1:8554/deer"
$PidFile = Join-Path $PSScriptRoot ".rtsp-publisher.pid"
$LogFile = Join-Path $PSScriptRoot ".rtsp-publisher.log"
$Ffmpeg = Join-Path $repoRoot "src-tauri\binaries\ffmpeg-x86_64-pc-windows-msvc.exe"

function Get-PublisherProcess {
    if (-not (Test-Path $PidFile)) { return $null }
    $procId = Get-Content $PidFile -ErrorAction SilentlyContinue
    if (-not $procId) { return $null }
    return Get-Process -Id $procId -ErrorAction SilentlyContinue
}

function Get-ContainerIsRunning {
    $running = docker ps --filter "name=^/$ContainerName$" --filter "status=running" -q
    return [bool]$running
}

function Start-Server {
    if (-not (Get-Command docker -ErrorAction SilentlyContinue)) {
        Write-Host "[FAIL] Docker not found on PATH - install Docker Desktop to use the RTSP test server." -ForegroundColor Red
        exit 1
    }
    docker info | Out-Null
    if ($LASTEXITCODE -ne 0) {
        Write-Host "[FAIL] Docker daemon isn't running - start Docker Desktop and try again." -ForegroundColor Red
        exit 1
    }

    $videoFullPath = Join-Path $repoRoot $VideoPath
    if (-not (Test-Path $videoFullPath)) {
        Write-Host "[FAIL] Video file not found: $videoFullPath" -ForegroundColor Red
        exit 1
    }

    if (-not (Test-Path $Ffmpeg) -or (Get-Item $Ffmpeg).Length -lt 1MB) {
        Write-Host "[FAIL] FFmpeg sidecar binary missing/placeholder at $Ffmpeg - run 'npm run doctor' for the fix-it." -ForegroundColor Red
        exit 1
    }

    if (Get-ContainerIsRunning) {
        Write-Host "[OK] mediamtx container '$ContainerName' already running." -ForegroundColor Green
    } else {
        Write-Host "==> Starting mediamtx container '$ContainerName'..." -ForegroundColor Cyan
        docker rm -f $ContainerName | Out-Null
        docker run -d --name $ContainerName `
            -p 8554:8554 -p 1935:1935 -p 8888:8888 -p 9997:9997 `
            bluenviron/mediamtx:latest | Out-Null
        if ($LASTEXITCODE -ne 0) {
            Write-Host "[FAIL] docker run failed for '$ContainerName'." -ForegroundColor Red
            exit 1
        }
        Start-Sleep -Seconds 2
        Write-Host "[OK] mediamtx container started." -ForegroundColor Green
    }

    $existing = Get-PublisherProcess
    if ($existing) {
        Write-Host "[OK] Publisher already running (PID $($existing.Id))." -ForegroundColor Green
    } else {
        Write-Host "==> Publishing '$VideoPath' to $RtspUrl on loop..." -ForegroundColor Cyan
        $proc = Start-Process -FilePath $Ffmpeg -ArgumentList @(
            "-re", "-stream_loop", "-1", "-i", "`"$videoFullPath`"",
            "-c", "copy", "-f", "rtsp", "-rtsp_transport", "tcp", $RtspUrl
        ) -WindowStyle Hidden -RedirectStandardOutput $LogFile -RedirectStandardError "$LogFile.err" -PassThru
        Set-Content -Path $PidFile -Value $proc.Id
        Start-Sleep -Seconds 2
        if ($proc.HasExited) {
            Write-Host "[FAIL] Publisher exited immediately - check $LogFile.err" -ForegroundColor Red
            Remove-Item $PidFile -ErrorAction SilentlyContinue
            exit 1
        }
        Write-Host "[OK] Publisher started (PID $($proc.Id)), logging to $LogFile.err" -ForegroundColor Green
    }

    Write-Host ""
    Write-Host "RTSP URL: $RtspUrl" -ForegroundColor Cyan
    Write-Host "Point Settings -> RTSP URL at that to test Live mode."
}

function Stop-Server {
    $proc = Get-PublisherProcess
    if ($proc) {
        Write-Host "==> Stopping publisher (PID $($proc.Id))..." -ForegroundColor Cyan
        Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
        Write-Host "[OK] Publisher stopped." -ForegroundColor Green
    } else {
        Write-Host "[OK] No publisher running." -ForegroundColor Green
    }
    Remove-Item $PidFile -ErrorAction SilentlyContinue

    if (Get-ContainerIsRunning) {
        Write-Host "==> Removing mediamtx container '$ContainerName'..." -ForegroundColor Cyan
        docker rm -f $ContainerName | Out-Null
        Write-Host "[OK] Container removed." -ForegroundColor Green
    } else {
        Write-Host "[OK] No mediamtx container running." -ForegroundColor Green
    }
}

function Show-Status {
    if (Get-ContainerIsRunning) {
        Write-Host "[OK] mediamtx container '$ContainerName' is running." -ForegroundColor Green
    } else {
        Write-Host "[--] mediamtx container '$ContainerName' is not running." -ForegroundColor DarkYellow
    }

    $proc = Get-PublisherProcess
    if ($proc) {
        Write-Host "[OK] Publisher is running (PID $($proc.Id))." -ForegroundColor Green
        Write-Host "RTSP URL: $RtspUrl" -ForegroundColor Cyan
    } else {
        Write-Host "[--] Publisher is not running." -ForegroundColor DarkYellow
    }
}

switch ($Action) {
    "start" { Start-Server }
    "stop" { Stop-Server }
    "status" { Show-Status }
}
