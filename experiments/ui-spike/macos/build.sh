#!/bin/sh
# Compile without launching either GUI executable on the host.
set -eu
cd "$(dirname "$0")/.."
mkdir -p target
export MACOSX_DEPLOYMENT_TARGET=27.0
for name in client driver; do
    clang -Wall -Wextra -Werror -O2 -fobjc-arc -framework AppKit -framework Carbon \
        "macos/$name.m" -o "target/$name"
    otool -l "target/$name" | grep -A5 LC_BUILD_VERSION
    shasum -a 256 "target/$name"
done
