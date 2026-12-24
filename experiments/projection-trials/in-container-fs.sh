#!/bin/sh
# Runs in the container, as an ordinary user (root passes every permission check).
set -eu
bin=/target/release/projection-trials
one() { # label directory
  work=$2/t-$$; mkdir -p "$work"
  for part in swap names held; do mkdir "$work/$part"; done
  {
    printf '\n## %s\n\n' "$1"
    printf '`%s`\n\n' "$(awk -v m="$3" '$5 == m { sub(/.* - /, ""); print substr($0, 1, 60) }' /proc/self/mountinfo)"
    "$bin" swap "$work/swap" || echo stopped
    echo; "$bin" names "$work/names" || echo stopped
    echo; "$bin" held "$work/held" || echo stopped
  } > "/tmp/fs-$4.md" 2>&1
  chmod -R u+w "$work"; rm -rf "$work"
}
one "ext4, a Docker volume" /ext /ext ext4 &
one "tmpfs" /tmpfs /tmpfs tmpfs &
one "overlayfs, files made in the container" /home/trial / overlay &
one "The macOS folder shared into the container" /share /share share &
wait
printf '%s\n' "$(uname -sr) $(uname -m), user $(id -u)"
cat /tmp/fs-ext4.md /tmp/fs-tmpfs.md /tmp/fs-overlay.md /tmp/fs-share.md
