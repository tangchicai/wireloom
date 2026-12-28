#!/usr/bin/env bash
# WireLoom Arch Linux Dual-Microarchitecture (x86-64-v3 + x86-64-v2) Signed Pacman Repo Builder
#
# Usage:
#   ./packaging/arch/build-signed-repo.sh [OPTIONS]
#
# Options:
#   --tiers v3,v2         Comma-separated microarch tiers to build/update (default: v3,v2)
#   --out DIR             Output repo root directory (default: dist/arch-repo)
#   --gpg-key KEYID       GPG signing key ID or 40-char fingerprint (recommended)
#   --wg-host HOST:PORT   Private WireGuard HTTP host for pacman.conf.snippet (default: 10.240.0.2:8088)
#   --keyring-only        Only rebuild & publish wireloom-keyring into existing tier repos + bootstrap/
#   --offline             Pass --offline to cargo inside makepkg
#
# Notes:
# - Never uses -march=native or -C target-cpu=native.
# - The v2 tier runs an automated QEMU -cpu Nehalem anti-SIGILL gate inside makepkg check().
# - Builds & publishes canonical `wireloom-keyring` (`arch=('any')`) into every tier repo so
#   clients receive future key additions, rotations, and revocations automatically via `pacman -Syu`.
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
KEYRING_ONLY="0"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --tiers) TIERS="$2"; shift 2 ;;
    --out) OUT_DIR="$2"; shift 2 ;;
    --gpg-key) GPG_KEY="$2"; shift 2 ;;
    --wg-host) WG_HOST="$2"; shift 2 ;;
    --keyring-only) KEYRING_ONLY="1"; shift ;;
    --offline) CARGO_OFFLINE="1"; shift ;;
    -h|--help)
      sed -n '2,22p' "$0"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

for cmd in makepkg repo-add tar sha256sum; do
  command -v "$cmd" >/dev/null 2>&1 || {
    echo "ERROR: required command '$cmd' not found." >&2
    exit 1
  }
done

KEYRING_DIR="${SCRIPT_DIR}/keyring"
FIREWALLD_DIR="${SCRIPT_DIR}/firewalld"
[[ -f "${KEYRING_DIR}/PKGBUILD" && -f "${KEYRING_DIR}/wireloom-trusted" ]] || {
  echo "ERROR: canonical keyring directory missing at ${KEYRING_DIR}" >&2
  exit 1
}

KEY_FPR="<GPG_KEY_FINGERPRINT>"
if [[ -n "${GPG_KEY}" ]]; then
  KEY_FPR="$(gpg --batch --no-tty --with-colons --fingerprint "${GPG_KEY}" \
    | awk -F: '$1 == "pub" {want=1; next} want && $1 == "fpr" {print $10; exit}')"
  if [[ -z "${KEY_FPR}" ]]; then
    echo "ERROR: could not resolve GPG key '${GPG_KEY}' in current GNUPGHOME." >&2
    exit 1
  fi
  if ! grep -qE "^${KEY_FPR}:[45]:$" "${KEYRING_DIR}/wireloom-trusted"; then
    echo "ERROR: signing key ${KEY_FPR} is NOT listed in ${KEYRING_DIR}/wireloom-trusted!" >&2
    echo "       Add ${KEY_FPR}.pub and '${KEY_FPR}:4:' to packaging/arch/keyring/ before signing." >&2
    exit 1
  fi
fi

WORK_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/wireloom-arch-build.XXXXXX")"
trap 'rm -rf "${WORK_ROOT}"' EXIT

RUN_AS_BUILDER=()
SHARED_CARGO_HOME="${WIRELOOM_CARGO_HOME:-${CARGO_HOME:-${HOME}/.cargo}}"
SHARED_NUGET_DIR="${WIRELOOM_NUGET_PACKAGES:-${NUGET_PACKAGES:-${HOME}/.nuget/packages}}"

if [[ "${EUID}" -eq 0 ]]; then
  if ! id -u "${BUILDER_USER}" >/dev/null 2>&1; then
    echo "==> Creating non-root makepkg build user '${BUILDER_USER}'..."
    useradd -m -s /bin/bash "${BUILDER_USER}"
  fi
  if [[ "${KEYRING_ONLY}" != "1" ]]; then
    # Stage cargo cache readable by builder if root has pre-warmed registry
    BUILDER_CARGO_HOME="${WORK_ROOT}/cargo-home"
    mkdir -p "${BUILDER_CARGO_HOME}"
    if [[ -d "${SHARED_CARGO_HOME}/registry" ]]; then
      cp -a "${SHARED_CARGO_HOME}/registry" "${BUILDER_CARGO_HOME}/" 2>/dev/null || true
    fi
    if [[ -d "${SHARED_CARGO_HOME}/git" ]]; then
      cp -a "${SHARED_CARGO_HOME}/git" "${BUILDER_CARGO_HOME}/" 2>/dev/null || true
    fi
    SHARED_CARGO_HOME="${BUILDER_CARGO_HOME}"
    if [[ -d "${SHARED_NUGET_DIR}" ]]; then
      BUILDER_NUGET_DIR="${WORK_ROOT}/nuget-packages"
      mkdir -p "${BUILDER_NUGET_DIR}"
      cp -a "${SHARED_NUGET_DIR}/." "${BUILDER_NUGET_DIR}/" 2>/dev/null || true
      SHARED_NUGET_DIR="${BUILDER_NUGET_DIR}"
    fi
  fi
  chown -R "${BUILDER_USER}:${BUILDER_USER}" "${WORK_ROOT}"
  chmod 755 "${WORK_ROOT}"
  RUN_AS_BUILDER=(su -s /bin/bash "${BUILDER_USER}" -c)
fi

run_makepkg() {
  local workdir="$1"
  local env_prefix="$2"
  local cmd="unset XDG_RUNTIME_DIR; cd '${workdir}' && ${env_prefix} makepkg -f --noconfirm"
  if [[ "${EUID}" -eq 0 ]]; then
    chown -R "${BUILDER_USER}:${BUILDER_USER}" "${workdir}"
    "${RUN_AS_BUILDER[@]}" "${cmd}"
  else
    bash -lc "${cmd}"
  fi
}

mkdir -p "${OUT_DIR}"

# ------------------------------------------------------------------------------
# 1. Build canonical wireloom-keyring (`arch=('any')`) + clean bootstrap artifacts
# ------------------------------------------------------------------------------
KEYRING_WORK="${WORK_ROOT}/build-keyring"
mkdir -p "${KEYRING_WORK}"
cp "${KEYRING_DIR}/PKGBUILD" \
   "${KEYRING_DIR}/wireloom-keyring.install" \
   "${KEYRING_DIR}/wireloom-trusted" \
   "${KEYRING_DIR}/wireloom-revoked" \
   "${KEYRING_DIR}"/*.pub \
   "${KEYRING_WORK}/"

echo "==> Building canonical wireloom-keyring package..."
run_makepkg "${KEYRING_WORK}" ""

shopt -s nullglob
KEYRING_PKGS=("${KEYRING_WORK}"/wireloom-keyring-*-any.pkg.tar.zst)
shopt -u nullglob
if [[ "${#KEYRING_PKGS[@]}" -ne 1 ]]; then
  echo "ERROR: expected exactly 1 wireloom-keyring package, got ${#KEYRING_PKGS[@]}!" >&2
  exit 1
fi
KEYRING_PKG="${KEYRING_PKGS[0]}"
KEYRING_BASENAME="$(basename "${KEYRING_PKG}")"

BOOTSTRAP_DIR="${OUT_DIR}/bootstrap"
mkdir -p "${BOOTSTRAP_DIR}"

# Publish clean plain-text PKGBUILD source bundle (Method A: AUR-style `makepkg -si`)
KEYRING_PUB_FILES=()
while IFS= read -r -d '' f; do
  KEYRING_PUB_FILES+=("$(basename "$f")")
done < <(find "${KEYRING_DIR}" -maxdepth 1 -type f -name '*.pub' -print0 | sort -z)

tar \
  --transform='s,^,wireloom-keyring/,' \
  -czf "${BOOTSTRAP_DIR}/wireloom-keyring-src.tar.gz" \
  -C "${KEYRING_DIR}" \
  PKGBUILD wireloom-keyring.install wireloom-trusted wireloom-revoked \
  "${KEYRING_PUB_FILES[@]}"

# Publish unversioned bootstrap .pkg.tar.zst (NO sibling .sig here so local `pacman -U` works
# cleanly on stock Arch `LocalFileSigLevel = Optional` right after verifying the SHA256 digest!)
cp "${KEYRING_PKG}" "${BOOTSTRAP_DIR}/wireloom-keyring-any.pkg.tar.zst"
rm -f "${BOOTSTRAP_DIR}/wireloom-keyring-any.pkg.tar.zst.sig"

(
  cd "${BOOTSTRAP_DIR}"
  sha256sum wireloom-keyring-src.tar.gz > wireloom-keyring-src.tar.gz.sha256
  sha256sum wireloom-keyring-any.pkg.tar.zst > wireloom-keyring-any.pkg.tar.zst.sha256
)

SRC_SHA256="$(awk '{print $1}' "${BOOTSTRAP_DIR}/wireloom-keyring-src.tar.gz.sha256")"
PKG_SHA256="$(awk '{print $1}' "${BOOTSTRAP_DIR}/wireloom-keyring-any.pkg.tar.zst.sha256")"

# Remove legacy ad-hoc wireloom-repo.asc if present (replaced by wireloom-keyring)
rm -f "${OUT_DIR}/wireloom-repo.asc"

# ------------------------------------------------------------------------------
# 1b. Build optional `wireloom-firewalld` (`arch=('any')`) service definition pkg
# ------------------------------------------------------------------------------
FIREWALLD_PKG=""
FIREWALLD_BASENAME=""
if [[ "${KEYRING_ONLY}" != "1" && -f "${FIREWALLD_DIR}/PKGBUILD" ]]; then
  FW_WORK="${WORK_ROOT}/build-firewalld"
  mkdir -p "${FW_WORK}"
  cp "${FIREWALLD_DIR}/PKGBUILD" \
     "${FIREWALLD_DIR}/wireloom-firewalld.install" \
     "${FIREWALLD_DIR}/wireloom.xml" \
     "${FW_WORK}/"
  echo "==> Building wireloom-firewalld service package..."
  run_makepkg "${FW_WORK}" ""
  shopt -s nullglob
  FW_PKGS=("${FW_WORK}"/wireloom-firewalld-*-any.pkg.tar.zst)
  shopt -u nullglob
  if [[ "${#FW_PKGS[@]}" -eq 1 ]]; then
    FIREWALLD_PKG="${FW_PKGS[0]}"
    FIREWALLD_BASENAME="$(basename "${FIREWALLD_PKG}")"
  fi
fi

# ------------------------------------------------------------------------------
# 2. Build (or update keyring inside) each requested microarchitecture tier repo
# ------------------------------------------------------------------------------
TARBALL=""
if [[ "${KEYRING_ONLY}" != "1" ]]; then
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
    --exclude='./clients/avalonia/src/*/bin' \
    --exclude='./clients/avalonia/src/*/obj' \
    --exclude='./clients/avalonia/tests/*/bin' \
    --exclude='./clients/avalonia/tests/*/obj' \
    --exclude='./clients/avalonia/publish*' \
    --exclude='./packaging/arch/*/src' \
    --exclude='./packaging/arch/*/pkg' \
    --exclude='*.pkg.tar.zst' \
    --exclude='*.pkg.tar.zst.sig' \
    --transform="s,^\.,wireloom-${PKGVER}," \
    -czf "${TARBALL}" \
    -C "${REPO_ROOT}" .
fi

IFS=',' read -r -a TIER_LIST <<< "${TIERS}"

for tier in "${TIER_LIST[@]}"; do
  tier="$(echo "${tier}" | xargs)"
  [[ "${tier}" == "v3" || "${tier}" == "v2" ]] || {
    echo "ERROR: unsupported tier '${tier}' (expected v3 or v2)" >&2
    exit 1
  }

  REPO_NAME="wireloom-${tier}"
  REPO_DIR="${OUT_DIR}/${REPO_NAME}/x86_64"

  if [[ "${KEYRING_ONLY}" == "1" ]]; then
    mkdir -p "${REPO_DIR}"
    # Remove any older wireloom-keyring package versions from the tier repo before adding the new one
    rm -f "${REPO_DIR}"/wireloom-keyring-*-any.pkg.tar.zst "${REPO_DIR}"/wireloom-keyring-*-any.pkg.tar.zst.sig
    cp "${KEYRING_PKG}" "${REPO_DIR}/${KEYRING_BASENAME}"

    REPO_ADD_ARGS=()
    if [[ -n "${GPG_KEY}" ]]; then
      echo "==> GPG-signing ${KEYRING_BASENAME} for [${REPO_NAME}] with key ${KEY_FPR}..."
      gpg --batch --yes --detach-sign --local-user "${GPG_KEY}" \
        --output "${REPO_DIR}/${KEYRING_BASENAME}.sig" "${REPO_DIR}/${KEYRING_BASENAME}"
      REPO_ADD_ARGS+=(--sign --key "${GPG_KEY}")
    fi

    echo "==> Updating Pacman repository database ${REPO_NAME}.db.tar.zst with ${KEYRING_BASENAME}..."
    repo-add "${REPO_ADD_ARGS[@]}" "${REPO_DIR}/${REPO_NAME}.db.tar.zst" "${REPO_DIR}/${KEYRING_BASENAME}"
    rm -f "${REPO_DIR}"/*.old "${REPO_DIR}"/*.old.sig
  else
    TIER_WORK="${WORK_ROOT}/build-${tier}"
    mkdir -p "${TIER_WORK}"
    cp "${SCRIPT_DIR}/${tier}/PKGBUILD" "${TIER_WORK}/PKGBUILD"
    cp "${TARBALL}" "${TIER_WORK}/wireloom-${PKGVER}.tar.gz"

    echo "==> Building Arch split packages for tier [${tier}]..."
    GIT_SHA="${WIRELOOM_GIT_SHA:-$(git -C "${REPO_ROOT}" rev-parse --short=7 HEAD 2>/dev/null || echo release)}"
    run_makepkg "${TIER_WORK}" "WIRELOOM_CARGO_HOME='${SHARED_CARGO_HOME}' WIRELOOM_CARGO_OFFLINE='${CARGO_OFFLINE}' WIRELOOM_NUGET_PACKAGES='${SHARED_NUGET_DIR}' WIRELOOM_GIT_SHA='${GIT_SHA}'"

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
    cp "${KEYRING_PKG}" "${REPO_DIR}/${KEYRING_BASENAME}"
    if [[ -n "${FIREWALLD_PKG}" ]]; then
      cp "${FIREWALLD_PKG}" "${REPO_DIR}/${FIREWALLD_BASENAME}"
    fi

    REPO_ADD_ARGS=()
    if [[ -n "${GPG_KEY}" ]]; then
      shopt -s nullglob
      ALL_TIER_PKGS=("${REPO_DIR}"/*.pkg.tar.zst)
      shopt -u nullglob
      echo "==> GPG-signing ${#ALL_TIER_PKGS[@]} packages for [${REPO_NAME}] with key ${KEY_FPR}..."
      for pkg in "${ALL_TIER_PKGS[@]}"; do
        gpg --batch --yes --detach-sign --local-user "${GPG_KEY}" --output "${pkg}.sig" "${pkg}"
      done
      REPO_ADD_ARGS+=(--sign --key "${GPG_KEY}")
    fi

    echo "==> Generating Pacman repository database ${REPO_NAME}.db.tar.zst..."
    repo-add "${REPO_ADD_ARGS[@]}" "${REPO_DIR}/${REPO_NAME}.db.tar.zst" "${REPO_DIR}"/*.pkg.tar.zst
  fi
done

SIG_LEVEL="$( [[ -n "${GPG_KEY}" ]] && echo "Required DatabaseRequired" || echo "Optional TrustAll" )"

cat > "${OUT_DIR}/pacman.conf.snippet" <<EOF
# ==============================================================================
# WireLoom Private WireGuard-Only Arch Linux Pacman Repository Setup
# Served by system Caddy/Nginx strictly on private WireGuard ${WG_HOST}.
#
# Key management uses the canonical \`wireloom-keyring\` package (identical to
# \`archlinux-keyring\` / \`alhp-keyring\`):
# - Never run manual \`pacman-key --add\` / \`--lsign-key\`!
# - Future key rotations & revocations are shipped as signed \`wireloom-keyring\`
#   updates inside [wireloom-v3] / [wireloom-v2] and applied automatically by
#   \`pacman -Syu\` (\`pacman-key --populate wireloom\`).
# - Uninstalling \`wireloom-keyring\` cleanly deletes every WireLoom key via pre_remove.
# ==============================================================================
#
# Step 1 (once per Arch client — bootstrap \`wireloom-keyring\`, choose Method A or B):
#
#   [Method A — Recommended, AUR-style auditable PKGBUILD (zero binary trust)]
#     mkdir -p /tmp/wireloom-keyring && cd /tmp/wireloom-keyring
#     curl -fsSLO http://${WG_HOST}/bootstrap/wireloom-keyring-src.tar.gz
#     echo "${SRC_SHA256}  wireloom-keyring-src.tar.gz" | sha256sum -c -
#     tar -xzf wireloom-keyring-src.tar.gz && cd wireloom-keyring
#     makepkg -si
#
#   [Method B — Fast prebuilt bootstrap package (SHA256-verified)]
#     mkdir -p /tmp/wireloom-keyring && cd /tmp/wireloom-keyring
#     curl -fsSLO http://${WG_HOST}/bootstrap/wireloom-keyring-any.pkg.tar.zst
#     echo "${PKG_SHA256}  wireloom-keyring-any.pkg.tar.zst" | sha256sum -c -
#     sudo pacman -U ./wireloom-keyring-any.pkg.tar.zst
#
#   Expected active signing key fingerprint: ${KEY_FPR}
#
# Step 2 (append ONE matching microarchitecture tier to /etc/pacman.conf):
#
# --- Modern Desktop / Ryzen / Intel Haswell+ (AVX2/FMA/BMI2) ---
[wireloom-v3]
SigLevel = ${SIG_LEVEL}
Server = http://${WG_HOST}/wireloom-v3/\$arch

# --- Legacy Surface / Intel Nehalem–Ivy Bridge (strict x86-64-v2, ZERO AVX) ---
# [wireloom-v2]
# SigLevel = ${SIG_LEVEL}
# Server = http://${WG_HOST}/wireloom-v2/\$arch
#
# Step 3 (sync & install):
#   sudo pacman -Syu wireloom-core wireloom-viewer wireloom-ui-iced
#   # Optional additional desktop heads: wireloom-ui-gtk4 wireloom-ui-gpui wireloom-ui-qt6 wireloom-ui-avalonia
#   # Optional firewalld service (UDP 14900-14901):
#   #   sudo pacman -S wireloom-firewalld
#   #   sudo firewall-cmd --permanent --add-service=wireloom && sudo firewall-cmd --reload
#   systemctl --user enable --now wireloomd.service
EOF

echo ""
echo "Arch dual-microarchitecture repository ready at: ${OUT_DIR}"
echo "  wireloom-keyring : ${KEYRING_BASENAME}"
echo "  bootstrap src    : sha256 ${SRC_SHA256}"
echo "  bootstrap pkg    : sha256 ${PKG_SHA256}"
ls -lh "${OUT_DIR}/bootstrap" "${OUT_DIR}"/wireloom-*/x86_64/ 2>/dev/null || true
