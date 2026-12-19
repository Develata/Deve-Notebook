"""Socket modes under an inheritable ACL entry. Run on macOS: macos.py <empty dir>."""
import getpass
import os
import socket
import stat
import subprocess
import sys

base = os.path.abspath(sys.argv[1])
os.umask(0o077)


def connect():
    with socket.socket(socket.AF_UNIX) as client:
        try:
            client.connect("s")
            return "ok"
        except OSError as error:
            return error.strerror


def probe(name, rule):
    folder = os.path.join(base, name.replace(" ", "-"))
    os.mkdir(folder, 0o700)
    if rule:
        entry = f"user:{getpass.getuser()} {rule}"
        subprocess.run(["chmod", "+a", entry, folder], check=True)
    os.chdir(folder)
    server = socket.socket(socket.AF_UNIX)
    server.bind("s")
    mode = stat.S_IMODE(os.lstat("s").st_mode)
    server.listen(1)
    live = connect()
    server.close()
    dead = connect()
    try:
        os.unlink("s")
        removed = "ok"
    except OSError as error:
        removed = error.strerror
    print(
        f"{name}: socket {mode:04o}, connect while listening: {live}, "
        f"after close: {dead}, unlink: {removed}"
    )


probe("no entry", None)
probe("inheritable deny write", "deny write,file_inherit,only_inherit")
probe("inheritable allow read", "allow read,file_inherit,only_inherit")
probe("deny delete_child", "deny delete_child")

# A directory made under such a parent carries the entry too.
parent = os.path.join(base, "parent")
os.mkdir(parent, 0o700)
entry = f"user:{getpass.getuser()} deny write,file_inherit,directory_inherit,only_inherit"
subprocess.run(["chmod", "+a", entry, parent], check=True)
os.mkdir(os.path.join(parent, "run"), 0o700)
listing = subprocess.run(
    ["ls", "-lde", os.path.join(parent, "run")], check=True, capture_output=True, text=True
).stdout.splitlines()
print("new directory under an inheritable entry:", listing[1].split(" ", 3)[3])
