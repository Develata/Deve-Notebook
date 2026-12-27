# Projection trials: what file systems, editors and watchers do

Run from 2026-12-24 to 2026-12-26 for Phase 3 ([roadmap](../../docs/roadmap.md)). This file holds what was **observed**. What was only read says so and names the source. The spec draws the conclusions. The first section lists what it has to cope with.

`P` is the path of a document, `S` the file that takes its place, and the *slot* the name under which `P`'s old file lies afterwards.

## What the design has to cope with

1. **An exchange loses nothing, but is not everywhere.** APFS, ext4, tmpfs, overlayfs and Docker's share of a macOS folder exchange two names in one step. HFS+ has only a rename that refuses to replace. exFAT and FAT32 on macOS have neither.
2. **A process that holds `P` open goes on writing to the old file, which now is in the slot.** This held for every kind of holder on every system. So the slot has to be read again later, and may be deleted only when nobody can write to it any more.
3. **The system can say whether a file is open elsewhere, but not always.** macOS answered rightly in every case. On overlayfs Linux answers "no" for a file that is only mapped, and on Docker's share of a macOS folder it cannot be asked.
4. **Most editors truncate and write again.** `P` is empty and then short for a moment, and a watcher or a scan sees it so. Vim, Neovim and Emacs also move `P` away and create it anew.
5. **An inode does not say which document a file is.** Vim's backup takes the old inode with it, and on ext4 a file created after a deletion got the inode of the deleted one.
6. **A watcher is a hint.** It loses events in a burst, and says so. On Linux it sees no write through a mapping, and goes on watching the old folder when another takes its place; it says neither.
7. **A scan by size and mtime misses a change that keeps both.** On macOS a write through a mapping moves the mtime only at `msync`, `munmap` or the end of the process.
8. **On Linux our own reading wakes the watcher**, as `notify` is configured by default.
9. **VS Code 1.149.0 on macOS saved an old buffer over a newer file of the same size**, even after an exchange. It refused to overwrite a newer file of a different size ([trial](#vs-code-with-an-old-buffer-on-macos)).
10. **Vim 9.1.1752 on macOS saved a changed buffer over another file with the same mtime**, whatever its size and inode. At every other mtime that was tried it asked ([trial](#vim-with-an-old-buffer-on-macos)).

## How it was run

| | |
|---|---|
| Mac | macOS 27.3 (26C62), arm64. APFS as installed, and disk images of 48 MB for the other file systems |
| Linux | A container of `rust:1.97.0-trixie`, kernel 7.0.14-linuxkit, arm64: ext4 (a Docker volume), tmpfs, overlayfs, and a macOS folder shared into it. File systems were tried as an ordinary user, editors as root |
| Editors | Linux: Vim 9.1.1230, Neovim 0.10.4, Emacs 30.1, nano 8.4, micro 2.0.14, ed 1.21.1, sed 4.9, git 2.47.3. macOS: the system's Vim 9.1, ed, sed and pico, and Foundation through Swift |
| Watcher | `notify` 9.0.1: FSEvents, inotify, and its polling every 400 ms by size and mtime (`poll`) and by content (`poll-hash`) |

```bash
./run-macos.sh                                                        # swap, names, open files
python3 editors.py target/release/projection-trials out/editors       # editors and watchers
./watcher-gaps.sh target/release/projection-trials EMPTY_DIRECTORY    # what the watcher does not say
python3 mapped-mtime.py EMPTY_DIRECTORY
python3 -I pids.py                                                    # macOS: whose processes are named
python3 -I busy-unlink.py EMPTY_DIRECTORY                             # macOS: deleting a file that is held
target/release/projection-trials burst EMPTY_DIRECTORY 20000
sh identity.sh                                                        # inode, birth time, locks; needs Docker
sh locks.sh                                                           # a lock on a file just made; needs Docker
```

In a container `in-container-fs.sh` does the first. `editors.py` needs `strace` there, and `TRIAL_DIR` set to a folder **outside `/tmp`**: Vim, Neovim and Emacs make no backup of a file in `/tmp` and save another way there. The first run had this fault, and all three settings of Vim came out alike.

## Replacing a file

`renamex_np(RENAME_SWAP)` on macOS, `renameat2(RENAME_EXCHANGE)` on Linux.

| File system | Exchange | Rename that does not replace | Hard link |
|---|---|---|---|
| APFS, both kinds | yes | yes | yes |
| HFS+ | `ENOTSUP` | yes | yes |
| exFAT, FAT32 (macOS) | `ENOTSUP` | `ENOTSUP`; `EEXIST` when the name is taken | `ENOTSUP` |
| ext4, tmpfs, overlayfs | yes | yes | yes |
| overlayfs, a file of a lower layer | yes | not run | not run |
| macOS folder shared into a container | yes | yes | yes |

Where the exchange works, it does the same everywhere:

- Inode, mode, extended attributes and mtime go with the file, so `P` has those of `S`. The ctime changes.
- `P` is missing: `ENOENT`, and nothing happened. `P` is a directory: **it is swapped all the same**. `P` is a symbolic link: the link itself is swapped and its target untouched. So the type of `P` has to be checked before, and the type of what came out after.
- `P` has a second hard link: that name keeps the old text.
- `P` has mode 0444: works. The directory has mode 0555: `EACCES` (not enforced on the shared folder). `P` is locked with `uchg`: `EPERM`. In both failures neither name has changed.
- Renaming a directory without replacing takes along the files we do not know.

**What is durable after which `fsync` was read, not observed;** nobody cut the power.

- Linux: `fsync` of a file does not cover its name; that needs an `fsync` of the directory ([fsync(2)](https://man7.org/linux/man-pages/man2/fsync.2.html)).
- macOS: `fsync` hands the data to the drive, which may still lose or reorder it. `F_FULLFSYNC` asks the drive to store it (`fsync(2)` of macOS 27.3).
- `fsync` of a directory returned no error on any of these file systems.

## Names

Which pairs a file system takes for one name, found by renaming a second file to the second name without replacing:

| Pair | APFS as installed | APFS, case-sensitive | HFS+ | exFAT | FAT32 | Linux |
|---|---|---|---|---|---|---|
| `Plan`, `plan` | one | two | one | one | one | two |
| `é` as one character and as two | one | one | one | one | one | two |
| `straße`, `STRASSE` | one | two | two | two | two | two |
| `ß`, `ẞ` | one | two | two | one | two | two |
| `İ`, `i` + U+0307 | one | two | one | one | two | two |
| `ﬁ` (a ligature), `fi` | one | two | two | two | two | two |
| `计划`, `計劃` | two | two | two | two | two | two |

"Linux" is ext4, tmpfs and overlayfs. The shared folder behaves as the APFS below it. No two columns of macOS agree, so a rule of our own would be wrong somewhere: **the file system has to be asked.** HFS+, exFAT and FAT32 list the decomposed form of a name that was created composed.

`a\b.md`, `CON.md`, `x:y.md`, `x?.md`, names that end in a dot or a space, a name with a newline and 255 bytes of Chinese were accepted everywhere. APFS refuses an unassigned character (U+0378) and bytes that are not UTF-8 (`EILSEQ`). HFS+ and FAT32 write such a byte as `%FF`, exFAT refuses it, Linux takes it. On exFAT and FAT32 a file `._NAME` appeared beside each file.

## Which file it is

Observed with `identity.sh` on 2026-12-25: what the inode number and the time of creation ("birth time") say.

| | APFS | ext4 | tmpfs | overlayfs | macOS folder shared into a container |
|---|---|---|---|---|---|
| The birth time is there | yes | yes | yes | yes | yes |
| Both go along with an exchange, a rename, a directory's rename, a write in place, a hard link | yes | yes | yes | yes | yes |
| A file made after another was deleted gets its number | 0 of 100 | **299 of 300** | 0 of 300 | **299 of 300** | 0 of 300 |
| ... and its birth time too | 0 | 0 | 0 | 0 | 0 |
| A program sets an older mtime | **the birth time moves back** | nothing moves | nothing moves | nothing moves | nothing moves at once; in one run the birth time had changed a moment later |

- **Neither is enough alone.** On ext4 the number comes again at once. On APFS the birth time follows an older mtime, as `cp -p`, `tar` or a sync tool sets it.
- **So a file is the same** if the number is the same and the birth time is the same or, on APFS and a folder shared from it, earlier than it was.

**A lock on a file** (`flock`, and `fcntl` with the same answers):

| Held | Tried | |
|---|---|---|
| on the Mac | on the Mac | refused |
| in the container, on ext4 | in the container | refused |
| on the Mac, in the shared folder | in the container | **got it** |
| in the container, in the shared folder | on the Mac | **got it** |
| in the container, in the shared folder | in the container | [depends on how the file was made](#a-lock-on-a-file-that-was-just-made) |

**A lock keeps a second host out within one system, and not across a shared folder.**

### A lock on a file that was just made

Observed with `locks.sh` on 2026-12-25, in a container of `debian:trixie-slim`. A program makes a file and locks it in the same call (`O_CREAT`, then `flock`). Then somebody else tries, 20 files each time:

| Who tries, and when | Folder shared from the Mac | ext4 volume | overlayfs | APFS, on the Mac |
|---|---|---|---|---|
| Another program after 1, 3 or 6 s | **got it, 20 of 20 each time** | 0 of 20 (after 3 s) | 0 of 20 (after 3 s) | not tried |
| The same, on a file that was there before | 0 of 20 each time | 0 of 20 | 0 of 20 | not tried |
| The same program with a second handle, after 1 s | **got it, 20 of 20** | 0 of 20 | 0 of 20 | 0 of 20 |

- **So a host in a container can find out by itself** that it is on such a folder: it makes a file, locks it and tries with a second handle after a second. A host on the Mac cannot: its locks hold among programs of the Mac.
- **It says nothing about a folder that is shared in another way,** by another system for containers or over a network. That the fault lies with the handle that made the file is inferred from the difference between the first two rows.

## A file that is open while it is replaced

Another process opened `P` before the exchange and wrote after it.

| It holds `P` | Its write lands in | Does the slot's mtime move? |
|---|---|---|
| to read | nothing; it reads the old text | |
| truncated, to append, or to write | the slot | yes. On FAT32 not always |
| through a mapping, descriptor closed | the slot | Linux: at once. macOS and the shared folder: only at `msync`. FAT32: not even then |

- A write to a file whose last name is gone succeeds, and is lost silently.
- On APFS a mapped write without `msync` moved the mtime at `munmap` or at the end of the process (`mapped-mtime.py`).
- **"Is it open elsewhere?"** On macOS `proc_listpidspath` said yes while the file was held or mapped and no afterwards, in every case of these trials. A test of the product's missed a holder of the same user once, on HFS+ in a full run (Codex, `461059880`). On Linux a write lease (`F_SETLEASE`) gave the same answers on ext4 and tmpfs. On overlayfs it said **no** for a file that was only mapped, although the mapping still wrote to it. On the shared folder it fails with `EINVAL`.
- **On macOS the processes of other users are not named,** and no error says so (`pids.py`, 2026-12-27, as an ordinary user). Every process uses its own program file. Asked about that file, the system named 0 of 127 processes of root, 0 of 63 of other users, and 568 of 723 of the same user. A second run looked at those of the same user that were not named: all that still ran were `/bin/sh`, which starts another program file in its place. *Inferred:* the same holds for a document that such a process has open. For a program of root's this was tried since, below.
- **macOS can refuse to delete a file that is held:** `unlinkat` with `AT_NODELETEBUSY` (`busy-unlink.py`, 2026-12-27, macOS 27.3, APFS and HFS+ alike):

  | Who holds the file | Named by the list | Deletion with the flag |
  |---|---|---|
  | a process of the same user, by a descriptor or by a mapping alone | yes | `EBUSY` |
  | nobody yet: the descriptor is under way over a socket | **no** | `EBUSY` |
  | a program of root's (`top`, with its output in the file) | **no** | `EBUSY` |
  | nobody any more | no | deleted |

  - **A write just before the deletion:** the host reads, a holder writes and lets go, the host looks at size, times, inode and number of names again. The look showed it for `write()` on both, and for a mapping on APFS. **For a mapping on HFS+ it did not,** not even after an `fsync`, and the deletion went through.
  - **Asking without deleting:** a second name (`link`), deleted with the flag, gives `EBUSY` while the file is held in any of these ways, and otherwise goes. The file keeps its inode, and its ctime moves.
  - **The flag is new.** In Apple's source `unlinkat` takes it in `xnu-12377.1.9` (macOS 26.0), and in `xnu-11417.140.69` (macOS 15.6) it answers `EINVAL` (read).
  - **A write lease as on Linux is not open to us:** `F_SETLEASE` answers `EPERM`, since it asks for a private entitlement of Apple's (read).

How long a slot must be kept follows from this: until the system says that nobody has the file open, where it can be asked and is right, and for a fixed time everywhere else.

## How editors save

"Short" means that a reader found `P` empty or half written. On Linux `strace` held back each `write` by 30 ms, so that this moment is seen every time.

| Editor | What it does | Inode of `P` | `P` absent | `P` short | Other names |
|---|---|---|---|---|---|
| Vim `backupcopy=yes` | copies `P` to `a.md~`, truncates `P`, writes, `fsync` | same | no | yes | `.a.md.swp`, `.a.md.swx`, `a.md~` |
| Vim `backupcopy=no` | renames `P` to `a.md~`, creates `P`, writes, `fsync` | new | yes | yes | the same |
| Vim `backupcopy=auto`, the default here | as `no` | new | yes | yes | the same, and `4913` |
| Neovim, default | as Vim `auto`; its swap file is elsewhere | new | yes | yes | `4913`, `a.md~` |
| Emacs, first save | renames `P` to `a.md~`, creates `P`, writes; no `fsync` | new | yes | yes | `.#a.md`, a link to nowhere; `a.md~` stays |
| Emacs, later saves | truncates, writes | same | no | yes | `.#a.md` |
| nano, micro, ed, Python's `open(w)` | truncates, writes; nano and micro `fsync` | same | no | yes | nano: `.a.md.swp` |
| pico on macOS | writes in place | same | no | not caught | |
| `git checkout` | deletes `P`, creates it, writes | **the same number again** on ext4, new on APFS | yes | yes | |
| `sed -i` | writes another file and renames it over `P` | new | no | no | `sedXXXXXX`; on macOS `.!PID!a.md` |
| Foundation, `.atomic` | the same | new | no | no | `a.md.sb-XXXXXXXX-XXXXXX` |
| Foundation, `replaceItemAt` | the same, prepared outside the folder | new | no | no | |

**VS Code 1.151.1, source only:**

- It opens a text file with `w` (on Windows with `r+`, and truncates), writes in place, then calls `fdatasync` ([diskFileSystemProvider.ts](https://github.com/microsoft/vscode/blob/1.151.1/src/vs/platform/files/node/diskFileSystemProvider.ts#L435)). So it belongs to nano's row.
- Its conflict check requires both a **newer** mtime on disk and a different size from the file it read ([fileService.ts](https://github.com/microsoft/vscode/blob/1.151.1/src/vs/platform/files/common/fileService.ts#L502-L537)). Its comment calls this a compromise.

### VS Code with an old buffer on macOS

On 2026-12-26 the installed VS Code **1.149.0** ran as a local Extension Development Host (`--extensionDevelopmentPath`, `--extensionTestsPath`). Five pilot runs timed out. A sixth finished three cases. The counts below cover only the two full runs.

Each full run used fresh user data, an empty user extensions directory and no workspace folder. The test checked that `files.autoSave` was off and `files.saveConflictResolution` had its default value `askUser`.

1. For each case open a separate Markdown file containing `# Demo\nAAA\n` (UTF-8, LF) with the initial mtime set two minutes in the past. With `TextEditor.edit`, replace the buffer with `# Demo\nlocal pending\n`, leaving it dirty and the file unchanged.
2. In another process write the file in place or exchange it with a staged file. Keep the heading and final LF. Use `B`, `BBB` or `peer version` for the second line. Set the mtime relative to the file as opened. Check the bytes, mtime and inode. The control leaves the file alone.
3. After the writer exits, wait 1,200 ms in one run and add no wait in the other. Call `TextDocument.save()`. At `onWillSaveTextDocument` the buffer still held the local edit and the file still held the writer's text, or the original in the control.

Each run had 19 cases, starting with the unchanged control. The nine cases below ran once per method and gave the same results in both runs. Size and mtime are relative to the file first opened.

| Change in mtime | Shorter | Same size | Longer |
|---|---|---|---|
| +4 s | refused | saved | refused |
| 0 | saved | saved | saved |
| −4 s | saved | saved | saved |

- **Saved** (14 overwrites and one control per run). The call returned `true` and `onDidSaveTextDocument` fired once. The buffer was clean and the file held the local edit.
- **Refused** (4 per run). The call returned `false` and `onDidSaveTextDocument` did not fire. The local edit stayed dirty and the other writer's file was unchanged. Only then did the test revert the buffer.
- **Read back.** In all 38 cases the inode at the path was the same before and after the save attempt. All 18 exchanges left the original file in the slot. After closing and reopening each document, its text agreed with a direct read of the file. A fresh VS Code process with a new profile received the file names and locations without the expected results. It opened all 38 and read the same texts. All reopened buffers were clean.
- **Checks on the evidence.** For each run the checker rejected all ten altered copies of observations, including a flipped save result, a missing save event and wrong text on the fresh read.

The native watcher, `poll` and `poll-hash` each named all 19 paths in each run. That does not tell which intermediate writes each saw. The scripts of this trial are not in the repository, so it cannot be repeated from here. The trial checked the save API and the resulting files. It did not check interactive prompts, trace system calls or run the Deve host. M7's [`folder_editors`](../../docs/work/3-rows.md#what-this-spec-adds) still has to check that every text enters the ledger once while the host publishes.

### Vim with an old buffer on macOS

On APFS the system Vim 9.1.1752 saved over another writer's file
without a prompt when the writer kept the original mtime, even when
the size, inode or both changed. With default backup settings it
asked for confirmation at differences as small as one nanosecond in
either direction. This describes these files, editor and commands.

From this directory, on a file system that supports exchange and
nanosecond mtimes, choose new directories outside Vim's backup skip
patterns. Use Vim with scripting and English messages. The run here
used the debug build of the same exchange helper.

```bash
cargo build --locked
python3 vim-stale.py target/debug/projection-trials out/vim-forward
python3 vim-stale.py target/debug/projection-trials out/vim-reverse --reverse
```

Each case starts a fresh Vim in Ex mode with no user startup files,
viminfo or swap. The file is `# Demo\nAAA\n`, with an integral-second
mtime in the past. Vim replaces the second line in its buffer with
`local pending` and signals that the buffer is modified. A different
process writes in place or exchanges a staged file, substituting
`BBB` or `peer version` for `AAA`. It sets the requested mtime and
checks the file before allowing Vim to continue. Vim records the
buffer and disk text separately and attempts an ordinary `:write`.
The answer to a change prompt is `n`. Check the feedback, modified
flag, file after exit, backup and exchanged file. An exit code alone
can miss an interrupted save.

| Backup settings | No other writer | Same mtime | Different mtime | Nonzero differences tested |
|---|---:|---:|---:|---|
| Defaults here (`auto`, `writebackup`, `nobackup`) | 1 | 4 | 24 | ±1 ns, ±999,999 ns, ±1 s |
| Each of `yes`, `no`, `auto`, each keeping or discarding the backup | 6 | 24 | 120 | ±4 s, ±1 s, +0.5 s |

Both orders gave the same outcome in every case. Per order, all 35
attempts in the first two columns wrote the local buffer. The other
144 prompted, left the buffer modified and kept the external file.
Of the 35 writes, the ten with `backupcopy=yes` preserved the inode
at the time of the save. The other 25 changed it. Where a backup
was kept, it held the file as it was just before Vim saved. After
every exchange the displaced file still held the original text.

A second session ran both orders again on the same day and machine,
with the same counts.

**HFS+ keeps whole seconds.** On a disk image an mtime moved on by
1 ms or 999 ms read back unchanged, and one moved on by 2 s did not.
APFS kept each. So on HFS+ Vim cannot see a small step (inferred,
Vim was not run on HFS+).

**On Linux, read and not run:** Vim and Neovim also accept a
difference of up to one second if the nanoseconds are equal
(`time_differs` in [Vim 9.1.1752](https://github.com/vim/vim/blob/v9.1.1752/src/fileio.c#L3213)
and [Neovim 0.11.4](https://github.com/neovim/neovim/blob/v0.11.4/src/nvim/fileio.c#L2177)).

This checks what can be overwritten by an editor. It does not run the
Deve host or establish that the ledger recorded either edit. M7's
[`folder_editors`](../../docs/work/3-rows.md#what-this-spec-adds)
is still due.

## What the watcher reports

| | FSEvents | inotify | `poll` | `poll-hash` |
|---|---|---|---|---|
| A save in place | one or two batches; flags are merged, so an old file is also "created" | an event for each write | seen | seen, at times with a half-written text |
| Vim `no`, Emacs' first save | names `a.md` and `a.md~`, not which became which | `a.md -> a.md~`, then `a.md` created | `a.md` changed | the same |
| `mv a.md b.md` | two names, not paired | a pair | one gone, one new | the same |
| A directory is moved | only the directory is named | only the directory, as a pair | every file | every file |
| A directory is deleted | every file | every file | every file | every file |
| Our own exchange | like any other change | the same | the same | the same |
| Same size and old mtime | seen | seen | **missed** | seen |
| A write through a mapping | seen after `msync` | **never**, as [inotify(7)](https://man7.org/linux/man-pages/man7/inotify.7.html) says | once the mtime has moved | at once |
| 300 new trees `N/x/y/f.md` | all named | all named | not run | not run |
| 20,000 files while nobody reads events | 489 named, one event with the `Rescan` flag | 4,096 named, one event with the flag | not run | not run |
| The folder moved away, another in its place | sees the new folder's file | **goes on with the old folder** under the old names; nothing of the new one | not run | not run |
| Folder shared from macOS, changed on the Mac | | create and write seen; a rename is "removed" and "created" | seen | seen |

- `notify` asks inotify for `Access` events by default. Then every file and directory that is read makes an event, our own scan's included. `EventKindMask::CORE` leaves them out.
- The polling watcher reports an error for Emacs' `.#a.md`, a link to nowhere, and goes on.

**So a scan must find by itself:** what a burst dropped, writes through a mapping, all that happened while nobody watched, all that lies under a moved directory, and whether the folder is still the same one. It must not take a file that is just being written for the text that is meant.

## Windows: read, not verified

Nothing was run on Windows. From [ReplaceFileW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-replacefilew):

- No function that exchanges two names was found. `ReplaceFileW` "combines several steps within a single function", and the page does not call it atomic.
- With a backup name, errors 1175 and 1176 leave both files under their names. **Error 1177 leaves `P` absent:** the old file is under the backup name, the new one still under its own.
- Without a backup name, the old file is gone after error 1176. So a backup name is always given.
- `REPLACEFILE_WRITE_THROUGH` is not supported. The new `P` has the file ID of the new file and keeps the creation time, access list and named streams of the old one.

## Not verified

- Power loss, on any system. Windows, iOS and Android.
- btrfs, XFS, ZFS, NFS, SMB, a folder kept by iCloud, Dropbox or Syncthing, and a bind mount of a Linux host. Docker's volume is a bind mount of an ext4 directory, which comes close.
- VS Code outside the [macOS trial](#vs-code-with-an-old-buffer-on-macos). The Obsidian trial did not reach a save. JetBrains and Zed were not run. GNU nano was run on Linux only.
- How long a file is short on a slow or busy disk. The delays here were made.
