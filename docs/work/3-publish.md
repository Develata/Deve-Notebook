# Phase 3 spec: the folder's state, and how a file is published

- **Status:** written on 2026-12-24, revised on 2026-12-25 after three reviews. The owner approved its questions (D125), and on 2026-12-27 how macOS is asked for open files (D151). The plan is [3.md](3.md). Nothing of it is built.
- **Evidence:** the trials of file systems and editors ([RESULTS](../../experiments/projection-trials/RESULTS.md)); the model of a publish ([README](../research/2026-12-24-projection-publish/README.md)).
- **Decided:** [D120, D125 and D151](3.md#decided).

`P` is a document's file, `S` the staged file that takes its place, and an **old file** is what lay under `P` before. A **version** is a Frontier of the document's text on one branch. `MAIN` is the document's main version now.

**Three rules carry this file:**

1. **An old file goes only by its row, and only if it has, whole, a text that the row expects.** Whatever else lies there stays or is taken in. [One procedure](#how-an-old-file-goes) deletes old files.
2. **Nothing is concluded from a state that is not fully known.** After a crash every open publish [ends the same way](#after-a-crash-or-a-failed-call). After a restore that it notices, the host [stops, and the user says which side is right](#after-a-restore-or-a-copy).
3. **One host works in a folder.**

## What is stored, and by whom

**One authority for each question:**

| Question | Answer | Kind |
|---|---|---|
| What does the document say? | The ops in the ledger | primary |
| What is to be written to the file? | The text of `MAIN`, whenever it is not what the record says is in the file. The `heads` rows change in the transaction of each op, so an edit that is confirmed is pending in the same transaction | derived; no row of its own |
| What did the host last see in the file? | The file's **record** | primary, of this device only |

**The ledger is never derived from the disk except by an op.** A record says what was on the disk. No read of the ledger looks at it, and deleting all records changes no document.

The tables lie in the store's file, so that an op taken from a file and the change of its record are one transaction. `deve-ledger` writes them, as everything in that file, and only the projection asks it to.

| Table | Key | Holds |
|---|---|---|
| `folder` | folder ID (16 random bytes) | One row for each folder that was ever attached, and which one is now. Path, how it replaces a file (`exchange`, `two_renames` or, on Windows, `replace_file`), whether "is it open elsewhere?" can be asked there, the external editor's `ActorId`, why it is halted, [what the user answered](#after-a-restore-or-a-copy) for as long as that holds, and the [number of the run](#one-host-in-the-folder) |
| `folder_files` | folder ID, `NodeId` | The **record**: the name and parent that the file has, and the place in the ledger that this name was chosen for; the version, hash and length of the last text seen or written, and whether that text is the version's (it is not after a [candidate](3-intake.md#asked-a-candidate)); inode and birth time; size, mtime and ctime at the look at which its text was read, or none, and then **its text is still to be read**; the list of versions ([3-intake.md](3-intake.md#what-can-be-known-about-a-writer)); why it is paused, if it is; and whether a [scan has put the node into the trash](3-names.md#a-file-is-gone). A directory has a record too, with name, place, inode and birth time |
| `folder_publish` | folder ID, `NodeId` | The **open publish**: the names of `S` and of the old file, the inode and birth time of `S`, the version and hash of its text. For a [rename](3-names.md#what-the-ledger-does-to-the-folder): the new name and the place it is for |
| `folder_old` | folder ID, the old file's name | The document, the hash or hashes expected in it, the version and the list of that time, and since when |
| `folder_candidates` | branch ID | One row for each save that was [asked](3-intake.md#asked-a-candidate): the document, the version on the branch, the reason and the time |
| `folder_marks` | document, number | The [marks](3-intake.md#marks), the newest 1,000 of each document |
| `folder_kept` | document, hash | Length of a kept version, for counting the files and bytes without reading the contents |
| `folder_kept_bytes` | document, hash | Bytes that could not be entered ([below](#bytes-that-are-not-a-text)) |

- **`attach` creates the tables,** and S1's schema version stays 1: a store without them has no folder. A program of Phase 2 that opens a store with them does not look at them, and what it writes is pending for the next program that knows them. The name `projection_pending`, which S1 had reserved, is given up: such a row would be a second copy of a comparison.
- **What is pending after a restart** is found by one pass over `heads` and the records, without loading a text. While the host runs, each commit says which documents it touched.
- **Equal text is no write.** If `MAIN` has the bytes that the record names, only the record's version moves.
- **The records name versions and hashes,** never commit numbers, which a restored store gives out again (D98).
- **The records of a folder stay** when it is detached or another one is attached ([3-names.md](3-names.md#the-first-scan)). `deve folder forget ID` removes them.

### Stored bytes (schema 1, folder rows version 1)

These eight optional primary tables are present together, even after the last forget. Each is redb `&[u8] -> &[u8]`. Concatenate fields from left to right. Only the value starts with `01`. Numbers are big endian, tags and flags one byte. Flags take only 0 and 1. `?X` is a flag followed by X only for 1. No padding, trailing bytes, code for an unknown variant or alternative encoding.

* `id` is 32 raw bytes (node, document, actor or op). `token` is 16 raw bytes (folder, branch, intent, run or file name). The random name on disk is the 32 lower-case hex digits of the token. `data` is u32 byte count and that many bytes. `str` is UTF-8 data. A path is absolute native data, without NUL. A place is parent id then name str. A place in the folder has a single nonempty component, with no slash, NUL or leading dot. A ledger spelling is kept verbatim. A node key or document ID cannot be ROOT or TRASH.
* `ms` is u64 Unix milliseconds. An unavailable time uses the absent option. A file time is i64 Unix seconds in two's complement, then u32 nanoseconds below a billion. A file ID is u64 inode and ?file time of birth. Attributes are u64 byte length, modification and change times.
* A frontier has S1's u64 count and strictly increasing op IDs. A fingerprint is SHA-256 of the exact bytes (32 raw bytes) and u64 byte length. A version is frontier then fingerprint. A visit is version and a source byte (0 publish, 1 save). A history is ?visit for the oldest dropped witness, then u16 count (1 through 256) and visits, oldest first through N. Only a full list can have a witness. It names main-branch versions even when the last observed bytes belong to a candidate.
* Answer bytes are 0 none, 1 files, 2 notebook. The folder answer covers the scan. Each document keeps its answer through its old files and then P. Pause codes 1 through 6 in order are NotUtf8, FileTooLarge, KeptFull, TooManyChanges, BaseNotRepresentable, CapacityExceeded. A pause is code, flag for an old file, ?fingerprint of the bytes copied, ?ms since.

| Table | Key | Value after 01 |
|---|---|---|
| folder | folder token | attached flag, path data, root file ID, strategy (1 exchange, 2 two renames, 3 replace file), can-ask flag, identity flag, actor id, halt (0 none, 1 folder changed, 2 too many missing, 3 too many name changes, 4 restored, 5 occupied private name), answer, run token, ?second run token |
| folder_files | folder token, node id | place in folder, ?place chosen for in ledger, file ID, scan-trashed flag, ?ms first missing, ?ms first present, ?ms trashed, answer, ?document (absent for directory). A document is history, observed fingerprint, ?attributes at read, ?pause, ?ms last publish. Equal fingerprints mean the observed text is N |
| folder_publish | folder token, node id | 1, destination, stage token, ?second token for old file, staged file ID, staged version **or** 2, destination, ?intermediate token **or** 3, token to remove into old/ **or** 4 for empty directory removal. A destination is place in folder then place in ledger. The stage keeps its token from new/ to old/ |
| folder_old | folder token, old token | document id, history, first expected fingerprint, ?second expected fingerprint, ?ms since displacement. Two expected texts occur in recovery. When the text is entered or kept the row expects just those bytes |
| folder_candidates | branch token other than MAIN | document id, base frontier N, version on branch, reason (1 through 8 in the order in [Asked](3-intake.md#asked-a-candidate)), ?ms |
| folder_marks | document id, u64 number | reason (1 through 5 in the order in [Marks](3-intake.md#marks)), ?intent (author id, intent token), frontier of the text in question, u64 start, u64 end exclusive in scalars. The intent identifies the ops of the save without repeating the whole chain per mark. No intent for a note without a save |
| folder_kept | document id, SHA-256 of bytes | u32 count of kept bytes, at most 16 MiB |
| folder_kept_bytes | same key as folder_kept | data of that length, matching the hash |

The last two rows are created and removed in pairs in a single transaction. A check compares their keys and lengths and verifies the hash. Opening or rebuilding the store does not interpret these local values. Damage within an intact row or a partial set of tables halts the folder with `FolderCorrupt`. An unknown row version gives `FolderVersionUnsupported`. Neither stops the ledger. Errors in the underlying database are still store errors.

Worked vectors. A pair of hex digits followed by `*n` denotes n copies of that byte (decimal n). Spaces are for reading. Here the folder is /x, inode 7. The document x.md has the empty text with the empty frontier. One proposal inserts a single byte 61. The last two rows together keep the single non-UTF-8 byte ff.

```text
folder a1*16 = 01 01 00000002 2f78 00*7 07 00 01 01 01 b2*32 00 00 c3*16 00
folder_files a1*16 d4*32 = 01 00*32 00000004 782e6d64 00 00*7 08 00 00 00 00 00 00 01 00 0001 00*8 e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855 00*8 00 e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855 00*8 00 00 00
folder_publish a1*16 d4*32 = 01 01 00*32 00000004 782e6d64 00*32 00000004 782e6d64 e5*16 00 00*7 09 00 00*8 e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855 00*8
folder_old a1*16 e5*16 = 01 d4*32 00 0001 00*8 e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855 00*8 00 e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855 00*8 00 00
folder_candidates f6*16 = 01 d4*32 00*8 00*7 01 17*32 ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb 00*7 01 02 00
folder_marks d4*32 00*7 01 = 01 05 00 00*8 00*8 00*8
folder_kept d4*32 a8100ae6aa1940d0b663bb31cd466142ebbdbd5187131b92d93818987832eb89 = 01 00000001
folder_kept_bytes d4*32 a8100ae6aa1940d0b663bb31cd466142ebbdbd5187131b92d93818987832eb89 = 01 00000001 ff
```

## The folder

```text
notes/                 the folder
  .deve/
    folder.json        folder ID, RepoId, and a sentence for whoever finds it
    .gitignore         "*"
    lock               held by the host that works here
    run                a random number, new at each start of the host
    new/               files that the host is writing. None was ever at a document's path
    old/               files that were, or are about to be. Random names
  计划.md
```

**The staged and old files lie in the folder itself.** They must be on the file system of `P`, and a directory elsewhere may not be: in a container each mounted folder is a file system of its own. Our own scan and watcher leave `.deve/` out.

**Attaching a folder** (`deve folder attach DIR`):

1. The folder is a directory of ours, not inside another attached folder, and it has no `.deve/`, or one whose `folder.json` names this store. Otherwise `FolderBoundElsewhere`, and nothing has been written. So a folder that a sync tool copied to a second device is not taken over by the host there, and neither is a home directory, whose `.deve/run` is the host's own (`2-p6.md`, "The endpoint").
   - A new `.deve/` is made under another name that begins with a dot, `folder.json` first. The trials below run in it. Then it is renamed, without replacing, so there is never a `.deve/` that says nothing of whose it is. If the folder is refused it is removed. A kill can leave it, and nobody needs it then.
2. The host **tries whether a lock holds**, here and at each start: it makes a file and locks it in the same call, and tries with a second handle after a second. If the second gets the lock too: `FolderUnsupported` ([why](#one-host-in-the-folder)). Then it takes its own lock.
3. It **tries** the file system, with files of its own in `.deve/new/`: the rename that does not replace, and the exchange. Without the first: `FolderUnsupported`, which names the operation and the file system. Without the second, files are replaced by two renames. The name of the file system decides nothing. Every folder needs the first, since names in `.deve/old/` and [names of documents](3-names.md#what-the-ledger-does-to-the-folder) are taken by it too. Each file system in the trials that has the exchange has it as well.
4. It tries whether a file keeps its inode and birth time through these, and says "no identity" if not ([3-names.md](3-names.md#what-a-scan-finds)).
5. It tries whether it can ask if a file is open elsewhere: it holds one open, then only maps one, and asks each time. The answers must be yes, yes, and afterwards no. On macOS it asks [as for an old file](#how-an-old-file-goes). macOS 15 does not know that question and answers `EINVAL` (read), so there it cannot be asked.
6. It makes files durable once (`F_FULLFSYNC` on macOS, else `fsync`) and stops with `FolderUnsupported` if that is refused.
7. `.deve/`, `new/` and `old/` are made durable, each in the directory above it, up to the folder. **That holds for every directory that the host makes,** also one for a document: nothing goes into it before. Otherwise a loss of power can take the directory, with the save that was moved into it.
8. One transaction writes the `folder` row. Then the first scan runs ([3-names.md](3-names.md#the-first-scan)).

**Tools that watch the folder** should leave `.deve/` out. None of them was tried, and neither was iCloud Drive, which may take files off the disk.

- **git:** `.deve/.gitignore` says `*`.
- **Dropbox:** the host sets its mark for a folder that is not to be synced, an extended attribute with [two names on macOS](https://help.dropbox.com/sync/ignored-files) (read), and goes on if it cannot.
- **Syncthing** needs a line `/.deve` in the user's [`.stignore`](https://docs.syncthing.net/users/ignoring.html) (read). `attach` prints it.
- **Any other** copies old files for ten minutes or so. That costs traffic and harms nothing.

### One host in the folder

Two stores can name the same folder: one is a restored copy of the other, and both have its folder ID. The lock of the store does not stop that.

- **The lock.** The host holds an exclusive lock on `.deve/lock` from before it looks at anything until it ends. A second one answers `FolderInUse`.
- **Where the host can see that a lock does not hold, the folder is refused.** That is so in a folder that a Mac shares into a container: each side got the lock while the other held it (observed). The Mac cannot see that. But in the container a second handle got the lock on a file just made, in 20 of 20 trials, and never on the container's own file systems. So the host in the container is refused, and one on the Mac works.
- **The number of the run** shows afterwards that another store has worked here, or that something was put back. At each start, in this order:
  1. The host reads `.deve/run`. If it is missing, cannot be read, or has a number that the `folder` row does not have, the folder is **halted** (`FolderRestored`).
  2. One transaction writes a new random number beside the one that was found.
  3. The number goes into a file in `new/`, which is made durable, is renamed over `.deve/run`, and `.deve/` and the folder are made durable. If `new/` or `old/` was missing, it is made first.
  4. A second transaction forgets the older number.

  Only then does the host look at anything else in the folder. In another order a loss of power could bring an older number back, and the store that it belongs to would not notice that another has worked here (the model has it). Each scan compares the number once more.
- **What none of this covers:** somebody replaces `.deve/` while a host works there. That host holds the lock on a file that is gone, and a second one locks the new file. **So the host has to be stopped before the folder or the store is put back from a backup.** The guide says so.

### After a restore or a copy

A store can be put back from a backup without the folder, the folder without the store, or both, over the files that are there or in place of them. What the rows say about the disk may then be about another one.

**If the number of the run shows it, the folder is halted.** Edits in the app go on. Only the user knows what was put back, so the user says it. `status` helps: how many files differ from their records, and how many of these have a text that the notebook had before.

| The user says | What happens | Right when |
|---|---|---|
| `deve folder resume`: the files are right | Each file is read as after any pause. An older text is a return to it | the store was put back, and the files have what it lacks |
| `deve folder restore`: the notebook is right | Each file gets the document's text. What a file had, or an old file that has a row, goes to a [candidate](3-intake.md#asked-a-candidate) if the notebook does not have it, or to `folder_kept` if it cannot be entered. Nothing of it goes into `MAIN` | the folder was put back, and its files are old |

- **The answer is stored** and holds until the old files that have rows, and then `P`, have been judged by it. So a kill does not lose it, and nobody is asked twice.
- **After either,** the start goes on from step 2 above. An open publish ends [as after a crash](#after-a-crash-or-a-failed-call), and a file in `old/` that has no row [stays](#a-file-that-nobody-knows). So neither answer loses a text.
- **The answer is about texts. Names go by the [scan](3-names.md#what-a-scan-finds) after both.** A file that the scan pairs with its document, by the file itself or by its whole text, gives that document its old name again, or takes it out of the trash. Any other becomes a new document.
- **If this CLI's journal has open requests** for this repository, both commands name them and ask once whether to go on. Such a request may have reached the ledger that is gone, and its text may be in the files. If it is sent later, consequence (b) below follows. The command settles none of them: a command handles only its own request (D101). Where it cannot ask, as under `--json`, it stops with `NeedsConfirmation`, and `--yes` confirms. The journals of others are not seen.

**A restore can go unnoticed,** if the copy is from the same run, or from the one before and the host was killed between steps 2 and 4 above. Then the files are read as always. Older texts that come back so are edits with the mark [`TakenBack`](3-intake.md#marks), since a `git checkout` of an older version looks the same and is meant. A text of the host's own that `MAIN` has, with something else since, would stand twice, so it is asked. Nobody needs a backup of the folder: `deve folder restore` writes the files from the ledger, and the guide has to say so.

### What a restore costs

Some promises do not hold across it. The owner has accepted these consequences (D125):

- **(a)** A confirmed edit that neither the ledger nor the folder still has is gone.
- **(b)** A text can stand twice: the restored ledger lacks a request that had reached the file, the text comes in from the file, and a client that never got its answer sends the request again. The command that reads the files has named such requests before, those of this journal.
- **(c)** What only the lost ledger had comes back with the external editor as its author.
- **(d)** A folder put back alone, if nobody notices or the user calls it right, takes documents back to older texts and puts those that are newer than the copy into the trash. Whatever the user answers, documents that were deleted or renamed since come back from it: under their old name or out of the trash where the scan pairs the file with them, and else as new ones.
- **(e)** Copies of store and folder from two moments of one run cannot be told from a run that went on, and (a) to (d) hold unnoticed.
- **(f)** Store and folder put back from one moment are the notebook as at that moment, and everything later is gone. The model has this with a copy from every step.
- **(g)** The host has to be stopped before anything is put back.

Against (b) and (c) the folder could hold the receipts of the last requests too. That would be a second durable copy, on a disk that others write to.

## A publish

It starts when the text of `MAIN` is not what the record says is in the file, at the [pace](3-host.md#pace) of the host, and only when nothing about the document waits to be read.

| Step | With the exchange | With two renames |
|---|---|---|
| 1 Look | `P` is a regular file with one name and the record's bytes, or is missing as the record says. No old file of the document waits to be taken in | the same |
| 2 Stage | Create `S` in `new/` under a random name that is not taken, and write the text of `MAIN` to it, with the mode of `P` and an mtime of now, or 2 seconds after the one that step 1 saw at `P`, if that is later. `fsync` `S` and `new/` | the same |
| 3 Open | One transaction: the open publish, with this version | the same |
| 4 Move | Rename `S` into `old/`, without replacing. `fsync` both | the same |
| 5 Swap | Exchange `S` and `P`. If replacing a recorded file and it disappears (also during exchange or 5a), end the attempt and scan. For creation or a known gap, only 5c | a. Rename `P` to a second name in `old/`, without replacing. b. `fsync` `old/` and the directory of `P`. c. Rename `S` to `P`, without replacing |
| 6 Durable | `fsync` `old/` and the directory of `P` | the same |
| 7 Close | One transaction: the record names the version of step 3; the old file gets a row that expects the bytes that the record named before; the open publish goes | the same |
| 8 Old file | It [goes](#how-an-old-file-goes), or is taken in first | the same |

- **`new/` has only what was never at a document's path.** So it is emptied at each start, whatever lies there, and a half-written `S` needs no rule. `S` leaves it before it can be seen, and durably. If it went from there to `P` at once, a loss of power could take that back, and `S` would lie in `new/` again with somebody's save in it. The model found that.
- **`S` gets a later mtime than the `P` of step 1,** so that an editor with an old buffer can notice. In the trials on macOS, with a changed buffer, Vim's `:write` overwrote a file with the same mtime, whatever its length and inode, and asked at every other one that was tried ([trial](../../experiments/projection-trials/RESULTS.md#vim-with-an-old-buffer-on-macos)). VS Code's `save()` refused only if the file was newer and had another length ([trial](../../experiments/projection-trials/RESULTS.md#vs-code-with-an-old-buffer-on-macos)).
- **Later by 2 seconds and not by less:** HFS+ keeps whole seconds, and an mtime moved on by 1 ms came back unchanged there (tried). On Linux, Vim and Neovim take up to one second for no difference if the fractions are equal ([read](../../experiments/projection-trials/RESULTS.md#vim-with-an-old-buffer-on-macos)).
- **This helps, and nothing relies on it.** Between the look and the swap another program can put a file at `P` that has the mtime of `S`, and an editor can load it. A program can set the time of `P` back to one that an old buffer knows. A file system may keep coarser times, or none so late. The publish goes on in each case, and the [rule for the version](3-intake.md#the-rule) has to cope with whatever is saved, asked or not.
- **`P` has exactly the bytes of the version of step 3 at the moment of the swap.** An edit that was confirmed since then is pending, and is published next. So step 7 asks only whether this publish is still open, and not what `MAIN` is by now. Nothing can be promised for any later moment, since any program may write.
- **Step 5 takes whatever is there.** If an editor saved just before, its text is now the old file, and step 8 takes it in. Step 1 only spares a swap that would be followed by an intake. If `P` turns out to be a directory or a link, it is swapped back.
- **Step 5c finds a new `P`** (`EEXIST`): an editor made it in between. Nothing is overwritten. The publish ends [as after a failed call](#after-a-crash-or-a-failed-call).
- **A file with a second hard link** is not published over: the other name would keep the old text and nobody would see it. `status` says `HardLinked`, and what is saved through either name is taken in.
- **Several documents can share the transactions** of steps 3 and 7. `attach` and `restore` publish in groups of 64.
- **On Windows** `ReplaceFileW` with a backup name does step 5. Error 1177 leaves `P` missing, the old file under the backup's name and `S` in place, as after step 5a. Errors 1175 and 1176 change no name. All of this was read, not tried.
- **A name that is taken is drawn again:** if `new/`, `old/` or a row has it. After a restore, a file that nobody knows may lie in `old/` and be the only copy of a save. `S` is created only if there is no such file, and no rename into `old/` replaces. As long as only the host writes into `.deve/`, neither finds its name taken (the model checks that). If one does, the folder is halted.
- **"The publish is complete"** (architecture §6) means that the old file's row is settled. The record moves before that, at step 7.

### After a crash or a failed call

The host may be killed, the power may fail, iOS may stop the app, or any call of steps 2 to 6 may fail. The same happens at the start or at once:

1. **`fsync`** `new/`, `old/` and the directory of `P`. If that fails, the publish stays open and this is tried again.
2. **A scan finds the document's file** ([3-names.md](3-names.md#what-a-scan-finds)). The staged file counts as the document's, like the one in the record.
3. **One transaction ends the open publish.** What lies under its names in `old/` gets a row in `folder_old`, which expects **either** text, whole: that of the record or that which was staged. The staged version joins the list of those that `P` has held if it was there: `P` has its text, or `S` is no longer in `new/`, nor in `old/` with the whole staged text.
4. **`new/` is emptied.** From there everything is as always. `P` is read. The old files go or are taken in. What `MAIN` has is still pending, and is published with a new `S`.

What `P` holds then (the states that ADR 0022 §3 asks for), with or without a still newer edit, which is pending by itself:

| `P` holds | What follows |
|---|---|
| The staged text | No op. The record moves to its version |
| The text of the record | No op. The document is published again |
| Another text | An [intake](3-intake.md#which-version-it-is-an-edit-of), once |
| Bytes that are no text | They are kept, and the document [pauses](#bytes-that-are-not-a-text) |
| Nothing | Scan for a move first. Only a file under the second name reserved by this open row proves a gap after 5a. Refill that gap by 5c alone. Otherwise a missing recorded file follows the usual absence rules. A first publish or an already requested refill remains pending |

- **`P` can be missing** from step 5a until the next publish of the document, which is the first thing that the host does for it. If the folder can no longer be written, that lasts as long as the fault, and `status` names the document.
- **After a loss of power the list can lack a version that was in the file.** If the power fails between steps 5 and 6, the swap can be undone, and nobody knows whether a program had read the new text. The next publish puts that version on the list, unless `MAIN` has gone on by then. An editor may keep its unsaved text in a backup of its own and save it after the start. Then the text is compared with the versions before, and brings along what the app wrote: as a rule it is [asked](3-intake.md#the-rule), and where the diff cuts it another way a passage can stand twice. No text is lost.
- **One case cannot be told apart:** a kill between 5 and 7, and before the next start somebody saves exactly the text from before. It is published over, and is in the history.

### How an old file goes

Everything in `old/` leaves the disk by this procedure and by no other. In this order:

1. **The file has one name.** Otherwise somebody can still open it by the other, and it stays.
2. **Nobody has it open.** Linux says so with a write lease. **On macOS the kernel is asked** (D151): the host gives the file a second name in `new/` and deletes that name with the flag `AT_NODELETEBUSY`. If anybody has the file open, root included, that is refused, and the second name goes without the flag ([tried](../../experiments/projection-trials/RESULTS.md#a-file-that-is-open-while-it-is-replaced) on APFS and HFS+). After "one name" and "nobody" none can come back: the name is random, and nothing else touches `.deve/`.
3. **Its bytes, read now, are a text that the row expects, whole.** If they are not, the text is [taken in](3-intake.md) as an edit of the version in the row, and the row then expects these bytes. That goes also for an empty file, and for one that has only the beginning of an expected text: it was whole when it left `new/`, so somebody wrote that.
4. **It is deleted,** `old/` is made durable, and then the row goes. Right before, the host looks at the file's size and times once more, and begins again if they have changed: where it cannot be asked, that shows most writes that came after step 3. Where macOS knows the flag, this deletion has it too. If it is refused, the file and its row stay.

**A row whose file is not there** is the same procedure from step 4 on: `old/` is made durable, and the row goes. A crash between the deletion and the last transaction leaves this, and a restore of the store.

| Folder | An old file with an expected text goes |
|---|---|
| "Is it open elsewhere?" can be asked (macOS from version 26 on; ext4 and tmpfs on Linux) | as soon as nobody has it open, usually at once. As long as somebody has, it stays |
| It cannot be asked, or the answer was wrong at `attach` (macOS 15, overlayfs) | **10 minutes** after it was displaced |
| The host may not ask for this file, because it belongs to another user | the same 10 minutes |

- **If the system no longer supports the question,** the host clears the binding’s stored capability and applies the same ten minutes. A denial affects that file only. An I/O error stops the operation.
- **The ten minutes protect** a save that was under way at the swap, and a program that keeps the file open and writes again within them. **They do not protect** one that writes later than that: its text is lost, without a sign. The model reproduces this limit. Each editor that was tried opens the file for the save and closes it. A program that appends to a log does not, and one that maps the file may not.
- **On macOS a list of the processes would not do here.** It leaves out those of other users, without an error, and once it missed one of the same user ([tried](../../experiments/projection-trials/RESULTS.md#a-file-that-is-open-while-it-is-replaced)). It stays for two uses where a wrong answer loses no text: whether [`P` is quiet](3-intake.md#when-a-text-is-taken), since a second name would change that file's ctime and its number of names, and who has a file open, for `status`.
- **A crash while macOS is asked** leaves the second name in `new/`, which is emptied at the start. The file keeps its name in `old/`, which is durable before the row exists.

### The disk it costs

- **Where it can be asked,** one old file for a moment. A program that holds files open can keep them there **without any limit in time**, and the host does not delete them.
- **Where it cannot,** a document is published at most every 30 seconds, so at most 21 old files of it exist: 2 MB for a document of 100 KB, 21 MB for one of 1 MB.
- **All old files together** may take 256 MB. Beyond that publishes wait until one has gone, and `status` names the largest and who has it open (`OldFilesFull`). Nothing is deleted early.

**The store comes first.** 256 MB stay free on the store's disk. So the host counts what it is about to write, **before** it writes, and it has to fit on top of them. Otherwise it waits with `LowSpace`, and the files stay as they are:

| Before | What is counted |
|---|---|
| A publish, if the folder is on the store's disk | The size of `S` |
| An entry: a text, names, or bytes to keep | The ops as they are built and the bytes, exactly; and 1,024 bytes for each op, for the indexes and the pages that the store writes anew |

**The 1,024 bytes are an estimate and no bound.** They are the 256 bytes that an op may take on average (D44), times the factor of 4 above which P2 had to report what is stored (S1 §11, Q-S1-3). P2d's stream took 330 (156.4 × 2.097). But the indexes of a single op have reached 692,044 bytes there, in an input made for it (`2-p2d.md`, S3). If an entry takes more than was counted, it takes that from the 256 MB. The [largest](3-intake.md#a-text-that-cannot-be-entered) would have to take three and a half times its estimate to use them up. M7 measures it. If the disk is full all the same, the transaction fails whole, and the host stops as in Phase 2 (`StoreIo`). Other programs can use the space up at any time.

**The store's file gets longer in larger steps than that,** up to twice its length at once. It is made longer without writing (`set_len`, read in redb 5.0.0), and the estimate takes it that this uses no space until the pages are written. That is so for sparse files (inferred, not measured); a file system without them fills the gap at once.

### A file that nobody knows

**A file in `old/` without a row stays, whatever it has, also if it is empty.** The host makes none: a file comes to `old/` after the transaction that names it. So it is there after a restore, and may be the only copy of a save. It is not read as an edit, since nobody knows of what. It goes by no clock and does not count for the 256 MB. `deve folder kept` lists it, and `kept discard` removes it when the user says so.

## Bytes that are not a text

ADR 0022 §3 fixes the properties. A tracked file, or an old file, that is not valid UTF-8 or is larger than 16 MiB makes no op.

| Where | What the host does | How it goes on |
|---|---|---|
| A new file | Nothing; `status` lists it with `NotUtf8` | When it is a text, it is a new document |
| At `P`, with or without a pending version | One transaction keeps the bytes and pauses the document. Nothing is published over them | By itself, when `P` is a text of up to 16 MiB again: taken in once, [like any saved text](3-intake.md) |
| In an old file, after a swap or by a late write | The same transaction for the old file, whose row then expects these bytes. The record stays as step 7 left it | Only by `deve folder resume DOC`. That ends the pause and does nothing else. What `P` holds is taken in after it |

- **The pause is durable with the bytes,** in one transaction, and a version of the bytes counts as observed when that has returned. If another program replaces them before, or a crash comes between, they were overwritten outside before the host had them. This is what ADR 0022 means by an observed version (D125).
- **Two more ways out for bytes at `P`,** since they are kept. If the user deletes the file, the rule for a [missing file](3-names.md#a-file-is-gone) applies. Refilling an empty path ends the public pause. A trashed document retains it if the same bytes return, even under another name. `deve folder restore DOC` writes the document's text. The file becomes an old file, and its row expects the bytes that were kept, so they do not pause the document again.
- **While a document is paused** no op comes from its file and nothing is written to it. Edits in the app go on. Other documents are not affected.
- **Every version that was observed stays** in `folder_kept`, also a later one through an old descriptor, until `deve folder kept discard`. `deve folder kept export` writes one out byte for byte. They lie in the store, so a backup has them.
- **What is not copied is not written over either:** a file over 16 MiB (`FileTooLarge`), and every further version once 64 of them or 256 MB are kept (`KeptFull`). An old file with it is not deleted. It ends when the user makes the file smaller or discards something.
- **Some texts pause a document in the same way,** since they [cannot be entered](3-intake.md#a-text-that-cannot-be-entered).

### A path that is taken before the first publish

There is no record yet, so there is no version to compare with, and none is made up.

- **The bytes are those of the document:** the record is written, and nothing else.
- **They differ:** the file is a stranger. It keeps its name and becomes a new document, and the one that the ledger had gets a [changed name](3-names.md#two-nodes-for-one-name).
- **They are not a text,** or no regular file is there: it is not touched, and the document gets a changed name as well.

## Why nothing is lost or entered twice

The model walks through every order of the steps above, each as an action of its own, with kills, losses of power and restores between any two, against programs that save in every way that the trials saw. It checks that no save is lost, that none is entered twice and none of the host's own texts comes back, that no version is on the list that was never in the file, that one is missing there only after a loss of power, that nothing which lay in the folder enters `MAIN` once the user has said that the notebook is right, and that everything comes to rest with the text of `MAIN` in `P`. It holds for both ways to replace a file, and each rule has a control in which it is broken and a check fails. Which version a save is an edit of is another question, with [another model](3-intake.md#which-version-it-is-an-edit-of).

**It rests on five assumptions.** Without `fsync` by the other program, a loss of power can take its last save, whatever the host does.

- An exchange and a rename happen as one step for every other program (observed on the systems of the trials).
- What `fsync` or `F_FULLFSYNC` has confirmed survives a loss of power (read).
- After a loss of power, a program's change of a name has not overtaken what happened to that name before (inferred from journaling file systems). The host's own two renames do not rely on it: there is an `fsync` between them.
- The store's transactions are durable when they return (S1).
- **No other program writes into `.deve/`, or gives a file there a second name.** Reading is harmless. A backup tool that makes hard links of the old files would break it: somebody could open such a link after the host has looked, and what is written there would go with the file. And the answer to "who has it open?" is right where `attach` found it so.

**Before a text is taken in,** the host makes the file and its directory durable itself. Otherwise the record could say more than the disk holds, and after a loss of power the old text would come back looking like an edit.
