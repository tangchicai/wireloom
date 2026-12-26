#!/usr/bin/env bash
# WireLoom Arch Linux Dual-Microarchitecture (x86-64-v3 + x86-64-v2) Signed Pacman Repo Builder
#
# Usage:
#   ./packaging/arch/build-signed-repo.sh [--tiers v3,v2] [--out dist/arch-repo] [--gpg-key <KEYID>] [--wg-host 10.240.0.2:8088]
#
# Notes:
# - Never uses -march=native or -C target-cpu=native.
# - The v2 tier runs an automated QEMU -cpu Nehalem anti-SIGILL gate inside makepkg check().
# - If invoked as root (e.g. Arch WSL2 build host), automatically runs makepkg under a non-root
#   builder account while keeping GPG signing keys clean and never committing private keys.

set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/../.." && pwd)"

PKGVER="$(awk -F'"' '/^version *= *"/ {print $2; exit}' "${REPO_ROOT}/Cargo.toml")"
TIERS="v3,v2"
OUT_DIR="${REPO_ROOT}/dist/arch-repo"
GPG_KEY="${WIRELOOM_GPG_KEY:-}"
WG_HOST="${WIRELOOM_REPO_HOST:-10.240.0.2:8088}"
BUILDER_USER="${WIRELOOM_BUILDER_USER:-wlbuilder}"
CARGO_OFFLINE="${WIRELOOM_CARGO_OFFLINE:-0}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --tiers) TIERS="$2"; shift 2 ;;
    --out) OUT_DIR="$2"; shift 2 ;;
    --gpg-key) GPG_KEY="$2"; shift 2 ;;
    --wg-host) WG_HOST="$2"; shift 2 ;;
    --offline) CARGO_OFFLINE="1"; shift ;;
    -h|--help)
      sed -n '2,15p' "$0"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

for cmd in makepkg repo-add tar; do
  command -v "$cmd" >/dev/null 2>&1 || {
    echo "ERROR: required command '$cmd' not found." >&2
    exit 1
  }
done

WORK_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/wireloom-arch-build.XXXXXX")"
trap 'rm -rf "${WORK_ROOT}"' EXIT

TARBALL="${WORK_ROOT}/wireloom-${PKGVER}.tar.gz"
echo "==> Creating clean source tarball wireloom-${PKGVER}.tar.gz ..."
tar \
  --exclude='./.git' \
  --exclude='./target' \
  --exclude='./dist' \
  --exclude='./data' \
  --exclude='./clients/*/target' \
  --exclude='./clients/*/build*' \
  --exclude='./clients/avalonia/*/bin' \
  --exclude='./clients/avalonia/*/obj' \
  --exclude='./packaging/arch/*/src' \
  --exclude='./packaging/arch/*/pkg' \
  --exclude='*.pkg.tar.zst' \
  --exclude='*.pkg.tar.zst.sig' \
  --transform="s,^\.,wireloom-${PKGVER}," \
  -czf "${TARBALL}" \
  -C "${REPO_ROOT}" .

RUN_AS_BUILDER=()
SHARED_CARGO_HOME="${WIRELOOM_CARGO_HOME:-${CARGO_HOME:-${HOME}/.cargo}}"

if [[ "${EUID}" -eq 0 ]]; then
  if ! id -u "${BUILDER_USER}" >/dev/null 2>&1; then
    echo "==> Creating non-root makepkg build user '${BUILDER_USER}'..."
    useradd -m -s /bin/bash "${BUILDER_USER}"
  fi
  # Copy/stage cargo cache readable by builder if root has pre-warmed registry
  BUILDER_CARGO_HOME="${WORK_ROOT}/cargo-home"
  mkdir -p "${BUILDER_CARGO_HOME}"
  if [[ -d "${SHARED_CARGO_HOME}/registry" ]]; then
    cp -a "${SHARED_CARGO_HOME}/registry" "${BUILDER_CARGO_HOME}/" 2>/dev/null || true
  fi
  if [[ -d "${SHARED_CARGO_HOME}/git" ]]; then
    cp -a "${SHARED_CARGO_HOME}/git" "${BUILDER_CARGO_HOME}/" 2>/dev/null || true
  fi
  chown -R "${BUILDER_USER}:${BUILDER_USER}" "${WORK_ROOT}"
  chmod 755 "${WORK_ROOT}"
  SHARED_CARGO_HOME="${BUILDER_CARGO_HOME}"
  RUN_AS_BUILDER=(su -s /bin/bash "${BUILDER_USER}" -c)
fi

mkdir -p "${OUT_DIR}"

IFS=',' read -r -a TIER_LIST <<< "${TIERS}"

for tier in "${TIER_LIST[@]}"; do
  tier="$(echo "${tier}" | xargs)"
  [[ "${tier}" == "v3" || "${tier}" == "v2" ]] || {
    echo "ERROR: unsupported tier '${tier}' (expected v3 or v2)" >&2
    exit 1
  }

  TIER_WORK="${WORK_ROOT}/build-${tier}"
  mkdir -p "${TIER_WORK}"
  cp "${SCRIPT_DIR}/${tier}/PKGBUILD" "${TIER_WORK}/PKGBUILD"
  cp "${TARBALL}" "${TIER_WORK}/wireloom-${PKGVER}.tar.gz"
  if [[ "${EUID}" -eq 0 ]]; then
    chown -R "${BUILDER_USER}:${BUILDER_USER}" "${TIER_WORK}"
  fi

  echo "==> Building Arch split packages for tier [${tier}]..."
  BUILD_CMD="cd '${TIER_WORK}' && WIRELOOM_CARGO_HOME='${SHARED_CARGO_HOME}' WIRELOOM_CARGO_OFFLINE='${CARGO_OFFLINE}' makepkg -f --noconfirm"
  if [[ "${EUID}" -eq 0 ]]; then
    "${RUN_AS_BUILDER[@]}" "${BUILD_CMD}"
  else
    bash -lc "${BUILD_CMD}"
  fi

  REPO_NAME="wireloom-${tier}"
  REPO_DIR="${OUT_DIR}/${REPO_NAME}/x86_64"
  rm -rf "${REPO_DIR}"
  mkdir -p "${REPO_DIR}"

  shopt -s nullglob
  PKGS=("${TIER_WORK}"/*.pkg.tar.zst)
  shopt -u nullglob
  if [[ "${#PKGS[@]}" -eq 0 ]]; then
    echo "ERROR: no .pkg.tar.zst packages produced for tier ${tier}!" >&2
    exit 1
  fi

  cp "${PKGS[@]}" "${REPO_DIR}/"

  REPO_ADD_ARGS=()
  if [[ -n "${GPG_KEY}" ]]; then
    echo "==> GPG-signing ${#PKGS[@]} packages for [${REPO_NAME}] with key ${GPG_KEY}..."
    for pkg in "${REPO_DIR}"/*.pkg.tar.zst; do
      gpg --batch --yes --detach-sign --local-user "${GPG_KEY}" --output "${pkg}.sig" "${pkg}"
    done
    REPO_ADD_ARGS+=(--sign --key "${GPG_KEY}")
  fi

  echo "==> Generating Pacman repository database ${REPO_NAME}.db.tar.zst..."
  repo-add "${REPO_ADD_ARGS[@]}" "${REPO_DIR}/${REPO_NAME}.db.tar.zst" "${REPO_DIR}"/*.pkg.tar.zst
done

if [[ -n "${GPG_KEY}" ]]; then
  echo "==> Exporting public GPG signing key to ${OUT_DIR}/wireloom-repo.asc ..."
  gpg --armor --export "${GPG_KEY}" > "${OUT_DIR}/wireloom-repo.asc"
  KEY_FPR="$(gpg --with-colons --fingerprint "${GPG_KEY}" | awk -F: '/^fpr:/ {print $10; exit}')"
else
  KEY_FPR="<GPG_KEY_FINGERPRINT>"
fi

cat > "${OUT_DIR}/pacman.conf.snippet" <<EOF
# ==============================================================================
# WireLoom Private WireGuard-Only Arch Linux Pacman Repository Snippets
# Served by system Caddy (packaging/arch/web/Caddyfile) or Nginx (packaging/arch/web/nginx-wireloom-repo.conf)
# bound strictly to the private WireGuard address ${WG_HOST}.
# ==============================================================================
#
# Step 1 (once per Arch client, if signed):
#   curl -fsSL http://${WG_HOST}/wireloom-repo.asc | sudo pacman-key --add -
#   sudo pacman-key --lsign-key ${KEY_FPR}
#
# Step 2 (choose ONE tier matching the machine's CPU microarchitecture):
#
# --- Modern Desktop / Ryzen / Intel Haswell+ (AVX2/FMA/BMI2) ---
[wireloom-v3]
SigLevel = $( [[ -n "${GPG_KEY}" ]] && echo "Required DatabaseRequired" || echo "Optional TrustAll" )
Server = http://${WG_HOST}/wireloom-v3/\$arch

# --- Legacy Surface / Intel Nehalem–Ivy Bridge (strict x86-64-v2, ZERO AVX) ---
# [wireloom-v2]
# SigLevel = $( [[ -n "${GPG_KEY}" ]] && echo "Required DatabaseRequired" || echo "Optional TrustAll" )
# Server = http://${WG_HOST}/wireloom-v2/\$arch
#
# Step 3:
#   sudo pacman -Syu wireloom-core wireloom-viewer wireloom-ui-iced
#   # Optional additional desktop heads: wireloom-ui-gtk4 wireloom-ui-gpui wireloom-ui-qt6
#   systemctl --user enable --now wireloomd.service
EOF

echo ""
echo "Arch dual-microarchitecture repository ready at: ${OUT_DIR}"
ls -lh "${OUT_DIR}"/wireloom-*/x86_64/ 2>/dev/null || true
