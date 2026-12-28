# Which file is which document: a model of names

> Historical record. For current scope and status see [work/3.md](../../work/3.md).

**Result.** The rule of [`docs/work/3-names.md`](../../work/3-names.md#what-a-scan-finds) holds in all 10 exhaustive runs and in 80,000 random walks, half of them without identity. All 16 controls and the one of the two names are caught, five of them the sequences of the second and third reviews of 2026-12-25.

*Revised on 2026-12-27,* after the review of Phase 3's first code. The random walks had all been with identity. Without it, 37 of 24,000 failed, all by faults of the model and none of the rule in the spec: a file at the target of a publish counted as the document's own by its number alone, and two checks took a file for certainly one document's where another document had the same text. The spec now says the first in words.

`names_model.py` is a model in Python, not product code. The folder has two or three documents and one directory. Between any two steps of the host, programs outside may rename a file, also over another document's; swap two; copy; delete; save in place, by a new file or as Vim does; rename as a sync tool does, which makes a new file and deletes the old one; or rename the directory. The app may rename, move, swap, edit or delete. The host may be killed. A publish is three steps here: the transaction that names the staged file, the exchange, and the transaction after it.

```bash
python3 -I names_model.py [random walks]     # five to ten minutes on four cores
```

## What it checks

1. **Nothing is lost.** An edit that nobody outside has overwritten or removed is in a file or in the ledger, after every step.
2. **Nothing is mixed up.** At the end, each file that the host had recorded for a document, and that lies under a document's path, is the file of that document and of no other.
3. **The end.** If all others stop, the host comes to rest. Every document outside the trash has one file with its text and the ledger's name or a changed one. Every document's file belongs to one document. No document whose file is there is in the trash.
4. **Nothing goes to the trash by itself.** In the run where programs only save, no document ends there.
5. **A doubt is marked.** If a rename of the host was interrupted, and a file is taken for the document's that has nothing of it, and not the text of its record either, the document has a mark. *The second half was added after the first full run:* a program had copied another file over the document's, a sync tool then made the file anew under a third name, and the scan found it there by its text, which is the third rule and not the path. That is the document's file, so there is nothing to mark. Every file that is found by the path while a rename is open gets the mark, without this exception.
6. **What the app deletes stays deleted,** also if a scan finds the file before the host has moved it.
7. **The user is asked once** for what one scan has found, however many transactions it takes, also across a kill.

**In a folder without identity** a file is known by its text and its path alone, so 2 cannot hold for a file that is renamed and changed. In its place: a file that has, whole, what the host wrote or was writing for a document, as the only one, is not taken for another's; and a document whose file lies at its path with its text keeps it. Neither is asked where two documents have the same text.

"One name in a transaction" is the bound of 100,000 ops, made small: what is beyond it waits for the next scan.

| Run | States |
|---|---|
| Two documents, 3 changes outside | 344,105 |
| Two documents, 2 outside, 1 in the app, 1 kill | 686,506 |
| Two documents, 1 outside, 2 in the app, 1 kill | 179,356 |
| Programs only save: a document and a directory, 2 outside, 2 in the app, 1 kill | 1,302,899 |
| A directory, 2 outside, 1 kill | 89,866 |
| A directory, 1 outside, 1 in the app, 1 kill | 42,855 |
| Without identity: two documents, 2 outside, 1 in the app, 1 kill | 682,534 |
| Without identity: a directory, 2 outside, 1 kill | 87,977 |
| One name in a transaction: two documents, 2 outside, 1 in the app, 1 kill | 750,992 |
| One name in a transaction: a directory, 2 outside, 1 kill | 96,863 |
| Random walks: 6 outside, 4 in the app, 2 kills, with and without identity | 80,000 walks |
| Two documents on two names of one file, the first name changed outside | one case |

| Rule that is broken | What goes wrong |
|---|---|
| **3-B9.** Without identity, the text of the staged file does not count | The host is killed after an exchange, and the new file is taken for another document's |
| Without identity, a document that a scan has put into the trash is served as early as the others | It takes the file of a document whose text lies at its path |
| **3-B10.** Nothing says that a text is still to be read | A file is saved and renamed, the host is killed between the names and the texts, and the text is never read |
| **3-B13.** The user's yes goes with the first portion | The user is asked again for what was answered |
| The user's yes goes with a scan that finds a file missing for the first time | The same, after a kill |
| A document that the app has deleted leaves the trash, since its file is still there | The deletion is undone by the next scan |
| **F15.** The open publish does not name the staged file | The host is killed after the exchange, and a program renames the new file over another document's. That document gets the text of the first as an edit |
| **F16.** A file found by its path after an interrupted rename has no mark | A stranger's file is taken for the document's, and nothing says so |
| **B17.** The path is looked at before the file's identity | Two files are swapped, and each document gets the other's text |
| There is no rule for the identity, only for path and text | A file is saved and renamed, and becomes a second document |
| A rename of the host's leaves no row | After a kill and a save, the document goes to the trash and a new one is made |
| One listing is enough | A file that moves during it is found nowhere, or taken for a new one |
| After its rename the host records the ledger's place of now, not the one it renamed for | The file keeps the wrong name for good |
| A name that somebody else gave the file counts as chosen for the ledger's place | The same |
| The host's rename replaces what is there | An edit is gone |
| Without identity, a file at the target with the record's number counts as the document's own | An edit is gone |
| A document's own path is not looked at first for its file (the case of the two names) | The renamed document takes the other one's name |

**Six of these came out of the model:** the two listings, the two rules about the place that a name was chosen for, the deletion in the app that a scan undid (the model did it too, and no check asked for it), and two on the trash and on the yes that the rules for the third review brought with them.

## What it does not see

- **A number that is given out again.** Where a folder has identity, it is taken as certain. [The trial](../../../experiments/projection-trials/RESULTS.md#which-file-it-is) says where it is.
- **What the listing costs,** and the 10 seconds: "missing" means missing in two scans.
- Hard links beyond the one case, links, names that differ in case only, ignored files, more than one level of directories, a folder that is halted for anything but too many names, the first scan.
- **The answer that the notebook is right.** The user always says here that the files are.
- **A rename that falls between the host's look and its swap.** The swap then takes the other document's file, whose text becomes an edit of this one, and that document goes to the trash with its history. Nothing is lost. The spec names it as a limit.
