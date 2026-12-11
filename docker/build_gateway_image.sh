#!/usr/bin/env bash
set -euo pipefail
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export CARGO_TARGET_DIR="${PACKAGE_TOOLS_TARGET_DIR:-${HOME}/dev/build/V-Scheduler/package-tools}"
exec cargo run --quiet --locked --manifest-path "$ROOT_DIR/ictrek.app/tools/package-tools/Cargo.toml" -- publish-gateway-image "$ROOT_DIR" "$@"
