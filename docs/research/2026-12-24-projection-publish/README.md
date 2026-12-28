# A model of a publish: the host, a crash and the programs outside, in every order

> Historical record. For current scope and status see [work/3.md](../../work/3.md).

**Result.** The steps of [`docs/work/3-publish.md`](../../work/3-publish.md) hold in all 43 runs: 21 for each way to replace a file, the exchange and the two renames, and one more for the exchange. All 32 controls are caught, among them the sequences with which three reviews of 2026-12-25 broke the designs before this one. Three more runs show known limits: the one that D120 accepts, a version that a loss of power takes off the list, and a folder that is put back alone during the same run.

`publish_model.py` is a model in Python, not product code. It visits every reachable state of one document: its file, a second name of it, the old files, the store's rows, up to two programs outside, up to two stores with a host each, and a bounded number of edits in the app, kills, losses of power and restores.

```bash
python3 -I publish_model.py                       # everything, three and a half minutes on four cores
python3 -I publish_model.py "exchange: the power" # the runs whose name contains this
python3 -I publish_model.py controls -v           # the controls and the way to each, a few seconds
```

Exit 0 means that every run holds and every control is caught.

## What it checks

After every step:

1. **Nothing is lost.** Each save has an identity, not only a text. A save that was whole, and that no program outside has overwritten or removed, is in a ledger or in a file.
2. **Nothing is entered twice.** No save enters a ledger twice, and no text that the host wrote enters the ledger that knows it.
3. **The list of versions.** When a publish ends, its version joins the list only if it was in the file. If it was, it joins, unless a loss of power took it out of the file again. Not asked after a restore.
4. **The answer.** Once the user has said that the notebook is right, no text that lay in the folder then enters `MAIN`, also after a kill.
5. **Names.** No rename into `old/` finds its name taken, and no file that nobody knows gets a row. A new name is drawn both ways: one that is free, and one that a file in `.deve/` or a row has already.
6. **The end.** If all others stop, the host comes to rest: the file has the text of `MAIN`, no publish is open, no row is left, `new/` is empty, and in `old/` lies exactly what had no row after a restore. A file with a second name is not published over.

Which version a save is an edit of is not asked here: a text is opaque. **Two kinds of saves have the bytes of something else:** an empty one, and one that is exactly the beginning of what the host stages. That is the matter of [`bases.py`](../2026-12-24-projection-diff/README.md#against-which-version). This model shows that each save is handed over once, or lies in a file; that one starts from there.

## The runs

"In place" is a program that empties the file and writes it. "Vim's way" renames the file away first. "Holds" keeps the file open and writes later.

| Run | Exchange, states | Two renames, states |
|---|---|---|
| In place and by a rename, 1 kill | 34,110 | 133,248 |
| In place and Vim's way, 1 kill | 433,479 | 1,136,813 |
| One holds the file, one saves in place | 6,294 | 6,854 |
| One holds the file, 2 edits, 1 kill | 21,023 | 41,286 |
| Through a second name, 1 kill | 3,072 | 5,533 |
| Through a second name, and one saves in place | 7,054 | 7,686 |
| In place, 2 edits, 2 kills | 105,835 | 336,789 |
| One removes the file, one saves by a rename, 1 kill | 12,937 | 28,884 |
| The power fails, in place and Vim's way | 421,582 | 964,639 |
| The power fails in any order, renames | 30,946 | 159,085 |
| The power fails in any order, writers that `fsync` | 42,874 | 142,558 |
| A restore, in place | 17,077 | 29,789 |
| A restore, one holds the file | 18,196 | 31,903 |
| A restore, and the power fails | 252,327 | 604,009 |
| A restore from an earlier run, in place | 195,994 | 531,692 |
| The store is put back from an earlier run, 2 kills | 973,741 | – |
| The folder alone is put back, from an earlier run, 1 kill | 196,772 | 544,123 |
| It cannot be asked who has a file open, renames, a restore, 1 kill | 67,840 | 368,596 |
| A second store with a host of its own, 2 kills | 72,842 | 180,934 |
| A second store, and the power fails, 1 kill | 3,482 | 7,751 |
| A save that is exactly a beginning of what is staged | 24,719 | 60,033 |
| An empty save, a restore | 18,894 | 32,437 |

Together 8,315,732 states. The last digits can differ from run to run, since equal states are recognized by way of Python's hashes and a few may be visited twice. A kill stands for a failed call too: the host goes through the same function then.

**A restore** goes back to a copy made at any moment, also in the middle of a publish: of the store alone; of both, copied over the folder; of both, written into the files that are there; or of both, with everything newer removed. **The folder alone** is put back to a copy from before the last start of the host, and only where its number does not fit. **Where a restore is noticed, both answers of the user are tried:** the files are right, and the notebook is right. Where the number fits, nobody can notice, and the older text counts as a save. That is so for a copy of the same run (a control below), and for one of the run before, if the host was killed between writing the new number and forgetting the older one.

## The controls

Each breaks one rule and must make a check fail. The last column is the length of the shortest way there.

| Rule that is broken | What goes wrong | Steps |
|---|---|---|
| **3-B1.** The directories that the host made are not made durable | A save is gone | 10 |
| **3-B2.** A name that a file in `old/` has already is replaced, with the exchange and with two renames | A save is gone | 18, 18 |
| **3-B2.** Only the rename finds that a name is taken, and not the drawing | A file that nobody knows gets a row, and is read as an edit of this document | 13 |
| **3-B3.** The user's answer is for `P` alone, and not for old files | The user said that the notebook is right, and a text of the folder enters `MAIN` | 19 |
| **3-B3.** The user's answer is not stored | The same, after two kills | 13 |
| **F1.** A row expects a beginning of the staged text too | A save is gone | 10 |
| **F2.** There is no rule for a row whose file is missing | A row stays for good | 14 |
| **F2.** A publish ends before its names are durable | A file is left that nobody knows | 15 |
| **F5.** An empty file without a row is deleted, after a restore | A file that nobody knows is deleted | 10 |
| **F7.** The number of the run is not made durable before the older one is forgotten | Another store has worked in the folder, and nobody notices | 6 |
| **F10.** The staged version joins the list whether or not it was in the file | A version that was never in the file is on the list | 5 |
| The staged file goes from `new/` to `P` at once | A save is gone | 10 |
| The name in `new/` is not made durable before the row | A version that was never in the file is on the list | 6 |
| **B1.** The staged file goes unread when somebody made a new `P` | A save is gone | 19 |
| **B2.** A file in `old/` without a row is deleted, after a restore | A file that nobody knows is deleted | 7 |
| **B3.** Two hosts on one folder, and no lock | A save is gone | 16 |
| **B4.** Another file under the staged name means that the swap happened, after a restore | An older text comes back as an edit | 6 |
| **B6.** The second name of an old file is ignored | A save is gone | 17 |
| The staged file is written in `old/`, so it is there before it has a row | A file is left that nobody knows | 3 |
| The staged file goes by its row alone, whatever it has | A save is gone | 11 |
| An old file is deleted unread | A save is gone | 4 |
| An old file is deleted while it is open | A save is gone | 15 |
| It is read before the host asks who has it open | A save is gone | 14 |
| After a loss of power the bytes alone say that the swap happened | An older text comes back as an edit | 10 |
| After a restore the file's identity alone says it | An older text comes back as an edit | 9 |
| What was read is taken in without an `fsync` | An older text comes back as an edit | 6 |
| No `fsync` between the two renames | A save is gone | 11 |
| The second rename replaces | A save is gone | 18 |
| `P` gets a hard link and is then replaced | A save is gone | 8 |
| A folder that another store has used is not noticed | An older text comes back as an edit | 34 |
| The number of the run before stays right after a start | An older text comes back as an edit | 14 |
| **The limit of D120:** it cannot be asked who has a file open, and a program writes after the fixed time | A save is gone | 15 |
| **A limit:** a program has read the new text, and then a loss of power takes it out of the file | A version that was in the file is not on the list | 9 |
| **A limit:** the folder alone is put back to a copy from the same run | An older text comes back as an edit | 11 |

## What the model changed in the design

- **A start does not decide whether the swap happened.** The first revision concluded it from inode numbers, and each kind of restore broke one of the conditions. Now an open publish always ends the same way.
- **Two directories.** What lies in `new/` was never at a document's path, so it can be emptied without a look. Nothing in `old/` goes without a row. In the design before, half-written files lay among the old ones, and a rule for telling them apart deleted a save (F1, F5).
- **The staged file goes into `old/` before the swap, and durably.** From `new/` straight to `P`, a loss of power puts it back into `new/` with somebody's save in it. The two renames showed that, and the exchange follows the same steps.
- **`new/` is made durable before the row names a file in it,** and the names are made durable before the publish ends. Otherwise a file comes back after a loss of power, and nobody knows it (F2).
- **The version that was to be published joins the list only if it was in the file** (F10). That needs one more look than the review asked for: at the text of `P` too, or after a restore the host takes its own text for an edit.
- **After a restore the user says which side is right.** Each rule by which the host concluded it was broken by some way of putting a backup back.
- **The user's answer is a row,** and holds until the old files that have rows, and then `P`, have been judged by it. Kept in memory, or for `P` alone, it let a text of the folder into `MAIN` after the user had said that the notebook is right.
- **After a restore a text of the host's own can be the edit of nobody:** `MAIN` has it, and the list does not. Taken in, it would stand twice, so it is asked.
- **The number of the run is made durable before the older one is forgotten** (F7), and the older one is forgotten then.

## What it assumes, and what it does not see

**Assumed:**

- One step in the names is atomic for everyone. This was observed on the systems of the [trials](../../../experiments/projection-trials/RESULTS.md).
- What `fsync` has confirmed stays. Changes of names that are not yet durable may survive a loss of power in any combination, with one exception: an outside program's change of a name does not overtake what happened to that name before. That is inferred from journaling file systems, not observed. Contents without `fsync` may be the old ones, the new ones, or short.
- Programs outside do not survive a loss of power.
- The answer to "is it open?" is right where it can be asked, and the link count too.

**Not seen:**

- **A save that brings back exactly an older text,** since each save is a text of its own. One such case is a known limit: if the host is killed between the swap and its transaction, and somebody saves exactly the text from before, the start cannot tell this from a swap that did not happen, and publishes again.
- **A folder that is put back under a running host.** A restore ends the host here, and the number of the run is compared at a start only. The spec asks that the host be stopped first.
- **A program that gives an old file a second name** in `.deve/`, or that keeps such a name and opens the file by it later. The spec assumes that nobody does.
- **Time.** There is no clock: not the ten minutes, not the 60 seconds, not the pace.
- **More than one document.** Names and directories are in [their own model](../2026-12-25-projection-names/README.md).
- Files that are no text, and a disk that is full.
- **Bounds:** at most two edits in the app, two programs with one save each, two kills, one loss of power and one restore in a run.
