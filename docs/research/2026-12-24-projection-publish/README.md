# A model of a publish: the host, a crash and the programs outside, in every order

**Result.** The steps of [`docs/work/3-publish.md`](../../work/3-publish.md) hold in all 34 runs, 17 for each way to replace a file: the exchange and the two renames. All 18 controls are caught, five of them the sequences with which the review of 2026-12-25 broke the design before this one. Two more runs show known limits: the one that D120 accepts, and a folder that is put back alone during the same run.

`publish_model.py` is a model in Python, not product code. It visits every reachable state of one document: its file, a second name of it, the old files, the store's rows, up to two programs outside, up to two stores with a host each, and a bounded number of edits in the app, kills, losses of power and restores.

```bash
python3 -I publish_model.py                       # everything, five minutes on four cores
python3 -I publish_model.py "exchange: the power" # the runs whose name contains this
python3 -I publish_model.py controls -v           # the controls and the way to each, a few seconds
```

Exit 0 means that every run holds and every control is caught.

## What it checks

After every step:

1. **Nothing is lost.** Each save has an identity, not only a text. A save that was whole, and that no program outside has overwritten or removed, is in a ledger or in a file.
2. **Nothing is entered twice.** No save enters a ledger twice, and no text that the host wrote enters the ledger that knows it.
3. **The end.** If all others stop, the host comes to rest: the file has the text of `MAIN`, no publish is open, and nothing is left in `old/`. After a restore, files that the store does not know stay there on purpose. A file with a second name is not published over.

Which version a save is an edit of is not asked here: a text is opaque. That is the matter of [`bases.py`](../2026-12-24-projection-diff/README.md#against-which-version). This model shows that each save is handed over once, or lies in a file; that one starts from there.

## The runs

"In place" is a program that empties the file and writes it. "Vim's way" renames the file away first. "Holds" keeps the file open and writes later.

| Run | Exchange, states | Two renames, states |
|---|---|---|
| In place and by a rename, 1 kill | 57,716 | 177,570 |
| In place and Vim's way, 1 kill | 584,828 | 926,353 |
| One holds the file, one saves in place | 6,277 | 6,837 |
| One holds the file, 2 edits, 1 kill | 35,443 | 45,840 |
| Through a second name, 1 kill | 4,736 | 6,312 |
| Through a second name, and one saves in place | 7,035 | 7,667 |
| In place, 2 edits, 2 kills | 350,524 | 553,927 |
| One removes the file, one saves by a rename, 1 kill | 17,370 | 31,599 |
| The power fails, in place and Vim's way | 458,912 | 722,007 |
| The power fails in any order, renames | 38,691 | 222,252 |
| The power fails in any order, writers that `fsync` | 60,410 | 183,309 |
| A restore, in place | 18,422 | 41,709 |
| A restore, one holds the file | 19,606 | 44,162 |
| A restore, and the power fails | 379,793 | 961,888 |
| The folder alone is put back, from an earlier run, 1 kill | 349,034 | 674,962 |
| It cannot be asked who has a file open, renames, a restore, 1 kill | 115,308 | 681,722 |
| A second store with a host of its own, 2 kills | 96,920 | 164,190 |

Together 8,053,331 states. The last digits can differ from run to run, since equal states are recognized by way of Python's hashes and a few may be visited twice. A kill stands for a failed call too: the host goes through the same function then.

**A restore** goes back to a copy made at any moment, also in the middle of a publish: of the store alone; of both, copied over the folder; of both, written into the files that are there; or of both, with everything newer removed. **The folder alone** is put back to a copy from before the last start of the host, and only where its number does not fit. Where it fits, nobody can notice, and the older text counts as a save. That is so for a copy of the same run (a control below), and for one of the run before, if the host was killed between writing the new number and forgetting the older one.

## The controls

Each breaks one rule and must make a check fail. The last column is the length of the shortest way there.

| Rule that is broken | What goes wrong | Steps |
|---|---|---|
| **B1.** The staged file goes unread when somebody made a new `P` | A save is gone, after a loss of power | 10 |
| **B2.** A file in `old/` without a row is deleted | A save is gone, after a restore | 12 |
| **B3.** Two hosts on one folder, and no lock | A save is gone | 15 |
| **B4.** Another file under the staged name means that the swap happened | After a restore the host takes its own older text for an edit | 5 |
| **B6.** The second name of an old file is ignored | A save is gone | 17 |
| The staged file has text before it has a row | A file is left that nobody knows | 3 |
| The staged file goes by its row alone, whatever it has | A save is gone, after a loss of power | 10 |
| An old file is deleted unread | A save is gone | 4 |
| An old file is deleted while it is open | A save is gone | 15 |
| It is read before the host asks who has it open | A save is gone | 14 |
| After a loss of power the bytes alone say that the swap happened | An older text comes back as an edit | 4 |
| After a restore the file's identity alone says it | The same | 9 |
| What was read is taken in without an `fsync` | The same | 5 |
| No `fsync` between the two renames | A save is gone | 10 |
| The second rename replaces | A save is gone | 18 |
| `P` gets a hard link and is then replaced | A save is gone | 8 |
| A folder that another store has used is not noticed | An older text comes back as an edit | 32 |
| The number of the run before stays right after a start | A folder from that run is not noticed, and the same | 14 |
| **The limit of D120:** it cannot be asked who has a file open, and a program writes after the fixed time | Its save is gone | 15 |
| **A limit:** the folder alone is put back to a copy from the same run | An older text comes back as an edit | 11 |

## What the model changed in the design

- **A start does not decide whether the swap happened.** The first revision concluded it from inode numbers, with more and more conditions, and each kind of restore broke one: a copy that is written into the files that are there keeps the numbers and brings the texts back. Now the open publish always ends the same way. Both files get rows that expect either text, and the version that was to be published joins those that `P` may have held.
- **So one row before the staged text is enough.** The second transaction before the swap, and the inodes in the row, are gone.
- **The number of the run before is forgotten** as soon as the new one is in the folder. Otherwise a folder from the run before would not be noticed.
- **A save can be there twice,** under `P` and in an old file, after a restore. The second time it is no edit.
- **After a folder was put back,** or another store has worked in it, a text at `P` that is exactly an older one is nobody's edit.

## What it assumes, and what it does not see

**Assumed:**

- One step in the names is atomic for everyone. This was observed on the systems of the [trials](../../../experiments/projection-trials/RESULTS.md).
- What `fsync` has confirmed stays. Changes of names that are not yet durable may survive a loss of power in any combination, with one exception: an outside program's change of a name does not overtake what happened to that name before. That is inferred from journaling file systems, not observed. Contents without `fsync` may be the old ones, the new ones, or short.
- Programs outside do not survive a loss of power.
- The answer to "is it open?" is right where it can be asked, and the link count too.

**Not seen:**

- **A save that brings back exactly an older text,** since each save is a text of its own. One such case is a known limit: if the host is killed between the swap and its transaction, and somebody saves exactly the text from before, the start cannot tell this from a swap that did not happen, and publishes again.
- **A folder that is put back under a running host.** A restore ends the host here, and the number of the run is compared at a start only. The spec compares it at each scan and before each round of publishes too.
- **Time.** There is no clock: not the ten minutes, not the 60 seconds, not the pace.
- **More than one document.** Names and directories are in [their own model](../2026-12-25-projection-names/README.md).
- Files that are no text, and a disk that is full.
- **Bounds:** at most two edits in the app, two programs with one save each, two kills, one loss of power and one restore in a run.
