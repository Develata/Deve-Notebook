# Phase 3 spec: the folder in the host, its commands, and iOS

- **Status:** a proposal of 2026-12-24, revised on 2026-12-25 after a review. The plan is [3.md](3.md). Nothing of it is built.
- **No number here has been measured.** They are measured once, at acceptance (D68).

## Who does what

One **folder thread** beside the engine thread of Phase 2. A host has one repository, a repository at most one folder.

| Thread | Does | Never does |
|---|---|---|
| Engine | Writes the ledger and the folder's tables, as short jobs in the queue that all requests use. Answers what `MAIN` is, and gives texts | Opens a file of the folder, or waits for the folder thread |
| Folder | Reads, writes and renames files. Compares texts. Decides, and hands the engine one job at a time | Writes a table itself |
| Watcher (of `notify`) | Tells the folder thread which paths to look at | Anything else |

- **A job names what it was decided on:** the record, and the heads of the document. If either has changed, the engine refuses it, and the folder thread looks again. So nothing needs a lock across the two threads.
- **Longest job:** the intake of one save, which is one transaction like a request. The comparison of texts runs on the folder thread before it. The check for overlaps, which needs the ledger, is part of the job.
- **The engine tells the folder thread** after a commit which documents it touched. The message may be lost, since what is pending is derived. The queue between them is bounded, and when it is full it becomes "look at all".
- **One text comparison at a time.** This bounds the memory below.

**A blocked document stops no other (A3).** Each step for a document ends in done, wait or fault. After a fault the document is tried again after 1 second, then twice as long each time up to 5 minutes, or as soon as the watcher names it. The others go on.

**A file system that does not answer** holds the folder thread and all documents of the folder, but not the engine. `status` says since when nothing has moved.

## Pace

- **A document is published** when nothing has been entered for 2 seconds, and while somebody goes on typing at least every 30 seconds.
- **Where it cannot be asked whether a file is open,** at most once in 30 seconds. That bounds the [old files](3-publish.md#the-disk-it-costs).
- **Nothing is published while the file is unsettled:** it was changed less than 2 seconds ago, it is cut short and the 60 seconds are not over, or an old file waits to be taken in.

## Watcher and scan

**The scan is what counts, the watcher makes it quick.** Everything a watcher misses, the next scan finds.

- **A full scan runs** at the start, every 5 minutes, after a `Rescan` event or an error of the watcher, after a change of `.deveignore`, when iOS lets the app go on, and on `deve folder scan`. It lists names, sizes, times and inodes, and reads a file only if these differ from the record.
- **A file whose mtime or ctime is less than 2 seconds older than the look at it** is read again at the next scan, since a change in the same tick would not show.
- **What a scan misses:** on macOS a write through a mapping, until the program calls `msync` or ends. It is found then. On Windows there is no ctime of this kind; a change that keeps size and mtime is found there only by `deve folder scan --full`, which reads every file.
- **The host's own changes** come back as events too. They cost a look at the file, and the record says that it is the same.
- **inotify is asked for `EventKindMask::CORE`** only. Otherwise the scan wakes the watcher.
- **Each scan begins at the folder itself:** its inode, `folder.json`, the lock, and the [number of the run](3-publish.md#one-host-in-the-folder). On Linux a watcher follows a folder that was moved away and reports nothing of the one in its place.
- **If the watcher cannot start** or runs out of watches (`max_user_watches`), scans run every 30 seconds instead, and `status` says `WatcherFailed`. Nothing else changes.

## When something fails

| Fault | What stops | What `status` says | How it ends |
|---|---|---|---|
| Disk full, quota, no permission, read-only, before the swap | This publish. The host has not touched `P` | `FolderIo` with the system's code, and the document | [Ends the publish](3-publish.md#after-a-crash-or-a-failed-call) and tries again |
| The same, or a failed `fsync`, at the swap or after it | This document. `P` has the new text, or **is missing** if it failed between two renames | The same, and that the file is missing | The same function. The first thing that is tried again |
| Little space left on the disk of the store | New publishes, and keeping bytes that are no text | `LowSpace` | By itself, when 256 MB are free |
| Old files take 256 MB | New publishes | `OldFilesFull`, with the largest file and who has it open | When one goes. While a program holds them open there is no limit in time |
| The store's disk is full | The host, as in Phase 2 (`StoreIo`) | – | Phase 2's rules. The folder is as after a kill |
| The folder is gone, or another is in its place | Everything in the folder | `FolderHalted` | [3-names.md](3-names.md#a-file-is-gone) |
| Another host has the lock | The folder is not opened | `FolderInUse` | Tried again |
| The number of the run is a strange one | Everything in the folder | `FolderRestored` | `deve folder resume` ([3-publish.md](3-publish.md#after-a-restore-or-a-copy)) |
| The watcher | Nothing | `WatcherFailed` | Started again at each full scan |
| A path is blocked, a file is no text, the base is not representable | One document | `PathBlocked`, `NotUtf8`, `FileTooLarge`, `BaseNotRepresentable` | By itself or by command, as each section says |

- **No fault of the folder touches the ledger.** Every read, every edit through the CLI and every confirmation goes on as without a folder. The old system refused edits when its folder or watcher was broken, because the files held the state. Here only the commands on the folder itself answer with its fault.
- **The fault is as durable as it needs to be:** what was not published is still pending after a restart, and is tried and reported again. No row holds an error.

## Start and stop

- **At the start** the host answers clients as soon as the store is open. The folder thread first settles the open publishes and old files, then scans. Until then `status` says `scanning`.
- **At the stop** (`SIGTERM`, the drain of Phase 2) the folder thread begins no new step. The engine drains and closes the store as without a folder, and does not wait for it. The process then ends, at the latest 5 seconds later, in whatever step the folder thread is: the rules of a crash hold. A call into a file system that does not answer can keep the system from ending the process. The store is closed by then.
- **A spawned host with a folder does not stop after ten minutes without a client.** Otherwise a save in the editor would be entered only when the next `deve` command runs. It costs one process that stays. After a reboot the first `deve` command starts it, until Phase 6 brings an app that does. **Proposed, for the owner (Q9);** it adds an exception to Q10 of Phase 2 (`2-p6.md`).

## Who signs

- **The author** of an edit made in a file is an actor of kind external editor, one for each device. The device's key signs. The ledger says so for good, and undo by author can tell the files from the app.
- **What this promises.** An edit that this host took from a file has that author, and no command that the host builds has it. It is no proof against somebody who has the device's key: a client may hand in entries that it has signed itself (S2), and the key's grant names the external editor too. The same is true today of every author in a grant.
- **It needs a grant** with `MAIN`, any proposal, and the capabilities to edit text and tree. Only the root key signs grants.
  - **New repositories:** `init` puts the actor into the device's first grant. The first grant in B5's own vectors is of this form (`g1`).
  - **Repositories that exist:** `deve folder attach` asks for the root key once, as `deve grant` does. A host without root-key code, as on a server, answers `FolderAuthorMissing` and prints the `deve grant` command for a machine that has the key.
- **S2 §1.2 has to change by one sentence.** The default binding takes the only author among the key's grants. With the second actor there would be two, and every command would answer `AuthorNotBound`. Proposed: actors of kind external editor do not count there, so no session is bound to one. The grant is checked in the transaction itself, at the writer's cut, like that of any request.
- **If the grant is revoked or runs out,** nothing is taken in, and `status` says `FolderAuthorMissing`. The files stay as they are, and nothing is published over a changed one. Unchanged ones are still published.

**Proposed, for the owner (Q1).** The alternative is to enter these edits in the person's name. It needs no grant, but gives up what architecture §6 says, and nobody could tell what was typed in the app from what a script wrote into the file.

## Commands

All are methods of the wire as well (`folder.*`), with the same codes, and take `--json`. Texts and marks are paged as Phase 2's lists.

| Command | Does |
|---|---|
| `deve folder attach DIR` | [Tries the folder](3-publish.md#the-folder), shows what will come in and go out, asks, and attaches. `--yes` for scripts |
| `deve folder status` | The folder, its watcher, the last scan; for each document that is not clean: its state, code, and since when |
| `deve folder scan [--full]` | Looks now, and answers when what it found has been entered |
| `deve folder detach` | Stops, and leaves files and records. If `.deve/old/` holds something, it says so |
| `deve folder move DIR` | The folder was moved by the user: checks `folder.json` there and goes on |
| `deve folder resume [DOC]` | Ends a pause or a halt, as described where they occur |
| `deve folder restore [DOC]` | Writes files again: those that are missing, or one document under its best name. An existing file with other content is taken in first, as always, or kept if it is no text |
| `deve folder kept`, `kept export`, `kept discard` | Bytes that are no text, and unknown files in `.deve/old/` |
| `deve folder candidates [show]` | [Candidates](3-intake.md#asked-a-candidate), with the difference |
| `deve folder marks [show\|clear] [--saved-over]` | [Marks](3-intake.md#marks) |

- **`repo.status` gets one line:** no folder, clean, how many documents wait or have a fault, or halted.
- **The whole notebook as Markdown files** (`cli_export_inspect.d`) is `attach` on an empty directory and `detach`. A command of its own is not needed.
- **New codes:** `FolderBoundElsewhere`, `FolderUnsettled`, `FolderUnsupported`, `FolderHalted`, `FolderInUse`, `FolderRestored`, `FolderIo`, `LowSpace`, `FolderAuthorMissing`, `OldFilesFull`, `PathBlocked`, `NotUtf8`, `FileTooLarge`, `KeptFull`, `Ignored`, `HardLinked`, `WatcherFailed`, `NoFolder`. They go into the one table of codes (S2, gate A4).

## Memory

Against 512 MB for a server (D104). Estimated from the sizes of the structures, not measured:

| What | Bytes |
|---|---|
| For each document in memory: a node ID, the fingerprint of its file, a state | about 200, so 2 MB for 10,000 documents |
| The records with their lists of versions | in the store, read when needed |
| Comparing texts: the two texts, the line tables, the search | for a document of 100 KB under 2 MB. For the largest, 16 MiB, about 100 MB: 32 MB of text, 32 MB of line tables, and the search within its bounds |
| A list of 256 versions | one text at a time, and only for a save that takes something back |
| Two new libraries, `notify` and `ignore` | to be measured by the part that adds them |

- **The texts are compared as UTF-8 bytes,** cut at characters. As `char` they would take four times as much.
- **Lines beyond 2²⁰** are not put into a table ([3-intake.md](3-intake.md#which-diff)).
- **16 MiB** is the limit of one request in Phase 2 (S2 §4.3). A file above it is not taken in, whatever the reason that it grew.

## iOS, and an application that embeds the notebook

- **Without a folder, everything is as in Phase 2.** The folder is a row in the store. No row means no folder thread, no watcher and no state. That is the case on iOS in Phase 3, and the default for an application that embeds the notebook (ADR 0027, "a repository with no projection"). A folder is turned on later by `attach`, with the first scan.
- **On iOS the engine runs in the app (D111),** and the system may suspend or end it between any two instructions. For the folder that is a pause or a kill, and each step of a publish and an intake is made for both. After a pause a full scan runs before anything is written, because others may have changed the folder meanwhile.
- **Not decided here:** whether the iPad app offers a folder in Files. It would lie in the app's own container or be opened by the user through the system, and whether the exchange, the question for open files and a watcher work there is unknown. That is Phase 8's, after the trial on a real iPad that D111 asks for.
