#!/usr/bin/env bash
set -euo pipefail

release=cargo-nextest-0.9.151
arch=$(uname -m)
case "$arch" in
    x86_64) sha=1d4ce302b820c41f4b89c5fb9bce45f0f0c94882c1cf08fc360caf08be6e7df4 ;;
    aarch64) sha=3e35e8f6913af92558ba09d7155f74e35dd1f0024ef3cd891637433ae4eacbdd ;;
    *) echo "Unsupported architecture: $arch" >&2; exit 1 ;;
esac

asset="$release-$arch-unknown-linux-gnu.tar.gz"
archive=$(mktemp)
trap 'rm -- "$archive"' EXIT
curl -fsSL "https://github.com/nextest-rs/nextest/releases/download/$release/$asset" -o "$archive"
printf '%s  %s\n' "$sha" "$archive" | sha256sum -c -

bin="${CARGO_HOME:-$HOME/.cargo}/bin"
mkdir -p "$bin"
tar -xzf "$archive" -C "$bin" cargo-nextest
