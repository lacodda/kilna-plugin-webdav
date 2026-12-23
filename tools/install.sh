#!/bin/sh
# kilna-plugin-webdav installer for macOS and Linux:
#   curl -fsSL https://raw.githubusercontent.com/lacodda/kilna-plugin-webdav/main/tools/install.sh | sh
set -eu

REPO="lacodda/kilna-plugin-webdav"

case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) TARGET="x86_64-unknown-linux-gnu"; HOME_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/com.lacodda.kilna" ;;
    Darwin-arm64) TARGET="aarch64-apple-darwin"; HOME_DIR="$HOME/Library/Application Support/com.lacodda.kilna" ;;
    MINGW*|MSYS*|CYGWIN*)
        echo "This is the macOS/Linux installer, but you are on Windows ($(uname -s))." >&2
        echo "Install with PowerShell instead:" >&2
        echo "  irm https://raw.githubusercontent.com/$REPO/main/tools/install.ps1 | iex" >&2
        exit 1
        ;;
    *)
        echo "No prebuilt binary for $(uname -s)/$(uname -m); build it with: cargo install --git https://github.com/$REPO" >&2
        exit 1
        ;;
esac

# The tag comes from the /releases/latest redirect rather than the REST API:
# unauthenticated API calls are capped at 60 per hour per IP.
# KILNA_PLUGIN_WEBDAV_VERSION pins a specific release.
TAG="${KILNA_PLUGIN_WEBDAV_VERSION:-}"
if [ -z "$TAG" ]; then
    LOCATION=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$REPO/releases/latest" || true)
    TAG="${LOCATION##*/}"
fi
case "$TAG" in
    v[0-9]*) ;;
    *)
        echo "Cannot resolve the latest release of $REPO - set KILNA_PLUGIN_WEBDAV_VERSION to a tag like v0.1.0" >&2
        exit 1
        ;;
esac

NAME="kilna-plugin-webdav-$TAG-$TARGET"
URL="https://github.com/$REPO/releases/download/$TAG/$NAME.tar.gz"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

echo "Downloading $URL"
curl -fsSL "$URL" | tar xz -C "$TMP"
BIN=$(find "$TMP" -type f -name kilna-plugin-webdav | head -n 1)
[ -n "$BIN" ] || { echo "The release archive holds no kilna-plugin-webdav" >&2; exit 1; }

# kilna looks for plugins in the plugins folder beside its workspace.
DIR="${KILNA_PLUGIN_WEBDAV_DIR:-$HOME_DIR/plugins}"
mkdir -p "$DIR"
install -m 755 "$BIN" "$DIR/kilna-plugin-webdav"
echo "Installed kilna-plugin-webdav $TAG to $DIR/kilna-plugin-webdav"
echo "In kilna, choose WebDAV under Settings > Files > Cloud."
