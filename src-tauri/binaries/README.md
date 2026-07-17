# FFmpeg sidecar binary

Tauri's `externalBin` bundling expects a real ffmpeg executable here, named
per Rust target triple, e.g.:

```
binaries/ffmpeg-x86_64-pc-windows-msvc.exe
```

Get the triple for your machine with `rustc --print host-tuple`.

Download a Windows build from https://www.gyan.dev/ffmpeg/builds/ (the
"essentials" build is sufficient) or https://ffmpeg.org/download.html, then
copy `ffmpeg.exe` into this directory under the name above.

The file currently checked in at that path (if any) is a placeholder used
only to satisfy `cargo check`/`cargo build` locally — it is **not**
functional ffmpeg and must be replaced before running `npm run tauri dev` or
`npm run tauri build` for real use. `scripts/doctor.ps1` checks for this and
will warn if the placeholder is still in place.
