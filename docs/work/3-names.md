# Phase 3 spec: names, directories, and files that are not documents

- **Status:** a proposal of 2026-12-24, for review. The plan is [3.md](3.md). Nothing of it is built.
- **Evidence:** the tables "Names" and "How editors save" of the trials ([RESULTS](../../experiments/projection-trials/RESULTS.md)). The model of a publish has one document and no names, so **nothing in this file has been modelled.** Part M4 has to check it with a property test over random trees.

Three rules carry the rest:

1. **The record says which file belongs to which node.** Only a change against the record is a change of name. No name is ever parsed for an ID.
2. **The file system decides whether two names are one.** The host tries, with a rename that does not replace.
3. **What the host does not know, it does not touch.**

## Which files are documents

ADR 0022 §3: a regular file whose name ends in `.md`, in any case of the letters, and that is not ignored.

- **Ignored** are `.deve/`, every entry whose name begins with a dot, and what `.deveignore` in the root of the folder names. It has the syntax of `.gitignore`. A change of it starts a full scan.
  - The rule for the dot covers `.git`, `.obsidian`, and the files that editors and `sed` make for a moment (`.a.md.swp`, `.#a.md`, `.!PID!a.md`).
  - `.gitignore` itself is not read: what git should not store is often what a notebook should.
- **A symbolic link** is not followed and is no document.
- **A second hard link** to a document's file keeps the old text after a publish, since the file is replaced. `status` names such a file (`HardLinked`). The mode goes to the new file, extended attributes do not, as tags in Finder. Copying them is left out.

**A document that stops being such a file:**

| What happens | Result |
|---|---|
| An ignore rule starts to cover it, or its name in the ledger begins with a dot | The record is **frozen**: nothing is read and nothing is published. The document lives on in the ledger. `status` lists it as `Ignored`. When the rule goes, the file is looked at as after a restart, with the record's version as the base |
| Outside, `a.md` is renamed to `a.txt` | For the notebook the file is gone: after 10 seconds the document goes to the [trash](#a-file-is-gone). `a.txt` is an untracked file and stays |
| Then a new `a.md` is made | A new document. If it is made within the 10 seconds, it is an edit of the old one, and `a.txt` stays untracked: Vim's saves look the same, with `a.md~` in the place of `a.txt`. ADR 0022 leaves the binding to this phase, and nothing is lost either way (Q7) |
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

- **Each directory is opened from the one above,** beginning at the folder, without following a link (`openat` with `O_NOFOLLOW`). A path is never put together as a string and opened at once.
- **If a component is a link or a file,** the documents below it are blocked with `PathBlocked`, which names it. Nothing is written there, others go on, and it is tried again at each scan.
- **A name cannot leave the folder:** G9 refuses `/`, NUL, `.` and `..`. On Windows the other separators are replaced as above.
- **A directory that is another mount** is not entered. A file cannot be exchanged across it. Nothing there is read, and documents that belong there are `PathBlocked`.
- **What lies at `P` is no regular file:** the same, `PathBlocked`. If a link or a directory comes out of the exchange, it is put back.

## What a scan finds

A scan lists the folder and compares the list with the records. The watcher only says where to look first ([3-host.md](3-host.md#watcher-and-scan)).

**Which file is which document,** in this order:

1. **The document's own file is at another path** that is a document's path and has no record, and no longer at its old one: it was renamed or moved there. What lies at the old path, if anything, is another document's.
2. **There is a file at the record's path:** that is the document's file, whatever its inode is. Vim, Emacs and git put a new file there at a save. Vim and Emacs move the old one to `a.md~`, which is no document's name, so the first rule does not see it.
3. **The file is missing, and a new file has the content of the record:** it was renamed or moved, if this is the only pair possible on both sides.

What stays without a partner is gone, or new. A rename or a move is one `Move` of the node, and then, if the text differs, an ordinary intake.

**"The document's own file"** is one with the record's inode and time of creation. The time is needed because ext4 gives the number of a deleted file to the next one. Where the system does not say it, the inode counts only together with the content of the record. *The time of creation was not part of the trials. M4 tries it first.*

- **A directory** is found by the first rule. Then one `Move` of the directory is entered, and none for what is below it.
- **If the ledger has renamed the node too,** and the folder does not have that yet, the ledger's name wins. The file gets it, and the document a mark.
- **Two nodes swapped their names between two scans:** both paths are there, so this is two edits, not two renames. Each text is in the history of both.

### A new file

It becomes a document: a `Move` that creates the node, then an ordinary intake on the empty document.

- **Directories** become nodes when a document lies in them. An empty directory, or one with images only, is not in the ledger.
- **If the ledger has a node of that name** and it has no record yet, see [Two nodes for one name](#two-nodes-for-one-name). Such a creation is entered although the name is held. S2 refuses that to a command (`NameExists`), and B5 allows it.
- **No text:** `NotUtf8` or `FileTooLarge` in `status`, and nothing else.

### A file is gone

1. **It has to be missing for 10 seconds,** over at least two scans, and all old files of the document are settled. Vim, Emacs and git take the file away for a moment at each save.
2. **If the ledger has something that was never in the file,** the file is published again, and the document gets the mark `Kept`. Whoever deleted it had not seen that.
3. **Otherwise the node goes to `TRASH`,** entered by the external editor. All deletions of one scan have one intent, so one undo brings them back. A directory goes when it is missing and all of its documents went.
4. **The record stays** as long as the node is in the trash, and the rules 1 and 3 above go on for it. So the node leaves the trash if its own file, or one with its content, appears at a document's path. Any other file at the old path is a new document. A node that was put into the trash in the app has no record any more.

**Too much at once is not taken for a deletion.** The folder is **halted** if:

- the path of the folder leads to another directory than before, or to none, or its `folder.json` is missing or another;
- or more than half of the documents, and at least 10, went within 10 minutes. A sync tool may take them away one by one.

A folder that is halted takes nothing in and publishes nothing (`FolderHalted`). Unmounted disks and sync tools that empty a folder look like this. `deve folder resume` says that the deletions are meant. `deve folder restore` writes the files again, and takes out of the trash what went there in those 10 minutes, and `deve folder move` says where the folder is now.

**Proposed, for the owner:** an outside deletion moves the document to the trash. The alternative, to publish the file again and ask, makes it impossible to delete a document in the file manager.

## What the ledger does to the folder

| In the ledger | In the folder |
|---|---|
| A document is renamed or moved | Rename without replacing. `EEXIST`: a changed name |
| A directory is renamed or moved | One rename of the whole directory, so files that are not ours go along. If the target is there already, its documents move one by one |
| A document goes to the trash | Its file moves to `.deve/old/` as an old file: read, taken in if it differs, and deleted by the rules of [3-publish.md](3-publish.md#the-old-file). A text that differs is then in the history of the document in the trash |
| A directory goes to the trash | Its documents as above, then the directory, if it is empty then |
| A node leaves the trash | A first publish |

**A crash.** Each of these is an open publish with the names before and after, written before the rename. At the start the host looks at the names:

- **The name after lies in `.deve/old/`,** or a rename goes through one there: these names are random and used once. If the file is there, that rename happened, whatever is in it. After a deletion it becomes an old file with the version and hash of the record. After a change of case the second rename is still due, and if somebody has made a new file there meanwhile, it becomes an old file too.
- **Both names are in the folder's tree.** Only the one after exists: it happened. Only the one before: it did not, and is due again. Both: it happened if the one after has the document's own file. The other is then a new file.
- **None:** the row goes, and the scan above decides. The document is not taken for deleted in that scan.

Without this row a file that was renamed by the host and changed by somebody before the restart would look like a deletion and a new document.

## The first scan

After `attach`, all files and nodes meet without a record.

- **A file where a document has to go, with its text:** the record is written, and nothing else.
- **Another text:** [two nodes for one name](#two-nodes-for-one-name).
- **A file without a node:** a new document.
- **A node without a file:** a first publish.

It goes document by document, each with its own transaction. A crash leaves some with a record and some without, and the scan goes on from there. `attach` first counts and shows what will come in and what will be written, and asks.

**A folder that was detached** keeps its records. Attached again, it goes on as after a restart, so changes made meanwhile have their base.

**Another folder begins without records.** The transaction of `attach` deletes those of the former one, which its folder ID tells apart. Otherwise every document would look deleted in the new folder. If the former folder still has an open publish or old files, `attach` names them and stops with `FolderUnsettled`: attach that one once more, or say `--forget`, which leaves the files where they are.

## Files that are not documents

An image, a PDF, a file of data.

**What Phase 3 needs in any case, without a change of the format:** the host never changes, moves or deletes such a file by itself. It goes along when its directory is renamed. A directory that holds one is not removed.

- **A document moved on its own leaves its images behind,** and a relative link to them breaks. ADR 0022 leaves the rewriting of links to a later decision.

**Whether the ledger should keep them is a question of the model.** The options:

| Option | What it gives | What it costs |
|---|---|---|
| **A. Markdown only** | Nothing new. The user's own tool syncs the images | On a second device, or in a browser whose server lacks the file, the image is missing. After a deletion or an overwrite the notebook has no copy |
| **B. A node of a new kind,** which names the content by its hash. The bytes lie outside the op DAG | Images sync with the text, have a history, and are there on every device | A new kind of node, so a later rules version, and an ADR. Bytes that cannot be rebuilt from the ledger, which touches invariant 1. A store for them, with sync, backup and reclaiming of its own |
| **C. The bytes in the ledger's ops** | No second store | Every device holds every version of every image for good, against a server of 512 MB. Also a new kind of op |

**Recommended, for the owner: A in Phase 3, and B decided before the rules version that brings the adoption receipt is frozen.** That version is the next chance for a new node kind. After it, B costs a further version. B is likely wanted by Phase 6 at the latest, when images are shown. Nothing in Phase 3 stands in its way: a file that is untracked today becomes a new node then.

**A `.md` file that is no valid UTF-8** is another matter: ADR 0022 has decided it, and [3-publish.md](3-publish.md#bytes-that-are-not-a-text) carries it out.
