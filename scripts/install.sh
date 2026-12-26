#!/usr/bin/env bash
set -euo pipefail

REPO="wenzhang1/notefork"
APP_NAME="NoteFork.app"
INSTALL_DIR="/Applications"
VERSION=""

usage() {
  cat <<EOF
NoteFork macOS Installer

Usage:
  curl -fsSL https://raw.githubusercontent.com/${REPO}/main/scripts/install.sh | bash
  curl -fsSL https://raw.githubusercontent.com/${REPO}/main/scripts/install.sh | bash -s -- [options]

Options:
  --version <tag>   Install a specific release tag (e.g. v0.1.0). Defaults to latest.
  --dir <path>      Target Applications directory (default: /Applications).
  -h, --help        Show this help message.
EOF
}

while [ $# -gt 0 ]; do
  case "$1" in
    --version)
      VERSION="${2:-}"
      shift 2
      ;;
    --dir)
      INSTALL_DIR="${2:-}"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

OS="$(uname -s)"
if [ "$OS" != "Darwin" ]; then
  echo "Error: NoteFork currently supports macOS only (detected: $OS)." >&2
  exit 1
fi

RAW_ARCH="$(uname -m)"
case "$RAW_ARCH" in
  arm64|aarch64) ARCH="aarch64" ;;
  x86_64) ARCH="x86_64" ;;
  *)
    echo "Error: Unsupported macOS architecture: $RAW_ARCH" >&2
    exit 1
    ;;
esac

if [ -n "$VERSION" ]; then
  case "$VERSION" in
    v*) ;;
    *) VERSION="v${VERSION}" ;;
  esac
  API_URL="https://api.github.com/repos/${REPO}/releases/tags/${VERSION}"
else
  API_URL="https://api.github.com/repos/${REPO}/releases/latest"
fi

echo "==> Checking NoteFork release (${VERSION:-latest}) for macOS ${ARCH}..."
RELEASE_JSON="$(curl -fsSL -H "Accept: application/vnd.github+json" "$API_URL")"

ASSET_URL="$(printf '%s' "$RELEASE_JSON" | grep -oE "https://github\.com/${REPO}/releases/download/[^\"]+_${ARCH}\.app\.tar\.gz" | head -n 1 || true)"
CHECKSUMS_URL="$(printf '%s' "$RELEASE_JSON" | grep -oE "https://github\.com/${REPO}/releases/download/[^\"]+/SHA256SUMS\.txt" | head -n 1 || true)"

if [ -z "$ASSET_URL" ]; then
  echo "Error: Could not find a macOS (${ARCH}) .app.tar.gz asset in the release." >&2
  echo "Check https://github.com/${REPO}/releases for available downloads." >&2
  exit 1
fi

ASSET_NAME="$(basename "$ASSET_URL")"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

echo "==> Downloading ${ASSET_NAME}..."
curl -fL --progress-bar "$ASSET_URL" -o "${TMP_DIR}/${ASSET_NAME}"

if [ -n "$CHECKSUMS_URL" ]; then
  echo "==> Verifying SHA256 checksum..."
  curl -fsSL "$CHECKSUMS_URL" -o "${TMP_DIR}/SHA256SUMS.txt"
  EXPECTED_SHA="$(grep " ${ASSET_NAME}\$" "${TMP_DIR}/SHA256SUMS.txt" | awk '{print $1}' | head -n 1 || true)"
  if [ -n "$EXPECTED_SHA" ]; then
    ACTUAL_SHA="$(shasum -a 256 "${TMP_DIR}/${ASSET_NAME}" | awk '{print $1}')"
    if [ "$EXPECTED_SHA" != "$ACTUAL_SHA" ]; then
      echo "Error: Checksum mismatch! Expected ${EXPECTED_SHA}, got ${ACTUAL_SHA}." >&2
      exit 1
    fi
    echo "    Checksum verified."
  fi
fi

echo "==> Extracting ${APP_NAME}..."
tar -xzf "${TMP_DIR}/${ASSET_NAME}" -C "$TMP_DIR"
if [ ! -d "${TMP_DIR}/${APP_NAME}" ]; then
  echo "Error: Archive did not contain ${APP_NAME}." >&2
  exit 1
fi

if [ ! -w "$INSTALL_DIR" ]; then
  if [ "$INSTALL_DIR" = "/Applications" ]; then
    INSTALL_DIR="${HOME}/Applications"
    mkdir -p "$INSTALL_DIR"
    echo "==> /Applications is not writable without sudo; installing to ${INSTALL_DIR}"
  else
    echo "Error: Target directory ${INSTALL_DIR} is not writable." >&2
    exit 1
  fi
fi

TARGET_APP="${INSTALL_DIR}/${APP_NAME}"
if pgrep -x "NoteFork" >/dev/null 2>&1; then
  echo "==> Closing running NoteFork instance..."
  osascript -e 'tell application "NoteFork" to quit' >/dev/null 2>&1 || true
  sleep 1
fi

echo "==> Installing to ${TARGET_APP}..."
rm -rf "$TARGET_APP"
mv "${TMP_DIR}/${APP_NAME}" "$TARGET_APP"
xattr -cr "$TARGET_APP" 2>/dev/null || true
if ! codesign -dv "$TARGET_APP" 2>&1 | grep -q "Authority=Developer ID Application"; then
  tccutil reset Accessibility com.notefork.app >/dev/null 2>&1 || true
fi

echo ""
echo "NoteFork installed successfully at: ${TARGET_APP}"
echo ""
echo "Next steps:"
echo "  1. Open NoteFork:  open \"${TARGET_APP}\""
echo "  2. Press Option+Space anywhere to summon the overlay."
echo "  3. (Optional) Grant Accessibility permission for auto-paste:"
echo "     System Settings -> Privacy & Security -> Accessibility -> NoteFork"
