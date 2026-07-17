# Deer Sentry

A Tauri desktop app (Vanilla TS + Vite frontend, Rust backend) that runs a YOLO/ONNX model over an RTSP camera stream to detect deer and runs a configurable command when one is detected. Also supports testing detection against a static image or `.mp4` file.

## How it works

- **Inference** runs in Rust via the [`ort`](https://ort.pyke.io/) crate (ONNX Runtime bindings), using DirectML for GPU acceleration on Windows. You provide your own `.onnx` model, fine-tuned to detect deer — there is no bundled default model, since the standard COCO-pretrained YOLO models have no "deer" class.
- **RTSP ingestion** is done by spawning a bundled `ffmpeg` binary as a Tauri sidecar process, which decodes the stream to raw frames piped back to Rust for inference.
- **ONVIF (optional)**: cameras are always ingested over RTSP — ONVIF doesn't replace that. It's a discovery/control layer on top: WS-Discovery (UDP multicast) finds Profile S cameras on the LAN, then a SOAP `GetStreamUri` call to the camera resolves its RTSP URL, which gets written into the same RTSP URL field. Use it when you don't already know your camera's stream URL/path by hand.
- **Detection trigger**: configure a shell command in Settings (with `{class}`, `{confidence}`, `{timestamp}`, `{source}` placeholders). It fires once when a deer is first detected, then won't fire again until a configurable cooldown of continuous non-detection has elapsed.
- **Test mode**: drag in a `.jpg`/`.png`/`.mp4` file (or use the file picker) to run the same detection pipeline offline and see the results.

## Prerequisites

- [Node.js](https://nodejs.org/) 22+ and npm
- [Rust](https://www.rust-lang.org/tools/install) via `rustup` (install: `winget install Rustlang.Rustup`, then restart your shell)
- Windows: [MSVC Build Tools](https://visualstudio.microsoft.com/downloads/) with the "Desktop development with C++" workload, and the [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) (preinstalled on most modern Windows systems)
- A real **ffmpeg** binary staged at `src-tauri/binaries/ffmpeg-x86_64-pc-windows-msvc.exe` — see [src-tauri/binaries/README.md](src-tauri/binaries/README.md). The repo ships a tiny placeholder file at that path so `cargo check`/`cargo build` succeed without it; it must be replaced with a real ffmpeg build before `npm run tauri dev`/`build` will actually work.
- A YOLO model fine-tuned to detect deer, exported to ONNX (YOLOv8/YOLOv11 export shape). Point Settings → Model path at it once the app is running.
- [Docker](https://www.docker.com/) (optional — only needed for the CI-parity container checks)

Run `npm run doctor` at any time to verify your environment has everything above, with fix-it instructions for anything missing.

## Recommended IDE Setup

- [VS Code](https://code.visualstudio.com/) + [Tauri](https://marketplace.visualstudio.com/items?itemName=tauri-apps.tauri-vscode) + [rust-analyzer](https://marketplace.visualstudio.com/items?itemName=rust-lang.rust-analyzer)

## Getting started

```sh
npm install
npm run tauri dev    # launch the app with hot reload
```

On first launch, go to **Settings** and set:
1. **Model path** — your `.onnx` deer-detection model.
2. **Target classes** — leave empty to alert on any detected class (typical for a single-class deer model), or select specific classes if your model detects more than one thing.
3. **RTSP URL** — your camera's stream URL, for Live mode. If you don't know it, use the **ONVIF camera** section right above it: click **Scan network** to find Profile S cameras on your LAN via WS-Discovery, or enter the camera's IP/port manually if it's on a different subnet/VLAN or discovery doesn't find it. Enter the camera's ONVIF credentials, click **Connect / list profiles**, pick a profile (e.g. main vs. sub stream), then **Use this stream** to fill in the RTSP URL field above. ONVIF is only used to *resolve* the URL — actual streaming still goes over RTSP via ffmpeg as usual.
   - If **Scan network** finds nothing, it may be a real absence (camera on a different subnet/VLAN) or Windows Firewall silently blocking the discovery reply on first run — check for a firewall prompt, or fall back to manual IP entry.
   - The `scripts/rtsp-test-server.ps1` dev tool (`npm run rtsp:start`) is RTSP-only — it doesn't speak ONVIF/WS-Discovery, so it can't be used to exercise the ONVIF flow. Testing that requires a real ONVIF Profile S camera/NVR, or a third-party ONVIF simulator.
4. **Trigger command** — the shell command to run on detection.

Note: all Settings, including the RTSP URL and ONVIF password, are stored in plaintext in the app's `settings.json` config file — this matches how a credential-embedded `rtsp://user:pass@host/...` URL was already stored before ONVIF support existed, not a new risk introduced by it.

## Building

```sh
npm run tauri build
```

Produces a release executable and installers (MSI + NSIS on Windows) under `src-tauri/target/release/` and `src-tauri/target/release/bundle/`.

## Build pipeline & test harness

This project ships with scripted tooling for running (and troubleshooting) the full build end to end — see [scripts/](scripts/) and [docker/](docker/).

| Command | What it does |
| --- | --- |
| `npm run doctor` | Checks Node, Rust, MSVC Build Tools, WebView2, Tauri CLI, git, Docker, the ffmpeg sidecar binary, DirectML/D3D12 OS support, and ONNX Runtime DLL staging, with actionable fixes for anything missing. |
| `npm run pipeline` | Runs the full native pipeline: doctor → `npm ci` → frontend build → `cargo check` → `cargo test` → frontend test → `tauri build`. Stops at the first failing stage with a clear `[stage] OK/FAIL` banner and a summary at the end. |
| `npm run pipeline:fast` | Same as above but skips the slow final `tauri build` step — use this while iterating. (Note: `npm run pipeline -- -SkipBuild` looks like it should do the same, but npm's `--` argument forwarding to the wrapped PowerShell script is unreliable from a PowerShell prompt, so use this dedicated script instead, or call `powershell -File scripts/pipeline.ps1 -SkipBuild` directly.) |
| `npm run pipeline:docker` | Runs the check/test/lint stages (`cargo check/test/clippy/fmt`, frontend build) inside a Linux Docker container ([docker/Dockerfile](docker/Dockerfile)) for a clean, host-independent run. Useful for telling apart "my machine" issues from real code issues. Does not produce the Windows build artifact — that still requires the native pipeline. |
| `npm test` | Frontend unit tests (Vitest) only. |
| `cargo test` (in `src-tauri/`) | Rust unit tests only. |

### Notes on the Docker CI-parity image

The image is based on Debian **trixie**, not bookworm: the prebuilt ONNX Runtime binary that `ort`'s `download-binaries` feature fetches at build time is linked against glibc's C23 `strtol`/`strtoll`/`strtoull` symbols (`__isoc23_*`), which don't exist before glibc 2.38. Bookworm ships glibc 2.36, so `cargo test` fails at the link step with `undefined symbol: __isoc23_strtoll` even though no test actually constructs an ONNX Runtime session — the symbols are still pulled in at link time. DirectML itself is Windows-only and isn't exercised in the Linux container either way; the container's job is `cargo check`/`clippy`/`fmt`/`test` type-check-and-lint parity, not GPU inference.

### Troubleshooting a broken build

1. Run `npm run doctor` first — most "it won't build" issues are a missing/misconfigured environment piece, and this will say exactly which one and how to fix it.
2. Run `npm run pipeline:fast` to quickly narrow the failure down to a specific stage (install, frontend build, Rust check, Rust tests, frontend tests) without waiting for the full release build.
3. Run `npm run pipeline:docker` to check whether the failure reproduces in a clean container — if it passes there but fails natively, the issue is local environment drift rather than the code itself.

CI runs the same stages: see [.github/workflows/build.yml](.github/workflows/build.yml).
