# P2a redb open-path probe (2026-12-05)

> Historical record. For current scope and status see [work/2-s1.md](../../work/2-s1.md).

A standalone crate (its own `[workspace]` table, `redb = "=5.0.0"`, plus `libc`) that checks the redb 5.0.0 facts behind [2-s1.md](../../work/2-s1.md) §1, "Creating the store" and "Opening the store". Evidence, not repository tooling. `src/main.rs` holds the code: `probe_backend()` is the host lock probe (redb's own `FileBackend` calls) and `probe()` runs it on a `FileBackend` built from a dup of a `File`, the same open file description, and `check_a` to `check_d` are the four checks.

```bash
cd docs/research/2026-12-05-p2a-redb-open-probe
CARGO_TARGET_DIR=/tmp/redbopen cargo build --release
mkdir -p /tmp/d; for c in a b c d; do /tmp/redbopen/release/redbopen $c /tmp/d/$c.redb; done
```

Run on this Mac only (macOS 27.2, arm64, APFS; checks a and d were also run on a FAT32 disk image, with identical output).

## What redb 5.0.0 does (read from source, `redb-5.0.0/src`)

- **`FileBackend::new(file)`** (`tree_store/page_store/file_backend/optimized.rs`) only stores the `File`. It takes no lock and does no I/O.
- **The locks come from `PageManager::new`** -> `lock_for_open` -> `lock_whole_storage` (`page_manager.rs`). For `ExclusiveWriter` it takes three exclusive **open-file-description byte-range locks**, in order: `MODE_RANGE` = [2^62+1, 2^62+896), the suffix [2^62+1024, EOF), and [0, 2^62+1). The call is `fcntl(fd, F_OFD_SETLK, F_WRLCK)` (`range_lock.rs`, `set_lock`). It is not `flock`. `EAGAIN`/`EACCES` mean "held", so `DatabaseAlreadyOpen`. `EINVAL`/`ENOTSUP`/`EOPNOTSUPP` become `Unsupported`.
- **The fallback.** On `Unsupported`, `lock_whole_storage` releases what it took and tries the whole file through std `File::try_lock` (`flock(LOCK_EX|LOCK_NB)`). If that is `Unsupported` as well, it logs a warning (only with the `logging` feature) and opens with no lock. Linux adds `whole_file_locked_elsewhere`, a try-flock-and-release, before the first range.
- **Initialization** (`PageManager::new`): `allow_initialize` is true for every `Builder::create*` path, including `create_with_backend`. A zero-length file gets a header; a non-empty file with the wrong magic is `not_a_database`; a non-empty file with the magic is opened.

## What each check shows (verified, this Mac)

**(a) Reopen through `create_with_backend`.** A store made with `Database::create`, one row written, closed. Then reopened with a `File` opened read+write, `truncate(false)`:

```
a1 reopen via create_with_backend: Ok; read back t[7] = Some("seven")
a1 len before/after = 73728/73728; first 64 bytes equal = false; whole-file differs bytes = 4184
```

It opens the existing data and the row reads back; it does not reinitialize. The open still rewrites bytes (4,184 of them: header slots and the recovery flag a writer sets), so "does not reinitialize" is true and "does not write the file" is false.

A caller that already holds a lock of the same kind:

```
a2 caller HOLDS OFD wrlck [0,EOF) on same description, then redb: Ok, t[7]=Some("seven")
a3 other description in same process holds OFD wrlck, then redb: Err(DatabaseAlreadyOpen)
a4 two Databases in one process, second: Err(DatabaseAlreadyOpen)
a4 Database::open while d1 open: Err(DatabaseAlreadyOpen)
```

OFD locks belong to the open file description. A lock held on the same description does not conflict with redb's (a2); a lock on any other description, even in the same process, does (a3, a4). A lock the caller left on that description is not protected from redb's own unlock (inferred from the source's `release_all_locks`; not separately checked).

**(b) The lock, and how to probe "the same kind".** The call is `F_OFD_SETLK`, as above. The probe in `main.rs` is exactly redb's public `StorageBackend` API on the `FileBackend` that is later handed to redb: `try_lock_range(Unbounded, Unbounded)`, then `unlock_range(Unbounded, Unbounded)`. `Ok(false)` is Held (`StoreLocked`); any `Err`, including a failed unlock, is `LocksUnsupported(...)`; no result is ignored. Internally `FileBackend::try_lock` over the whole storage is `F_OFD_SETLK` [0, EOF), falling back to `flock` on `Unsupported` (`optimized.rs`), and `unlock_range` releases whichever was taken. The a5, c1 and d0 probes run on the same `FileBackend` value that is then passed to `create_with_backend`:

```
a5 probe_backend (try_lock_range + unlock_range, whole storage) -> Free
a5 probe_backend again (idempotent) -> Free
a5 after probe-release, redb on same description: Ok, t[7]=Some("seven")
a6 probe on a second description while redb holds it (same process): Held
a6 probe after redb dropped: Free
b1 other process holds flock(LOCK_EX): probe (OFD [0,EOF)) -> Held
b1 redb open -> Err(DatabaseAlreadyOpen)
b2 other process holds OFD wrlck: probe -> Held
b2 flock-only probe (try_lock) -> Err("WouldBlock")
b2 redb open -> Err(DatabaseAlreadyOpen)
b3 redb in other process: OFD probe -> Held
b3 flock-only probe -> "WouldBlock"
b4 after holder killed: probe -> Free
b5 probe on a read-only description: LocksUnsupported("try_lock_range: Io(Os { code: 9, kind: Uncategorized, message: \"Bad file descriptor\" })")
```

- Probe, release, then hand the same `FileBackend` to redb works (a5, repeated probes included); nothing is left behind.
- The whole-storage exclusive lock conflicts with every range redb takes, so it detects a redb holder in another process (b3) and any other OFD locker (b2).
- On macOS `flock` and `fcntl` locks interact (b1: a flock holder blocks the OFD probe and redb; b2, b3: a flock-only probe sees an OFD or redb holder). That is a macOS fact. On local Linux file systems `flock` and OFD locks are independent, so a flock-only probe would miss redb there (not tested). That independence does not hold on NFS or SMB: the flock(2) man page says that on NFS `flock` is emulated with byte-range locks, so the two kinds can conflict. The `FileBackend` probe does not depend on either behaviour, because it makes the same calls redb will make.
- The probe needs a writable description: on a read-only one `F_WRLCK` fails with `EBADF` (b5), which the probe reports as `LocksUnsupported` (any error is). The spec opens read+write, so this is a note, not a defect.

**(c) A second process.** The probe binary spawned itself (`hold`), which opened with `Database::create` and slept:

```
c1 probe_backend while child holds -> Held
c1 create_with_backend while child holds -> Err(DatabaseAlreadyOpen) / Display: Database already open. Cannot acquire lock.
c2 Database::create while child holds -> Err(DatabaseAlreadyOpen)
c2 Database::open while child holds -> Err(DatabaseAlreadyOpen)
c3 file len after refused opens = 20480
c4 after SIGKILL of holder: probe -> Free
c4 create_with_backend after kill -> Ok
```

The error is `DatabaseError::DatabaseAlreadyOpen`. The refused opens left the length unchanged, and a SIGKILLed holder releases the lock at once.

**(d) A zero-byte file.**

```
d0 len before = 0
d0 probe_backend on zero-byte file -> Free; len after probe = 0
d1 create_with_backend on zero-byte file -> Ok
d1 len after = 73728; magic = "redb\u{1a}\n\u{fffd}\r\n"
d2 Database::open on zero-byte file -> Err(Storage(Io(Custom { kind: InvalidData, error: "Database file is empty and creating a new database was not requested" }))); len after = 0
d3 host check f.metadata().len()==0 on the open description: true
```

`create_with_backend` initializes a zero-byte file (73,728 bytes, redb magic). The host's refusal therefore has to come first. The probe does not change the size, and `File::metadata().len()` on the very description handed to redb sees 0.

## What this does not show

- **Linux.** Not run. The source shows the same `F_OFD_SETLK` plus the extra flock check `whole_file_locked_elsewhere`; flock/fcntl interplay differs from macOS. P6 must run it.
- **A file system without lock support.** Not reached: FAT32 on a disk image here supports the locks. The `LocksUnsupported` branch (OFD `EINVAL`/`ENOTSUP`, then `flock` `Unsupported`) follows the source's classification and was never executed. NFS, SMB, FUSE and bind mounts are untested.
- The publication lock, link and fsync steps; the gap between the host's `len == 0` check and redb's open (closed by the publication lock the spec already takes, and by redb's own lock against a process that ignores it); a crash during open; `quick_repair`.

## S1 §1's assumptions

1. **`create_with_backend` on a File opens an existing store without reinitializing, on the probed file.** Holds (a1). Rewording: the open still rewrites header bytes.
2. **A probe through redb's own `FileBackend::try_lock_range` and `unlock_range` over the whole storage, any error `LocksUnsupported`, `Ok(false)` `StoreLocked`.** Holds as written on this Mac (b, c; the probed backend then opens the store intact, a5). The conflict half was run; the error half only for `EBADF` (b5); the unsupported-file-system case was not.
3. **A zero-byte `ledger.redb` is refused before redb touches it.** Holds as a host check; redb itself would initialize it (d1).
4. **A second process gets `DatabaseAlreadyOpen`.** Holds (c1, c2), through `create_with_backend`, `create` and `open`.

**Erratum.** None required for assumptions 1, 3 and 4 beyond the wording note on 1 (the open may rewrite header bytes). For 2, the spec's description of the probe as redb's own `FileBackend` calls is accurate, and "the kind of lock redb takes" holds by construction. One addition is worth making: the probe needs a read+write description (b5: a read-only one fails with `EBADF`, reported as `LocksUnsupported`).

## Changes in this revision

- The probe is now redb's `try_lock_range` and `unlock_range` over `(Unbounded, Unbounded)` on the `FileBackend` passed to `create_with_backend`; the earlier hand-written `fcntl` probe is gone. Results (a)-(d) are unchanged. The b5 read-only case is now `LocksUnsupported(EBADF)` instead of `Other`.
- The earlier proposed erratum (describe the lock as raw `F_OFD_SETLK` plus a hand-written `flock` fallback) is withdrawn: calling redb's own `FileBackend` makes the probe the same lock and the same fallback by construction.
- The Linux flock/OFD remark is limited to local file systems; it does not hold on NFS or SMB.
