# CI-parity image: runs the check/lint/test/frontend-build stages of the
# pipeline in a clean, host-independent Linux environment. This image is
# NOT used to produce the shippable Windows artifact - `tauri build` for
# Windows still runs natively (see scripts/pipeline.ps1 and the
# build-windows job in .github/workflows/build.yml).
#
# Uses Debian trixie (glibc 2.41), not bookworm (glibc 2.36): the prebuilt
# ONNX Runtime binary that `ort`'s `download-binaries` feature fetches is
# linked against glibc's C23 strtol/strtoll/strtoull symbols
# (`__isoc23_*`), which don't exist before glibc 2.38. Linking `cargo test`
# against bookworm's glibc fails with "undefined symbol: __isoc23_strtoll"
# even though no test actually runs an ONNX Runtime session at runtime -
# the symbols are pulled in at link time regardless.
FROM rust:1-slim-trixie

# Tauri v2 Linux build/check dependencies.
RUN apt-get update && apt-get install -y --no-install-recommends \
    curl \
    build-essential \
    pkg-config \
    libssl-dev \
    libgtk-3-dev \
    libwebkit2gtk-4.1-dev \
    librsvg2-dev \
    libayatana-appindicator3-dev \
    ca-certificates \
    && rm -rf /var/lib/apt/lists/*

# Node.js (LTS) via NodeSource.
RUN curl -fsSL https://deb.nodesource.com/setup_22.x | bash - \
    && apt-get install -y --no-install-recommends nodejs \
    && rm -rf /var/lib/apt/lists/*

RUN rustup component add clippy rustfmt

WORKDIR /workspace
