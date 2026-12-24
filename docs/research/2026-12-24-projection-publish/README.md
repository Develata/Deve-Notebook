# A model of a publish: the host, a crash and the programs outside, in every order

**Result.** The steps of `docs/work/3-publish.md` and the rule of `docs/work/3-intake.md` hold in all 44 runs, 22 for each way to replace a file: the exchange and the two renames. Every one of the 26 controls is caught: 22 break a rule on purpose, and 4 show a limit that the spec states.

`publish_model.py` is a model in Python, not product code. It visits every reachable state of one document, its file and its old files, the host's durable rows, up to two programs outside, and a bounded number of edits in the app, kills and power failures.

```bash
python3 -I publish_model.py                       # everything, about 15 minutes one after another
python3 -I publish_model.py "exchange: the power" # the runs whose name contains this
python3 -I publish_model.py mutants               # the controls, half a minute
```

Exit 0 means that every run holds and every control is caught.

## What it checks

In terms of the ledger and the files that remain, after every step:

1. **Nothing is lost.**
   - A text that a program outside has saved whole is the text of a version in the ledger, or lies in a file under `P` or an old file's name, or a program outside has overwritten it itself.
   - An edit confirmed in the app leaves the main version only through a writer that had seen it. The one exception is a save that is exactly an older text that the main version had.
2. **Nothing is entered twice.** A save gives at most one op, on whatever branch, so the host's own output gives none. No op from a file adds to the main version a text that it has already.
3. **As saved.** If one program alone writes, the main version ends as the text that it saved last.
4. **The end.** From every state, if everyone else stops, the host comes to rest with `P` equal to the main version, no publish open and no old file left.

A text is a set of tokens. Each token was typed by one party, so a wrong base shows as a token that goes without having been seen, or that is entered twice.

## The runs

| Run | Exchange: states, steps that enter an edit, steps that ask | Two renames: the same |
|---|---|---|
| Saves in place twice, 2 edits | 414,499 / 14,180 / 9,883 | 970,442 / 26,898 / 16,715 |
| An editor saves twice, alone | 120 / 6 / 6 | 135 / 6 / 6 |
| An editor saves the same text twice, 2 edits | 22,981 / 678 / 1,057 | 53,175 / 1,009 / 2,038 |
| The same, in the same place of the text | 24,185 / 374 / 1,087 | 54,565 / 618 / 2,034 |
| An editor saves what it loaded, and one more, 2 edits | 139,852 / 5,614 / 3,879 | 296,799 / 9,694 / 7,004 |
| An editor saves twice, 2 edits | 35,372 / 967 / 920 | 75,668 / 1,830 / 1,753 |
| Saves in place, 3 edits, a list of one version | 23,981 / 173 / 741 | 38,161 / 247 / 1,007 |
| Saves in place, 2 edits, 2 kills | 14,220 / 204 / 204 | 20,846 / 270 / 270 |
| One renames, one saves in place, 1 kill | 29,971 / 1,208 / 438 | 54,345 / 1,938 / 714 |
| Vim's way, 2 edits, 1 kill | 9,158 / 136 / 136 | 13,508 / 180 / 180 |
| Holds the old file and writes late, 2 edits, 1 kill | 5,021 / 66 / 66 | 5,911 / 66 / 66 |
| Late and in place | 12,322 / 536 / 368 | 20,907 / 719 / 468 |
| Deletes the app's text, stale or not, 1 kill | 1,078 / 68 / 0 | 1,540 / 84 / 0 |
| Deletes and adds, and one more | 249,749 / 9,829 / 3,952 | 487,217 / 17,194 / 6,952 |
| Writes the main version's text, and one more | 180,031 / 6,288 / 2,974 | 420,214 / 9,470 / 8,034 |
| The same place in the text | 182,096 / 3,232 / 8,758 | 381,544 / 6,205 / 15,335 |
| A host that does not wait for the end of a write | 561,246 / 19,090 / 7,434 | 1,167,328 / 33,278 / 11,851 |
| Deletes the file, and one saves | 4,653 / 90 / 72 | 6,155 / 106 / 84 |
| The power fails, in place | 21,761 / 312 / 525 | 26,536 / 427 / 443 |
| The power fails, renames | 10,293 / 376 / 76 | 15,595 / 500 / 98 |
| The power fails, writers that fsync | 62,267 / 2,894 / 1,056 | 108,136 / 4,554 / 1,354 |
| A restored store | 71,312 / 3,827 / 1,685 | 113,542 / 4,619 / 2,286 |

Together 6,408,437 states.

"Steps that enter an edit" and "steps that ask" count transitions over all states. They show that a run reaches both. They are not frequencies.

## The controls

Each breaks one rule and must make a check fail. The last column is the length of the shortest way there.

| Rule that is broken | What goes wrong | Steps |
|---|---|---|
| The base is not always the last version | An edit confirmed in the app is gone, and its writer never saw it | 8 |
| An old file is read before it is deleted | A saved text is gone | 5 |
| It is not deleted while it is open | A saved text is gone | 11 |
| A candidate's text, saved again, is no return to an older text | A confirmed edit is gone | 17 |
| The host asks whether it is open, and then reads it | A saved text is gone | 11 |
| Its text is an edit of the version in its row, not of the new one | A confirmed edit is gone | 5 |
| A durable note comes before the exchange | The host takes its own output for an outside edit | 7 |
| After a power failure the inode decides, not the bytes | The same | 8 |
| The record moves after the `fsync` | The same | 6 |
| A file is made durable before it is taken in | The same | 4 |
| Op and record are one transaction | One save gives two ops | 5 |
| Text that is there already is not entered | It stands twice | 5 |
| What the file's own saves brought is not news to its writer | The notebook does not have what was saved last | 6 |
| `fsync` between the two renames | A saved text is gone | 9 |
| The second rename does not replace | A saved text is gone | 7 |
| `P` is renamed away, not linked and then replaced | A saved text is gone | 7 |
| A staged file is read before it is dropped | A saved text is gone | 9 |
| An old file's row goes after the `fsync` | An old file is left that nobody knows | 10 |
| A save from outside does not clear the list of versions | A confirmed edit is gone | 14 |
| A short file is not an edit | A confirmed edit is gone | 2 |
| A missing file is a deletion only if nothing is unpublished | The document goes to the trash with an edit that was never in the file | 3 |
| Where the list was cut, the host asks | A confirmed edit is gone | 8 |

**Four limits.** These are not broken rules. They are cases in which the design as proposed gives way, and the model reaches each:

| Limit | What happens |
|---|---|
| A program saves an old buffer without having changed it | The bytes are those of an older version, so it counts as a return to it. The host's edit since then is taken back, with a mark |
| A program saves its text, the host publishes an edit, and the program saves the same text once more | The same |
| The list of versions was cut, and another program's save has shown the host's edit meanwhile | The host does not ask, and a third program with a still older version takes the edit back, with a mark |
| It cannot be asked whether a file is open, and a writer goes on after the fixed time | Its text is gone |

**Three rules only spare a question.** Without them everything still holds, and the host asks more often: a text that the notebook has is no edit (0 steps that ask instead of 2 in the run compared), the old files are read before `P` (565 instead of 583), and an old file's row knows which version displaced it (5 instead of 6).

## What the model changed in the design

Each of these was a run that failed first:

- **A staged file is not always the host's own.** The exchange happens, a program saves into the new `P`, and the power fails before the names are durable. Then the staged name holds the program's text.
- **An old file's row goes only after the directory is durable.** Otherwise the file comes back without its row.
- **The list of versions must not be cleared by a save from outside.** Another program may still hold an older version.
- **Old files are read before `P`,** and their rows name the version that displaced them.
- **The document's file, when it comes back,** takes the document out of the trash, and a missing file is no deletion while an edit is unpublished.
- **A list with a bound needs a question** where it was cut.
- **"The last version is the base if all of the host's news shows"** and not "if some of it shows".

## What it assumes, and what it does not see

**Assumed:**

- One step in the names is atomic for everyone. This was observed on the systems of the [trials](../../../experiments/projection-trials/RESULTS.md).
- What `fsync` has confirmed stays. Changes of names that are not yet durable may survive a power failure in any combination, with one exception: an outside program's change of a name does not overtake what happened to that name before. That is inferred from journaling file systems, not observed. Contents without `fsync` may be the old ones, the new ones, or short.
- Programs outside do not survive a power failure.
- In place of "the file has been quiet for 2 seconds" the host sees whether a program is in the middle of a write. In one run it does not wait at all, and that holds as well.

**Not seen:**

- **Positions.** A token has no place in the text. One run treats every edit since a version as an edit of the same place. Characters, slides and the 24 bytes of the rule are in [the study of the bases](../2026-12-24-projection-diff/README.md).
- **Time.** There is no clock: not the ten minutes, not the 60 seconds, not the pace.
- **Steps that it takes as one.** "Nobody has it open, it is as expected, delete it" is one step, since nobody can open the old file anew. The control shows that the order counts.
- **More than one document,** names that collide, directories, a move or a deletion by the app, a folder that is detached, files that are no text, a disk that is full.
- **Which file has come back.** The model takes every file under `P` for the document's. The spec tells the document's own file from a new one.
- **After a restored store** the end is not checked, since files that nobody knows stay on purpose. Nor is it checked there that a save gives only one op: the restored ledger may lack it, and then it is rightly entered again.
- **Bounds:** at most three edits in the app, two programs, two kills and one power failure in a run.
