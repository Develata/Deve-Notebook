#!/bin/sh
# What the watcher does not say: new trees, writes through a mapping, a folder moved away.
# usage: watcher-gaps.sh BINARY EMPTY_DIRECTORY
set -eu
bin=$1 dir=$2
mkdir -p "$dir/trees" "$dir/map" "$dir/root"
watch() { "$bin" watch "$1" "$2"; }

{ sleep 1; i=0; while [ $i -lt 300 ]; do mkdir -p "$dir/trees/$i/x/y"; echo t > "$dir/trees/$i/x/y/f.md"; i=$((i + 1)); done; sleep 1.5; } \
    | watch "$dir/trees" native > "$dir/trees.log" &
trees=$!
echo "a text of some length" > "$dir/map/a.md"
for how in native poll poll-hash; do
    { sleep 2; python3 - "$dir/map/a.md" $how <<'P'
import mmap, os, sys, time
if sys.argv[2] == "native":  # one writer, three watchers
    f = open(sys.argv[1], "r+b")
    m = mmap.mmap(f.fileno(), 0)
    before = os.stat(sys.argv[1]).st_mtime_ns
    m[0:1] = b"X"; time.sleep(1.2)
    unsynced = os.stat(sys.argv[1]).st_mtime_ns != before
    m[1:2] = b"Y"; m.flush(); time.sleep(0.3)
    print("mapped write moved mtime:", unsynced, "- after msync:", os.stat(sys.argv[1]).st_mtime_ns != before, file=sys.stderr)
P
      sleep 1.5; } | watch "$dir/map" $how > "$dir/map-$how.log" &
done
echo t > "$dir/root/a.md"
{ sleep 1; mv "$dir/root" "$dir/gone"; echo u > "$dir/gone/a.md"; mkdir "$dir/root"; echo v > "$dir/root/b.md"; sleep 1.5; } \
    | watch "$dir/root" native > "$dir/root.log" &
wait
echo "new trees: $(grep -o '[0-9]*/x/y/f.md' "$dir/trees.log" | sort -u | wc -l | tr -d ' ') of 300 files named"
for how in native poll poll-hash; do echo "mapped write, $how:"; grep -v ' Access(' "$dir/map-$how.log" || true; done
echo "the watched folder moved away, another in its place:"; grep -v ' Access(' "$dir/root.log"
