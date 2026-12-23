#!/usr/bin/env bash
set -euo pipefail

# Builds a clickable macOS Siphonix.app launcher in /Applications (or custom OUTPUT_DIR).
# The app opens Terminal, auto-updates the siphonix binary from GitHub Releases, and runs it.
#
# Usage:
#   ./scripts/build_macos_app.sh [path/to/logo.png]
#
# Environment overrides:
#   OUTPUT_DIR=/Applications   (default: /Applications)
#   INSTALL_DIR=$HOME/.local/bin (where the auto-updated siphonix binary is stored)
#   GITHUB_REPO=cp099/Siphonix

ICON_PNG="${1:-}"
OUTPUT_DIR="${OUTPUT_DIR:-/Applications}"
APP_NAME="Siphonix"
APP_BUNDLE="${OUTPUT_DIR}/${APP_NAME}.app"
CONTENTS_DIR="${APP_BUNDLE}/Contents"
MACOS_DIR="${CONTENTS_DIR}/MacOS"
RESOURCES_DIR="${CONTENTS_DIR}/Resources"
INSTALL_DIR="${INSTALL_DIR:-$HOME/.local/bin}"
GITHUB_REPO="${GITHUB_REPO:-cp099/Siphonix}"

echo "Building ${APP_BUNDLE}..."

rm -rf "${APP_BUNDLE}"
mkdir -p "${MACOS_DIR}" "${RESOURCES_DIR}"

# Convert optional PNG logo (or bundled assets/siphonix-icon.png) into macOS .icns
ICON_KEY=""
ICON_TEMP=""
if [ -z "${ICON_PNG}" ]; then
    SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
    if [ -f "${SCRIPT_DIR}/../assets/siphonix-icon.png" ]; then
        ICON_PNG="${SCRIPT_DIR}/../assets/siphonix-icon.png"
    else
        ICON_TEMP="$(mktemp -t siphonix-icon).png"
        if curl -fsSL --max-time 15 "https://raw.githubusercontent.com/${GITHUB_REPO}/main/assets/siphonix-icon.png" -o "${ICON_TEMP}" 2>/dev/null; then
            ICON_PNG="${ICON_TEMP}"
        else
            rm -f "${ICON_TEMP}"
            ICON_TEMP=""
        fi
    fi
fi

if [ -n "${ICON_PNG}" ]; then
    if [ ! -f "${ICON_PNG}" ]; then
        echo "Error: Icon file not found: ${ICON_PNG}" >&2
        exit 1
    fi
    if command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
        TMP_ICONSET="$(mktemp -d)/siphonix.iconset"
        mkdir -p "${TMP_ICONSET}"
        for size in 16 32 128 256 512; do
            sips -z "${size}" "${size}" "${ICON_PNG}" --out "${TMP_ICONSET}/icon_${size}x${size}.png" >/dev/null
            double=$((size * 2))
            sips -z "${double}" "${double}" "${ICON_PNG}" --out "${TMP_ICONSET}/icon_${size}x${size}@2x.png" >/dev/null
        done
        iconutil -c icns "${TMP_ICONSET}" -o "${RESOURCES_DIR}/siphonix.icns"
        rm -rf "$(dirname "${TMP_ICONSET}")"
        ICON_KEY=$'    <key>CFBundleIconFile</key>\n    <string>siphonix</string>'
        echo "  Added Siphonix app icon"
    else
        echo "  Warning: sips/iconutil not found; skipping icon conversion."
    fi
fi
[ -n "${ICON_TEMP}" ] && rm -f "${ICON_TEMP}"

# Info.plist
cat > "${CONTENTS_DIR}/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>${APP_NAME}</string>
    <key>CFBundleDisplayName</key>
    <string>${APP_NAME}</string>
    <key>CFBundleIdentifier</key>
    <string>com.cp099.siphonix.launcher</string>
    <key>CFBundleVersion</key>
    <string>1.0.0</string>
    <key>CFBundleShortVersionString</key>
    <string>1.0.0</string>
    <key>CFBundleExecutable</key>
    <string>${APP_NAME}</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
${ICON_KEY}
</dict>
</plist>
EOF

# Runtime helper script executed inside Terminal.app
cat > "${RESOURCES_DIR}/launch.sh" <<EOF
#!/usr/bin/env bash
set -u

export PATH="/opt/homebrew/bin:/usr/local/bin:\$HOME/.local/bin:\$PATH"

REPO="${GITHUB_REPO}"
INSTALL_DIR="${INSTALL_DIR}"
BIN_PATH="\${INSTALL_DIR}/siphonix"
DATA_DIR="\$HOME/.siphonix"
VERSION_FILE="\${DATA_DIR}/installed_version"

mkdir -p "\${INSTALL_DIR}" "\${DATA_DIR}"

# Detect Mac architecture
case "\$(uname -m)" in
    arm64)  ARCH="arm64" ;;
    x86_64) ARCH="x86_64" ;;
    *)      ARCH="\$(uname -m)" ;;
esac

# Check GitHub Releases for latest version via redirect header (avoids API rate limits)
LATEST_URL="\$(curl -fsSL -o /dev/null -w '%{url_effective}' --max-time 8 "https://github.com/\${REPO}/releases/latest" 2>/dev/null || echo "")"
LATEST_TAG=""
case "\${LATEST_URL}" in
    */releases/tag/*) LATEST_TAG="\${LATEST_URL##*/releases/tag/}" ;;
esac
CURRENT_TAG="\$(cat "\${VERSION_FILE}" 2>/dev/null || echo "")"

if [ -n "\${LATEST_TAG}" ] && { [ ! -x "\${BIN_PATH}" ] || [ "\${LATEST_TAG}" != "\${CURRENT_TAG}" ]; }; then
    echo "Updating Siphonix to \${LATEST_TAG}..."
    ASSET_NAME="siphonix-\${LATEST_TAG}-macos-\${ARCH}.tar.gz"
    URL="https://github.com/\${REPO}/releases/download/\${LATEST_TAG}/\${ASSET_NAME}"
    TMP_DIR="\$(mktemp -d)"
    if curl -fsSL --max-time 60 "\${URL}" -o "\${TMP_DIR}/\${ASSET_NAME}"; then
        tar -xzf "\${TMP_DIR}/\${ASSET_NAME}" -C "\${TMP_DIR}"
        EXTRACTED="\${TMP_DIR}/siphonix-\${LATEST_TAG}-macos-\${ARCH}/siphonix"
        if [ -f "\${EXTRACTED}" ]; then
            mv "\${EXTRACTED}" "\${BIN_PATH}"
            chmod +x "\${BIN_PATH}"
            xattr -d com.apple.quarantine "\${BIN_PATH}" 2>/dev/null || true
            echo "\${LATEST_TAG}" > "\${VERSION_FILE}"
            echo "Updated Siphonix to \${LATEST_TAG}!"
        fi
    else
        echo "Could not download \${ASSET_NAME} (continuing with existing version if installed)."
    fi
    rm -rf "\${TMP_DIR}"
fi

# Verify dependencies
if ! command -v yt-dlp >/dev/null 2>&1 || ! command -v ffmpeg >/dev/null 2>&1; then
    echo ""
    echo "Missing required tools (yt-dlp and/or ffmpeg)."
    echo "Install them once with: brew install yt-dlp ffmpeg"
    echo ""
    read -r -p "Press Enter to close..." _
    exit 1
fi

if [ ! -x "\${BIN_PATH}" ]; then
    echo ""
    echo "Siphonix binary not found at \${BIN_PATH}."
    echo "Make sure you have internet access and a macOS release exists on GitHub."
    echo ""
    read -r -p "Press Enter to close..." _
    exit 1
fi

clear
exec "\${BIN_PATH}"
EOF
chmod +x "${RESOURCES_DIR}/launch.sh"

# App executable: opens Terminal.app and runs launch.sh
cat > "${MACOS_DIR}/${APP_NAME}" <<EOF
#!/usr/bin/env bash
LAUNCH_SCRIPT="\$(cd "\$(dirname "\$0")/../Resources" && pwd)/launch.sh"
osascript -e "tell application \"Terminal\" to activate" -e "tell application \"Terminal\" to do script \"'\${LAUNCH_SCRIPT}'\""
EOF
chmod +x "${MACOS_DIR}/${APP_NAME}"

# Remove quarantine flag on the generated app bundle
xattr -dr com.apple.quarantine "${APP_BUNDLE}" 2>/dev/null || true

echo "Done! Installed: ${APP_BUNDLE}"
echo "You can now search 'Siphonix' in Spotlight or drag it to the Dock."
