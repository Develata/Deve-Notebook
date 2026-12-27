# Phase 3 spec: how a file saved outside becomes an edit

- **Status:** written on 2026-12-24, revised on 2026-12-25 after three reviews. The owner approved its questions (D125), and on 2026-12-27 two amendments (D151): [several writers in one publish](#several-writers-in-one-publish) and [the work of one save](#the-work-of-one-save). The plan is [3.md](3.md). Nothing of it is built.
- **Evidence:** the comparison of diffs and the rule for the version ([README](../research/2026-12-24-projection-diff/README.md), also on where the script differs from this text; when a text is taken is in no model); the model of a publish ([README](../research/2026-12-24-projection-publish/README.md)); the editors in the trials ([RESULTS](../../experiments/projection-trials/RESULTS.md)).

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

- **Why the block.** A program that is killed or meets a full disk stops at the end of a block (inferred; no editor was killed in the trials).
- **A cut inside a character** makes bytes that are no text. ADR 0022 pauses the document then, and it goes on with the next whole save ([3-publish.md](3-publish.md#bytes-that-are-not-a-text)).
- **A user who empties a file on purpose** finds the old text there again after a minute. To empty the document, delete the text in the app, use `deve doc edit`, or delete the file. Taken as an edit at once, an editor that dies during a save would empty the document on every device.

## Which version it is an edit of

A program may have loaded an older version than `N` and then save over it. In the [macOS trial](../../experiments/projection-trials/RESULTS.md#vs-code-with-an-old-buffer-on-macos), VS Code 1.149.0's `TextDocument.save()` overwrote a newer file of the same size even after an exchange. With the original mtime, [Vim 9.1.1752](../../experiments/projection-trials/RESULTS.md#vim-with-an-old-buffer-on-macos) wrote an old buffer over an exchanged file of a different size without prompting. With another mtime it asked, and a publish [gives one, as a rule](3-publish.md#a-publish). A script can do the same (gate A1). The old buffer lacks what came since. Taking the save as an edit of `N` would count what the writer never saw as a deletion.

### What can be known about a writer

1. **What it can have read from the file is what lay in the file.** So its version is one that the file has held. An edit that is confirmed in the app and not in the file yet was never there, and `MAIN` is not a possible version while it is ahead. A text can reach a program by another way, from `deve doc text` or the clipboard; the check for text that would stand twice is for that.
2. **The bytes name neither the program nor its version.** A text that one program saved and another one overwrites with an old buffer looks like one editor that rewrites its own save.
3. **Time says nothing.** Another program may keep its old buffer for a day.
4. **A long text that came later and is there** says that the writer had it.

**The record keeps the list of the versions that the file has held,** each with who brought it: the host's publish, or a save. One leaves only when there are more than 256, the oldest first. The record then keeps the oldest version that it has dropped, so that it knows of the gap. **No version is on the list that was not in the file,** also not after a crash ([3-publish.md](3-publish.md#after-a-crash-or-a-failed-call)): such a one could come out as the nearest, and the save would take back an edit that its writer never saw. The other way round one can be missing, [after a loss of power](3-publish.md#after-a-crash-or-a-failed-call): then a save is asked more often than it has to be. For an old file its row has the list of its time.

A **piece** is a run of text that came to the file, or went from it, between two versions of the list. **What came is cut further** ([why](#several-writers-in-one-publish)), since one publish can bring text of several writers: an insertion (one op) of 24 bytes or more is a piece of its own, and shorter ones that stand side by side are one piece together.

- `E` **shows** a piece that came if the diff against `N` keeps the whole of it or 24 bytes in a row. A run ends at a character of the piece that the save deletes, and where the save inserts something between two that it keeps. What the app had put between them before does not end it.
- `E` **takes back** a piece that came if it does not show it. It takes back one that went if it has the whole of it once more than `N`, or 24 bytes of it that `N` has not. Places that overlap count each.

### The rule

1. **`E` is a text that the notebook has already:** that of `MAIN`, of `N`, of a version that came to the file after `N`, of a [candidate](#asked-a-candidate), or of a save that was entered from another file. No op. The record moves to that version. A candidate's text is there already, and the file is published again.
2. **`E` takes back nothing:** it is an edit of `N`. No other version is read.
3. **`E` is exactly the text of an older version on the list:** a return to it, as by an undo or `git checkout`. An edit of `N` ([below](#a-save-that-is-exactly-an-older-text)).
4. **Otherwise the nearest possible version.** In this order:
   - A version is **not possible** if the edit from it to `E` inserts 24 bytes in a row of a piece that came to the file after it.
   - The distance is the number of characters that the [diff](#which-diff) deletes and inserts.
   - If only saves from outside lie between a version and `N`, it counts as `N`: the last save stands.
   - If two versions are equally near then, and have different texts: **asked**.
   - `N` came out: an edit of `N`. An older version came out, so the host has published something since: the edit may touch nothing that `MAIN` changed since it. Then it is an edit of that version, and what came since stays. If it touches such a place: **asked**.

**Four checks on whatever version came out,** returns and edits of `N` included. Each makes it **asked**:

| Check | Why |
|---|---|
| A change could lie elsewhere at the same cost, and `MAIN` has changed that range | The places give different texts ([ambiguous](#what-counts-as-ambiguous)) |
| The edit inserts, at a place that `MAIN` changed since that version, a text that `MAIN` has gained there | It would stand twice |
| The list was cut, `E` shows none of the pieces that are on it, and `E` takes back something that came or went between the dropped version and the list | The writer may have a version that the host no longer knows |
| The [work for the older versions](#the-work-of-one-save) is used up | The result would be a guess |

- **"Touches"** is S2's rule for a stale agent (Q9, §2.2), with the same code. What is deleted has to be there still, and side by side; the gap of an insertion has to be a gap still.
- **Every save that takes something back gets a mark,** whichever version was chosen. **What counts is the document after the save,** not only what `E` shows: the app may have deleted meanwhile what `E` still has. So a piece that came is taken back too if neither all that `MAIN` had of it nor 24 bytes in a row are left there, and one that went, if 24 bytes of it are there anew. "In a row" is meant for a piece that came as [above](#what-can-be-known-about-a-writer), and for one that went in the document after the save: two insertions with an edit of the app's between them are no run.
- **No piece that came goes from `MAIN` without a mark:** so in all 88,992 small histories and in 12,000 random ones, where each version came by one edit, and in all 110,136 small ones with a save and the app in one publish, of which 3,774 failed before. In 0.1 % of the random ones a deletion came back in part, by too little to show. **In larger histories a piece of short insertions can hide one that goes** ([below](#several-writers-in-one-publish)).
- **What was in the file before the list begins** is no piece. If it goes, the history has it and there is no mark.

#### Several writers in one publish

*Decided on 2026-12-27 (D151). D125 had signed the mark with all that came side by side as one piece.*

A save that landed in an old file has no version on the document's list. It is entered, and published together with what the app wrote meanwhile. The program that made it goes on with its own buffer and saves again: its own text is there, and the app's beside it is not. If all that came side by side were one piece, the program's own text would show it, and the app's would go without a mark. Two random walks over the code of M3 found that. So what came is cut at the borders between ops, which the record of each character has already: nothing more is stored.

[Computed](../research/2026-12-24-projection-diff/README.md#several-writers-in-one-publish), on histories made for this case:

| | One piece | Cut |
|---|---|---|
| The app wrote passages: text gone without a mark | 44.5 % of 400, up to 597 bytes in a row | 0.2 %, 20 bytes |
| The app's text was typed, a few characters for each op | 40.8 %, up to 314 bytes | 0.2 %, 2 bytes |
| The program had made two such saves of 2 to 8 characters each, side by side | 10.5 %, up to 234 bytes | **4.2 %, up to 234 bytes** |
| Marks for 100 saves that came out right, where the writer cuts 30 % or more of what came | 118 | 155 |
| Asked, the same writer | 30.2 % | 31.0 % |

- **What is left** is the third row. A border between ops is not one between writers: the host does not store which op came from a save. Where short insertions of a program and of the app stand side by side, they are one piece. If 24 bytes in a row of the program's own stay, what was typed in the app beside them can go without a mark. That takes two or more short saves into old files before one publish, or one save that the app has typed into. How much can go so has no bound. It is in the history, and the owner has accepted that.
- **Not taken:** a mark also when 24 bytes in a row of such a piece go, which doubles the marks for whoever corrects in an editor what was typed in the app; and each insertion alone, however short, which gives them four times as many, and asks about 12 % of their saves in place of 7 %.
- **What went is not cut.** A deletion that comes back has a mark from 24 bytes in a row on, whoever made it.
- **Pieces of one version that stand side by side and have one reason get one mark.**

#### The work of one save

*Decided on 2026-12-27 (D151). D125 had signed one budget of 10⁷ steps for each save, which counted the older texts that are read as well, and asked when it was used up. With it a list of 72 versions of 100,000 characters was asked for its length alone, and so was every section of 5,000 characters that was written anew outside.*

- **The comparison with `N`** may take 10⁷ steps of the search. Beyond that the diff [replaces the rest of a block whole](#which-diff), and nothing is asked: what is entered is still the saved text. If only CR and LF differ, it has bounds of its own.
- **All older versions together** may take another 10⁷. Beyond that: asked.
- **An older version is not compared if it cannot be the nearest:** its length differs from that of `E` by more characters than the nearest distance so far. And none is if only saves have come to the list, since then each counts as `N`.
- **Reading does not count.** A file has at most 16 MiB and the list 256 versions, which are read one at a time on the folder's thread. Pieces are looked for once, all together, and only near the places that the save changed: elsewhere `E` has what `N` has.

[Computed](../research/2026-12-24-projection-diff/README.md#the-work): a passage of 5,000 English characters or 3,000 Chinese ones that is written anew uses up the first. With 256 versions of typing in the app on the list, a save that writes 300 characters anew around the last of them takes up to an eighth of the second. One that writes 1,500 anew there uses it up and is asked. A larger bound was tried for 800 characters: 7 of 12 saves used up the 10⁷ steps, and all 7 are asked without a bound too, since they touch what the app wrote.

**What the rule gets wrong.** Different writers save the same bytes, so no rule can be right for all. These are heuristics too:

| Rule | When it is wrong |
|---|---|
| The nearest version | A writer who has seen a passage of the app's, deletes it whole and changes something else in the same save, looks like one who never saw it. The passage stays, with the mark `Kept`. The writer deletes it once more, alone, and point 3 does it |
| The last save stands | A second program with an old buffer takes back what the first one saved. The mark `SavedOver` names it, and the text is in the history |
| 24 bytes | A shorter passage that somebody types anew rules out no version, and a longer one that is pasted from elsewhere may rule out the right one. Either way there is a mark |
| The nearest version, with words that came twice | The app replaced `b` by `XY`. A program that still has `b` types `XY` after it. That looks like an edit of the new text which puts `b` back, and `b` is there again, with the mark `TakenBack` |

**What was not taken.** The shares are of 1,500 random histories for each kind of writer; the kinds are not equally common.

- **Always an edit of `N`** undid an edit of the app in nearly every history in which the writer had an older version.
- **Always the nearest, and nothing else,** keeps 80 % of what a writer deletes whole on purpose, also in its own last save.
- **Without "the last save stands"** two programs on one file come out right in 94 %. But when one editor deletes what it saved last itself, a third is kept and a quarter asked, and people do that every day.
- **Ask whenever something is taken back:** then every deletion of a passage that an agent wrote is a question.

### A save that is exactly an older text

Point 3 has two readings, and the bytes are the same:

- Somebody deletes exactly the paragraph that an agent has just written, undoes, or checks out an older version.
- A program saves an old buffer unchanged, or saves its text, and saves the same text once more after the host has published.

**The first reading holds, with the mark `TakenBack`.** It is what people do every day with an agent in the same document. The second needs a program that neither loads the changed file again nor asks before it overwrites it. A script is one. So can an editor be: in the trials VS Code's `save()` wrote a changed buffer over a newer file [of the same length](../../experiments/projection-trials/RESULTS.md#vs-code-with-an-old-buffer-on-macos), and Vim's `:write` over one [with the same mtime](../../experiments/projection-trials/RESULTS.md#vim-with-an-old-buffer-on-macos). Buffers without changes were not tried. No rule here relies on an editor that asks. The text that was taken back stays in the history, and the mark shows it.

The alternatives, to keep the app's text or to ask, bring a paragraph back each time that somebody deletes it in the editor.

## Which diff

**Lines first, then characters.** The search is that of diff v1 (`2-p5.md`, 6b), written once over any sequence of items:

1. If the texts differ in CR and LF only, find the smallest change in each gap between other characters, including the gaps at the two ends. If one run is a subsequence of the other or they have no character in common, this needs no search. Otherwise search up to a distance of 10⁴ for the gap, whatever its work, and beyond that replace the run whole.
2. Trim the common start and end.
3. Search over lines. A line owns the whole run of breaks after it. Two lines are equal here if they differ only in spaces, tabs or that run.
4. For each pair of such lines, and for each block without a partner, run diff v1 over the characters.
5. If the runs that a block keeps are shorter than 4 characters on average, replace the block whole. Changes of breaks alone do not count for this.
6. Where a bound is reached, replace what is left of that block whole.

- **Diff v1 alone** gives up when a long file changes all its line breaks or is indented anew, and then every character loses its identity. Git's histogram gave the same results as this, with a second algorithm.
- **The bounds** are a distance of 10⁴ and [the work](#the-work-of-one-save). Only the comparison with `N` in point 1 is not bound by the work: 3,000 CR and then 3,000 LF, turned around, take 1.8·10⁷ steps, and would be replaced whole although they are far below 10⁴. Older versions are compared within the work, since there the distance only decides which is nearest.
  - One gap visits about 5·10⁷ points at most and needs a bit for each, 6 MB. The steps along equal breaks are at most 2·10⁴ times the length of the text, compared 8 at a time, or about 4·10¹⁰ comparisons at worst for 16 MiB of nothing but breaks.
  - **One count per save** ([D132](3.md#decided)). In point 1 against `N`, add the number of CR and LF characters inserted and deleted in each searched gap. A gap that needs no search adds zero. A search that gives up and replaces a run adds 10,000. Exactly 100,000 passes this check. Above 100,000, stop the entire save with [`TooManyChanges`](#a-text-that-cannot-be-entered). The separate limit on ops still applies.
- **None of these numbers is in a format.** They are the host's own: the ops are what is stored. So the diff can improve later without a new version of anything.
- **Its memory.** One entry of 16 bytes for each line. A text with more than 2²⁰ lines is compared by characters only; point 1 holds for it too.

**Line breaks and bytes (ADR 0022).** There is no normalization in either direction. For an accepted save changing only line breaks, every other character stays. The host inserts and deletes the smallest set of CR and LF characters except where a search exceeds the per-gap limit above. `a\r\nb` to `a\rb` deletes the LF, and the CR keeps its identity. A byte order mark is the character U+FEFF.

### What counts as ambiguous

**An ambiguity counts only where a concurrent change makes it matter** (ADR 0022 §2). If nobody else changed the place, each alignment gives the same text, and the leftmost is taken. If `MAIN` changed the range over which a change can slide, the alignments give different texts. That is S2's `AmbiguousSlide`, and it is asked, on whatever version the edit is made. If every ambiguity counted, adding an item to a list of equal items would be a question each time.

## What is written

An intake is no request: nobody waits for an answer, and the record makes sure that it happens once. One transaction holds the ops, the record or row with the new version, the list, the mark and the candidate. So a save that has been taken in is never taken in again.

- **The ops** are those that `doc.edit` builds for a whole text (S2 §2.2): `parents` are the heads of the chosen version. An overlap with `MAIN` is entered all the same, as `--merge` does, and gets a mark. The writer is not there to be asked to do it again.
- **The new version,** unless it was asked, is the chosen one with the new ops. Its text is `E`, so the record matches the file. If `MAIN` has more, that is pending, and is published.
- **One save is one intent,** so one undo takes it back.
- **Before the transaction** the host makes the file and its directory durable ([why](3-publish.md#why-nothing-is-lost-or-entered-twice)).
- **It is one transaction,** as a request is in Phase 2 (S1 §5), and the engine does nothing else meanwhile. Taking a save in by parts was left out: between two parts the record would name a version that the file never held. So [its size is bounded](#a-text-that-cannot-be-entered).
- **It gets a commit number, a `delivery` row and events** like every transaction that admits ops, so clients see it as any other edit.
- **The document may be in the trash** when an old file of it is read, or unplaced, since its creation was undone. The text goes into its history all the same, and the document stays where it is. S2 §2.3 refuses that to a request, and excepts the folder (D129).

### A text that cannot be entered

Three kinds. The host keeps the bytes in `folder_kept`, pauses the document with the code, and does nothing by itself:

| Code | When | The way out |
|---|---|---|
| `TooManyChanges` | The edit needs more than **100,000 ops**, or the [search count in point 1](#which-diff) exceeds **100,000**. In either case the file stays as saved and no part of the edit enters the ledger. A short insertion is an op of its own, so a file with 1.3 million lines that gets CRLF would need 1.3 million ops, more than 800 MB | `deve folder restore DOC` writes the document's text again, and `kept export` gives out what was saved. The user makes the change in steps |
| `BaseNotRepresentable` (B5, G9) | The version has more than about 32,000 heads and cannot be the base of an op. The host does not take a smaller base by itself | The same two commands give the bytes back. **No edit of the current version can be entered, from the app neither.** One on a narrower version can, with an explicit base (S2 §2.1). If that names some of the heads, its op joins them into one, and the document can be narrow enough again (inferred from S2 §2.1, not tried). No command does this by itself; until one does, the text can go on as a new document, under another name |
| `CapacityExceeded` (S2 §1.5, row 8) | An op of the edit holds, since the document's history has reached what the engine can number (B5, stage 12): its inserted characters, its events and their parents each stay below 2³² − 1. Nothing of the transaction is written | The same. Here too the text goes on as a new document |

- **What counts are the ops as they are built** (S2 §2.2). A deletion is one. An insertion is one for each body that it fills, which is 1,048,331 bytes of text if the op has one parent and no other dependency. A replacement is both. So `LF` to `CRLF` takes one op for each break, since each gets a `CR` of its own. `LF` to `CR` takes two for each run of breaks whose `CR` fit into one body: 10,002 for 5,001 lines, but two for 10,001 `LF` in a row. A run of 1,048,332 takes three, and with 49,999 single ones beside it the save has 100,001 ops and is over the limit, without any search (counted with `diffs.py` and the size of a body).
- **100,000 ops is the host's own limit** for one transaction of a folder and sits in no format. A small insertion has a frame of about 310 bytes (S2 §2.2, S1 §3), and its indexes took 330 in P2d's stream (`2-p2d.md`, D44: 156.4 × 2.097). That makes 64 MB. Before it writes, the host [counts](3-publish.md#the-disk-it-costs) the frames, which it has, and 1,024 bytes for each op: about 31 and 102 MB, on top of the 256 that stay free. M7 measures it, and how long the engine is held. What P6 has measured [does not say it](3.md#what-a-large-save-costs-is-not-known-yet). For names see [What a scan finds](3-names.md#what-a-scan-finds). **A request has a limit of its own,** 10,000 ops for one `doc.edit` (D137).

**Who wrote it (D121).** The author is an actor of kind external editor, one for each device. Its label is the device's label and nothing more. The actor's kind already says that the text came from a file, and a client says so in the language of its user. A label is signed, so an English "files on" in it would stay for good. The device's key signs. See [3-host.md](3-host.md#who-signs) for its grant.

## Asked: a candidate

**The text goes to a branch of its own,** and `MAIN` does not change:

1. In the same transaction as above, the ops go to a new branch. Op v1 has this: a proposal branch exists through its ops. The host draws its ID, 16 random bytes. **The parent is always `N`,** whatever the reason: it is the one version that the host knows to have been in this file last.
2. A row in `folder_candidates` holds the branch ID, the document, the reason and the time, if the device has a usable clock. **One save that is asked is one branch and one row.** The host's branch aliases are not used: an alias is a name that a request may move or delete.
3. The record keeps its version and notes that the file has another text, the saved one. So `P` is due, also after a restart, and is published again with `MAIN`. The list does not change: it has versions of `MAIN` only.

- **A program that goes on with the text that was asked** and does not read the file again makes a further candidate with each save that differs. Each has the whole text.
- **Seeing it:** `deve folder candidates` lists document, branch, time and reason, and shows the diff against `N` and against `MAIN`. The branch goes to other devices with the ledger; the row does not, so the reason is known on this device only.
- **The reasons:** `NoSingleBase`, `Conflict`, `AmbiguousSlide`, `StandsTwice`, `OldVersionUnknown`, `CutShort`, `TooMuchWork`, and `Restored` for what a file, or an old file, had when the user [said that the notebook is right](3-publish.md#after-a-restore-or-a-copy).
- **The same text saved once more** makes no second candidate, by point 1 of the rule.
- **Taking it:** Phase 4 brings review and adoption. Until then the user copies what is wanted, or says "this is the text" with `deve doc edit` at the current version, which asks nothing.

## Marks

A mark tells the user that a save outside met an edit by someone else, or that the host could not be sure whose file it was. It does not stop anything.

| Reason | When |
|---|---|
| `Kept` | The saved text lacked something that had come since the version it is an edit of, by the app or by a save, and it stayed. Or it still had what went since, and that stays away |
| `TakenBack` | The save [took back](#the-rule) a piece that the app brought, or brought back one that the app deleted |
| `SavedOver` | The save took back a piece that an earlier save brought, or brought back one that it deleted |
| `Overlap` | The edit overlaps with one that was not in the file yet |
| `OtherFile` | The host was stopped while it renamed the document's file, and then found a file for it only [by the path](3-names.md#what-a-scan-finds). It may be another one |

- **A mark is a note on this device:** the save's ops, the reason and the range. `deve folder marks` lists them and shows the text in question, and clears one. The newest 1,000 of a document stay.
- **`SavedOver` is apart.** Whoever rewrites a passage in an editor makes one, and only two programs on one file make it worth a look. `deve folder marks --saved-over` lists the newest 100 of a document; they are not in the count of `repo.status`.
- **Why not in the ledger.** Op v1 has no kind for it, and a mark says nothing that the ops do not say: Phase 4's review can show the same from them on every device. A new kind of op would only sync that somebody has read a mark.
