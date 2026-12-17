#!/bin/sh
# Run in a fresh directory in the clone. The host retrieves the evidence even on failure.
set -eu
test "$(sysctl -n kern.hv_vmm_present)" = 1
test "$(stat -f %Su /dev/console)" = "$(id -un)"
kind=$1 case_name=$2 source=$3
mkdir receipt
exec >receipt/session.log 2>&1
sw_vers
sysctl hw.memsize hw.ncpu hw.model machdep.cpu.brand_string
./driver
shasum -a 256 -c inputs.sha256
case "$kind" in
  check) defaults read com.apple.HIToolbox AppleEnabledInputSources; system_profiler SPDisplaysDataType; exit ;;
  S|IME)
    mkdir note
    cp initial.md note/note.md
    printf 'version = 1\nview_mode = "source"\n' >note/config.toml
    cp note/config.toml receipt/
    if test "$kind" = S; then
      export STICKYMD_DIAGNOSTIC_INPUT_LATENCY="$PWD/latency.txt"
    fi
    set -- ./StickyMD.app/Contents/MacOS/StickyMD ;;
  client) set -- ./client "$case_name" "$(cat initial.md)" ;;
  winit) set -- ./manual_probe ;;
  *) exit 64 ;;
esac
cp initial.md inputs.sha256 receipt/
"$@" >receipt/app.log 2>&1 </dev/null &
pid=$!
trap 'kill -TERM "$pid" 2>/dev/null || true' EXIT
sleep 3
kill -0 "$pid"
result=0
./driver "$pid" "$case_name" "$source" >receipt/driver.log 2>&1 || result=$?
kill -TERM "$pid" || result=1
trap - EXIT
i=0
while kill -0 "$pid" 2>/dev/null; do
  sleep 0.2
  i=$((i+1))
  if test "$i" -ge 75; then echo 'BLOCKED child exit'; exit 1; fi
done
status=0
wait "$pid" || status=$?
echo "driver=$result child=$status"
for f in *.png latency.txt committed.md note/note.md; do
  if test -f "$f"; then cp "$f" receipt/; fi
done
if test "$kind" = S || test "$kind" = IME; then test "$status" = 0; fi
exit "$result"
