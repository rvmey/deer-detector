#!/usr/bin/env bash
# Runs the host-independent stages of the pipeline: install, frontend build,
# cargo check/test/clippy/fmt. Does NOT run `tauri build` for Windows -
# scoped to check/test/lint parity only. Stops at the first failure.
set -euo pipefail

run_stage() {
  local name="$1"; shift
  echo ""
  echo "==> [$name] starting..."
  if "$@"; then
    echo "==> [$name] OK"
  else
    echo "==> [$name] FAILED"
    exit 1
  fi
}

run_stage "npm ci" npm ci
run_stage "frontend build (tsc + vite)" npm run build
run_stage "frontend test (vitest)" npm run test
run_stage "cargo check" bash -c "cd src-tauri && cargo check"
run_stage "cargo test" bash -c "cd src-tauri && cargo test"
run_stage "cargo clippy" bash -c "cd src-tauri && cargo clippy --all-targets -- -D warnings"
run_stage "cargo fmt --check" bash -c "cd src-tauri && cargo fmt --check"

echo ""
echo "All container-parity checks passed."
