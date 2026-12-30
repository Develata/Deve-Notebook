# Phase 3 spec: the folder in the host, its commands, and iOS

- **Status:** [Phase 3](3.md) spec (D125, D129, D132, D151). See [build steps and evidence](3-build.md).
- **No number here has been measured.** They are measured once, at acceptance (D68).

## Who does what

One **folder thread** beside the engine thread of an active repository. Each instance has at most one attached folder. The device process serves all of them.

| Thread | Does | Never does |
|---|---|---|
| Engine | Writes the ledger and the folder's tables, as short jobs in the queue that all requests use. Answers what `MAIN` is, and gives texts | Opens a file of the folder, or waits for the folder thread |
| Folder | Reads, writes and renames files. Compares texts. Decides, and hands the engine one job at a time | Writes a table itself |
| Watcher (of `notify`) | Tells the folder thread which paths to look at | Anything else |

- **A job names what it was decided on,** and the engine refuses it if that has changed. Then the folder thread looks again. So nothing needs a lock across the two threads. For an intake that is the record and the heads of `MAIN`. For the transactions of a publish it is the record and the open publish, not the heads: an edit confirmed meanwhile does not undo a swap that has happened.
- **Longest job:** the intake of one save, at most [100,000 ops](3-intake.md#a-text-that-cannot-be-entered) in one transaction. The folder thread compares versions and checks for overlaps through a Reader. The [engine turn](3.md#what-a-large-save-costs) rechecks the base, builds, signs and admits the edit, commits it and updates watched views. M7 measures waits at the host.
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

- **A full scan runs** at the start, every 5 minutes, after a `Rescan` event or an error of the watcher, after a change of `.deveignore`, when iOS lets the app go on, and on `deve folder scan`. It lists names, sizes, times and inodes, and reads a file only if these differ from the record, or if the record says that its text is [still to be read](3-names.md#what-a-scan-finds).
- **A file whose mtime or ctime is less than 2 seconds older than the look at it** is read again at the next scan, since a change in the same tick would not show.
- **What a scan misses:** on macOS a write through a mapping, until the program calls `msync` or ends. It is found then. On Windows there is no ctime of this kind; a change that keeps size and mtime is found there only by `deve folder scan --full`, which reads every file.
- **The host's own changes** come back as events too. They cost a look at the file, and the record says that it is the same.
- **inotify is asked for `EventKindMask::CORE`** only. Otherwise the scan wakes the watcher.
- **Each scan begins at the folder itself:** its inode, `folder.json`, and the [number of the run](3-publish.md#one-host-in-the-folder). On Linux a watcher follows a folder that was moved away and reports nothing of the one in its place.
- **If the watcher cannot start** or runs out of watches (`max_user_watches`), scans run every 30 seconds instead, and `status` says `WatcherFailed`. Nothing else changes.

## When something fails

| Fault | What stops | What `status` says | How it ends |
|---|---|---|---|
| Disk full, quota, no permission, read-only, before the swap | This publish. The host has not touched `P` | `FolderIo` with the system's code, and the document | [Ends the publish](3-publish.md#after-a-crash-or-a-failed-call) and tries again |
| The same, or a failed `fsync`, at the swap or after it | This document. `P` has the new text, or **is missing** if it failed between two renames | The same, and that the file is missing | The same function. The first thing that is tried again |
| What is to be written does not fit on the store's disk [with 256 MB to spare](3-publish.md#the-disk-it-costs) | Entering saves and names, keeping bytes, and, if the folder is on the same disk, publishes. The files stay as they are | `LowSpace` | By itself, when there is space |
| Old files take 256 MB | New publishes | `OldFilesFull`, with the largest file and who has it open | When one goes. While a program holds them open there is no limit in time |
| The store's disk is full | The affected instance, as in Phase 2 (`StoreIo`) | – | Phase 2's rules. The folder is as after a kill |
| The folder is gone, or another is in its place | Everything in the folder | `FolderHalted` | [3-names.md](3-names.md#a-file-is-gone) |
| A whole page has a bad folder row or the set of tables is incomplete | The folder only | `FolderCorrupt` | Forget the damaged, detached binding by ID where possible |
| A folder row has a newer encoding | The folder only | `FolderVersionUnsupported` | Open with a program that understands that row |
| A second attach, or a forget of the attached ID | That command | `FolderAlreadyAttached` | Detach first |
| Another host has the lock | The folder is not opened | `FolderInUse` | Tried again |
| The number of the run is a strange one, or missing | Everything in the folder | `FolderRestored` | The user says [which side is right](3-publish.md#after-a-restore-or-a-copy) |
| The watcher | Nothing | `WatcherFailed` | Started again at each full scan |
| A path is blocked, a file is no text, or its text cannot be entered | One document | `PathBlocked`, `NotUtf8`, `FileTooLarge`, `TooManyChanges`, `BaseNotRepresentable`, `CapacityExceeded` | By itself or by command, as each section says |

- **No fault of the folder touches the ledger.** Every read, every edit through the CLI and every confirmation goes on as without a folder. Only the commands on the folder itself answer with its fault.
- **The fault is as durable as it needs to be:** what was not published is still pending after a restart, and is tried and reported again. No row holds an error.

## Start and stop

- **When the instance opens** the host answers clients as soon as the store is open. The folder thread takes the lock, checks the [number of the run](3-publish.md#one-host-in-the-folder), and scans. The scan also ends what was [open](3-publish.md#after-a-crash-or-a-failed-call). Until it is through, `status` says `scanning`.
- **At the stop** (`SIGTERM`), in this order:
  1. The folder thread begins no new step.
  2. The engine drains as in Phase 2 (`2-p6.md`). An intake that is running is one of the jobs that it finishes, so the drain can take as long as the longest job.
  3. Each writer closes its store.
  4. After all stores close the process waits at most five seconds for the remaining folder threads together. The rules of a crash hold for any unfinished step.

  **An instance stopping on a storage failure** also stops its folder worker. A stuck worker keeps the folder lock. Once the store and caches are gone the place is free for another repository, but this path answers `FolderStopping` until the thread has ended. A different host trying to use the same folder gets `FolderInUse`.
- **An attached folder keeps its instance open even without clients.** A queued folder request keeps its lease past a disconnect. A detached review holds its worker through the last block or the reader's disconnect. Only a spawned process with no instance and no connection ends after ten minutes. After a reboot the first request for this repository starts its folder again.

## Who signs

**Decided (D121):** the author, its grant, and the default binding.

- **The author** of an edit made in a file is an actor of kind external editor, one for each device. The device's key signs. The ledger says so for good, and undo by author can tell the files from the app.
- **The limit.** It tells apart what the host itself builds. A program that has the device's key can sign under that name, as under every author in a grant of that key, since a client may hand in entries that it has signed itself (S2).
- **It needs a grant** with `MAIN`, any proposal, and the capabilities to edit text and tree. Only the root key signs grants.
  - **New repositories:** `init` puts the actor into the device's first grant (P7, part 6). The first grant in B5's own vectors is of this form (`g1`).
  - **Repositories without such a grant** need one signed by the root key: `deve folder attach` asks for the root key once, as `deve grant` does. A host without root-key code, as on a server, answers `FolderAuthorMissing` and prints the `deve grant` command for a machine that has the key.
- **The default binding** (S2 §1.2) does not count actors of this kind. Otherwise there would be two authors, and every command would answer `AuthorNotBound`.
- **For each entry** the grant is checked in the transaction itself, at the writer's cut, like that of any request, and by the same rule if the device has no usable clock (S2 §2.6): a grant without an end counts, one with an end does not.
- **If no grant counts,** nothing is taken in, and `status` says `FolderAuthorMissing`, or `ClockUnavailable` if only the clock is missing. The files stay as they are, and nothing is published over a changed one. Unchanged ones are still published.

## Commands

All are methods of the wire as well (`folder.*`), with the same codes, and take `--json`. Texts and marks are paged as Phase 2's lists.

| Command | Does |
|---|---|
| `deve folder attach DIR` | [Tries the folder](3-publish.md#the-folder), shows what will come in and go out, asks, and attaches. The attachment receipt stands even if the initial scan fails or exceeds the deadline. The error code is a notice on stderr or in JSON `notices.first_scan`. `--yes` for scripts |
| `deve folder status` | The folder, its watcher, the last scan, the number of open candidates across bindings; for each document that is not clean: its state, code, and since when |
| `deve folder scan [--full]` | Looks now, and answers when what it found has been entered. Counts saves put into new candidates since this request, including follow-up passes. Both replies carry `candidates` on the wire and in JSON and point readers to `deve folder candidates` in person |
| `deve folder detach`, `forget ID` | Stops, and leaves files and [records](3-names.md#the-first-scan). `forget` removes the records of a folder that is not attached |
| `deve folder move DIR` | The folder was moved by the user: checks `folder.json` there and goes on |
| `deve folder resume [DOC]` | **The files are right.** Ends a halt, or the pause of one document, and reads the files as always. The answer is stored until it is carried out |
| `deve folder restore [DOC]` | **The notebook is right.** Writes the text of every document, or of one under its best name. What a file had and the notebook does not goes to a candidate, or to `kept` if it is no text or cannot be entered. The answer is stored as well |
| `deve folder kept`, `kept export`, `kept discard` | Bytes that are no text, and unknown files in `.deve/old/` |
| `deve folder candidates [show]` | [Candidates](3-intake.md#asked-a-candidate), with the difference |
| `deve folder marks [show\|clear] [--saved-over]` | [Marks](3-intake.md#marks) |

- **After a restore** `resume` and `restore` [name the open requests](3-publish.md#after-a-restore-or-a-copy) of this CLI's journal and ask once. `--yes` confirms.
- **`repo.status` gets one line:** no folder, clean, how many documents wait or have a fault, or halted.
- **The whole notebook as Markdown files** (`cli_export_inspect.d`) is `attach` on an empty directory and `detach`. A command of its own is not needed.
- **New codes:** `FolderCorrupt`, `FolderVersionUnsupported`, `FolderAlreadyAttached`, `FolderBoundElsewhere`, `FolderUnsupported`, `FolderHalted`, `FolderInUse`, `FolderRestored`, `FolderIo`, `LowSpace`, `FolderAuthorMissing`, `OldFilesFull`, `PathBlocked`, `NotUtf8`, `FileTooLarge`, `TooManyChanges`, `KeptFull`, `Ignored`, `HardLinked`, `WatcherFailed`, `NoFolder`. They go into the one table of codes (S2, gate A4). `NeedsConfirmation`, `BaseNotRepresentable` and `CapacityExceeded` are there already.

## Memory

Against 512 MB for a server (D104). Estimated from the sizes of the structures, not measured:

| What | Bytes |
|---|---|
| For each document in memory: a node ID, the fingerprint of its file, a state | about 200, so 2 MB for 10,000 documents |
| The records with their lists of versions | in the store, read when needed |
| Comparing texts: the two texts, the line tables, the search | for a document of 100 KB under 2 MB. For the largest, 16 MiB, about 100 MB: 32 MB of text, 32 MB of line tables, and the search within its bounds. A search over breaks alone needs 6 MB more |
| A list of 256 versions | one text at a time, and only for a save that takes something back |
| Two new libraries, `notify` and `ignore` | to be measured by the part that adds them |

- **The texts are compared as UTF-8 bytes,** cut at characters. As `char` they would take four times as much.
- **16 MiB** is the limit of one request in Phase 2 (S2 §4.3). A file above it is not taken in.

## iOS, and an application that embeds the notebook

- **Without a folder, everything is as in Phase 2.** The folder is a row in the store. No row means no folder thread, no watcher and no state. That is the case on iOS in Phase 3, and the default for an application that embeds the notebook (ADR 0027, "a repository with no projection"). A folder is turned on later by `attach`, with the first scan.
- **On iOS the engine runs in the app (D111),** and the system may suspend or end it between any two instructions. For the folder that is a pause or a kill, and each step of a publish and an intake is made for both. After a pause a full scan runs before anything is written, because others may have changed the folder meanwhile.
- **Not decided here:** whether the iPad app offers a folder in Files, and whether the exchange, the question for open files and a watcher work there. That is Phase 8's, after the trial on a real iPad that D111 asks for.
