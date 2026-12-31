#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/.."
source_commit=$(git rev-parse HEAD)
version=$(plutil -extract CFBundleShortVersionString raw apps/desktop/Info.plist)
package_version=$(cargo metadata --locked --no-deps --format-version 1 |
    jq -er '.packages[] | select(.name == "rummio-desktop") | .version')
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ || "$version" != "$package_version" ]]; then
    echo "Expected matching X.Y.Z versions in Info.plist and the desktop crate." >&2
    exit 1
fi
if [[ -n "${RUMMIO_RELEASE_TAG:-}" ]]; then
    if [[ "$RUMMIO_RELEASE_TAG" != "v$version" ]]; then
        echo "Expected tag v$version, got $RUMMIO_RELEASE_TAG." >&2
        exit 1
    fi
    git merge-base --is-ancestor "$source_commit" origin/main || {
        echo "A release must be built from a commit on main." >&2
        exit 1
    }
fi
[[ "$(uname -m)" == arm64 ]] || { echo "Expected an Apple Silicon Mac." >&2; exit 1; }
if [[ -n "$(git status --porcelain)" ]]; then
    echo "Build release candidates from a clean checkout." >&2
    exit 1
fi

mkdir -p target
work=$(mktemp -d "$PWD/target/release-candidate.XXXXXX")
dist="$work/dist"
mount="$work/mount"
mkdir "$dist" "$mount"
RUMMIO_PACKAGE_DIR="$work" RUMMIO_SIGN_IDENTITY=- scripts/package-macos.sh --dmg
asset="Rummio-$version-macos-arm64.dmg"
mv "$work/Rummio.dmg" "$dist/$asset"

hdiutil attach -quiet -readonly -nobrowse -mountpoint "$mount" "$dist/$asset"
trap 'hdiutil detach -quiet "$mount"' EXIT
app="$mount/Rummio.app"
plist="$app/Contents/Info.plist"
binary="$app/Contents/MacOS/rummio"
test "$(plutil -extract CFBundleShortVersionString raw "$plist")" = "$version"
test "$(plutil -extract CFBundleIdentifier raw "$plist")" = io.github.ddupg.rummio
test "$(lipo -archs "$binary")" = arm64
test "$(readlink "$binary-mcp")" = rummio
codesign --verify --strict --deep "$app"
codesign -dv --verbose=4 "$app" 2>&1 | grep -Fx 'Signature=adhoc'
build=$(plutil -extract CFBundleVersion raw "$plist")
if [[ "$(git rev-parse HEAD)" != "$source_commit" || -n "$(git status --porcelain)" ]]; then
    echo "The checkout changed during packaging." >&2
    exit 1
fi
(
    cd "$dist"
    shasum -a 256 "$asset" > "$asset.sha256"
    shasum -a 256 -c "$asset.sha256"
    printf 'Version %s (build %s)\nSource %s\nArchitecture arm64\nSignature ad hoc\nNotarized no\n' \
        "$version" "$build" "$source_commit" | tee build-info.txt
)
echo "Verified release files in $dist"
if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
    echo "dist=$dist" >> "$GITHUB_OUTPUT"
fi
