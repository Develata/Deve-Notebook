#!/bin/sh
# No launch. Keep the trace build out of the ordinary application directory.
set -eu
cd "$(dirname "$0")/../.."
export CARGO_BUILD_JOBS=3 CARGO_INCREMENTAL=0
out=target/desktop-vm
mkdir -p "$out"
clang -fobjc-arc -Wall -Werror -framework AppKit -framework Carbon scripts/desktop-vm/driver.m -o "$out/driver"
cargo build --locked -p deve
cp target/debug/deve "$out/deve"
cargo build --locked -p deve-desktop --features trace
cp target/debug/deve-desktop "$out/deve-desktop"
cargo build --locked -p deve-desktop
git rev-parse HEAD > "$out/commit"
python3 -I scripts/desktop-vm/run.py selftest
