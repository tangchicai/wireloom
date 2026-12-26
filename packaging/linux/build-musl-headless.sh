#!/usr/bin/env bash
# WireLoom Pure Static Linux x86_64-unknown-linux-musl Headless Full-Replica Builder
#
# Produces completely static, zero-libc-dependency `wireloomd` and `wireloom-cli` binaries
# (without ALSA/PulseAudio/D-Bus C deps) suitable for NAS, VPS, Docker, and legacy Linux servers.
#
# Usage:
#   ./packaging/linux/build-musl-headless.sh [--tier v2|v3] [--out dist/musl-headless] [--verify-nehalem]

set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/../.." && pwd)"

TIER="v2"
OUT_DIR="${REPO_ROOT}/dist/musl-headless"
VERIFY_NEHALEM=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --tier) TIER="$2"; shift 2 ;;
    --out) OUT_DIR="$2"; shift 2 ;;
    --verify-nehalem) VERIFY_NEHALEM=1; shift ;;
    -h|--help)
      sed -n '2,10p' "$0"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

case "${TIER}" in
  v2)
    MUSL_RUSTFLAGS="-C target-cpu=x86-64-v2 -C target-feature=-avx,-avx2,-fma,-bmi1,-bmi2,-f16c,+crt-static"
    MUSL_CFLAGS="-march=x86-64-v2 -mno-avx -mno-avx2 -mno-fma -mno-bmi -mno-bmi2 -mno-f16c -mtune=generic -O2"
    ;;
  v3)
    MUSL_RUSTFLAGS="-C target-cpu=x86-64-v3 -C target-feature=+crt-static"
    MUSL_CFLAGS="-march=x86-64-v3 -mtune=generic -O2"
    ;;
  *)
    echo "ERROR: unsupported tier '${TIER}' (expected v2 or v3)" >&2
    exit 1
    ;;
esac

TARGET="x86_64-unknown-linux-musl"
TARGET_DIR="${REPO_ROOT}/target/musl-${TIER}"

# Select musl C compiler for bundled SQLite + aws-lc-sys C sources
if command -v musl-gcc >/dev/null 2>&1; then
  export CC_x86_64_unknown_linux_musl="musl-gcc"
elif ldd --version 2>&1 | grep -qi musl; then
  export CC_x86_64_unknown_linux_musl="cc"
else
  echo "ERROR: musl-gcc not found (install Arch 'musl' + 'rust-musl' or build inside Alpine)." >&2
  exit 1
fi

echo "==> Building pure static ${TARGET} headless binaries (tier=${TIER}, CC=${CC_x86_64_unknown_linux_musl})..."
(
  cd "${REPO_ROOT}"
  unset CARGO_BUILD_RUSTFLAGS CARGO_ENCODED_RUSTFLAGS
  export RUSTFLAGS="${MUSL_RUSTFLAGS}"
  export CFLAGS_x86_64_unknown_linux_musl="${MUSL_CFLAGS}"
  export CXXFLAGS_x86_64_unknown_linux_musl="${MUSL_CFLAGS}"
  export CFLAGS="${MUSL_CFLAGS}"
  export CXXFLAGS="${MUSL_CFLAGS}"

  # Build without desktop-media (no cpal/PipeWire/ALSA, no ashpd/D-Bus) — 100% static musl!
  CARGO_TARGET_DIR="${TARGET_DIR}" cargo build --release \
    --target "${TARGET}" \
    --no-default-features --features server \
    -p wireloom-daemon

  CARGO_TARGET_DIR="${TARGET_DIR}" cargo build --release \
    --target "${TARGET}" \
    --no-default-features \
    -p wireloom-cli
)

OUT_TIER_DIR="${OUT_DIR}/x86_64-${TIER}"
mkdir -p "${OUT_TIER_DIR}"
cp "${TARGET_DIR}/${TARGET}/release/wireloomd" "${OUT_TIER_DIR}/wireloomd"
cp "${TARGET_DIR}/${TARGET}/release/wireloom-cli" "${OUT_TIER_DIR}/wireloom-cli"

echo "==> Auditing static linkage of musl binaries..."
for bin in "${OUT_TIER_DIR}/wireloomd" "${OUT_TIER_DIR}/wireloom-cli"; do
  LDD_OUT="$(ldd "${bin}" 2>&1 || true)"
  echo "  $(basename "${bin}"): ${LDD_OUT}"
  if echo "${LDD_OUT}" | grep -qE '\.so'; then
    echo "FAIL: expected static musl binary, but dynamic .so dependency found in ${bin}!" >&2
    exit 1
  fi
done

(
  cd "${OUT_TIER_DIR}"
  sha256sum wireloomd wireloom-cli > SHA256SUMS
)

if [[ "${VERIFY_NEHALEM}" -eq 1 && "${TIER}" == "v2" ]]; then
  command -v qemu-x86_64 >/dev/null 2>&1 || {
    echo "ERROR: --verify-nehalem requested but qemu-x86_64 not found." >&2
    exit 1
  }
  echo "==> Running QEMU -cpu Nehalem anti-SIGILL gate on static musl x86-64-v2 binary..."
  qemu-x86_64 -cpu Nehalem "${OUT_TIER_DIR}/wireloom-cli" self-test --json
  qemu-x86_64 -cpu Nehalem "${OUT_TIER_DIR}/wireloomd" --version
fi

echo "==> Static musl headless bundle ready at: ${OUT_TIER_DIR}"
ls -lh "${OUT_TIER_DIR}"
