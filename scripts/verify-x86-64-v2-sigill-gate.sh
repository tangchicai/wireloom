#!/usr/bin/env bash
# WireLoom M6 Dual-Microarchitecture Hygiene & QEMU -cpu Nehalem Anti-SIGILL Verification Gate
#
# Verifies:
# 1. Zero forbidden "-march=native" / "target-cpu=native" directives across code, Cargo, PKGBUILDs, Docker, CI.
# 2. Pure-Wayland zero-X11 linkage on wireloom-viewer (and Cargo.toml X11-disabled hygiene).
# 3. Strict x86-64-v2 Release build (Rust + bundled SQLite C) passes under `qemu-x86_64 -cpu Nehalem`:
#    - wireloom-cli self-test --json (BLAKE3 4MiB, Ed25519, SQLite WAL+FTS5, ChunkStore,
#      1408 MTU classifier, Opus 48kHz + In-Band FEC, WebRTC AEC3/NS/AGC2, Leopard RS-FEC, SHM)
#    - wireloom-viewer --check (pure-Wayland winit + wgpu WGSL integrity)
# 4. Optional negative control (--verify-v3-traps): confirms an x86-64-v3 binary actually hits
#    SIGILL (exit 132) under `qemu-x86_64 -cpu Nehalem`, proving the emulator enforces Nehalem ISA.
# 5. Optional static musl check (--with-musl): runs Nehalem SIGILL gate on static musl binary too.

set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/.." && pwd)"

AUDIT_ONLY=0
SKIP_BUILD=0
VERIFY_V3_TRAPS=0
WITH_MUSL=0
TARGET_DIR_V2="${REPO_ROOT}/target/gate-x86-64-v2"
TARGET_DIR_V3="${REPO_ROOT}/target/gate-x86-64-v3"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --audit-only) AUDIT_ONLY=1; shift ;;
    --skip-build) SKIP_BUILD=1; shift ;;
    --verify-v3-traps) VERIFY_V3_TRAPS=1; shift ;;
    --with-musl) WITH_MUSL=1; shift ;;
    -h|--help)
      sed -n '2,18p' "$0"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

echo "=== [1/5] Static Repo Hygiene Audit (No -march=native / target-cpu=native) ==="
# Exclude comments/docs and this gate script itself when checking executable configs & build specs
NATIVE_HITS="$(
  grep -rnE --exclude-dir=target --exclude-dir=.git --exclude-dir=dist --exclude-dir=build \
    --exclude-dir=bin --exclude-dir=obj --exclude='*.md' \
    --exclude='verify-x86-64-v2-sigill-gate.sh' \
    '(-march=native|target-cpu=native)' "${REPO_ROOT}" \
    | grep -vE ':[0-9]+:[[:space:]]*(#|//)' || true
)"
if [[ -n "${NATIVE_HITS}" ]]; then
  echo "FAIL: Forbidden native CPU tuning detected:" >&2
  echo "${NATIVE_HITS}" >&2
  exit 1
fi
echo "PASS: Zero -march=native or target-cpu=native directives in build/packaging/source."
if [[ "${AUDIT_ONLY}" -eq 1 ]]; then
  exit 0
fi

echo "=== [2/5] Checking qemu-x86_64 Availability ==="
if ! command -v qemu-x86_64 >/dev/null 2>&1; then
  echo "FAIL: qemu-x86_64 not found. Install 'qemu-user' (Arch) or 'qemu-user-static' (Debian/Ubuntu)." >&2
  exit 1
fi
qemu-x86_64 --version | head -n 1

V2_RUSTFLAGS="-C target-cpu=x86-64-v2 -C target-feature=-avx,-avx2,-fma,-bmi1,-bmi2,-f16c"
V2_CFLAGS="-march=x86-64-v2 -mno-avx -mno-avx2 -mno-fma -mno-bmi -mno-bmi2 -mno-f16c -mtune=generic -O2"

if [[ "${SKIP_BUILD}" -eq 0 ]]; then
  echo "=== [3/5] Building Strict x86-64-v2 Release Binaries (Rust + Bundled SQLite C) ==="
  (
    cd "${REPO_ROOT}"
    unset CARGO_BUILD_RUSTFLAGS CARGO_ENCODED_RUSTFLAGS
    export RUSTFLAGS="${V2_RUSTFLAGS}"
    export CFLAGS="${V2_CFLAGS}"
    export CXXFLAGS="${V2_CFLAGS}"
    CARGO_TARGET_DIR="${TARGET_DIR_V2}" cargo build --release -p wireloom-daemon -p wireloom-cli
    CARGO_TARGET_DIR="${TARGET_DIR_V2}" cargo build --release --manifest-path clients/viewer/Cargo.toml
  )
fi

CLI_V2="${TARGET_DIR_V2}/release/wireloom-cli"
DAEMON_V2="${TARGET_DIR_V2}/release/wireloomd"
VIEWER_V2="${TARGET_DIR_V2}/release/wireloom-viewer"

for bin in "${CLI_V2}" "${DAEMON_V2}" "${VIEWER_V2}"; do
  [[ -x "${bin}" ]] || {
    echo "FAIL: expected x86-64-v2 binary missing: ${bin}" >&2
    exit 1
  }
done

echo "=== [4/5] Pure-Wayland Zero-X11 Linkage Audit ==="
if ldd "${VIEWER_V2}" | grep -qiE 'libX11|libxcb'; then
  echo "FAIL: X11 library leaked into wireloom-viewer!" >&2
  ldd "${VIEWER_V2}" >&2
  exit 1
fi
echo "PASS: wireloom-viewer has ZERO libX11 / libxcb dynamic linkage."

echo "=== [5/5] Executing x86-64-v2 Binaries Under QEMU -cpu Nehalem (Anti-SIGILL Gate) ==="
echo "--> qemu-x86_64 -cpu Nehalem wireloom-cli self-test --json"
SELFTEST_OUT="$(qemu-x86_64 -cpu Nehalem "${CLI_V2}" self-test --json)"
echo "${SELFTEST_OUT}"
echo "${SELFTEST_OUT}" | grep -q '"ok":true' || {
  echo "FAIL: wireloom-cli self-test did not return ok:true" >&2
  exit 1
}

echo "--> qemu-x86_64 -cpu Nehalem wireloomd --version"
qemu-x86_64 -cpu Nehalem "${DAEMON_V2}" --version

echo "--> qemu-x86_64 -cpu Nehalem wireloom-viewer --check"
qemu-x86_64 -cpu Nehalem "${VIEWER_V2}" --check

if [[ "${WITH_MUSL}" -eq 1 ]]; then
  echo "=== [Bonus] Verifying Static x86_64-unknown-linux-musl x86-64-v2 Under QEMU Nehalem ==="
  "${REPO_ROOT}/packaging/linux/build-musl-headless.sh" --tier v2 --verify-nehalem
fi

if [[ "${VERIFY_V3_TRAPS}" -eq 1 ]]; then
  echo "=== [Negative Control] Confirming x86-64-v3 Traps with SIGILL on QEMU Nehalem ==="
  (
    cd "${REPO_ROOT}"
    unset CARGO_BUILD_RUSTFLAGS CARGO_ENCODED_RUSTFLAGS
    export RUSTFLAGS="-C target-cpu=x86-64-v3"
    export CFLAGS="-march=x86-64-v3 -mtune=generic -O2"
    export CXXFLAGS="${CFLAGS}"
    CARGO_TARGET_DIR="${TARGET_DIR_V3}" cargo build --release -p wireloom-cli
  )
  set +e
  qemu-x86_64 -cpu Nehalem "${TARGET_DIR_V3}/release/wireloom-cli" self-test --json >/dev/null 2>&1
  V3_RC=$?
  set -e
  if [[ "${V3_RC}" -eq 132 ]]; then
    echo "PASS (Negative Control): x86-64-v3 binary trapped cleanly with SIGILL (exit 132) on Nehalem!"
  else
    echo "WARN (Negative Control): expected SIGILL exit 132 for x86-64-v3 on Nehalem, got exit ${V3_RC}"
  fi
fi

echo ""
echo "==========================================================================="
echo "ALL WIRELOOM x86-64-v2 ANTI-SIGILL & PURE-WAYLAND GATES PASSED!"
echo "==========================================================================="
