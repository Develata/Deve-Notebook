# Phase 3 spec: how a file saved outside becomes an edit

- **Status:** a proposal of 2026-12-24, for review. The plan is [3.md](3.md). Nothing of it is built.
- **Evidence:** the comparison of diffs and of bases ([README](../research/2026-12-24-projection-diff/README.md)); the model of a publish ([README](../research/2026-12-24-projection-publish/README.md)); the editors in the trials ([RESULTS](../../experiments/projection-trials/RESULTS.md)).

`E` is the text that was read, from `P` or from an old file. `N` is the version that its record or row names. `MAIN` is the document's main version now. The **host's news** since a version `V` is what the versions after `V` brought to the file and what did not come from this file's own saves: text that was inserted and text that was deleted.

**The order:** the old files of a document are read before `P`. A program may have read a text at `P` that now lies in an old file, and have saved its own over the new one.

## When a text is taken

Nearly every editor truncates the file and writes it again, so a scan can find it empty or half written.

1. **Quiet.** Size, mtime, ctime and inode have not changed for 2 seconds. The file is read, and they are the same after the read.
2. **Not cut short.** `E` is taken for cut short when it is empty and `N` is not, or when its length is a multiple of 4,096 bytes and it lacks the end of `N`: the last hunk of the edit from `N` deletes up to the end and inserts nothing there.
3. **A text that is cut short waits.** After 60 seconds without a change, and when nobody has the file open where that can be asked, it is [asked](#asked-a-candidate): the short text goes to a branch, and the file is published again with the document's text.

- **Why these signs.** A program that is killed or meets a full disk stops at the end of a block. This is inferred. The trials saw the empty file, and did not kill an editor.
- **What it misses.** A program that writes in pieces of another size and dies between two of them leaves a shorter text that looks meant. It is taken as an edit that deletes the end. The end is in the history, and the edit has a [mark](#marks) if it takes back the host's news.
- **What it takes for cut short and is not.** Somebody deletes the end of a document, and what is left happens to be a multiple of 4,096 bytes long: one such deletion in 4,096. The end is there again after a minute, and the candidate has the shorter text.
- **A cut inside a character** makes bytes that are no text. ADR 0022 pauses the document then, and it goes on with the next whole save ([3-publish.md](3-publish.md#bytes-that-are-not-a-text)).
- **A user who empties a file on purpose** finds the old text there again after a minute. To empty the document, delete the text in the app, use `deve doc edit`, or delete the file. **Proposed, for the owner.** The alternative takes the empty file as an edit at once. Then an editor that dies during a save empties the document on every device, and nothing tells the two apart.

## Which version it is an edit of

A program may have loaded an older version than `N`, and then saves over it. VS Code does so without a question if the length is the same (read), and a script always does (gate A1). Its text lacks the host's news. As an edit of `N` it would delete them, and nobody wanted that.

**The record keeps a list of the versions that this file has held.** A version enters it when it is published and when it is taken in. It leaves:

- 10 minutes after a save from outside has shown all of the host's news since that version, since then at least one program has the newer text;
- or when the list has more than 256 versions, the oldest first. The record notes that it was cut, and up to where.

**The rule.** The distance from a version to `E` is the number of characters that the [diff](#which-diff) deletes and inserts.

| # | Case | Result |
|---|---|---|
| 1 | `E` is the text of `MAIN`, of a version on the list that is newer than `N`, such as the one that displaced this old file, or of a candidate | No op. The record moves. If it is the text of a [candidate](#asked-a-candidate): no op either, since that is there already, and the file is published again |
| 2 | `E` is the text of an older version on the list that `MAIN` had | A return to it, such as an undo or a `git checkout`: an edit of `N` ([below](#a-save-that-is-exactly-an-older-text)) |
| 3 | Otherwise the nearest of `N`, `MAIN` and the versions on the list. One that differs from `N` only by this file's own saves stands for `N`. Two with different texts are equally near | **Asked** |
| 4 | The nearest is `N` | An edit of `N` |
| 5 | It is another version `V`, and the edit from `V` to `E` touches nothing that `MAIN` changed since `V` | An edit of `V`. The host's news stay |
| 6 | It touches such a place, but `E` shows every piece of the host's news since `V`: whole, or a run of 24 bytes of it | The writer had them, and changed them: an edit of `N` |
| 7 | It touches such a place, and `E` does not show them all | **Asked** |

Two conditions are checked on whatever version came out, and either makes it **asked**:

| # | Condition | Why |
|---|---|---|
| 8 | The edit inserts, at a place that `MAIN` changed since that version, a text that `MAIN` has gained there | The text would stand twice. It can reach the file by another way than the file itself, for instance from `deve doc text` |
| 9 | The list was cut, and `E` takes back whole a piece of the host's news that is older than the list and that no save has shown | The writer may have loaded a version that the host no longer knows. Taking the nearest without asking undid an edit of the host's in 85 % of such histories. With this rule it was 3 % |

- **"Touches"** is S2's rule for a stale agent (Q9, §2.2), with the same code: the characters are still there and side by side, the gap of an insertion is still a gap, and no hunk can slide over a place that changed.
- **The diff against `N` comes first.** If it takes back none of the host's news, `N` is the nearest, and no other version is read. So the list costs work only for a save that takes something back.
- **All diffs of one save share one budget of work.** When it is used up, the save is **asked**.
- **For an old file** the same rule holds with its row in place of the record.

**What the rule gets wrong, on purpose.** A writer who has seen the host's news, deletes a whole piece of them, and changes something else in the same save produces the same bytes as one who never saw them. Case 5 keeps the piece. Nothing is lost: the text stays, and a mark says so. The writer deletes it once more, alone, and case 2 does it. This can happen only until ten minutes after a first save that showed the piece.

**The rule is proposed, for the owner.** The alternatives:

| Alternative | Why it loses |
|---|---|
| Always an edit of `N` | Undid the host's edits in 92 % of the histories in which the writer had an older version |
| Always the nearest | Keeps what a writer deleted on purpose in 36 % to 80 % of such saves, and never says that it is unsure |
| Ask whenever something is taken back | Every deletion of a passage that an agent wrote becomes a question |

### A save that is exactly an older text

Case 2 has two readings, and the bytes are the same:

- Somebody deletes exactly the paragraph that an agent has just written, undoes, or checks out an older version.
- A program saves an old buffer unchanged, or saves its text, and saves the same text once more after the host has published.

**Proposed, for the owner: the first reading, with the mark `TakenBack`.** It is what people do every day with an agent in the same document. The second needs a program that neither loads the changed file again nor asks before it overwrites it. The text that was taken back stays in the history, and the mark shows it. Apart from a list that was cut or whose ten minutes ran out, this is the one way in which a confirmed edit can leave `MAIN` through a writer that never saw it. The model reaches it both ways.

| Alternative | Why it loses |
|---|---|
| Keep the host's news, with a mark | A paragraph deleted in the editor comes back, each time, until ten minutes after a save that showed it |
| Ask | The same, with a candidate for each deletion |

**Left out:** a rule that nobody can have read and deleted what was published a few seconds before. It would sort out some of these saves by the clock.

### The rule and the two scripts

| | This text | `bases.py` | `publish_model.py` |
|---|---|---|---|
| Cases 1 and 2 | as above | case 2; case 1 does not occur | both |
| Cases 3 to 5 | as above | the same, on characters. All versions there are the host's | the same, on tokens. "Touches" is a token that is there already or no longer, or, in one run, any news at all |
| Case 6 | a piece, whole or 24 bytes | the same | a token cannot be there in part |
| Cut short | 60 seconds, 4,096 bytes | does not occur | a mark on the file, and asked at once |
| Case 8 | as above | does not occur | the same |
| Case 9 | "whole" | fewer than 4 characters of it are left | the same |
| Ten minutes, 256 versions | | no clock; a list that lacks the version | no clock; a list of one version |

## Which diff

**Lines first, then characters.** The search is that of diff v1 (`2-p5.md`, 6b), written once over any sequence of items:

1. Trim the common start and end.
2. Search over lines. Two lines are equal here if they differ only in spaces, tabs or the line break.
3. For each pair of such lines, and for each block without a partner, run diff v1 over the characters.
4. If the runs that a block keeps are shorter than 4 characters on average, replace the block whole.
5. Where a bound is reached, replace what is left of that block whole.

- **Why not diff v1 alone.** It gives up when a long file changes all its line breaks or is indented anew, and then every character loses its identity.
- **Why not git's histogram.** It gave the same results with a second algorithm.
- **The bounds** are a distance of 10⁴ and a work of 10⁷ steps, for all diffs of a save together. They are the host's own and not in any format: the ops are what is stored. So the diff can improve later without a new version of anything.
- **Its memory.** One entry of 16 bytes for each line. A text with more than 2²⁰ lines is compared by characters only.

**Line breaks and bytes (ADR 0022).** There is no normalization in either direction: the text is the file's bytes. A change of line breaks alone comes out as the smallest set of CR and LF inserted and deleted, for a file of any length up to 2²⁰ lines. `a\r\nb` to `a\rb` deletes the LF, and the CR keeps its identity. A byte order mark is the character U+FEFF.

### What counts as ambiguous

ADR 0022 says: "If alignment is ambiguous (for example, duplicate lines), the change becomes a candidate branch." Read by the letter, adding an item to a list of equal items would be a question each time.

**Proposed, for the owner: an ambiguity counts only where a concurrent change makes it matter.** If nobody else changed the place, each alignment gives the same text, and the leftmost is taken. If `MAIN` changed the range over which a hunk can slide, the alignments give different texts. That is S2's `AmbiguousSlide`, and it is case 7. The ADR's sentence needs that addition.

## What is written

An intake is no request: nobody waits for an answer, and the record makes sure that it happens once. One transaction holds the ops, the record or row with the new version, the list, and the mark. So a save that has been taken in is never taken in again.

- **The ops** are those that `doc.edit` builds for a whole text (S2 §2.2): `parents` are the heads of the chosen version. An overlap with `MAIN` is entered all the same, as `--merge` does, and gets a mark. The writer is not there to be asked to do it again.
- **The new version,** unless it was asked, is the chosen one with the new ops. Its text is `E`, so the record matches the file. If `MAIN` has more, that is pending, and is published.
- **One save is one intent,** so one undo takes it back.
- **Before the transaction** the host makes the file and its directory durable. See [3-publish.md](3-publish.md#why-nothing-is-lost-or-entered-twice).
- **It is one transaction at any size,** as a request is in Phase 2 (S1 §5). A save that changes 26,000 line breaks holds the engine for as long as a request with as many ops. M7 measures it. Taking such a save in by parts was left out: between two parts the record would name a version that the file never held.
- **It gets a commit number, a `delivery` row and events** like every transaction that admits ops, so clients see it as any other edit.
- **`BaseNotRepresentable`** (B5, G9): a version with more than about 32,000 heads cannot be the base of an op. The document pauses with that code, and the file stays as it is. An edit in the app joins the heads, and then it goes on.

**Who wrote it.** The author is an actor of kind external editor, one for each device, labelled "files on" and the device's name. The device's key signs. See [3-host.md](3-host.md#who-signs) for its grant.

## Asked: a candidate

**The text goes to a branch of its own,** and `MAIN` does not change:

1. In the same transaction as above, the ops go to a new branch, with the chosen version as parent. Op v1 has this: a proposal branch exists through its ops.
2. The branch gets a name in the host's branch aliases (S2 §6.3), such as `file/2026-12-24/3`.
3. The record keeps its version and notes that the file has another text, the saved one. So `P` is due, also after a restart, and is published again with `MAIN`. The version on the branch joins the list.

- **Seeing it:** `deve folder candidates` lists document, branch, time and reason, and shows the diff against the version that it is an edit of, and against `MAIN`. All of this is in the ledger and the alias table, so it survives a restart. The branch goes to other devices with the ledger.
- **The reasons:** `NoSingleBase` (case 3), `Conflict` (case 7), `StandsTwice` (case 8), `OldVersionUnknown` (case 9), `CutShort`, `TooMuchWork` (the budget is used up).
- **The same text saved once more** is on the list, so it makes no second candidate. A program that goes on from it adds to the same branch.
- **Taking it:** Phase 4 brings review and adoption. Until then the user copies what is wanted, or says "this is the text" with `deve doc edit` at the current version, which asks nothing.

## Marks

A mark tells the user that a save outside met an edit by someone else. It does not stop anything.

| Reason | When |
|---|---|
| `Kept` | Case 5: the saved text lacked the host's news, and they stayed |
| `TakenBack` | Case 2, 4 or 6: the save took back a piece of the host's news |
| `Overlap` | The edit overlaps with one that was not in the file yet |

- **A mark is a note on this device:** the save's ops, the reason and the range. `deve folder marks` lists them and shows the text in question, and clears one. The newest 1,000 of a document stay.
- **Why not in the ledger.** Op v1 has no kind for it. A mark says nothing that the ops do not say: an op by an external editor and an edit that is concurrent with it are there for every device to see, and Phase 4's review can show the same from them. **Proposed, for the owner.** The alternative is a new kind of op in a later rules version, which would sync that somebody has read a mark.
