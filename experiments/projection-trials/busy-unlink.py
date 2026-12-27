"""macOS: is a file kept that somebody still holds, if it is deleted with AT_NODELETEBUSY?

For each holder: does the list of processes name it, what does the deletion say while the file is held,
and what after that. Then the gap: a holder writes and lets go between our read and the deletion. Does a
last look at size, times, inode and number of names show it? And the same question put to the kernel by a
second name, which is deleted with the flag, without deleting the file.

    python3 -I busy-unlink.py EMPTY_DIRECTORY      on APFS; makes an HFS+ image of 20 MB there
"""
import ctypes, errno, fcntl, mmap, os, pathlib, signal, socket, subprocess, sys, time

C = ctypes.CDLL(None, use_errno=True)
AT_NODELETEBUSY = 0x4000
F_SETLEASE = 106


def named(path):
    pids = (ctypes.c_int * 64)()
    n = C.proc_listpidspath(1, 0, os.path.realpath(path).encode(), 0, pids, ctypes.sizeof(pids))
    return "error" if n < 0 else "yes" if n else "no"


def delete(path):
    parent = os.open(path.parent, os.O_RDONLY)
    r = C.unlinkat(parent, path.name.encode(), AT_NODELETEBUSY)
    e = ctypes.get_errno()
    os.close(parent)
    return "deleted" if r == 0 else errno.errorcode[e]


def lease(path):
    fd = os.open(path, os.O_RDONLY)
    try:
        fcntl.fcntl(fd, F_SETLEASE, fcntl.F_WRLCK)
        return "granted"
    except OSError as e:
        return errno.errorcode[e.errno]
    finally:
        os.close(fd)


def by_second_name(path):
    other = path.with_name("second")
    os.link(path, other)
    got = delete(other)
    if got != "deleted":
        os.unlink(other)
    return {"deleted": "free", "EBUSY": "held"}.get(got, got)


def process(path, how):
    """Another process of the same user holds the file. Returns how to end it."""
    r, w = os.pipe()
    pid = os.fork()
    if pid == 0:
        fd = os.open(path, os.O_RDWR)
        if how == "a mapping alone":
            m = mmap.mmap(fd, 4, trackfd=False)  # needs Python 3.13: no copy of the descriptor
            os.close(fd)
        os.write(w, b"!")
        time.sleep(60)
        os._exit(0)
    os.read(r, 1)
    os.close(r)
    os.close(w)
    return lambda: (os.kill(pid, signal.SIGKILL), os.waitpid(pid, 0))


def in_flight(path):
    """The descriptor has been sent over a socket and not been received. No process has it."""
    a, b = socket.socketpair(socket.AF_UNIX)
    fd = os.open(path, os.O_RDWR)
    socket.send_fds(a, [b"x"], [fd])
    os.close(fd)
    return lambda: (a.close(), b.close())


def of_root(path):
    """`top` runs as root for everybody, and has the file as its output."""
    fd = os.open(path, os.O_RDWR | os.O_APPEND)
    top = subprocess.Popen(["/usr/bin/top", "-l", "0", "-s", "2", "-n", "1"], stdout=fd, stderr=subprocess.DEVNULL)
    os.close(fd)
    time.sleep(0.5)
    user = subprocess.run(["/bin/ps", "-o", "user=", "-p", str(top.pid)], capture_output=True, text=True).stdout.strip()
    assert user == "root", user
    return lambda: (top.terminate(), top.wait())


def holders(fs, base):
    p = base / "old.md"
    for how in ("a descriptor", "a mapping alone", "a descriptor in flight", "a program of root's"):
        p.write_text("text")
        end = in_flight(p) if "flight" in how else of_root(p) if "root" in how else process(p, how)
        say = named(p), by_second_name(p), delete(p)
        end()
        print(f"{fs:5} {how:23} named: {say[0]:4} by a second name: {say[1]:5} deletion: {say[2]:6} "
              f"after release: {by_second_name(p)}, {delete(p)}")


def look(path):
    s = path.stat()
    return s.st_mtime_ns, s.st_ctime_ns, s.st_size, s.st_ino, s.st_nlink


def gap(fs, base):
    p = base / "old.md"
    for how in ("write()", "a mapping", "a mapping, then our fsync"):
        p.write_text("text")
        fd = os.open(p, os.O_RDWR)
        m = mmap.mmap(fd, 4, trackfd=False) if "mapping" in how else None
        time.sleep(1.1)  # HFS+ keeps whole seconds
        before, read = look(p), p.read_text()
        if m:
            m[:4] = b"TEXT"
            m.close()
        else:
            os.pwrite(fd, b"TEXT", 0)
        if "fsync" in how:
            os.fsync(fd)
        os.close(fd)
        seen = look(p) != before
        print(f"{fs:5} we read {read!r}, {how} makes it {p.read_text()!r} and lets go: "
              f"a last look shows it: {'yes' if seen else 'NO'}, deletion: {delete(p)}")


def main():
    base = pathlib.Path(sys.argv[1])
    probe = base / "lease"
    probe.write_text("x")
    print("F_SETLEASE:", lease(probe))
    probe.unlink()
    holders("APFS", base)
    gap("APFS", base)
    image, mount = base / "hfs.dmg", base / "hfs"
    mount.mkdir()
    subprocess.run(["hdiutil", "create", "-quiet", "-size", "20m", "-fs", "HFS+", "-volname", "DEVEPROJ", image], check=True)
    subprocess.run(["hdiutil", "attach", "-quiet", "-nobrowse", "-mountpoint", mount, image], check=True)
    try:
        holders("HFS+", mount)
        gap("HFS+", mount)
    finally:
        subprocess.run(["hdiutil", "detach", "-quiet", "-force", mount], check=True)
        image.unlink()
        mount.rmdir()


main()
