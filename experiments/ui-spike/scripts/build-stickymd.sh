#!/bin/sh
# Builds StickyMD (candidate S) from its repo HEAD without touching that repo:
# own target dir, and the spike's uniform release profile via env overrides.
#   build-stickymd.sh [stickymd-repo] [output-dir]
set -eu
spike=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
repo=${1:-"$HOME/gitclone/StickyMD"}
output=${2:-"$spike/target/apps/S"}
target=aarch64-apple-darwin
export CARGO_TARGET_DIR="$spike/target/stickymd"
export CARGO_PROFILE_RELEASE_OPT_LEVEL=3 CARGO_PROFILE_RELEASE_LTO=thin \
       CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 CARGO_PROFILE_RELEASE_PANIC=unwind \
       CARGO_PROFILE_RELEASE_STRIP=true
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$repo/Cargo.toml" | head -n 1)
if [ -e "$repo/.git" ]; then
    revision=$(git -C "$repo" rev-parse --short HEAD)
else
    revision="archive ${STICKYMD_REVISION:?identify the exported source}"
fi
echo "StickyMD $revision v$version"
cargo build --manifest-path "$repo/Cargo.toml" -p stickymd-mac --release --locked --target "$target"
cargo build --manifest-path "$repo/Cargo.toml" -p stickymd-smoke --release --locked --target "$target"
mkdir -p "$output"
bundle="$output/StickyMD.app"
rm -rf "$bundle"; mkdir -p "$bundle/Contents/MacOS"
cp "$CARGO_TARGET_DIR/$target/release/stickymd-mac" "$bundle/Contents/MacOS/StickyMD"
sed "s/@VERSION@/$version/g" "$repo/apps/stickymd-mac/packaging/Info.plist" >"$bundle/Contents/Info.plist"
codesign --force --sign - --timestamp=none "$bundle"
cp "$CARGO_TARGET_DIR/$target/release/stickymd-smoke" "$output/stickymd-smoke"
ls -l "$bundle/Contents/MacOS/StickyMD" "$output/stickymd-smoke"
du -sh "$bundle"
