#!/usr/bin/env bash
# WireLoom macOS Apple Silicon (arm64) Native Core Builder
# Builds `wireloomd` and `wireloom-cli` natively on Apple Silicon, installs them into
# ~/Applications/WireLoom.app/Contents/MacOS/, and optionally uploads them to the private
# WireGuard release host so future releases bundle them automatically.
#
# Usage (on M3 MacBook):
#   ./packaging/macos/build-macos-core.sh
#   ./packaging/macos/build-macos-core.sh --upload root@10.240.0.2

set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/../.." && pwd)"
UPLOAD_TARGET=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --upload) UPLOAD_TARGET="$2"; shift 2 ;;
    *) echo "Unknown option: $1" >&2; exit 1 ;;
  esac
done

cd "${REPO_ROOT}"
echo "==> Building wireloomd, wireloom-cli, wireloom-viewer, iced & gpui for macOS arm64 (release)..."
cargo build --release -p wireloom-daemon -p wireloom-cli
cargo build --release --manifest-path clients/viewer/Cargo.toml
cargo build --release --manifest-path clients/iced/Cargo.toml
cargo build --release --manifest-path clients/gpui/Cargo.toml

BUILT_BINS=(
  target/release/wireloomd
  target/release/wireloom-cli
  clients/viewer/target/release/wireloom-viewer
  clients/iced/target/release/wireloom-ui-iced
  clients/gpui/target/release/wireloom-ui-gpui
)

if command -v cmake >/dev/null 2>&1 && (brew --prefix qt >/dev/null 2>&1 || [[ -n "${Qt6_DIR:-}" ]]); then
  QT_PREFIX="${Qt6_DIR:-$(brew --prefix qt 2>/dev/null || true)}"
  echo "==> Building wireloom-ui-qt6 for macOS arm64 (release)..."
  cmake -S clients/qt6 -B clients/qt6/build-macos -DCMAKE_BUILD_TYPE=Release ${QT_PREFIX:+-DCMAKE_PREFIX_PATH="${QT_PREFIX}"}
  cmake --build clients/qt6/build-macos -j
  if [[ -x clients/qt6/build-macos/wireloom-ui-qt6 ]]; then
    BUILT_BINS+=(clients/qt6/build-macos/wireloom-ui-qt6)
  fi
fi

./target/release/wireloom-cli self-test --json

MACOS_DIR="${HOME}/Applications/WireLoom.app/Contents/MacOS"
mkdir -p "${MACOS_DIR}"
pkill -x wireloomd 2>/dev/null || true
for b in "${BUILT_BINS[@]}"; do
  name="$(basename "${b}")"
  cp -f "${b}" "${MACOS_DIR}/${name}"
  chmod +x "${MACOS_DIR}/${name}"
done
echo "==> Installed native macOS binaries into ${MACOS_DIR}"

if [[ -n "${UPLOAD_TARGET}" ]]; then
  echo "==> Uploading macOS arm64 binaries to ${UPLOAD_TARGET}:/srv/wireloom-repo/releases/osx-arm64/core/ ..."
  ssh "${UPLOAD_TARGET}" 'mkdir -p /srv/wireloom-repo/releases/osx-arm64/core'
  scp "${BUILT_BINS[@]}" "${UPLOAD_TARGET}:/srv/wireloom-repo/releases/osx-arm64/core/"
  echo "==> Uploaded! Re-run publish-cross-releases.sh on the repo host to bundle into osx-arm64 releases."
fi
