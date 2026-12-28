#!/usr/bin/env bash
# WireLoom Cross-Platform Framework-Dependent (.NET 11) Release Publisher
#
# Uses native RID-specific `dotnet publish -r <rid> --no-self-contained -p:DebugType=None -p:DebugSymbols=false -p:UseAppHost=true`
# (zero manual runtime/pdb pruning) to publish clean bundles + manifests + non-invasive install/uninstall scripts
# for Windows x64 (`win-x64`) and macOS Apple Silicon (`osx-arm64`).

set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/../.." && pwd)"

OUT_DIR="${REPO_ROOT}/dist/releases"
VERSION="$(awk -F'"' '/^version *= *"/ {print $2; exit}' "${REPO_ROOT}/Cargo.toml")-$(awk -F'=' '/^pkgrel=/ {print $2; exit}' "${REPO_ROOT}/packaging/arch/v3/PKGBUILD")"
WIN_CORE_DIR=""
MACOS_CORE_DIR=""
NUGET_DIR="${WIRELOOM_NUGET_PACKAGES:-${NUGET_PACKAGES:-${HOME}/.nuget/packages}}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --out) OUT_DIR="$2"; shift 2 ;;
    --version) VERSION="$2"; shift 2 ;;
    --win-core-dir) WIN_CORE_DIR="$2"; shift 2 ;;
    --macos-core-dir) MACOS_CORE_DIR="$2"; shift 2 ;;
    --nuget-dir) NUGET_DIR="$2"; shift 2 ;;
    *) echo "Unknown option: $1" >&2; exit 1 ;;
  esac
done

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/wireloom-cross-rel.XXXXXX")"
trap 'rm -rf "${WORK_DIR}"' EXIT

export DOTNET_CLI_TELEMETRY_OPTOUT=1
export DOTNET_NOLOGO=1
export DOTNET_SKIP_FIRST_TIME_EXPERIENCE=1
export DOTNET_CLI_HOME="${WORK_DIR}/.dotnet-home"
export XDG_RUNTIME_DIR="${WORK_DIR}/.xdg-runtime"
mkdir -p "${DOTNET_CLI_HOME}" "${XDG_RUNTIME_DIR}"
chmod 700 "${XDG_RUNTIME_DIR}"

DOTNET_RESTORE_EXTRA=()
if [[ -d "${NUGET_DIR}" ]]; then
  export NUGET_PACKAGES="${NUGET_DIR}"
  DOTNET_RESTORE_EXTRA+=(--source "${NUGET_DIR}")
fi

CSPROJ="${REPO_ROOT}/clients/avalonia/src/WireLoom.Avalonia/WireLoom.Avalonia.csproj"

mkdir -p "${OUT_DIR}/win-x64" "${OUT_DIR}/osx-arm64"
cp -f "${REPO_ROOT}/packaging/windows/install-windows.ps1" "${OUT_DIR}/install-windows.ps1"
cp -f "${REPO_ROOT}/packaging/windows/uninstall-windows.ps1" "${OUT_DIR}/uninstall-windows.ps1"
cp -f "${REPO_ROOT}/packaging/macos/install-macos.sh" "${OUT_DIR}/install-macos.sh"
cp -f "${REPO_ROOT}/packaging/macos/uninstall-macos.sh" "${OUT_DIR}/uninstall-macos.sh"
chmod 755 "${OUT_DIR}/install-macos.sh" "${OUT_DIR}/uninstall-macos.sh"

NOW_UTC="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
GIT_SHA="${WIRELOOM_GIT_SHA:-$(git -C "${REPO_ROOT}" rev-parse --short=7 HEAD 2>/dev/null || echo release)}"

# ------------------------------------------------------------------------------
# 1. Windows x64 (`win-x64`) native RID framework-dependent publish
# ------------------------------------------------------------------------------
WIN_STAGE="${WORK_DIR}/win-x64"
echo "==> Publishing Avalonia 12 for win-x64 (.NET 11 framework-dependent, apphost, zero PDB)..."
dotnet restore "${CSPROJ}" -r win-x64 "${DOTNET_RESTORE_EXTRA[@]}"
dotnet publish "${CSPROJ}" -c Release -r win-x64 --no-restore --no-self-contained \
  -p:DebugType=None -p:DebugSymbols=false -p:CopyOutputSymbolsToPublishDirectory=false -p:UseAppHost=true \
  -p:InformationalVersion="${VERSION}+${GIT_SHA}" -o "${WIN_STAGE}"

if find "${WIN_STAGE}" -iname '*.pdb' | grep -q .; then
  echo "ERROR: .pdb file leaked into win-x64 Avalonia publish output!" >&2
  find "${WIN_STAGE}" -iname '*.pdb' >&2
  exit 1
fi

WIN_HAS_CORE="false"
WIN_GUIS=('"avalonia"')
if [[ -n "${WIN_CORE_DIR}" && -d "${WIN_CORE_DIR}" ]]; then
  for exe in wireloomd.exe wireloom-cli.exe wireloom-viewer.exe wireloom-ui-iced.exe wireloom-ui-gpui.exe wireloom-ui-qt6.exe; do
    if [[ -f "${WIN_CORE_DIR}/${exe}" ]]; then
      cp -f "${WIN_CORE_DIR}/${exe}" "${WIN_STAGE}/${exe}"
      [[ "${exe}" == "wireloomd.exe" ]] && WIN_HAS_CORE="true"
      [[ "${exe}" == "wireloom-ui-iced.exe" ]] && WIN_GUIS+=('"iced"')
      [[ "${exe}" == "wireloom-ui-gpui.exe" ]] && WIN_GUIS+=('"gpui"')
      [[ "${exe}" == "wireloom-ui-qt6.exe" ]] && WIN_GUIS+=('"qt6"')
    fi
  done
  if [[ -d "${WIN_CORE_DIR}/qt6-runtime" ]]; then
    cp -a "${WIN_CORE_DIR}/qt6-runtime/." "${WIN_STAGE}/"
  fi
fi
WIN_GUIS_JSON="$(IFS=,; echo "[${WIN_GUIS[*]}]")"

WIN_ARCHIVE="wireloom-win-x64-${VERSION}.zip"
WIN_ZIP_PATH="${OUT_DIR}/win-x64/${WIN_ARCHIVE}"
rm -f "${WIN_ZIP_PATH}"
python3 - "${WIN_STAGE}" "${WIN_ZIP_PATH}" <<'PY'
import os, sys, zipfile
src, dst = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(dst, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as zf:
    for root, _, files in os.walk(src):
        for fn in sorted(files):
            full = os.path.join(root, fn)
            rel = os.path.relpath(full, src)
            zf.write(full, rel)
PY

WIN_SHA="$(sha256sum "${WIN_ZIP_PATH}" | awk '{print $1}')"
printf '%s  %s\n' "${WIN_SHA}" "${WIN_ARCHIVE}" > "${WIN_ZIP_PATH}.sha256"
cat > "${OUT_DIR}/win-x64/manifest.json" <<EOF
{
  "version": "${VERSION}",
  "platform": "win-x64",
  "deployment": "framework-dependent-net11",
  "includes_core_daemon": ${WIN_HAS_CORE},
  "included_guis": ${WIN_GUIS_JSON},
  "archive": "${WIN_ARCHIVE}",
  "sha256": "${WIN_SHA}",
  "published_utc": "${NOW_UTC}"
}
EOF

# ------------------------------------------------------------------------------
# 2. macOS Apple Silicon (`osx-arm64`) native RID framework-dependent publish
# ------------------------------------------------------------------------------
MAC_STAGE="${WORK_DIR}/osx-arm64"
echo "==> Publishing Avalonia 12 for osx-arm64 (.NET 11 framework-dependent, apphost, zero PDB)..."
dotnet restore "${CSPROJ}" -r osx-arm64 "${DOTNET_RESTORE_EXTRA[@]}"
dotnet publish "${CSPROJ}" -c Release -r osx-arm64 --no-restore --no-self-contained \
  -p:DebugType=None -p:DebugSymbols=false -p:CopyOutputSymbolsToPublishDirectory=false -p:UseAppHost=true \
  -p:InformationalVersion="${VERSION}+${GIT_SHA}" -o "${MAC_STAGE}"

if find "${MAC_STAGE}" -iname '*.pdb' | grep -q .; then
  echo "ERROR: .pdb file leaked into osx-arm64 Avalonia publish output!" >&2
  find "${MAC_STAGE}" -iname '*.pdb' >&2
  exit 1
fi

MAC_HAS_CORE="false"
MAC_GUIS=('"avalonia"')
if [[ -z "${MACOS_CORE_DIR}" && -d "${OUT_DIR}/osx-arm64/core" ]]; then
  MACOS_CORE_DIR="${OUT_DIR}/osx-arm64/core"
fi
if [[ -n "${MACOS_CORE_DIR}" && -d "${MACOS_CORE_DIR}" ]]; then
  for bin in wireloomd wireloom-cli wireloom-viewer wireloom-ui-iced wireloom-ui-gpui wireloom-ui-qt6; do
    if [[ -f "${MACOS_CORE_DIR}/${bin}" ]]; then
      cp -f "${MACOS_CORE_DIR}/${bin}" "${MAC_STAGE}/${bin}"
      chmod +x "${MAC_STAGE}/${bin}"
      [[ "${bin}" == "wireloomd" ]] && MAC_HAS_CORE="true"
      [[ "${bin}" == "wireloom-ui-iced" ]] && MAC_GUIS+=('"iced"')
      [[ "${bin}" == "wireloom-ui-gpui" ]] && MAC_GUIS+=('"gpui"')
      [[ "${bin}" == "wireloom-ui-qt6" ]] && MAC_GUIS+=('"qt6"')
    fi
  done
fi
MAC_GUIS_JSON="$(IFS=,; echo "[${MAC_GUIS[*]}]")"

MAC_ARCHIVE="wireloom-osx-arm64-${VERSION}.tar.gz"
MAC_TAR_PATH="${OUT_DIR}/osx-arm64/${MAC_ARCHIVE}"
rm -f "${MAC_TAR_PATH}"
tar -czf "${MAC_TAR_PATH}" -C "${MAC_STAGE}" .

MAC_SHA="$(sha256sum "${MAC_TAR_PATH}" | awk '{print $1}')"
printf '%s  %s\n' "${MAC_SHA}" "${MAC_ARCHIVE}" > "${MAC_TAR_PATH}.sha256"
cat > "${OUT_DIR}/osx-arm64/manifest.json" <<EOF
{
  "version": "${VERSION}",
  "platform": "osx-arm64",
  "deployment": "framework-dependent-net11",
  "includes_core_daemon": ${MAC_HAS_CORE},
  "included_guis": ${MAC_GUIS_JSON},
  "archive": "${MAC_ARCHIVE}",
  "sha256": "${MAC_SHA}",
  "published_utc": "${NOW_UTC}"
}
EOF

echo ""
echo "==> Cross-platform releases published to ${OUT_DIR}:"
ls -lh "${OUT_DIR}" "${OUT_DIR}/win-x64" "${OUT_DIR}/osx-arm64"
