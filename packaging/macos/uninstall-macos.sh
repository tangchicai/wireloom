#!/usr/bin/env bash
# WireLoom macOS Uninstaller
# Completely undoes every modification made by install-macos.sh (including any legacy artifacts),
# while strictly preserving user database & Ed25519 identity in ~/Library/Application Support/wireloom
# unless --purge-data is explicitly passed.
#
# Usage:
#   curl -fsSL http://10.240.0.2:8088/releases/uninstall-macos.sh | bash
#   curl -fsSL http://10.240.0.2:8088/releases/uninstall-macos.sh | bash -s -- --purge-data

set -euo pipefail

PURGE_DATA="0"
for arg in "$@"; do
  case "${arg}" in
    --purge-data) PURGE_DATA="1" ;;
    *) echo "Unknown option: ${arg}" >&2; exit 1 ;;
  esac
done

APP_BUNDLE="${HOME}/Applications/WireLoom.app"
LEGACY_LAUNCH_AGENT="${HOME}/Library/LaunchAgents/org.wireloom.wireloomd.plist"
DATA_APP_SUPPORT="${HOME}/Library/Application Support/wireloom"
LEGACY_BIN_DIR="${HOME}/.local/bin"

echo "==> Stopping running WireLoom processes..."
if [[ -f "${LEGACY_LAUNCH_AGENT}" ]]; then
  launchctl bootout "gui/$(id -u)" "${LEGACY_LAUNCH_AGENT}" 2>/dev/null || true
  rm -f "${LEGACY_LAUNCH_AGENT}"
  echo "  Removed legacy LaunchAgent: ${LEGACY_LAUNCH_AGENT}"
fi
pkill -x WireLoom.Avalonia 2>/dev/null || true
pkill -x wireloomd 2>/dev/null || true
sleep 0.2

if [[ -d "${APP_BUNDLE}" ]]; then
  rm -rf "${APP_BUNDLE}"
  echo "  Removed: ${APP_BUNDLE}"
fi

# Note: macOS APFS is case-insensitive by default, so "Application Support/WireLoom" == "Application Support/wireloom"
# (which holds wireloom.db & Ed25519 keys). Only remove legacy binary subdirs without touching user data!
if [[ "${PURGE_DATA}" != "1" && -d "${DATA_APP_SUPPORT}" ]]; then
  for legacy_sub in bin app; do
    if [[ -d "${DATA_APP_SUPPORT}/${legacy_sub}" ]]; then
      rm -rf "${DATA_APP_SUPPORT}/${legacy_sub}"
      echo "  Removed legacy program dir: ${DATA_APP_SUPPORT}/${legacy_sub}"
    fi
  done
  rm -f "${DATA_APP_SUPPORT}/version.txt" 2>/dev/null || true
fi

for shim in wireloom wireloom-update wireloom-cli; do
  if [[ -e "${LEGACY_BIN_DIR}/${shim}" || -L "${LEGACY_BIN_DIR}/${shim}" ]]; then
    rm -f "${LEGACY_BIN_DIR}/${shim}"
    echo "  Removed legacy shim: ${LEGACY_BIN_DIR}/${shim}"
  fi
done

if [[ "${PURGE_DATA}" == "1" ]]; then
  for data_dir in \
    "${DATA_APP_SUPPORT}" \
    "${HOME}/.config/wireloom" \
    "${HOME}/.local/share/wireloom"
  do
    if [[ -d "${data_dir}" ]]; then
      rm -rf "${data_dir}"
      echo "  Purged user data: ${data_dir}"
    fi
  done
fi

echo ""
echo "WireLoom has been completely uninstalled."
if [[ "${PURGE_DATA}" != "1" ]]; then
  echo "User data & identity preserved in: ${DATA_APP_SUPPORT}"
fi
