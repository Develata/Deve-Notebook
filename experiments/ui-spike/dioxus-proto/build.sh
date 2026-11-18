#!/bin/sh
# Builds every variant of the Dioxus spike and assembles the artifacts under
# experiments/ui-spike/target/dioxus/artifacts/. Usage: ./build.sh [gpu|cpu|desktop|web ...]
# (default: all four). Release profile from Cargo.toml (SPEC: opt-level 3, thin LTO, 1 CGU,
# strip, panic=unwind).
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
SPIKE=$(cd "$HERE/.." && pwd)
export CARGO_TARGET_DIR="$SPIKE/target/dioxus"
OUT="$CARGO_TARGET_DIR/artifacts"
mkdir -p "$OUT"
cd "$HERE"

# A hand-rolled bundle: dx 0.7.10 only knows dioxus' own `native` renderer feature, and the
# `stickymd-smoke mac-latency` harness requires the executable at Contents/MacOS/StickyMD.
native_bundle() { # <variant> <feature> <display name>
    cargo build --locked --release --features "$2"
    app="$OUT/$3.app"
    rm -rf "$app"
    mkdir -p "$app/Contents/MacOS"
    cp "$CARGO_TARGET_DIR/release/deve-spike-dioxus" "$app/Contents/MacOS/StickyMD"
    cp "$CARGO_TARGET_DIR/release/deve-spike-dioxus" "$OUT/deve-spike-dioxus-$1"
    cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>StickyMD</string>
<key>CFBundleIdentifier</key><string>dev.deve.spike.dioxus-$1</string>
<key>CFBundleName</key><string>$3</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.0.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>LSMinimumSystemVersion</key><string>11.0</string>
</dict></plist>
EOF
    codesign --force --sign - "$app" >/dev/null 2>&1 || true
}

desktop_bundle() {
    dx bundle --desktop --release --features desktop --package-types macos \
        --out-dir "$CARGO_TARGET_DIR/bundle-desktop"
    rm -rf "$OUT/SpikeDioxusWebView.app"
    cp -R "$CARGO_TARGET_DIR/bundle-desktop/DeveSpikeDioxus.app" "$OUT/SpikeDioxusWebView.app"
}

web_build() {
    dx build --web --release --features web
    rm -rf "$OUT/web"
    cp -R "$CARGO_TARGET_DIR/dx/deve-spike-dioxus/release/web/public" "$OUT/web"
}

[ $# -eq 0 ] && set -- gpu cpu desktop web
for variant in "$@"; do
    case "$variant" in
        gpu) native_bundle gpu native SpikeDioxusGpu ;;
        cpu) native_bundle cpu native-cpu SpikeDioxusCpu ;;
        desktop) desktop_bundle ;;
        web) web_build ;;
        *) echo "unknown variant: $variant" >&2; exit 2 ;;
    esac
done
du -sh "$OUT"/* 2>/dev/null || true
