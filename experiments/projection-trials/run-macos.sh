#!/bin/zsh
# Trials on this Mac: APFS as it is, and four small disk images. No window opens.
set -eu
here=${0:A:h}
cd "$here"
cargo build --release --locked -q
bin=$here/target/release/projection-trials
work=$(mktemp -d "${TMPDIR:-/tmp}/deve-proj.XXXXXX")
trap 'for v in "$work"/mnt-*(N); do hdiutil detach -quiet "$v" || true; done; rm -rf "$work"' EXIT

one() { # label directory
  mkdir -p "$2"/{swap,names,held}
  echo "\n## $1\n"
  echo "\`$(stat -f 'device %d' "$2")\`, $(mount | grep -F " on $(df "$2" | tail -1 | sed 's/.*% *//') (" | sed 's/.*(/(/')\n"
  "$bin" swap "$2/swap" || echo "stopped"
  echo; "$bin" names "$2/names" || echo "stopped"
  echo; "$bin" held "$2/held" || echo "stopped"
}

sw_vers | tr '\n' ' '; uname -m
one "APFS, the system's own volume" "$work/apfs"
for fs in "Case-sensitive APFS" "HFS+" "ExFAT" "MS-DOS FAT32"; do
  tag=${${fs//[^A-Za-z0-9]/}:l}
  hdiutil create -quiet -size 48m -fs "$fs" -volname "DEVEPROJ" "$work/$tag.dmg"
  mkdir "$work/mnt-$tag"
  hdiutil attach -quiet -nobrowse -mountpoint "$work/mnt-$tag" "$work/$tag.dmg"
  one "$fs, a disk image" "$work/mnt-$tag/t"
done
