# Phase 3 spec: the folder's state, and how a file is published

- **Status:** a proposal of 2026-12-24, revised on 2026-12-25 after a review. The plan is [3.md](3.md). Nothing of it is built.
- **Evidence:** the trials of file systems and editors ([RESULTS](../../experiments/projection-trials/RESULTS.md)); the model of a publish ([README](../research/2026-12-24-projection-publish/README.md)).
- **Decided by D120:** the two renames where there is no exchange; that an old file stays until the system confirms that nobody has it open, or for a fixed time where that cannot be asked; the refusal of a folder that can do neither. The fixed time and the bound on the disk are proposed.

`P` is a document's file, `S` the staged file that takes its place, and an **old file** is what lay under `P` before. A **version** is a Frontier of the document's text on one branch. `MAIN` is the document's main version now.

**Three rules carry this file:**

1. **A file goes only by its row, and only with the bytes that the row expects.** [One procedure](#how-a-file-goes) deletes files, whatever they are.
2. **After a crash the host does not guess what happened.** Every open publish [ends the same way](#after-a-crash-or-a-failed-call), and the files are read like any others.
3. **One host works in a folder,** and [notices](#one-host-in-the-folder) if another has.

## What is stored, and by whom

**One authority for each question:**

| Question | Answer | Kind |
|---|---|---|
| What does the document say? | The ops in the ledger | primary |
| What is to be written to the file? | The text of `MAIN`, whenever it is not what the record says is in the file. The `heads` rows change in the transaction of each op, so an edit that is confirmed is pending in the same transaction | derived; no row of its own |
| What did the host last see in the file? | The file's **record** | primary, of this device only |
| What does the file hold now? | The file | outside our control |

**The ledger is never derived from the disk except by an op.** A record says what was on the disk. No read of the ledger looks at it, and deleting all records changes no document.

The tables lie in the store's file, so that an op taken from a file and the change of its record are one transaction. `deve-ledger` writes them, as everything in that file, and only the projection asks it to.

| Table | Key | Holds |
|---|---|---|
| `folder` | one row | Folder ID (16 random bytes), path, how it replaces a file (`exchange`, `two_renames` or, on Windows, `replace_file`), whether "is it open elsewhere?" can be asked there, the external editor's `ActorId`, whether the folder is attached, why it is halted, and the [number of the run](#one-host-in-the-folder) |
| `folder_files` | `NodeId` | The **record**: the name and parent that the file has, and the place in the ledger that this name was chosen for; the version, hash and length of the last text seen or written, and whether that text is the version's (it is not after a [candidate](3-intake.md#asked-a-candidate)); size, mtime, ctime, inode and birth time; the list of versions ([3-intake.md](3-intake.md#what-can-be-known-about-a-writer)); why it is paused, if it is. A directory has a record too, with name, place, inode and birth time |
| `folder_publish` | `NodeId` | The **open publish**: the names of `S` and of the old file, the version and hash of the text that `S` gets. For a [rename](3-names.md#what-the-ledger-does-to-the-folder): the new name and the place it is for |
| `folder_old` | the old file's name | The document, the hash or hashes expected in it, the version and the list of that time, and since when |
| `folder_candidates` | branch ID | The document, the reason and the time of a [candidate](3-intake.md#asked-a-candidate) |
| `folder_marks` | document, number | The [marks](3-intake.md#marks), the newest 1,000 of each document |
| `folder_kept` | document, hash | Bytes that are no text ([below](#bytes-that-are-not-a-text)) |

- **`attach` creates the tables,** and S1's schema version stays 1: a store without them has no folder. A program of Phase 2 that opens a store with them does not look at them and goes on writing documents. The next program that knows them finds these documents pending, as after any commit.
- **The name `projection_pending`,** which S1 reserves for a row in the op's transaction, stays unused: that row would be a second copy of a comparison.
- **What is pending after a restart** is found by one pass over `heads` and the records: a document whose heads are not the record's version, or whose record says that the file has another text. No text is loaded for that. While the host runs, each commit says which documents it touched.
- **Equal text is no write.** If `MAIN` has the bytes that the record names, only the record's version moves.
- **The records name versions and hashes,** never commit numbers, which a restored store gives out again (D98).

## The folder

```text
notes/                 the folder
  .deve/
    folder.json        folder ID, RepoId, and a sentence for whoever finds it
    .gitignore         "*"
    lock               held by the host that works here
    run                a random number, new at each start of the host
    old/               staged and old files, with random names
  计划.md
```

**The staged and old files lie in the folder itself.** They must be on the file system of `P`, and a directory elsewhere may not be: in a container each mounted folder is a file system of its own. The name is hidden, and our own scan and watcher leave `.deve/` out.

**Attaching a folder** (`deve folder attach DIR`):

1. The folder is a directory of ours, not inside another attached folder, and its `folder.json` is missing or names this store. Otherwise `FolderBoundElsewhere`. So a folder that a sync tool copied to a second device is not taken over by the host there.
2. The host takes the lock, and tries with a second handle whether it holds.
3. It **tries** the file system, with files of its own in `.deve/old/`: the exchange, else the rename that does not replace. With neither: `FolderUnsupported`, which names the operation and the file system. Its name decides nothing.
4. It tries whether a file keeps its inode and birth time through these, and says "no identity" if not ([3-names.md](3-names.md#what-a-scan-finds)).
5. It tries whether it can ask if a file is open elsewhere: it holds one open, then only maps one, and asks each time. The answers must be yes, yes, and afterwards no.
6. It makes files durable once (`F_FULLFSYNC` on macOS, else `fsync`) and stops with `FolderUnsupported` if that is refused.
7. One transaction writes the `folder` row. Then the first scan runs ([3-names.md](3-names.md#the-first-scan)).

**What tools that watch the folder do with `.deve/`:**

| Tool | What the user or the host does |
|---|---|
| git | `.deve/.gitignore` says `*` |
| Dropbox | It has a mark for a folder that it is not to sync: an extended attribute, whose name on macOS depends on the version, and which team accounts do not have ([Dropbox](https://help.dropbox.com/sync/ignored-files), read). The host sets both on `.deve/` and goes on if it cannot |
| Syncthing | A line `/.deve` in `.stignore`, in the root of its folder ([Syncthing](https://docs.syncthing.net/users/ignoring.html), read). That file is the user's; `attach` prints the line |
| Others | They copy old files for ten minutes or so. This costs traffic and harms nothing, since only names in `folder_old` are ours |

None of these tools was tried. A folder in iCloud Drive, whose files the system may take off the disk, was not either.

### One host in the folder

Two stores can name the same folder: one is a restored copy of the other, and both have its folder ID. The lock of the store does not stop that.

- **The lock.** The host takes an exclusive lock on `.deve/lock` before it looks at anything, and holds it as long as it works there. A second one answers `FolderInUse`. At each scan it looks whether the path still leads to the file that it has locked.
- **Where the lock holds.** Within one system. It does **not** across a folder that a Mac shares into a container: each side got the lock while the other held it (observed). There `attach` warns, and only the next point is left.
- **The number of the run.** At each start the host draws a random number. One transaction writes it into the `folder` row beside the one that it found, then it goes into `.deve/run`, and a second transaction forgets the older one. The host compares it at the start, at each scan and before each round of publishes. If the file has another number, somebody else has worked here, or something was put back: the folder is **halted** (`FolderRestored`).

### After a restore or a copy

A store can be put back from a backup without the folder, the folder without the store, or both, over the files that are there or in place of them. What the rows say about the disk may then be about another one.

**What is thrown away:** nothing needs to be. No rule in this file rests on an inode. The inodes in the records serve only to [recognize a renamed file](3-names.md#what-a-scan-finds), and one that does not fit is a new file with a known text or path.

**What happens,** if the numbers of the run show it:

1. The folder is halted. Edits in the app go on. So requests that a client still has open can be sent again before anything comes in from the files.
2. `deve folder resume` ends that. It first lets this CLI's journal finish what it has open.
3. **A file that has exactly the text of its record or of an older version** on its list is nobody's edit then, and is published again. Otherwise a folder from last week would take back this week's edits.
4. Any other text is an edit, as always. A file in `old/` that no row knows [stays](#a-file-that-nobody-knows).

**It is a heuristic: the numbers can fit although something was put back.**

- **Store and folder,** from a copy of the same run: the rows and files are of one moment, except for what is newer in the folder. The rules for a crash cover this. The model has it with a copy from every step, put back in three ways.
- **The folder alone,** from a copy of the same run, as of last week on a server that has run for a month: the older texts look as if somebody had saved them. Each document goes back, with the mark [`TakenBack`](3-intake.md#marks), and the history has what went. `git checkout` of an older version looks the same, and is meant. *Proposed, for the owner (Q15).* Nobody needs a backup of the folder: `deve folder restore` writes the files from the ledger, and the guide has to say so.
- **The folder alone, from the run before,** if the host was killed between writing the new number and forgetting the older one. The same happens.

**What ends at a restore, proposed for the owner (Q13):**

| Promise | After a restore |
|---|---|
| No saved text is lost | Holds for what the folder still has |
| A save is entered once | **Withdrawn.** The restored ledger may lack a request that had reached the file. The text comes in from the file, and a client that never got its answer sends the request once more. Then it stands twice |
| The author is right | **Withdrawn** for text that only the lost ledger had. It comes back as the external editor's |

The alternative is to keep a list of the last requests in the folder. It needs a second durable copy of the ledger's receipts, on a disk that others write to.

## A publish

It starts when the text of `MAIN` is not what the record says is in the file, at the [pace](3-host.md#pace) of the host, and only when nothing about the document waits to be read.

| Step | With the exchange | With two renames |
|---|---|---|
| 1 Look | `P` is a regular file with one name and the record's bytes, or is missing as the record says. No old file of the document waits to be taken in | the same |
| 2 Create | `S`, **empty**, under a new random name (`O_EXCL`), with the mode of `P` | the same |
| 3 Open | One transaction: the open publish | the same |
| 4 Stage | Write the text. Give it an mtime of now, or 1 ms after that of `P` if that is later. `fsync` it and `old/` | the same |
| 5 Swap | Exchange `S` and `P`. If `P` is missing, only 5c | a. Rename `P` to the old file's name, without replacing. b. `fsync` both directories. c. Rename `S` to `P`, without replacing |
| 6 Durable | `fsync` both directories | the same |
| 7 Close | One transaction: the record names the new version; the old file gets a row that expects the bytes of the version it had; the open publish goes | the same |
| 8 Old file | It [goes](#how-a-file-goes), or is taken in first | the same |

- **Nothing that has content lies in `old/` without a row.** A crash between 2 and 3 leaves an empty file.
- **Step 1 is not what keeps edits safe.** A file can change right after it. It only spares a swap that would be followed by an intake.
- **Step 5 takes whatever is there.** If an editor saved just before, its text is now the old file, and step 8 takes it in. If `P` turns out to be a directory or a link, it is swapped back.
- **`P` has `MAIN`'s bytes at the moment of the swap.** Nothing can be promised for any later moment, since any program may write.
- **Step 5c finds a new `P`** (`EEXIST`): an editor made it in between. Nothing is overwritten. The publish ends [as after a failed call](#after-a-crash-or-a-failed-call).
- **Why two renames and not a hard link and a rename:** with a link `P` never goes missing, but the rename replaces what an editor put there in between, and that text is gone. The model shows it.
- **A file with a second hard link** is not published over: the other name would keep the old text and nobody would see it. `status` says `HardLinked`, and what is saved through either name is taken in. *Proposed, for the owner (Q14).*
- **Several documents can share the transactions** of steps 3 and 7. `attach` and `restore` publish in groups of 64.
- **On Windows** `ReplaceFileW` with a backup name does step 5. Error 1177 leaves `P` missing, the old file under the backup's name and `S` in place, as after step 5a. Errors 1175 and 1176 change no name. All of this was read, not tried.
- **"The publish is complete"** (architecture §6) means that the old file's row is settled. The record moves at step 7, because the new file is on the disk then, whatever the old one holds.

### After a crash or a failed call

The host may be killed, the power may fail, iOS may stop the app, or any call of steps 2 to 6 may fail. The same function runs, at the start or at once:

1. **One transaction ends the open publish.**
   - What lies under the names of `S` and of the old file gets a row in `folder_old`. It expects **either** text: that of the record or that which was staged, also a beginning of the latter.
   - The version that was staged joins the list of those that `P` may have held. It does not if `S` still has the whole staged text and `P` that of the record: then the swap did not happen.
2. **From there everything is as always.** `P` is read: it has the record's text, the staged one, another one, no text, or it is missing. The old files go or are taken in. What `MAIN` has is still pending, and is published with a new `S`.

What `P` holds then (the states that ADR 0022 §3 asks for), with or without a still newer edit, which is pending by itself:

| `P` holds | What follows |
|---|---|
| The staged text | No op. The record moves to its version |
| The text of the record | No op. The document is published again |
| Another text | An [intake](3-intake.md#which-version-it-is-an-edit-of), once |
| Bytes that are no text | They are kept, and the document [pauses](#bytes-that-are-not-a-text) |
| Nothing | The document is published again. The host cannot tell its own gap from a deletion |

- **So no row and no rule says whether the swap happened.** The first version of this spec concluded it from inode numbers. A backup that is written back into the same files keeps the numbers and brings the texts back, and one that is copied over the folder does the opposite. The model has both as controls.
- **After a failed `fsync`** the old files stay until one of the directory has succeeded. `S` is not used again, since a system may drop what it could not write.
- **`P` can be missing** from step 5a until the next publish of the document, which is the first thing that the host does for it. If the folder can no longer be written, that lasts as long as the fault, and `status` names the document.
- **One case cannot be told apart:** the host is killed between 5 and 7, and before it starts again somebody saves exactly the text from before the publish. That looks like a swap that did not happen. The newer text is published again. The user has to undo once more; both texts are in the history.

### How a file goes

Everything in `old/` leaves the disk by this procedure and by no other. In this order:

1. **The file has one name.** Otherwise somebody can still open it by the other, and it stays.
2. **Nobody has it open.** Linux says so with a write lease, macOS with a list of the processes. After "one name" and "nobody" none can come back: the name is random, and nothing else writes into `.deve/`.
3. **Its bytes, read now, are what the row expects.** If they are not, the text is [taken in](3-intake.md) as an edit of the version in the row, and the row then expects these bytes.
4. **It is deleted,** the directory is made durable, and then the row goes. In the other order a loss of power brings the file back without its row.

| Folder | An old file with the expected bytes goes |
|---|---|
| "Is it open elsewhere?" can be asked (APFS, ext4, tmpfs) | as soon as nobody has it open, usually at once. As long as somebody has, it stays |
| It cannot be asked, or the answer was wrong at `attach` (overlayfs, a macOS folder shared into a container) | **10 minutes** after it was displaced |
| The host may not ask for this file, because it belongs to another user | the same 10 minutes |

- **What the ten minutes protect:** a save that was under way at the swap, and a program that keeps the file open and writes again within them.
- **What they do not protect:** a program that writes into the old file later than that. Its text is lost, without a sign. The model has this as a limit that it reproduces. Editors do not work so: each one tried opens the file for the save and closes it. A program that appends to a log does, and one that maps the file may.

**Decided (D120):** that it stays, and that a fixed time takes the place of an answer. **Proposed, for the owner:** the ten minutes and the numbers below (Q8).

### The disk it costs

- **Where it can be asked,** one old file for a moment. A program that holds files open can keep them there **without any limit in time**, and the host does not delete them.
- **Where it cannot,** a document is published at most every 30 seconds, so at most 21 old files of it exist: 2 MB for a document of 100 KB, 21 MB for one of 1 MB.
- **All old files together** may take 256 MB. Beyond that publishes wait until one has gone, and `status` names the largest and who has it open (`OldFilesFull`). Nothing is deleted early.
- **The store comes first.** If the folder lies on the store's file system, no publish begins and no bytes are kept while less than 256 MB would be left free (`LowSpace`). So the folder does not use up what the ledger needs for its next commit. Other programs still can.

### A file that nobody knows

A file in `old/` without a row is there after a restore, or after a crash between steps 2 and 3.

- **It is empty:** it goes by the [procedure above](#how-a-file-goes), as if a row expected an empty file. Where it cannot be asked who has it open, that is ten minutes after the host first saw it.
- **Anything else stays,** also what is written into an empty one before it goes. It may be the only copy of a save. It is not read as an edit, since nobody knows of what. It goes by no clock and does not count for the 256 MB. `deve folder kept` lists it, and `kept discard` removes it when the user says so.

## Bytes that are not a text

ADR 0022 §3 fixes the properties. A tracked file, or an old file, that is not valid UTF-8 or is larger than 16 MiB makes no op.

| Where | What the host does | How it goes on |
|---|---|---|
| A new file | Nothing; `status` lists it with `NotUtf8` | When it is a text, it is a new document |
| At `P`, with or without a pending version | One transaction keeps the bytes and pauses the document. Nothing is published over them | By itself, when `P` is a text of up to 16 MiB again: taken in once, [like any saved text](3-intake.md) |
| In an old file, after a swap or by a late write | The same transaction for the old file, whose row then expects these bytes. The record stays as step 7 left it | Only by `deve folder resume DOC`. That ends the pause and does nothing else. What `P` holds is taken in after it |

- **The pause is durable with the bytes,** in one transaction. Before it the record does not move and nothing is published. A crash before it finds the file as it is then.
- **A version of the bytes counts as observed when that transaction has returned.** If another program replaces them between the read and the transaction, or before a crash, they were overwritten outside before the host had them. ADR 0022 promises to keep every observed version, and needs this sentence.
- **Two more ways out for bytes at `P`,** since they are kept. If the user deletes the file, the pause ends and the rule for a [missing file](3-names.md#a-file-is-gone) applies. `deve folder restore DOC` writes the document's text. The file becomes an old file, and its row expects the bytes that were kept, so they do not pause the document again.
- **While a document is paused** no op comes from its file and nothing is written to it. Edits in the app go on. Other documents are not affected.
- **Every version that was observed stays** in `folder_kept`, also a later one through an old descriptor, until `deve folder kept discard`. `deve folder kept export` writes one out byte for byte. They lie in the store, so a backup has them.
- **What is not read is not copied, and is not written over either.** That goes for a file over 16 MiB (`FileTooLarge`), also if it is a text, and for every further version once 64 of them or 256 MB are kept (`KeptFull`). The file stays where it is, and an old one is not deleted, until the user makes it smaller or discards something.

### A path that is taken before the first publish

There is no record yet, so there is no version to compare with, and none is made up:

- **The bytes are those of the document:** the record is written, and nothing else.
- **They differ:** the file is a stranger. It keeps its name and becomes a new document of its own. The document that the ledger had is published under a [name with a suffix](3-names.md#two-nodes-for-one-name). That is the same state as two devices that each made a `计划.md`, and needs no rule of its own.
- **They are not a text,** or the path holds something that is no regular file: it is not touched, and the document gets a suffix as well.

## Why nothing is lost or entered twice

The model walks through every order of the steps above, each as an action of its own, with kills, losses of power and restores between any two, against programs that save in place, rename over `P`, save as Vim does, hold the old file open, or come through a second name. It checks, in terms of the ledger and the files that remain:

1. **Nothing is lost.** A save that was whole is in the ledger, or lies in a file, or a program outside has overwritten or removed it itself.
2. **Nothing is entered twice.** A save gives at most one op, on whatever branch, and the host's own output gives none in the ledger that knows it.
3. **The end.** When everyone else stops, `P` has the text of `MAIN`, no publish is open and no old file is left.

It holds for both ways to replace a file. Each rule that it rests on has a control in which the rule is broken and a check fails. Which version a save is an edit of is another question, with [another model](3-intake.md#which-version-it-is-an-edit-of).

**It rests on five assumptions:**

- An exchange and a rename happen as one step for every other program (observed on the systems of the trials).
- What `fsync` or `F_FULLFSYNC` has confirmed survives a loss of power (read).
- After a loss of power, a program's change of a name has not overtaken what happened to that name before (inferred from journaling file systems). The host's own two renames do not rely on it: there is an `fsync` between them.
- The store's transactions are durable when they return (S1).
- No other program writes into `.deve/`, and the answer to "who has it open?" is right where `attach` found it so.

**Without `fsync` by the other program,** a loss of power can take its last save, whatever the host does. What the host has taken in is safe: before the transaction it makes the file and its directory durable itself. Otherwise the record could say more than the disk holds, and the old text would come back looking like an edit.
