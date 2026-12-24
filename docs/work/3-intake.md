# Phase 3 spec: how a file saved outside becomes an edit

- **Status:** a proposal of 2026-12-24, revised on 2026-12-25 after a review. The plan is [3.md](3.md). Nothing of it is built.
- **Evidence:** the comparison of diffs and the rule for the version ([README](../research/2026-12-24-projection-diff/README.md)); the model of a publish ([README](../research/2026-12-24-projection-publish/README.md)); the editors in the trials ([RESULTS](../../experiments/projection-trials/RESULTS.md)).

`E` is the text that was read, from `P` or from an old file. `N` is the version that its record or row names. `MAIN` is the document's main version now.

**The order:** the old files of a document are read before `P`. A program may have read a text at `P` that now lies in an old file, and have saved its own over the new one.

## When a text is taken

Nearly every editor truncates the file and writes it again, so a scan can find it empty or half written. **No sign tells for certain that a write is over.** What follows are heuristics.

1. **Quiet.** Size, mtime, ctime and inode have not changed for 2 seconds, nobody has the file open where that can be asked, and they are the same after the read. A file that somebody keeps open is taken after 60 quiet seconds.
2. **Looks cut short.** `E` is shorter than `N`, its length is a multiple of 4,096 bytes, zero included, and the last change against `N` reaches the end of `N`. Such a text waits for 60 quiet seconds and is then [asked](#asked-a-candidate): it goes to a branch, and the file gets the document's text again.

| When a sign is wrong | What happens |
|---|---|
| A program stalls longer than that in the middle of a save | Two edits: the first is a part, the second the whole. The document is right in the end. In between, the end of the text is missing |
| A program writes in pieces of another size, and dies | The shorter text looks meant, and is taken as an edit that deletes the end. The end is in the history. There is a [mark](#marks) only for what is on the list of versions |
| Somebody shortens a document, and what is left happens to be a multiple of 4,096 bytes long | The end is there again after a minute, and the candidate has the shorter text |

- **Why the block.** A program that is killed or meets a full disk stops at the end of a block. This is inferred. The trials saw the empty file, and did not kill an editor.
- **A cut inside a character** makes bytes that are no text. ADR 0022 pauses the document then, and it goes on with the next whole save ([3-publish.md](3-publish.md#bytes-that-are-not-a-text)).
- **A user who empties a file on purpose** finds the old text there again after a minute. To empty the document, delete the text in the app, use `deve doc edit`, or delete the file. **Proposed, for the owner (Q4).** The alternative takes the empty file as an edit at once. Then an editor that dies during a save empties the document on every device, and nothing tells the two apart.

## Which version it is an edit of

A program may have loaded an older version than `N`, and then saves over it. VS Code does so without a question if the length is the same (read), and a script always does (gate A1). Its text lacks what came since. As an edit of `N` it would delete that, and nobody wanted it.

### What can be known about a writer

1. **What it can have read from the file is what lay in the file.** So its version is one that the file has held. An edit that is confirmed in the app and not in the file yet was never there, and `MAIN` is not a possible version while it is ahead. A text can reach a program by another way, from `deve doc text` or the clipboard; the check for text that would stand twice is for that.
2. **The bytes name neither the program nor its version.** A text that one program saved and another one overwrites with an old buffer looks like one editor that rewrites its own save.
3. **Time says nothing.** That one program has shown a newer text does not mean that another has thrown its old buffer away, ten minutes later or a day.
4. **A long text that came later and is there** says that the writer had it.

**The record keeps the list of the versions that the file has held,** each with who brought it: the host's publish, or a save. One leaves only when there are more than 256, the oldest first. The record then keeps the oldest version that it has dropped, so that it knows of the gap. A version that a crash left in doubt is on the list too ([3-publish.md](3-publish.md#after-a-crash-or-a-failed-call)). For an old file its row has the list of its time.

A **piece** is a run of text that came to the file, or went from it, between two versions of the list.

- `E` **shows** a piece that came if the diff against `N` keeps the whole of it or 24 bytes in a row.
- `E` **takes back** a piece that came if it does not show it. It takes back one that went if it has the whole of it once more than `N`, or 24 bytes of it that `N` has not.

### The rule

1. **`E` is a text that the notebook has already:** that of `MAIN`, of `N`, of a version that came to the file after `N`, of a [candidate](#asked-a-candidate), or of a save that was entered from another file. No op. The record moves to that version. A candidate's text is there already, and the file is published again.
2. **`E` takes back nothing:** it is an edit of `N`. No other version is read.
3. **`E` is exactly the text of an older version on the list:** a return to it, as by an undo or `git checkout`. An edit of `N` ([below](#a-save-that-is-exactly-an-older-text)).
4. **Otherwise the nearest possible version.**
   - A version is **not possible** if the edit from it to `E` inserts 24 bytes in a row of a piece that came to the file after it.
   - The distance is the number of characters that the [diff](#which-diff) deletes and inserts. If two versions with different texts are equally near: **asked**.
   - If only saves from outside lie between that version and `N`, it is an edit of `N`: the last save stands.
   - If the host has published something since that version, the edit may touch nothing that `MAIN` changed since it. Then it is an edit of that version, and what came since stays. If it touches such a place: **asked**.

**Four checks on whatever version came out,** returns and edits of `N` included. Each makes it **asked**:

| Check | Why |
|---|---|
| A change could lie elsewhere at the same cost, and `MAIN` has changed that range | The places give different texts ([ambiguous](#what-counts-as-ambiguous)) |
| The edit inserts, at a place that `MAIN` changed since that version, a text that `MAIN` has gained there | It would stand twice |
| The list was cut, `E` shows none of the pieces that are on it, and `E` takes back something that came or went between the dropped version and the list | The writer may have a version that the host no longer knows |
| The work for all comparisons of this save is used up | The result would be a guess |

- **"Touches"** is S2's rule for a stale agent (Q9, §2.2), with the same code. What is deleted has to be there still, and side by side; the gap of an insertion has to be a gap still.
- **For one save there is one budget** of 10⁷ steps. It counts the texts that are read too.
- **Every save that takes something back gets a mark,** whichever version was chosen. In all 61,824 small histories, and in 12,000 random ones, no piece that came went from `MAIN` without one. In 0.1 % of the random ones a deletion came back in part, by too little to show.
- **What was in the file before the list begins** is no piece. If it goes, the history has it and there is no mark.

**What the rule gets wrong.** Different writers save the same bytes, so no rule can be right for all. These are heuristics too:

| Rule | When it is wrong |
|---|---|
| The nearest version | A writer who has seen a passage of the app's, deletes it whole and changes something else in the same save, looks like one who never saw it. The passage stays, with the mark `Kept`. The writer deletes it once more, alone, and point 3 does it |
| The last save stands | A second program with an old buffer takes back what the first one saved. The mark `SavedOver` names it, and the text is in the history |
| 24 bytes | A shorter passage that somebody types anew rules out no version, and a longer one that is pasted from elsewhere may rule out the right one. Either way there is a mark |

**Proposed, for the owner (Q2).** The shares are of 1,500 random histories for each kind of writer; the kinds are not equally common.

| Alternative | Why it loses |
|---|---|
| Always an edit of `N` | Undid an edit of the app in nearly every history in which the writer had an older version |
| Always the nearest, and nothing else | Keeps 80 % of what a writer deletes whole on purpose, also in its own last save |
| Without "the last save stands" | Right for two programs on one file (94 %, asked 5 %). Wrong for one editor that deletes what it saved last itself: a third is kept, a quarter asked. The second is what people do every day |
| Ask whenever something is taken back | Every deletion of a passage that an agent wrote becomes a question |

### A save that is exactly an older text

Point 3 has two readings, and the bytes are the same:

- Somebody deletes exactly the paragraph that an agent has just written, undoes, or checks out an older version.
- A program saves an old buffer unchanged, or saves its text, and saves the same text once more after the host has published.

**Proposed, for the owner (Q3): the first reading, with the mark `TakenBack`.** It is what people do every day with an agent in the same document. The second needs a program that neither loads the changed file again nor asks before it overwrites it. The text that was taken back stays in the history, and the mark shows it.

| Alternative | Why it loses |
|---|---|
| Keep the app's text, with a mark | A paragraph deleted in the editor comes back each time |
| Ask | The same, with a candidate for each deletion |

**After [a restore](3-publish.md#after-a-restore-or-a-copy) that was noticed** the point does not hold: such a text is nobody's edit then.

## Which diff

**Lines first, then characters.** The search is that of diff v1 (`2-p5.md`, 6b), written once over any sequence of items:

1. If the texts differ in CR and LF only, compare them gap by gap: between two other characters, the smallest change from one run of breaks to the other. This has no bound.
2. Trim the common start and end.
3. Search over lines. A line owns the whole run of breaks after it. Two lines are equal here if they differ only in spaces, tabs or that run.
4. For each pair of such lines, and for each block without a partner, run diff v1 over the characters.
5. If the runs that a block keeps are shorter than 4 characters on average, replace the block whole. Changes of breaks alone do not count for this.
6. Where a bound is reached, replace what is left of that block whole.

- **Why not diff v1 alone.** It gives up when a long file changes all its line breaks or is indented anew, and then every character loses its identity.
- **Why not git's histogram.** It gave the same results with a second algorithm.
- **The bounds** are a distance of 10⁴ and the work of the save. They are the host's own and not in any format: the ops are what is stored. So the diff can improve later without a new version of anything.
- **Its memory.** One entry of 16 bytes for each line. A text with more than 2²⁰ lines is compared by characters only; point 1 holds for it too.

**Line breaks and bytes (ADR 0022).** There is no normalization in either direction: the text is the file's bytes. A change of line breaks alone comes out as the smallest set of CR and LF inserted and deleted, for a file of any length. `a\r\nb` to `a\rb` deletes the LF, and the CR keeps its identity. A byte order mark is the character U+FEFF.

### What counts as ambiguous

ADR 0022 says: "If alignment is ambiguous (for example, duplicate lines), the change becomes a candidate branch." Read by the letter, adding an item to a list of equal items would be a question each time.

**Proposed, for the owner (Q5): an ambiguity counts only where a concurrent change makes it matter.** If nobody else changed the place, each alignment gives the same text, and the leftmost is taken. If `MAIN` changed the range over which a change can slide, the alignments give different texts. That is S2's `AmbiguousSlide`, and it is asked, on whatever version the edit is made. The ADR's sentence needs that addition.

## What is written

An intake is no request: nobody waits for an answer, and the record makes sure that it happens once. One transaction holds the ops, the record or row with the new version, the list, the mark and the candidate. So a save that has been taken in is never taken in again.

- **The ops** are those that `doc.edit` builds for a whole text (S2 §2.2): `parents` are the heads of the chosen version. An overlap with `MAIN` is entered all the same, as `--merge` does, and gets a mark. The writer is not there to be asked to do it again.
- **The new version,** unless it was asked, is the chosen one with the new ops. Its text is `E`, so the record matches the file. If `MAIN` has more, that is pending, and is published.
- **One save is one intent,** so one undo takes it back.
- **Before the transaction** the host makes the file and its directory durable. See [3-publish.md](3-publish.md#why-nothing-is-lost-or-entered-twice).
- **It is one transaction at any size,** as a request is in Phase 2 (S1 §5). A save that changes 26,000 line breaks holds the engine for as long as a request with as many ops. M7 measures it. Taking such a save in by parts was left out: between two parts the record would name a version that the file never held.
- **It gets a commit number, a `delivery` row and events** like every transaction that admits ops, so clients see it as any other edit.
- **The document may be in the trash** when an old file of it is read. The text is then entered there, as history. S2 refuses that to a request (`TargetTrashed`); this is an exception for the folder.

**`BaseNotRepresentable`** (B5, G9): a version with more than about 32,000 heads cannot be the base of an op, and no later op makes it one. The host does not take a smaller base by itself. It keeps the bytes in `folder_kept` and pauses the document with that code. The ways out are those for [bytes that are no text](3-publish.md#bytes-that-are-not-a-text): `restore` writes the document's text again, `kept export` gives out what was saved, and the user puts in what is wanted.

**Who wrote it.** The author is an actor of kind external editor, one for each device, labelled "files on" and the device's name. The device's key signs. See [3-host.md](3-host.md#who-signs) for its grant.

## Asked: a candidate

**The text goes to a branch of its own,** and `MAIN` does not change:

1. In the same transaction as above, the ops go to a new branch. Op v1 has this: a proposal branch exists through its ops. **The parent is always `N`,** whatever the reason: it is the one version that the host knows to have been in this file last. If `E` is nearest to the text of another candidate of this file, it goes on from there, on the same branch.
2. A row in `folder_candidates` holds the branch ID, the document, the reason and the time. The host's branch aliases are not used: an alias is a name that a request may move or delete.
3. The record keeps its version and notes that the file has another text, the saved one. So `P` is due, also after a restart, and is published again with `MAIN`. The version on the branch joins the list.

- **Seeing it:** `deve folder candidates` lists document, branch, time and reason, and shows the diff against `N` and against `MAIN`. The branch goes to other devices with the ledger; the row does not, so the reason is known on this device only.
- **The reasons:** `NoSingleBase`, `Conflict`, `AmbiguousSlide`, `StandsTwice`, `OldVersionUnknown`, `CutShort`, `TooMuchWork`.
- **The same text saved once more** is on the list, so it makes no second candidate.
- **Taking it:** Phase 4 brings review and adoption. Until then the user copies what is wanted, or says "this is the text" with `deve doc edit` at the current version, which asks nothing.

## Marks

A mark tells the user that a save outside met an edit by someone else. It does not stop anything.

| Reason | When |
|---|---|
| `Kept` | The saved text lacked something of the app's, and it stayed |
| `TakenBack` | The save took back a piece that the app brought, or brought back one that the app deleted |
| `SavedOver` | The same with a piece that an earlier save brought or deleted |
| `Overlap` | The edit overlaps with one that was not in the file yet |

- **A mark is a note on this device:** the save's ops, the reason and the range. `deve folder marks` lists them and shows the text in question, and clears one. The newest 1,000 of a document stay.
- **`SavedOver` is apart.** Whoever rewrites a passage in an editor makes one, and only two programs on one file make it worth a look. `deve folder marks --saved-over` lists the newest 100 of a document; they are not in the count of `repo.status`.
- **Why not in the ledger.** Op v1 has no kind for it. A mark says nothing that the ops do not say: an op by an external editor and an edit that is concurrent with it are there for every device to see, and Phase 4's review can show the same from them. **Proposed, for the owner (Q10).** The alternative is a new kind of op in a later rules version, which would sync that somebody has read a mark.

## The text and the script

`bases.py` carries out points 1 to 4 and the four checks on characters, and leaves out one part at a time. It differs from this text in four places:

| Here | There |
|---|---|
| Point 1: any text that the notebook has | The text of `MAIN` only. The rest is in the model of a publish |
| Used-up work makes it asked | Only if an older version than `N` came out |
| Of the versions that left the list the record keeps the oldest, so nobody knows who brought what came after it | It has them all, and asks only if the app's is taken back |
| Candidates | "Asked" is the end |

When a text is taken is in no model.
