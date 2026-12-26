#!/bin/sh
# Which file is this? What inode number and birth time say, and whether a lock keeps a second host out.
# Run on macOS with Docker: sh identity.sh. Everything is made in a folder of its own and in one container.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
dir="$here/out/identity-tmp"
mkdir -p "$dir"
cat > "$dir/id.py" <<'PY'
"""python3 id.py FOLDER: what a rename, an exchange, a write in place, a hard link and a reuse do to (inode, birth time)."""
import ctypes, os, platform, subprocess, sys, tempfile
mac = platform.system() == "Darwin"
libc = ctypes.CDLL(None, use_errno=True)

def ident(p):
    if mac:
        s = os.stat(p)
        return s.st_ino, s.st_birthtime_ns if hasattr(s, "st_birthtime_ns") else round(s.st_birthtime * 1e9)
    ino, w = subprocess.check_output(["stat", "-c", "%i %.W", p], text=True).split()
    return int(ino), int(w.replace(".", "").ljust(1, "0")) if w not in ("0", "-") else 0

def swap(a, b):
    a, b = a.encode(), b.encode()
    r = libc.renameatx_np(-2, a, -2, b, 2) if mac else libc.renameat2(-100, a, -100, b, 2)
    return r == 0 or os.strerror(ctypes.get_errno())

def write(p, t):
    with open(p, "w") as f:
        f.write(t)

d = tempfile.mkdtemp(dir=sys.argv[1])
os.chdir(d)
write("a", "a"); write("b", "b")
a, b = ident("a"), ident("b")
print("birth time present:", a[1] != 0, "| resolution seen:", a[1] % 1000 != 0 and "ns" or a[1] % 10**9 != 0 and "finer than 1 s" or "1 s or none")
r = swap("a", "b")
print("exchange:", r, "| identities went along:", r is True and (ident("a"), ident("b")) == (b, a))
os.rename("a", "c"); print("rename keeps it:", ident("c") in (a, b))
os.mkdir("d"); i = ident("d"); os.rename("d", "e"); print("a directory's rename keeps it:", ident("e") == i)
i = ident("b"); write("b", "longer text"); print("a write in place keeps it:", ident("b") == i)
os.utime("b", (1, 1)); print("an old mtime keeps it:", ident("b") == i, "| the inode number:", ident("b")[0] == i[0]); i = ident("b")
try:
    os.link("b", "l"); print("a hard link has the same:", ident("l") == i)
except OSError as e:
    print("a hard link:", e.strerror)
seen, inode, both = {}, 0, 0
n = 100 if mac else 300
for k in range(n):
    write("x", "x"); i = ident("x")
    inode += i[0] in seen; both += i[0] in seen and seen[i[0]] == i[1]; seen[i[0]] = i[1]
    os.unlink("x")
print(f"made and removed {n} times: the inode number came again {inode} times, with the same birth time {both} times")
PY
cat > "$dir/lock.py" <<'PY'
"""python3 lock.py hold|try FILE [seconds]: flock(2), and a lock by fcntl(2)."""
import fcntl, sys, time
how, path = sys.argv[1:3]
f, g = open(path, "a"), open(path + ".fcntl", "a")
for name, h, call in (("flock", f, fcntl.flock), ("fcntl", g, fcntl.lockf)):
    try:
        call(h, fcntl.LOCK_EX | fcntl.LOCK_NB)
        print(how, name, "got it", flush=True)
    except OSError as e:
        print(how, name, "refused:", e.strerror, flush=True)
if how == "hold":
    time.sleep(float(sys.argv[3]))
PY
docker rm -f deve-proj-id >/dev/null 2>&1 || true
docker volume create deve-proj-id >/dev/null
docker run -d --name deve-proj-id --cpus 1 --memory 256m --tmpfs /ram -v deve-proj-id:/ext4 -v "$dir":/shared debian:trixie sleep 600 >/dev/null
trap 'docker rm -f deve-proj-id >/dev/null; docker volume rm deve-proj-id >/dev/null' EXIT
if ! docker exec deve-proj-id sh -c 'command -v python3 >/dev/null'; then
    docker exec deve-proj-id sh -c 'apt-get -qq update && apt-get -qq install -y python3-minimal python3 >/dev/null 2>&1'
fi
echo "== macOS $(sw_vers -productVersion), APFS"; python3 -I "$dir/id.py" "$dir"
for f in /ext4 /ram /shared /root; do
    echo "== Linux $(docker exec deve-proj-id uname -r), $f: $(docker exec deve-proj-id stat -f -c %T $f)"
    docker exec deve-proj-id python3 -I /shared/id.py $f
done
echo "== a lock held on the Mac, tried on the Mac and in the container"
python3 -I "$dir/lock.py" hold "$dir/l1.$$" 8 & sleep 2
python3 -I "$dir/lock.py" try "$dir/l1.$$"
docker exec deve-proj-id python3 -I /shared/lock.py try /shared/l1.$$
wait
for f in /ext4 /shared; do
    echo "== a lock held in the container in $f, tried in the container$([ $f = /shared ] && echo ' and on the Mac')"
    docker exec deve-proj-id python3 -I /shared/lock.py hold $f/l2.$$ 8 & sleep 3
    docker exec deve-proj-id python3 -I /shared/lock.py try $f/l2.$$
    [ $f = /shared ] && python3 -I "$dir/lock.py" try "$dir/l2.$$"
    wait
done
