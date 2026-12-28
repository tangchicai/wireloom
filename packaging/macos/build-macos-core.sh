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
echo "==> Building wireloomd & wireloom-cli for macOS arm64 (release)..."
cargo build --release -p wireloom-daemon -p wireloom-cli

./target/release/wireloom-cli self-test --json

MACOS_DIR="${HOME}/Applications/WireLoom.app/Contents/MacOS"
mkdir -p "${MACOS_DIR}"
pkill -x wireloomd 2>/dev/null || true
cp -f target/release/wireloomd "${MACOS_DIR}/wireloomd"
cp -f target/release/wireloom-cli "${MACOS_DIR}/wireloom-cli"
chmod +x "${MACOS_DIR}/wireloomd" "${MACOS_DIR}/wireloom-cli"
echo "==> Installed native macOS core binaries into ${MACOS_DIR}"

if [[ -n "${UPLOAD_TARGET}" ]]; then
  echo "==> Uploading macOS arm64 core binaries to ${UPLOAD_TARGET}:/srv/wireloom-repo/releases/osx-arm64/core/ ..."
  ssh "${UPLOAD_TARGET}" 'mkdir -p /srv/wireloom-repo/releases/osx-arm64/core'
  scp target/release/wireloomd target/release/wireloom-cli \
    "${UPLOAD_TARGET}:/srv/wireloom-repo/releases/osx-arm64/core/"
  echo "==> Uploaded! Re-run publish-cross-releases.sh on the repo host to bundle into osx-arm64 releases."
fi
