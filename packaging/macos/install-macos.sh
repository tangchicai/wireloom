#!/usr/bin/env bash
# WireLoom macOS Apple Silicon (osx-arm64, .NET 11 Framework-Dependent) Installer & Updater
#
# Install or update:
#   curl -fsSL http://10.240.0.2:8088/releases/install-macos.sh | bash
#
# Uninstall cleanly:
#   curl -fsSL http://10.240.0.2:8088/releases/uninstall-macos.sh | bash
#
# Non-invasive design:
# - Installs strictly as one self-contained app bundle: ~/Applications/WireLoom.app
# - Uses the native arm64 apphost executable directly (zero shell wrapper scripts).
# - Does NOT touch ~/.zshrc, LaunchAgents, PATH, or auto-start wireloomd (user starts wireloomd directly, matching Linux).

set -euo pipefail

REPO_BASE="${WIRELOOM_RELEASE_BASE:-http://10.240.0.2:8088/releases}"
FORCE="${WIRELOOM_FORCE_UPDATE:-0}"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "ERROR: This installer is for macOS (Darwin)." >&2
  exit 1
fi

APP_BUNDLE="${HOME}/Applications/WireLoom.app"
MACOS_DIR="${APP_BUNDLE}/Contents/MacOS"
VERSION_FILE="${APP_BUNDLE}/Contents/Resources/version.txt"
MANIFEST_URL="${REPO_BASE}/osx-arm64/manifest.json"

mkdir -p "${HOME}/Applications"

echo "==> Checking ${MANIFEST_URL} ..."
MANIFEST_JSON="$(curl -fsSL --connect-timeout 15 "${MANIFEST_URL}")"

parse_json_field() {
  local key="$1"
  python3 -c 'import json,sys; d=json.loads(sys.stdin.read()); print(d.get(sys.argv[1], ""))' "${key}" <<< "${MANIFEST_JSON}"
}

TARGET_VERSION="$(parse_json_field version)"
ARCHIVE_NAME="$(parse_json_field archive)"
EXPECTED_SHA="$(parse_json_field sha256 | tr '[:upper:]' '[:lower:]')"
[[ -n "${TARGET_VERSION}" && -n "${ARCHIVE_NAME}" && -n "${EXPECTED_SHA}" ]] || {
  echo "ERROR: Invalid manifest JSON from ${MANIFEST_URL}" >&2
  exit 1
}

CURRENT_VERSION=""
if [[ -f "${VERSION_FILE}" ]]; then
  CURRENT_VERSION="$(tr -d '[:space:]' < "${VERSION_FILE}")"
fi

if [[ "${FORCE}" != "1" && "${CURRENT_VERSION}" == "${TARGET_VERSION}" && -x "${MACOS_DIR}/WireLoom.Avalonia" ]]; then
  echo "==> WireLoom ${TARGET_VERSION} is already up to date."
  exit 0
fi

echo "==> Installing/Updating WireLoom: '${CURRENT_VERSION:-none}' -> '${TARGET_VERSION}' (${ARCHIVE_NAME})"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/wireloom-macos-install.XXXXXX")"
trap 'rm -rf "${TMP_DIR}"' EXIT

ARCHIVE_PATH="${TMP_DIR}/${ARCHIVE_NAME}"
curl -fSL --connect-timeout 20 "${REPO_BASE}/osx-arm64/${ARCHIVE_NAME}" -o "${ARCHIVE_PATH}"
ACTUAL_SHA="$(shasum -a 256 "${ARCHIVE_PATH}" | awk '{print tolower($1)}')"
if [[ "${ACTUAL_SHA}" != "${EXPECTED_SHA}" ]]; then
  echo "ERROR: SHA256 mismatch! expected=${EXPECTED_SHA} actual=${ACTUAL_SHA}" >&2
  exit 1
fi
echo "==> SHA256 verified: ${ACTUAL_SHA}"

STAGE_BUNDLE="${TMP_DIR}/WireLoom.app"
mkdir -p "${STAGE_BUNDLE}/Contents/MacOS" "${STAGE_BUNDLE}/Contents/Resources"
tar -xzf "${ARCHIVE_PATH}" -C "${STAGE_BUNDLE}/Contents/MacOS"

# Preserve locally-built arm64 binaries if the archive does not include them
for bin in wireloomd wireloom-cli wireloom-viewer wireloom-ui-iced wireloom-ui-gpui wireloom-ui-qt6; do
  if [[ ! -f "${STAGE_BUNDLE}/Contents/MacOS/${bin}" && -x "${MACOS_DIR}/${bin}" ]]; then
    cp -p "${MACOS_DIR}/${bin}" "${STAGE_BUNDLE}/Contents/MacOS/${bin}"
  fi
done

chmod +x "${STAGE_BUNDLE}/Contents/MacOS/WireLoom.Avalonia"
chmod +x "${STAGE_BUNDLE}/Contents/MacOS/wireloomd" \
  "${STAGE_BUNDLE}/Contents/MacOS/wireloom-cli" \
  "${STAGE_BUNDLE}/Contents/MacOS/wireloom-viewer" \
  "${STAGE_BUNDLE}/Contents/MacOS/wireloom-ui-iced" \
  "${STAGE_BUNDLE}/Contents/MacOS/wireloom-ui-gpui" \
  "${STAGE_BUNDLE}/Contents/MacOS/wireloom-ui-qt6" 2>/dev/null || true
printf '%s' "${TARGET_VERSION}" > "${STAGE_BUNDLE}/Contents/Resources/version.txt"

cat > "${STAGE_BUNDLE}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>WireLoom</string>
  <key>CFBundleDisplayName</key>
  <string>WireLoom</string>
  <key>CFBundleIdentifier</key>
  <string>org.wireloom.ui.avalonia</string>
  <key>CFBundleVersion</key>
  <string>${TARGET_VERSION}</string>
  <key>CFBundleShortVersionString</key>
  <string>${TARGET_VERSION}</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleExecutable</key>
  <string>WireLoom.Avalonia</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
</dict>
</plist>
EOF

pkill -x WireLoom.Avalonia 2>/dev/null || true
pkill -x wireloomd 2>/dev/null || true
sleep 0.2

rm -rf "${APP_BUNDLE}"
mv "${STAGE_BUNDLE}" "${APP_BUNDLE}"

echo ""
echo "WireLoom ${TARGET_VERSION} installed to ${APP_BUNDLE}"
echo "  GUI    : open -a '${APP_BUNDLE}'"
echo "  Daemon : '${APP_BUNDLE}/Contents/MacOS/wireloomd' (start manually when needed)"
echo "  Update : curl -fsSL ${REPO_BASE}/install-macos.sh | bash"
echo "  Remove : curl -fsSL ${REPO_BASE}/uninstall-macos.sh | bash"
if [[ ! -x "${APP_BUNDLE}/Contents/MacOS/wireloomd" ]]; then
  echo ""
  echo "NOTE: Native arm64 'wireloomd' is not bundled in this archive yet."
  echo "      Build it once on Apple Silicon with: ./packaging/macos/build-macos-core.sh"
fi
