# Phase 3 spec: the folder's state, and how a file is published

- **Status:** a proposal of 2026-12-24, for review. The plan is [3.md](3.md). Nothing of it is built.
- **Evidence:** the trials of file systems and editors ([RESULTS](../../experiments/projection-trials/RESULTS.md)); the model of a publish ([README](../research/2026-12-24-projection-publish/README.md)).
- **Decided by D120:** the two renames where there is no exchange; that an old file stays until the system confirms that nobody has it open, or for a fixed time where that cannot be asked; the refusal of a folder that can do neither. The fixed time and the bound on the disk are proposed.

`P` is a document's file, `S` the staged file that takes its place, and an **old file** is what lay under `P` before. A **version** is a Frontier of the document's text on one branch. `MAIN` is the document's main version now.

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
| `folder` | one row | Folder ID (16 random bytes), path, how it replaces a file (`exchange`, `two_renames` or, on Windows, `replace_file`), whether "is it open elsewhere?" can be asked there, the external editor's `ActorId`, whether the folder is attached, and the number of the last run ([below](#a-file-that-nobody-knows)) |
| `folder_files` | `NodeId` | The **record**: the name and parent that the ledger gave the node, and the file's name as the file system gives it back; the version, hash and length of the last text seen or written, and whether that text is the version's (it is not after a [candidate](3-intake.md#asked-a-candidate)); size, mtime, ctime, inode and time of creation; the list of versions (see [3-intake.md](3-intake.md#which-version-it-is-an-edit-of)); why it is paused, if it is. A directory has a record too, with its names and inode only |
| `folder_publish` | `NodeId` | The **open publish**: the version and hash of `S`, its name and inode; the name that the old file will get, and the version and hash expected in it. For a [move](3-names.md#what-the-ledger-does-to-the-folder): the names before, between and after |
| `folder_old` | the old file's name | The document (none for [a file that nobody knows](#a-file-that-nobody-knows)), the version and hash expected in it, the list of versions of that time and the version that displaced it, and when |
| `folder_marks` | document, number | The [marks](3-intake.md#marks), the newest 1,000 of each document |
| `folder_kept` | document, hash | Bytes that are no text ([below](#bytes-that-are-not-a-text)) |

- **`attach` creates the tables,** and S1's schema version stays 1: a store without them has no folder. A program of Phase 2 that opens a store with them does not look at them and goes on writing documents. The next program that knows them finds these documents pending, as after any commit.
- **The name `projection_pending`,** which S1 reserves for a row in the op's transaction, stays unused: that row would be a second copy of a comparison.
- **What is pending after a restart** is found by one pass over `heads` and the records: a document whose heads are not the record's version, or whose record says that the file has another text. No text is loaded for that. While the host runs, each commit says which documents it touched.
- **No file goes into `.deve/old/` before a row names it,** with one exception: `S` itself, until step 3. So what lies there without a row has never been under a document's path.
- **Equal text is no write.** If `MAIN` has the bytes that the record names, only the record's version moves.
- **A restored store** has old records. A newer file is then an outside edit like any other, and an equal one moves the record. The records name versions and hashes, never commit numbers, which a restored store gives out again (D98).

## The folder

```text
notes/                 the folder
  .deve/
    folder.json        folder ID, RepoId, and a sentence for whoever finds it
    .gitignore         "*"
    run                a random number, new at each start of the host
    old/               staged and old files, with random names
  计划.md
```

**The staged and old files lie in the folder itself.** They must be on the file system of `P`, and a directory elsewhere may not be: in a container each mounted folder is a file system of its own. The name is hidden, and our own scan and watcher leave `.deve/` out.

**Attaching a folder** (`deve folder attach DIR`):

1. The folder is a directory of ours, not inside another attached folder, and its `folder.json` is missing or names this store. Otherwise `FolderBoundElsewhere`. So a folder that a sync tool copied to a second device is not taken over by the host there.
2. The host **tries** the file system, with files of its own in `.deve/old/`: the exchange, else the rename that does not replace. With neither: `FolderUnsupported`, which names the operation and the file system. Its name decides nothing.
3. It tries whether it can ask if a file is open elsewhere: it holds one open, then only maps one, and asks each time. The answers must be yes, yes, and afterwards no.
4. It makes files durable once (`F_FULLFSYNC` on macOS, else `fsync`) and stops with `FolderUnsupported` if that is refused.
5. One transaction writes the `folder` row. Then the first scan runs ([3-names.md](3-names.md#the-first-scan)).

**What tools that watch the folder do with `.deve/`:**

| Tool | What the user or the host does |
|---|---|
| git | `.deve/.gitignore` says `*` |
| Dropbox | It has a mark for a folder that it is not to sync: an extended attribute, whose name on macOS depends on the version, and which team accounts do not have ([Dropbox](https://help.dropbox.com/sync/ignored-files), read). The host sets both on `.deve/` and goes on if it cannot |
| Syncthing | A line `/.deve` in `.stignore`, in the root of its folder ([Syncthing](https://docs.syncthing.net/users/ignoring.html), read). That file is the user's; `attach` prints the line |
| Others | They copy old files for ten minutes or so. This costs traffic and harms nothing, since only names in `folder_old` are ours |

None of these tools was tried. A folder in iCloud Drive, whose files the system may take off the disk, was not either.

## A publish

It starts when the text of `MAIN` is not what the record says is in the file, at the [pace](3-host.md#pace) below, and only when nothing about the document waits to be read.

| Step | With the exchange | With two renames |
|---|---|---|
| 1 Look | `P` is a regular file with the record's bytes, and no old file of the document waits to be taken in | the same |
| 2 Stage | Create `S` under a new random name (`O_EXCL`). Write the text. Give it the mode of `P`, and an mtime of now, or 1 ms after that of `P` if that is later. `fsync` it and its directory | the same |
| 3 Open | One transaction: the open publish | the same |
| 4 Swap | Exchange `S` and `P`. If `P` is missing, as in a first publish, only 4c | a. Rename `P` to an old file's name, without replacing. b. `fsync` both directories. c. Rename `S` to `P`, without replacing |
| 5 Durable | `fsync` both directories | the same |
| 6 Close | One transaction: the record names the new version; the old file gets a row with the version it displaced; the open publish goes | the same |
| 7 Old file | [Read it again](#the-old-file) | the same |

- **Step 1 is not what keeps edits safe.** A file can change right after it. It only spares a swap that would be followed by an intake.
- **Step 4 takes whatever is there.** If an editor saved just before, its text is now the old file, and step 7 takes it in. If `P` turns out to be a directory or a link, it is swapped back.
- **Step 4c finds a new `P`** (`EEXIST`): an editor made it in between. Nothing is overwritten. The publish ends without moving the record, `S` goes, the old file gets its row, and the new `P` is an outside edit like any other.
- **Why two renames and not a hard link and a rename:** with a link `P` never goes missing, but the rename replaces what an editor put there in between, and that text is gone. The model shows it in seven steps.
- **On Windows** `ReplaceFileW` with a backup name does step 4. Error 1177 leaves `P` missing, the old file under the backup's name and `S` in place. That is the state after step 4a, and it goes on the same way. Errors 1175 and 1176 change no name. All of this was read, not tried.
- **"The publish is complete"** (architecture §6) means that the old file's row is settled. The record moves at step 6, because the new file is on the disk then, whatever the old one holds.

### After a crash

The host may be killed, the power may fail, or iOS may stop the app between any two steps. At the start it looks at the rows and names of each open publish:

| What is there | What happened | What it does |
|---|---|---|
| No open publish, a file in `old/` without a row | Killed between 2 and 3 | Deletes it: it was staged and never swapped. Not so [after a restore](#a-file-that-nobody-knows) |
| `S` has its own inode, and there is no old file | Step 4 did not happen | Ends the publish. Deletes `S` **only if it still holds the text that was staged**; otherwise it is an old file whose version is the staged one |
| The name of `S` holds another inode | The exchange happened | Goes on at 5 |
| `P` missing, the old file and `S` there | Between 4a and 4c | Goes on at 4b |
| `S` gone | 4c happened. In a first publish there is no old file | Goes on at 5 |
| `P` and the old file and `S` there | A new `P` was made in between | As `EEXIST` above |
| The open publish is gone, the old file has a row | After 6 | Step 7 |

- **The inode decides, not the bytes.** An outside program may have saved the very text that was staged. After a power failure the names may be back while the bytes are not.
- **The second row's condition** came out of the model: a program saves into the new `P` before step 5, and the power fails. The exchange is undone, and the saved text lies in `S`.
- **On Windows** the old file's presence decides instead, until a trial shows what identity a file has after `ReplaceFileW`.
- **What `P` holds then does not matter to this table.** After it, `P` is read as always: the record's bytes; the new version; a new valid text; bytes that are no text; or nothing. The last three are [3-intake.md](3-intake.md), [below](#bytes-that-are-not-a-text) and [3-names.md](3-names.md#a-file-is-gone). A still newer version is pending by itself.

### A file that nobody knows

After a store is restored from a backup, `old/` may hold files that the restored rows do not know. Such a file may be the only copy of an outside edit, and it looks like a staged one.

- **The host has to notice the restore.** At each start it draws a random number and writes it into its `folder` row and then into `.deve/run`. A backup is taken while no host runs, so a store restored after a later start has another number than the folder.
- **If the numbers differ, or `.deve/run` is missing,** each file in `old/` without a row gets one in `folder_old`, in the transaction that writes the new number: a row without a document. So it is known as unknown at every later start too. The rules for old files below do not apply to it: it is not read, makes no edit, goes by no clock, and does not count for the 256 MB. `deve folder kept` lists it, and `deve folder kept discard` removes it when the user says so. A crash between the two writes looks the same and costs no more than such a list.

## The old file

A program that had `P` open goes on writing into the old file. So the host **first asks whether somebody has it open, and then reads it.** In the other order a program can write and close in between, and its text goes unread. After the answer "nobody" none can come back, since the name is random and hidden.

- **Its bytes differ from what its row expects:** an outside edit of the version in the row. It is taken in, and the row then expects the new bytes.
- **They are equal, and nobody has it open:** it is deleted, the directory is made durable, and then the row goes. In the other order a power failure brings the file back without its row.
- **They are equal, and it is open or cannot be asked:** it stays, and is looked at again.

| Folder | The old file goes |
|---|---|
| "Is it open elsewhere?" can be asked (APFS, ext4, tmpfs) | as soon as nobody has it open, usually at once. As long as somebody has, it stays |
| It cannot be asked, or the answer was wrong at `attach` (overlayfs, a macOS folder shared into a container) | **10 minutes** after it was displaced |
| The host may not ask for this file, because it belongs to another user | the same 10 minutes |

- **What the ten minutes protect:** a save that was under way at the swap, and a program that keeps the file open and writes again within them.
- **What they do not protect:** a program that writes into the old file later than that. Its text is lost, without a sign. The model has this as a limit that it reproduces. Editors do not work so: each one tried opens the file for the save and closes it. A program that appends to a log does, and one that maps the file may.
- **The disk it costs.** Where it can be asked, one old file for a moment. Where it cannot, a document is published at most every 30 seconds, so at most 21 old files of it exist: 2 MB for a document of 100 KB, 21 MB for one of 1 MB. All old files together may take 256 MB. Beyond that the next publish waits, for at most ten minutes, and `status` says so (`OldFilesFull`). Nothing is deleted early.

**Decided (D120):** that it stays, and that a fixed time takes the place of an answer. **Proposed, for the owner:** the ten minutes, the 30 seconds and the 256 MB (Q8).

## Bytes that are not a text

ADR 0022 §3 fixes the properties. A tracked file, or an old file, that is not valid UTF-8 or is larger than 16 MiB makes no op.

| Where | What the host does | How it goes on |
|---|---|---|
| A new file | Nothing; `status` lists it with `NotUtf8` | When it is a text, it is a new document |
| At `P`, with or without a pending version | One transaction keeps the bytes and pauses the document. Nothing is published over them | By itself, when `P` is a text again: taken in once, [like any saved text](3-intake.md) |
| In an old file, after a swap or by a late write | The same transaction for the old file, whose row then expects these bytes. The record stays as step 6 left it | Only by `deve folder resume DOC`. That ends the pause and does nothing else. What `P` holds is taken in after it |

- **The pause is durable with the bytes,** in one transaction. Before it the record does not move and nothing is published. A crash before it finds the file as it was.
- **Two more ways out for bytes at `P`,** since they are kept. If the user deletes the file, the pause ends and the rule for a [missing file](3-names.md#a-file-is-gone) applies. `deve folder restore DOC` writes the document's text. The file becomes an old file, and its row expects the bytes that were kept, so they do not pause the document again.
- **While a document is paused** no op comes from its file and nothing is written to it. Edits in the app go on. Other documents are not affected.
- **Every version of the bytes that the host has read stays** in `folder_kept`, also a later one through an old descriptor, until `deve folder kept discard`. `deve folder kept export` writes one out byte for byte. They lie in the store, so a backup has them.
- **What is not read is not copied, and is not written over either.** That goes for a file over 16 MiB, and for every further version once 64 of them or 256 MB are kept (`KeptFull`). The file stays where it is, and an old one is not deleted, until the user discards something.

### A path that is taken before the first publish

There is no record yet, so there is no version to compare with, and none is made up:

- **The bytes are those of the document:** the record is written, and nothing else.
- **They differ:** the file is a stranger. It keeps its name and becomes a new document of its own. The document that the ledger had is published under a [name with a suffix](3-names.md#two-nodes-for-one-name). That is the same state as two devices that each made a `计划.md`, and needs no rule of its own.
- **They are not a text,** or the path holds something that is no regular file: it is not touched, and the document gets a suffix as well.

## Why nothing is lost or entered twice

The model walks through every order of the steps above, with kills and power failures between any two, against programs that save in place, rename over `P`, save as Vim does, hold the old file open, or save from an old buffer. It checks, in terms of the ledger and the files that remain:

1. **Nothing is lost.** A text that a program saved whole is the text of a version in the ledger, or lies in a file, or a program outside has overwritten it itself. An edit confirmed in the app leaves `MAIN` only through a writer that had seen it, or through a save that is [exactly an older text](3-intake.md#a-save-that-is-exactly-an-older-text).
2. **Nothing is entered twice.** A save gives at most one op, on whatever branch. The host's own output gives none.
3. **What one program alone saves last** is what the document says.
4. **The end.** When everyone else stops, `P` equals `MAIN`, no publish is open and no old file is left.

It holds for both ways to replace a file. Each rule that it rests on has a control in which the rule is broken and a check fails. The [README](../research/2026-12-24-projection-publish/README.md) lists them and says what the model does not see.

**It rests on four assumptions:**

- An exchange and a rename happen as one step for every other program (observed on the systems above).
- What `fsync` or `F_FULLFSYNC` has confirmed survives a loss of power (read).
- After a loss of power, a program's change of a name has not overtaken what happened to that name before (inferred from journaling file systems). The host's own two renames do not rely on it: there is an `fsync` between them.
- The store's transactions are durable when they return (S1).

**Without `fsync` by the other program,** a loss of power can take its last save, whatever the host does. What the host has taken in is safe: before the transaction it makes the file and its directory durable itself. Otherwise the record could say more than the disk holds, and the old text would come back looking like an edit.
