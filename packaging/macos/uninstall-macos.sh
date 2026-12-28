#!/usr/bin/env bash
# WireLoom macOS Uninstaller
# Completely undoes every modification made by install-macos.sh (including any legacy artifacts).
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
LEGACY_APP_SUPPORT="${HOME}/Library/Application Support/WireLoom"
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

if [[ -d "${LEGACY_APP_SUPPORT}" ]]; then
  rm -rf "${LEGACY_APP_SUPPORT}"
  echo "  Removed legacy directory: ${LEGACY_APP_SUPPORT}"
fi

for shim in wireloom wireloom-update wireloom-cli; do
  if [[ -e "${LEGACY_BIN_DIR}/${shim}" || -L "${LEGACY_BIN_DIR}/${shim}" ]]; then
    rm -f "${LEGACY_BIN_DIR}/${shim}"
    echo "  Removed legacy shim: ${LEGACY_BIN_DIR}/${shim}"
  fi
done

if [[ "${PURGE_DATA}" == "1" ]]; then
  for data_dir in \
    "${HOME}/Library/Application Support/wireloom" \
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
