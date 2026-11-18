#!/bin/sh
# M3: launch an app binary, wait, record phys_footprint (footprint) and vmmap summary, then SIGTERM.
#   measure-mem.sh <label> <wait-seconds> <executable> [args...]
set -eu
label=$1; wait_s=$2; shift 2
spike=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
out="$spike/results/raw/mem"; mkdir -p "$out"
"$@" >"$out/$label.stdout" 2>&1 &
pid=$!
sleep "$wait_s"
if ! kill -0 "$pid" 2>/dev/null; then echo "$label: process exited early"; cat "$out/$label.stdout" | tail -5; exit 1; fi
footprint -p "$pid" >"$out/$label.footprint" 2>&1 || footprint "$pid" >"$out/$label.footprint" 2>&1 || true
vmmap --summary "$pid" >"$out/$label.vmmap" 2>&1 || true
rss=$(ps -o rss= -p "$pid" | tr -d ' ')
phys=$(grep -m1 -iE 'phys_footprint|Footprint:' "$out/$label.footprint" || true)
peak=$(grep -m1 -i 'phys_footprint_peak' "$out/$label.vmmap" "$out/$label.footprint" 2>/dev/null | head -1 || true)
kill -TERM "$pid" 2>/dev/null || true; sleep 1; kill -KILL "$pid" 2>/dev/null || true
echo "$label | rss_kb=$rss | $phys | $peak"
