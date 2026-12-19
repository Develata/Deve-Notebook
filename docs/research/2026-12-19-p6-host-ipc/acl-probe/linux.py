"""Socket modes under a default ACL. Run as root on ext4: linux.py <empty dir>.

The default ACL is written as a raw xattr, so no tool has to be installed.
"""
import os
import socket
import stat
import struct
import sys

base = sys.argv[1]
os.chown(base, 1000, 1000)
os.setgroups([])
os.setgid(1000)
os.setuid(1000)
os.umask(0o077)


def acl(owner):
    entries = ((0x01, owner), (0x04, 0), (0x20, 0))
    return struct.pack("<I", 2) + b"".join(
        struct.pack("<HHI", tag, perm, 0xFFFFFFFF) for tag, perm in entries
    )


def connect(path):
    with socket.socket(socket.AF_UNIX) as client:
        try:
            client.connect(path)
            return "ok"
        except OSError as error:
            return error.strerror


def probe(name, owner):
    folder = os.path.join(base, name)
    os.mkdir(folder, 0o700)
    if owner is not None:
        os.setxattr(folder, "system.posix_acl_default", acl(owner))
    has_access = "system.posix_acl_access" in os.listxattr(folder)
    path = os.path.join(folder, "s")
    server = socket.socket(socket.AF_UNIX)
    server.bind(path)
    mode = stat.S_IMODE(os.lstat(path).st_mode)
    server.listen(1)
    live = connect(path)
    server.close()
    print(
        f"{name}: directory {stat.S_IMODE(os.stat(folder).st_mode):04o}, "
        f"access ACL {'present' if has_access else 'absent'}, socket {mode:04o}, "
        f"connect while listening: {live}, after close: {connect(path)}"
    )


probe("no default ACL", None)
probe("owner r-x", 5)
probe("owner rwx", 7)
