#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/.."
profile=${1:-compact}
case "$profile" in
    debug|release|compact) ;;
    --dmg) profile=compact ;;
    *) echo "Usage: $0 [debug|release|compact|--dmg]" >&2; exit 2 ;;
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

if [[ "$profile" == compact ]]; then
    cargo build --locked --profile compact -p rummio-desktop --features lance,iceberg
fi

build="${CARGO_TARGET_DIR:-target}/$profile"
dir="${RUMMIO_PACKAGE_DIR:-$build}"
mkdir -p "$dir"
stage=$(mktemp -d "$dir/package.XXXXXX")
mounted=false
detach_image() {
    local delay
    for delay in 0 1 2 4; do
        sleep "$delay"
        if hdiutil detach "$stage/mount" >/dev/null; then
            mounted=false
            return 0
        fi
    done
    return 1
}
cleanup() {
    if [[ "$mounted" == true ]]; then
        detach_image || return 1
    fi
    if [[ -d "$stage/previous.app" && ! -e "$dir/Rummio.app" ]]; then
        mv "$stage/previous.app" "$dir/Rummio.app" || return 1
    fi
    rm -rf "$stage"
}
trap cleanup EXIT

app="$stage/image/Rummio.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp apps/desktop/Info.plist "$app/Contents/"
cp apps/desktop/assets/macos/Rummio.icns "$app/Contents/Resources/"
cp LICENSE "$app/Contents/Resources/LICENSE.txt"
cp "$build/rummio" "$app/Contents/MacOS/"
# Existing agent configurations launch this name directly.
ln -s rummio "$app/Contents/MacOS/rummio-mcp"
codesign --force --sign "$identity" --timestamp=none "$app"
codesign --verify --strict --deep "$app"

if [[ "${1:-}" == --dmg ]]; then
    # Keep the writable volume out of /Volumes and wait for a clean unmount before compression.
    size_kb=$(du -sk "$app" | cut -f1)
    mkdir "$stage/mount"
    hdiutil create -size "$((size_kb + 32768))k" -fs HFS+ -volname Rummio \
        -nospotlight "$stage/staging.dmg" >/dev/null
    hdiutil attach -nobrowse -mountpoint "$stage/mount" "$stage/staging.dmg" >/dev/null
    mounted=true
    ditto "$app" "$stage/mount/Rummio.app"
    detach_image
    hdiutil convert "$stage/staging.dmg" -format ULMO -o "$stage/Rummio.dmg" >/dev/null
    hdiutil verify "$stage/Rummio.dmg" >/dev/null
fi

# Publish only verified artifacts. A cancelled signing prompt must leave the last build usable.
if [[ -e "$dir/Rummio.app" ]]; then
    mv "$dir/Rummio.app" "$stage/previous.app"
fi
mv "$app" "$dir/Rummio.app"
echo "$dir/Rummio.app"
if [[ -f "$stage/Rummio.dmg" ]]; then
    mv "$stage/Rummio.dmg" "$dir/Rummio.dmg"
    echo "$dir/Rummio.dmg"
fi
