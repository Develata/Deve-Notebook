# Which file is which document: a model of names

**Result.** The rule of [`docs/work/3-names.md`](../../work/3-names.md#what-a-scan-finds) holds in all 6 exhaustive runs and in 40,000 random walks. All 9 controls are caught, two of them the sequences of the second review of 2026-12-25.

`names_model.py` is a model in Python, not product code. The folder has two or three documents and one directory. Between any two steps of the host, programs outside may rename a file, also over another document's; swap two; copy; delete; save in place, by a new file or as Vim does; rename as a sync tool does, which makes a new file and deletes the old one; or rename the directory. The app may rename, move, swap, edit or delete. The host may be killed. A publish is three steps here: the transaction that names the staged file, the exchange, and the transaction after it.

```bash
python3 -I names_model.py [random walks]     # five minutes on four cores
```

## What it checks

1. **Nothing is lost.** An edit that nobody outside has overwritten or removed is in a file or in the ledger, after every step.
2. **Nothing is mixed up.** At the end, each file that the host had recorded for a document, and that lies under a document's path, is the file of that document and of no other.
3. **The end.** If all others stop, the host comes to rest. Every document outside the trash has one file with its text and the ledger's name or a changed one. Every document's file belongs to one document. No document whose file is there is in the trash.
4. **Nothing goes to the trash by itself.** In the run where programs only save, no document ends there.
5. **A doubt is marked.** If a rename of the host was interrupted, and a file is taken for the document's that has nothing of it, and not the text of its record either, the document has a mark. *The second half was added after the first full run:* a program had copied another file over the document's, a sync tool then made the file anew under a third name, and the scan found it there by its text, which is the third rule and not the path. That is the document's file, so there is nothing to mark. Every file that is found by the path while a rename is open gets the mark, without this exception.

| Run | States |
|---|---|
| Two documents, 3 changes outside | 333,516 |
| Two documents, 2 outside, 1 in the app, 1 kill | 671,224 |
| Two documents, 1 outside, 2 in the app, 1 kill | 180,786 |
| Programs only save: a document and a directory, 2 outside, 2 in the app, 1 kill | 1,254,068 |
| A directory, 2 outside, 1 kill | 88,324 |
| A directory, 1 outside, 1 in the app, 1 kill | 42,339 |
| Random walks: 6 outside, 4 in the app, 2 kills | 40,000 walks |

| Rule that is broken | What goes wrong |
|---|---|
| **F15.** The open publish does not name the staged file | The host is killed after the exchange, and a program renames the new file over another document's. That document gets the text of the first as an edit |
| **F16.** A file found by its path after an interrupted rename has no mark | A stranger's file is taken for the document's, and nothing says so |
| **B17.** The path is looked at before the file's identity | Two files are swapped, and each document gets the other's text |
| There is no rule for the identity, only for path and text | A file is saved and renamed, and becomes a second document |
| A rename of the host's leaves no row | After a kill and a save, the document goes to the trash and a new one is made |
| One listing is enough | A file that moves during it is found nowhere, or taken for a new one |
| After its rename the host records the ledger's place of now, not the one it renamed for | The file keeps the wrong name for good |
| A name that somebody else gave the file counts as chosen for the ledger's place | The same |
| The host's rename replaces what is there | An edit is gone |

**Three of these came out of the model:** the two listings, and the two rules about the place that a name was chosen for.

## What it does not see

- **A number that is given out again.** Identity is taken as certain here. [The trial](../../../experiments/projection-trials/RESULTS.md#which-file-it-is) says where it is.
- **What the listing costs,** and the 10 seconds: "missing" means missing in two scans.
- Hard links, links, names that differ in case only, ignored files, more than one level of directories, a halted folder, the first scan.
- **A rename that falls between the host's look and its swap.** The swap then takes the other document's file, whose text becomes an edit of this one, and that document goes to the trash with its history. Nothing is lost. The spec names it as a limit.
