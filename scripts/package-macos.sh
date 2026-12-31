#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/.."
profile=${1:-release}
case "$profile" in
    debug|release) ;;
    *) echo "Usage: $0 [debug|release]" >&2; exit 2 ;;
esac

identity=${RUMMIO_SIGN_IDENTITY:-}
if [[ -z "$identity" ]]; then
    identity=$(security find-identity -p codesigning |
        awk '/"Rummio Local Development"/ { print $2 }' | sort -u)
fi
if [[ -z "$identity" || "$identity" == *$'\n'* ]]; then
    echo "Set RUMMIO_SIGN_IDENTITY to a signing certificate fingerprint." >&2
    exit 1
fi

dir="${CARGO_TARGET_DIR:-target}/$profile"
app="$dir/Rummio.app"
plist=apps/desktop/Info.plist
id=$(plutil -extract CFBundleIdentifier raw "$plist")
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$plist" "$app/Contents/Info.plist"
cp design/macos/Rummio.icns "$app/Contents/Resources/"
cp "$dir/rummio" "$dir/rummio-mcp" "$app/Contents/MacOS/"
codesign --force --sign "$identity" --timestamp=none --identifier "$id.mcp" "$app/Contents/MacOS/rummio-mcp"
codesign --force --sign "$identity" --timestamp=none "$app"
codesign --verify --strict --deep "$app"
echo "$app"
