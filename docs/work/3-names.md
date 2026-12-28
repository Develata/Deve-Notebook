# Phase 3 spec: names, directories, and files that are not documents

- **Status:** written on 2026-12-24, revised on 2026-12-25 after three reviews. The owner approved its questions (D125), and on 2026-12-27 the rule for a bad line in `.deveignore` (D151). The plan is [3.md](3.md). Nothing of it is built.
- **Evidence:** the tables "Names", "Which file it is" and "How editors save" of the trials ([RESULTS](../../experiments/projection-trials/RESULTS.md)); [the model of names](../research/2026-12-25-projection-names/README.md), for [what a scan finds](#what-a-scan-finds), [a file is gone](#a-file-is-gone) and [what the ledger does](#what-the-ledger-does-to-the-folder). The rest of this file has not been modelled.

Three rules carry the rest:

1. **The record says which file belongs to which node.** Only a change against the record is a change of name. No name is ever parsed for an ID.
2. **The file system decides whether two names are one.** The host tries, with a rename that does not replace.
3. **What the host does not know, it does not touch.**

## Which files are documents

ADR 0022 §3: a regular file whose name ends in `.md`, in any case of the letters, and that is not ignored.

- **Ignored** are `.deve/`, every entry whose name begins with a dot, and what `.deveignore` in the root of the folder names. It has the syntax of `.gitignore`. A change of it starts a full scan. A line without a meaning is passed over, `status` names it, and until it is corrected no new file becomes a document (D151). If `.deveignore` cannot be read at all, outside saves wait. After startup nothing is published until one complete scan has read the rules and established which files to leave alone. If the rules later become unreadable, only files already known to be active can be published. New paths, moves and refills wait.
  - The rule for the dot covers `.git`, `.obsidian`, and the files that editors and `sed` make for a moment (`.a.md.swp`, `.#a.md`, `.!PID!a.md`).
  - `.gitignore` itself is not read: what git should not store is often what a notebook should.
- **A symbolic link** is not followed and is no document.
- **A second hard link:** such a file is read but not published over ([3-publish.md](3-publish.md#a-publish)), and `status` says `HardLinked`.
- **The mode** goes to the new file at a publish, extended attributes do not, as tags in Finder. Copying them is left out.

**A document that stops being such a file:**

| What happens | Result |
|---|---|
| An ignore rule starts to cover it, or its name in the ledger begins with a dot | The record is **frozen**: nothing is read and nothing is published. The document lives on in the ledger. `status` lists it as `Ignored`. When the rule goes, the file is looked at as after a restart, with the record's version as the base |
| Outside, `a.md` is renamed to `a.txt` | For the notebook the file is gone, and the document goes to the [trash](#a-file-is-gone). `a.txt` is an untracked file and stays |
| Then a new `a.md` is made | An edit of the old document, if the host has not entered its deletion yet: it did not see the file missing, or not for long enough. Otherwise a new document. Vim's saves look the same, with `a.md~` in the place of `a.txt`. ADR 0022 leaves the binding to this phase, and nothing is lost either way |
| `a.txt` is renamed back to `a.md`, or to `b.md` | The same file is back: the document leaves the trash, and changes in the file are an edit |
| In the ledger, `a.md` is renamed to `a.txt` | It stays a document (B5 §A.8). Its file is `a.txt.md`, by the rule for names below |

## From a node to a file

A node's file has the node's name in its directory's directory. It gets a **changed name** when that cannot be:

| Why | Example |
|---|---|
| A document's name does not end in `.md` | `a.txt` becomes `a.txt.md` |
| The name is taken by another node or a file that is not ours | [below](#two-nodes-for-one-name) |
| The file system refuses the name, or gives back another that is not the same to it | U+0378 on APFS; a last dot on Windows |
| Windows would take it for something else: `\ / : * ? " < > \|`, control characters, `CON` and its like, a dot or a space at the end | `a\b.md`, `CON.md` |

- **The changed name** is `STEM (xxxxxxxx).md`: the characters in question become `_`, and the first 8 hex digits of the `NodeId` follow. More digits are used if that is taken too, and the stem is cut if it gets too long. A name that only lacks `.md` gets that and no digits.
- **It stays** as long as the ledger's name stays, also when the reason goes. `deve folder restore DOC` writes the file anew under the best name.
- **It never enters the ledger.** If somebody renames `计划 (a1b2c3d4).md` to `b.md`, that is a rename of the node to `b.md`.
- **Renaming a node by letter case only** goes through a name in `.deve/old/`, since the plain rename would find the name taken by the file itself.

### Two nodes for one name

Two devices each make a `计划.md`; or the ledger has `Plan.md` and `plan.md`, and the file system takes them for one; or a file that nobody knows lies where a document has to go.

- **Who has the file keeps it.** If both are new, the smaller `NodeId` gets the name. The other gets a changed name.
- **The choice belongs to this device.** Another may have made the other one. Both texts are there on each, and the ledger is the same.
- **The ledger has two nodes of one name then,** which B5 allows. A path that names them answers `AmbiguousPath` with both, until the user renames one.

### A path stays inside the folder

- **Each directory is opened from the one above,** beginning at the folder, without following a link (`openat` with `O_NOFOLLOW`).
- **If a component is a link or a file,** the documents below it are blocked with `PathBlocked`, which names it. Nothing is written there, others go on, and it is tried again at each scan.
- **A name cannot leave the folder:** G9 refuses `/`, NUL, `.` and `..`. On Windows the other separators are replaced as above.
- **A directory that is another mount** is not entered, since a file cannot be exchanged across it. Documents that belong there are `PathBlocked`.
- **What lies at `P` is no regular file:** the same, `PathBlocked`. If a link or a directory comes out of the exchange, it is put back.

## What a scan finds

A scan lists the folder and compares the list with the records. The watcher only says where to look first ([3-host.md](3-host.md#watcher-and-scan)).

**A listing is not a snapshot:** a file that moves while the host lists can be missing in it, or be there twice. So before the host decides anything about names it lists twice, and both have to be the same, with the times of the directories. If names have not changed against the records, one listing is enough.

**Which file is which document.** Each rule goes over the **whole** set of files and documents before the next begins:

1. **By the file itself.** A file at a document's path that is the one in a document's record, or the one that is staged in its [open publish](3-publish.md#a-publish), belongs to that document, wherever it lies. If it lies there twice, as a hard link, the path in the record counts, else the first. Two documents can have two names of one file. So every document whose file is at the path of its record gets it before another one's file is looked for elsewhere.
2. **By the path.** A document that has no file yet gets the one at the path of its record, if no document has that by now. The path is that of the directory as it is now called. Vim, Emacs and git put a new file there at a save. Vim and Emacs move the old one to `a.md~`, which is no document's name, so the first rule does not see it.
   - If the host had begun to [rename the file](#what-the-ledger-does-to-the-folder) and nothing is at the old path, the new path counts. A document that gets its file by this second rule while a rename is open always has the mark [`OtherFile`](3-intake.md#marks): an editor may have saved the file anew, or a stranger's file may lie there, and nothing tells the two apart.
3. **By the text.** A document whose file is missing gets a new file that has exactly the text of its record, if this is the only pair possible on both sides.

What stays without a partner is gone, or new. **The names come first, then the texts:**

- **One transaction for all that the scan found about names:** a `Move` for each node that was renamed, moved, made or deleted, and the records with their files as they are now. It also ends the open publishes and renames of these documents.
- **A record whose file has another text than it says gets no size and no times in it.** That says durably that the text is still to be read, and no scan skips such a file, whatever its size and times are. They are written by the transaction that takes the text in.
- **At most 100,000 ops of names go in at once.** This number is not the [limit of a save](3-intake.md#a-text-that-cannot-be-entered), and does not follow it if that changes: a save above its limit pauses one document, and here the whole folder waits for the user. What is beyond it waits for the next scan, as if it had been done later. New files wait so without a question. More changes of names than that are [too much at once](#a-file-is-gone), and the user is asked first. Either answer is a yes to the names, since they [go by the scan after both](3-publish.md#after-a-restore-or-a-copy); after `restore` a missing file is written again and not taken for a deletion. They go in by portions, one for each scan, and the stored yes holds until a scan leaves nothing for a later one, and has found no file missing for the first time. So nobody is asked twice, also not after a kill. Each portion has an intent of its own, so an undo takes back one.
- **Then one transaction for each text** that is to be read: an ordinary [intake](3-intake.md#what-is-written). After a crash in between, the next scan goes on.

| Outside | What comes out |
|---|---|
| `a.md` is renamed over `b.md` | The first document is now `b.md`. The second has no file and is [gone](#a-file-is-gone) |
| `a.md` and `b.md` are swapped | Two moves |
| A sync tool deletes `a.md` and writes it anew as `b.md` | A move, by the third rule. If it also changed the text: a new document, and the old one goes to the trash |
| A sync tool swaps two files by writing both anew | Two edits. Each text is in the history of both |
| `a.md` is renamed to `old.md`, and a new `a.md` is written | The document is now `old.md`, and `a.md` is a new one. An editor that keeps its backups under names ending in `.md` does this at each save. None of those tried does |

**"The file in the record"** has the record's inode, and its birth time: the same, or on macOS an earlier one. Neither is enough alone ([observed](../../experiments/projection-trials/RESULTS.md#which-file-it-is)).

- **A directory** is found by the first two rules. Then one `Move` of the directory is entered, and none for what is below it.
- **If the ledger has renamed the node too,** and the folder does not have that yet, the ledger's name wins. The file gets it, and the document a mark.
- **The record says for which place in the ledger the file's name was chosen.** A name that somebody else gave the file was chosen for none, until it is the ledger's. Without that, a node that is renamed in the ledger and back keeps the wrong file name for good (the model found it).
- **If the file moves away before the swap,** the host ends the attempt and scans for its new name before writing. Only the backup of this publish proves that step 5a took it away.
- **One case goes wrong without a loss:** a program renames `b.md` over `a.md` between the host's look and its swap. The swap then takes the other document's file. Its text becomes an edit of the first document, and the second goes to the trash with its history.

**A folder without identity** has no birth time, or its files do not keep these through a rename, as `attach` found. No number counts there, also not when the host writes: a file is the document's own only at the path of its record, with the text of its record. In place of the first and the third rule:

- **By the whole text:** a file belongs to the document whose record has its text, or whose open publish has staged it. First at the path of the record, and then anywhere, if this is the only pair possible on both sides. Documents that a scan has put into the trash come last.
- **Then by the path,** as above. So a file that is renamed and changed between two scans is a new document there, and the old one is gone. One that is renamed over another document's, and changed, is an edit of that one. Nothing is lost by either.
- **Directories** go by the path alone: one that is renamed is a new one, and its documents move into it by their texts.

### A new file

It becomes a document: a `Move` that creates the node, with a record of an empty text, and then an ordinary intake.

- **Directories** become nodes when a document lies in them. An empty directory, or one with images only, is not in the ledger.
- **If the ledger has a node of that name** and it has no record yet, see [Two nodes for one name](#two-nodes-for-one-name). Such a creation is entered although the name is held. S2 refuses that to a command (`NameExists`), and B5 allows it.
- **No text:** `NotUtf8` or `FileTooLarge` in `status`, and nothing else.

### A file is gone

1. **The host has seen it missing in two scans, at least 10 seconds apart,** the last of them just before the transaction, and all old files of the document are settled. Vim, Emacs and git take the file away for a moment at each save. *What happened between two scans the host does not know.* A file that was away for an hour and is there again was never missing for it, and one that was made in the place of another is an edit.
2. **If the ledger has something that was never in the file,** the file is published again, and the document gets the mark `Kept`. Whoever deleted it had not seen that.
3. **Otherwise the node goes to `TRASH`,** entered by the external editor. All deletions of one scan have one intent, so one undo brings them back. A directory goes when it is missing and all of its documents went.
4. **The record stays** as long as the node is in the trash, and the rules 1 and 3 above, or the one by the whole text, go on for it. So the node leaves the trash if its own file, or one with its content, appears at a document's path. Any other file at the old path is a new document.
5. **Only a node that a scan has put there leaves the trash in this way.** The record says so. One that was deleted in the app stays deleted, and one whose creation was undone stays out of the tree: as long as its file is still in the folder, a scan only notes where it lies, until the host [moves it to `.deve/old/`](#what-the-ledger-does-to-the-folder) and the record goes. (The model found this. Before, a scan between the two brought the document back.)

**Too much at once is not taken for a deletion.** The folder is **halted** if:

- the path of the folder leads to another directory than before, or to none, or its `folder.json` is missing or another;
- or the changes of names of one scan, without the new files, would need more than 100,000 ops, and the user has not answered yet;
- or, of the documents that had a file ten minutes ago, more than half and at least 10 are missing, or all of at least 2. A sync tool may take them away one by one;
- or [another host was here](3-publish.md#one-host-in-the-folder), or something was put back.

**This is a heuristic.** Below it, a folder that loses eight of its nine files loses them in the notebook too: the documents are in the trash, and one undo for each scan brings them back.

A folder that is halted takes nothing in and publishes nothing (`FolderHalted`). Unmounted disks and sync tools that empty a folder look like this. The user says what is right, [as after a restore](3-publish.md#after-a-restore-or-a-copy): `deve folder resume`, the files, so the deletions are meant; or `deve folder restore`, the notebook, which writes the files again and takes out of the trash what went there in those 10 minutes. `deve folder move` says where the folder is now.

## What the ledger does to the folder

| In the ledger | In the folder |
|---|---|
| A document is renamed or moved | Rename without replacing. If a file of another document has the name and is itself to be renamed, one of them goes through a name in `.deve/old/`. `EEXIST`: a changed name |
| A directory is renamed or moved | One rename of the whole directory, so files that are not ours go along. If the target is there already, its documents move one by one |
| A document goes to the trash, or its creation is undone | Its file moves to `.deve/old/`, wherever a scan has found it by then, as an old file: read, taken in if it differs, and deleted by the rules of [3-publish.md](3-publish.md#how-an-old-file-goes). A text that differs is then in the [history of the document](3-intake.md#what-is-written), which stays where it is |
| A directory goes to the trash | Its documents as above, then the directory, if it is empty then |
| A node leaves the trash | A first publish |

**A crash.** Each of these is an open publish: before the rename, a row says the new name and the place in the ledger that it is for. After it both directories are made durable, and then one transaction changes the record and ends the row. At the start the host does not decide whether the rename happened:

- **Both names in the folder's tree:** the row stays for the [scan](#what-a-scan-finds). It finds the document by its file, at the old path or at the new one. If the file is at neither, the second rule decides, with a mark.
- **A name in `.deve/old/`:** it is random and used once. If the file is there, it goes on from there: a change of case or a swap to its target, without replacing; a deletion becomes an old file with the version and hash of the record.
- **None of these:** the row goes, and the scan decides. The document is not taken for deleted in that scan.

After the rename the record gets the place that the row names, not the one that the ledger has by then.

## The first scan

After `attach`, all files and nodes meet without a record.

- **A file where a document has to go:** [as before any first publish](3-publish.md#a-path-that-is-taken-before-the-first-publish).
- **A file without a node:** a new document.
- **A node without a file:** a first publish.

It goes document by document, each with its own transaction, since no record can be mixed up yet. A crash leaves some with a record and some without, and the scan goes on from there. `attach` first counts and shows what will come in and what will be written, and asks.

**Each folder has records of its own,** by its folder ID, and they stay when it is detached or another folder is attached. So a new folder begins without records, and no document looks deleted in it. A former one that is attached again goes on as after a restart: changes made in it meanwhile have their base, and what was taken in before is not taken in again.

- **`deve folder forget ID`** removes the records of a folder that is not attached. If it still has old files or an open publish, the command names them and asks.
- **A folder that was forgotten** is a new one when it is attached again. Its files that have another text than the notebook come in as new documents, and `attach` counts them before it asks.

## Files that are not documents

An image, a PDF, a file of data.

**What Phase 3 needs in any case, without a change of the format:** the host never changes, moves or deletes such a file by itself. It goes along when its directory is renamed. A directory that holds one is not removed.

- **A document moved on its own leaves its images behind,** and a relative link to them breaks. ADR 0022 leaves the rewriting of links to a later decision.

**The ledger does not keep them (D160, 2026-12-28).** A module of its own will sync them between devices, beside the ledger, in Phase 5. It has a spec and an ADR of its own when it comes. The options as they stood:

| Option | What it gives, and what it costs |
|---|---|
| **A. Markdown only** | Nothing new; the user's own tool syncs the images. On a second device, or in a browser whose server lacks the file, an image is missing. After a deletion or an overwrite the notebook has no copy |
| **B. A node of a new kind,** which names the content by its hash | Images sync with the text and have a history. It needs a later rules version, an ADR, and a store for bytes that cannot be rebuilt from the ledger, which touches invariant 1 |
| **C. The bytes in the ledger's ops** | No second store. But every device holds every version of every image for good, against a server of 512 MB |

**Phase 3 has A (D125),** and D160 adds the module to it. B and C are not taken, so the rules version of the adoption receipt does not wait for this.

**A `.md` file that is no valid UTF-8** is another matter: ADR 0022 has decided it, and [3-publish.md](3-publish.md#bytes-that-are-not-a-text) carries it out.
