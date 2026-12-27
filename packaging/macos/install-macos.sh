#!/usr/bin/env bash
# WireLoom macOS Apple Silicon (M1/M2/M3/M4, .NET 11 Framework-Dependent) One-Command Installer & Updater
#
# First-time install (Terminal):
#   curl -fsSL http://10.240.0.2:8088/releases/install-macos.sh | bash
#
# Future updates (Terminal):
#   wireloom-update

set -euo pipefail

REPO_BASE="${WIRELOOM_RELEASE_BASE:-http://10.240.0.2:8088/releases}"
FORCE="${WIRELOOM_FORCE_UPDATE:-0}"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "ERROR: This installer is for macOS (Darwin)." >&2
  exit 1
fi

ARCH="$(uname -m)"
if [[ "${ARCH}" != "arm64" ]]; then
  echo "WARNING: Expected Apple Silicon (arm64), detected '${ARCH}'. Continuing with osx-arm64 bundle." >&2
fi

# 1. Verify .NET 11 runtime is installed
DOTNET_BIN="$(command -v dotnet || true)"
if [[ -z "${DOTNET_BIN}" ]]; then
  for candidate in /usr/local/share/dotnet/dotnet /opt/homebrew/bin/dotnet "${HOME}/.dotnet/dotnet"; do
    if [[ -x "${candidate}" ]]; then
      DOTNET_BIN="${candidate}"
      break
    fi
  done
fi
if [[ -z "${DOTNET_BIN}" ]]; then
  echo "ERROR: 'dotnet' not found. Please install .NET 11 Runtime for macOS arm64 first." >&2
  exit 1
fi
if ! "${DOTNET_BIN}" --list-runtimes | grep -q 'Microsoft\.NETCore\.App 11\.'; then
  echo "ERROR: .NET 11 runtime (Microsoft.NETCore.App 11.x) is required." >&2
  "${DOTNET_BIN}" --list-runtimes >&2 || true
  exit 1
fi

INSTALL_ROOT="${HOME}/Library/Application Support/WireLoom"
APP_DIR="${INSTALL_ROOT}/app"
VERSION_FILE="${INSTALL_ROOT}/version.txt"
APP_BUNDLE="${HOME}/Applications/WireLoom.app"
BIN_DIR="${HOME}/.local/bin"
LAUNCH_AGENT="${HOME}/Library/LaunchAgents/org.wireloom.wireloomd.plist"

mkdir -p "${INSTALL_ROOT}" "${HOME}/Applications" "${BIN_DIR}" "${HOME}/Library/LaunchAgents"

# 2. Fetch manifest.json
MANIFEST_URL="${REPO_BASE}/osx-arm64/manifest.json"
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

if [[ "${FORCE}" != "1" && "${CURRENT_VERSION}" == "${TARGET_VERSION}" && -f "${APP_DIR}/WireLoom.Avalonia.dll" ]]; then
  echo "==> WireLoom ${TARGET_VERSION} is already up to date!"
  exit 0
fi

echo "==> Installing/Updating WireLoom: '${CURRENT_VERSION:-none}' -> '${TARGET_VERSION}' (${ARCHIVE_NAME})"

# 3. Download and verify SHA256
TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/wireloom-macos-update.XXXXXX")"
trap 'rm -rf "${TMP_DIR}"' EXIT

ARCHIVE_PATH="${TMP_DIR}/${ARCHIVE_NAME}"
curl -fSL --connect-timeout 20 "${REPO_BASE}/osx-arm64/${ARCHIVE_NAME}" -o "${ARCHIVE_PATH}"
ACTUAL_SHA="$(shasum -a 256 "${ARCHIVE_PATH}" | awk '{print tolower($1)}')"
if [[ "${ACTUAL_SHA}" != "${EXPECTED_SHA}" ]]; then
  echo "ERROR: SHA256 mismatch! expected=${EXPECTED_SHA} actual=${ACTUAL_SHA}" >&2
  exit 1
fi
echo "==> SHA256 verified: ${ACTUAL_SHA}"

EXTRACT_DIR="${TMP_DIR}/extracted"
mkdir -p "${EXTRACT_DIR}"
tar -xzf "${ARCHIVE_PATH}" -C "${EXTRACT_DIR}"

# 4. Preserve locally-built wireloomd/wireloom-cli if the remote archive is UI-only
PRESERVE_CORE="${TMP_DIR}/preserve-core"
mkdir -p "${PRESERVE_CORE}"
for bin in wireloomd wireloom-cli; do
  if [[ ! -f "${EXTRACT_DIR}/${bin}" && -x "${APP_DIR}/${bin}" ]]; then
    cp -p "${APP_DIR}/${bin}" "${PRESERVE_CORE}/${bin}"
  fi
done

# Stop running daemon cleanly before swap (user DB in ~/Library/Application Support/wireloom is untouched)
launchctl bootout "gui/$(id -u)" "${LAUNCH_AGENT}" 2>/dev/null || true
pkill -x wireloomd 2>/dev/null || true
sleep 0.2

rm -rf "${APP_DIR}"
mv "${EXTRACT_DIR}" "${APP_DIR}"
for bin in wireloomd wireloom-cli; do
  if [[ -f "${PRESERVE_CORE}/${bin}" && ! -f "${APP_DIR}/${bin}" ]]; then
    mv "${PRESERVE_CORE}/${bin}" "${APP_DIR}/${bin}"
  fi
done
chmod +x "${APP_DIR}/wireloomd" "${APP_DIR}/wireloom-cli" 2>/dev/null || true
printf '%s' "${TARGET_VERSION}" > "${VERSION_FILE}"

# 5. Create native macOS ~/Applications/WireLoom.app bundle (Spotlight & Launchpad ready)
rm -rf "${APP_BUNDLE}"
mkdir -p "${APP_BUNDLE}/Contents/MacOS" "${APP_BUNDLE}/Contents/Resources"

cat > "${APP_BUNDLE}/Contents/Info.plist" <<EOF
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
  <string>WireLoom</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
</dict>
</plist>
EOF

cat > "${APP_BUNDLE}/Contents/MacOS/WireLoom" <<EOF
#!/usr/bin/env bash
set -euo pipefail
export PATH="/usr/local/share/dotnet:/opt/homebrew/bin:\${HOME}/.dotnet:\${PATH}"
APP_DIR="${APP_DIR}"
if [[ -x "\${APP_DIR}/wireloomd" ]] && ! pgrep -x wireloomd >/dev/null 2>&1; then
  nohup "\${APP_DIR}/wireloomd" >/dev/null 2>&1 &
  sleep 0.25
fi
cd "\${APP_DIR}"
exec "${DOTNET_BIN}" "\${APP_DIR}/WireLoom.Avalonia.dll" "\$@"
EOF
chmod +x "${APP_BUNDLE}/Contents/MacOS/WireLoom"

# 6. Install one-command updater & CLI shims in ~/.local/bin
cat > "${BIN_DIR}/wireloom-update" <<EOF
#!/usr/bin/env bash
set -euo pipefail
exec curl -fsSL "${REPO_BASE}/install-macos.sh" | bash
EOF
chmod +x "${BIN_DIR}/wireloom-update"

cat > "${BIN_DIR}/wireloom" <<EOF
#!/usr/bin/env bash
exec open -a "${APP_BUNDLE}" "\$@"
EOF
chmod +x "${BIN_DIR}/wireloom"

if [[ -x "${APP_DIR}/wireloom-cli" ]]; then
  ln -sf "${APP_DIR}/wireloom-cli" "${BIN_DIR}/wireloom-cli"
fi

# 7. Install LaunchAgent for zero-idle background wireloomd (if binary is present)
if [[ -x "${APP_DIR}/wireloomd" ]]; then
  cat > "${LAUNCH_AGENT}" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>org.wireloom.wireloomd</string>
  <key>ProgramArguments</key>
  <array>
    <string>${APP_DIR}/wireloomd</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>StandardOutPath</key>
  <string>/tmp/wireloomd.out.log</string>
  <key>StandardErrorPath</key>
  <string>/tmp/wireloomd.err.log</string>
</dict>
</plist>
EOF
  launchctl bootstrap "gui/$(id -u)" "${LAUNCH_AGENT}" 2>/dev/null || launchctl load -w "${LAUNCH_AGENT}" 2>/dev/null || true
fi

# Ensure ~/.local/bin is in zsh PATH for future terminals
if [[ -f "${HOME}/.zshrc" ]] && ! grep -q '\.local/bin' "${HOME}/.zshrc"; then
  printf '\nexport PATH="$HOME/.local/bin:$PATH"\n' >> "${HOME}/.zshrc"
fi

echo ""
echo "WireLoom ${TARGET_VERSION} installed successfully!"
echo "  App    : ${APP_BUNDLE} (open from Spotlight or run 'open -a WireLoom')"
echo "  Update : wireloom-update"
if [[ ! -x "${APP_DIR}/wireloomd" ]]; then
  echo ""
  echo "NOTE: Native arm64 'wireloomd' was not pre-bundled in this archive yet."
  echo "      Build it once on Apple Silicon with: ./packaging/macos/build-macos-core.sh"
  echo "      (Afterward 'wireloom-update' automatically preserves or upgrades it!)"
fi
