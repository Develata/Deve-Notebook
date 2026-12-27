#!/bin/sh
set -eu
umask 077
stop() { printf 'BLOCKED %s\n' "$*" >&2; exit 77; }
test "$(sysctl -n kern.hv_vmm_present)" = 1 || stop "Guest only."
test "$(stat -f %Su /dev/console)" = "$(id -un)" || stop "Unlock the guest console."
test "$(dscl . -read "/Users/$(id -un)" NFSHomeDirectory | cut -d' ' -f2-)" = "$HOME" || stop "Wrong home."
mode=$1 target=$2 name=$3 source=$4
case "$mode:$target:$name" in
  check:none:check) ;;
  all:field:*|all:document:*|hand:field:*|hand:document:*|accent:field:accent|accent:document:accent)
    case "$name" in
      space|digit|return|cancel|edit|selection|emoji|before|after|inside|click|switch|pause|quit) ;;
      candidate|picker) test "$mode" = hand || exit 64 ;;
      accent) test "$mode" = accent || exit 64 ;;
      *) exit 64 ;;
    esac ;;
  *) exit 64 ;;
esac
case "$mode:$source" in
  accent:com.apple.keylayout.ABC|check:com.apple.inputmethod.SCIM.ITABC|all:com.apple.inputmethod.SCIM.ITABC|hand:com.apple.inputmethod.SCIM.ITABC) ;;
  *) exit 64 ;;
esac
base=$(pwd -P)
shasum -a 256 -c inputs.sha256 >/dev/null
export PROBE_OS=$(sw_vers -productVersion) PROBE_COMMIT=$(cat commit)
export PROBE_TARGET=$target PROBE_CASE=$name PROBE_SOURCE=$source PROBE_N=3
case "$name" in candidate|picker) export PROBE_CASE=click ;; esac
printf 'macOS %s\n' "$PROBE_OS"
./driver "$source"
state="$HOME/.deve"
if test -e "$state" || test -L "$state"; then
    test -d "$state" && test ! -L "$state" && test -f "$state/.desktop-vm" &&
        test ! -L "$state/.desktop-vm" && test "$(cat "$state/.desktop-vm")" = deve-probe-v1 ||
        stop "The guest already has an unrelated .deve directory."
elif test "$mode" != check; then
    mkdir -m 700 "$state"
    printf 'deve-probe-v1\n' >"$state/.desktop-vm"
fi
test "$mode" != check || exit 0
export DEVE_STORE="$base/store"
if test ! -e ready; then
    mkdir keys
    openssl rand -hex 32 | ./deve init --root "$base/keys/root.age" --passphrase-fd 3 --card-fd 4 3<&0 4>keys/card </dev/null >init.log
    test -s keys/card
    touch ready
fi
case_dir="$base/receipt/$target-$name"
mkdir "$case_dir"
doc="/$target-$name.md"
./deve doc create --path "$doc" >create.log
./deve doc edit --path "$doc" --base tip --file initial.md >edit.log
./deve checkout --path "$doc" >actual.md
cmp initial.md actual.md
./deve tree list >tree
id=$(awk -v path="$doc" 'index($0,path) {print $2}' tree)
test "${#id}" -eq 64 || stop "Document ID missing."
cd "$case_dir"
"$base/deve-desktop" --store "$DEVE_STORE" --doc "$id" >app.log 2>&1 </dev/null &
pid=$!
trap 'kill -TERM "$pid" 2>/dev/null || true' EXIT
i=0
while test ! -s trace.jsonl; do
    kill -0 "$pid" && test "$i" -lt 300 || stop "No fixture trace."
    i=$((i+1))
    sleep 0.1
done
"$base/driver" "$source" "$pid" "$name" "$mode"
if test "$mode" = hand; then
    case "$name" in
      digit) step="Press 1." ;;
      return) step="Press Return." ;;
      cancel) step="Press Escape." ;;
      edit) step="Press Left, Right, Backspace, o and Space." ;;
      click) step="At the scripted click the old candidates must vanish. Type ao and Space. Fail if the old syllable continues or the new input is ignored." ;;
      candidate) step="Choose a candidate with the pointer immediately after the scripted click." ;;
      picker) step="Choose an emoji with the pointer from the guest Character Viewer after the scripted click." ;;
      quit) step="Wait for the scripted quit after the third mark." ;;
      *) step="Press Space." ;;
    esac
    keys=nihao
    case "$name" in quit|candidate|picker|click) keys=nih ;; esac
    printf '%s %s — Type %s in Deve. %s\n' "$target" "$name" "$keys" "$step"
    printf 'Quit Deve if still open, then press Return here.\n'
    read -r answer
fi
i=0
while kill -0 "$pid" 2>/dev/null; do
    test "$i" -lt 200 || stop "Deve is still open."
    i=$((i+1))
    sleep 0.1
done
trap - EXIT
wait "$pid"
"$base/deve" checkout --path "$doc" >final.md
