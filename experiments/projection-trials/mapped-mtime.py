#!/usr/bin/env python3
"""Does a write through a mapping, never msync'ed, ever move mtime or ctime? usage: mapped-mtime.py DIRECTORY"""
import mmap, os, subprocess, sys, time
path = os.path.join(sys.argv[1], "mapped.md")
open(path, "w").write("a text of some length\n")
WRITER = """import mmap, os, sys
f = open(sys.argv[1], 'r+b'); m = mmap.mmap(f.fileno(), 0); f.close()
m[0:1] = sys.argv[2].encode()
sys.stdout.write('w'); sys.stdout.flush(); sys.stdin.read()
if sys.argv[3] == 'unmap': m.close(); sys.stdout.write('u'); sys.stdout.flush(); import time; time.sleep(0.5)
os._exit(0)"""
stat = lambda: (os.stat(path).st_mtime_ns, os.stat(path).st_ctime_ns)
for how in ("unmap", "exit"):
    time.sleep(1.1)
    before, letter = stat(), {"unmap": "U", "exit": "E"}[how]
    p = subprocess.Popen([sys.executable, "-c", WRITER, path, letter, how], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    p.stdout.read(1); time.sleep(0.3)
    held = stat() != before
    p.stdin.close(); p.wait(); time.sleep(0.3)
    gone = stat() != before
    os.sync(); time.sleep(1.5)
    print(f"{how}: text changed: {open(path).read(1) == letter}; stat moved while mapped: {held}, after {how}: {gone}, after sync(2): {stat() != before}")
