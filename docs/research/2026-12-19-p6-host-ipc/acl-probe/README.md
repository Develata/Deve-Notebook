# ACL probe: a socket its owner cannot connect to

> Historical record. For current scope and status see [work/2-p6.md](../../../work/2-p6.md).

Record, 2026-12-19, run by Claude. It tests R5 of [review-r2.md](../review-r2.md) and its macOS counterpart. It uses plain Python sockets, not the host.

**Result.** Both systems can create a socket that its owner can never connect to, with umask 0077 set and a directory of mode 0700. The connection fails with `EACCES` while the listener lives and after it is gone, so a cleanup that waits for `ECONNREFUSED` never runs.

- **Linux:** a default ACL without the owner's write bit gives a socket of mode 0500. The directory has no access ACL, so a check of that ACL alone finds nothing.
- **macOS:** an inheritable deny entry gives the same failure, and the socket's mode still reads 0700. A check of the mode finds nothing, and `apps/deve/src/acl.rs` skips deny entries today.
- **macOS, after the review of r3 (F1):** a plain `deny delete_child` lets the socket be made and never removed, and a new directory takes an inheritable entry from its parent.

```text
Linux 7.0.14-linuxkit, ext4, uid 1000 (linux.py)
no default ACL: directory 0700, access ACL absent, socket 0700, connect while listening: ok, after close: Connection refused
owner r-x: directory 0700, access ACL absent, socket 0500, connect while listening: Permission denied, after close: Permission denied
owner rwx: directory 0700, access ACL absent, socket 0700, connect while listening: ok, after close: Connection refused

macOS 27.3 (macos.py)
no entry: socket 0700, connect while listening: ok, after close: Connection refused, unlink: ok
inheritable deny write: socket 0700, connect while listening: Permission denied, after close: Permission denied, unlink: ok
inheritable allow read: socket 0700, connect while listening: ok, after close: Connection refused, unlink: ok
deny delete_child: socket 0700, connect while listening: ok, after close: Connection refused, unlink: Permission denied
new directory under an inheritable entry: inherited deny add_file,file_inherit,directory_inherit
```

**Commands.** `linux.py` ran as root in a container with no network, on an anonymous volume, and drops to uid 1000 itself. `macos.py` ran as the normal user.

```bash
docker run --rm -i --network none -v /v --entrypoint python3 <an image with Python 3> - /v < linux.py
python3 macos.py "$(mktemp -d)"
```

**Not tested:** the product's own checks, other Linux file systems, and inheritance by a new directory on Linux.
