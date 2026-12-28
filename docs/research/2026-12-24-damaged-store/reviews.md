# Reviews

> Historical record. For current scope and status see [work/2-damaged-store.md](../../work/2-damaged-store.md).

## The first version

The first version (`cf02f6092`) checked each page against its parent, by a patch of redb. Codex reviewed it twice on 2026-12-24, `gpt-6.3-astra` at max, read-only, with neutral briefs: once the proofs and the patch, once our own code, the experiment and what was given up. It read source; it ran nothing. Both ended with blockers. The author checked those named here in the source, and tried the first one.

### The proofs and the patch

| Finding | What came of it |
|---|---|
| **A page that a transaction wrote and reads again is not checked,** and the commit then computes a valid checksum over whatever came back. | True: the experiment has it now, and the patch wrote wrong data for good in 22 of 276 cases. It is why the mechanism changed. |
| **redb's own walks read without a check:** freeing the old allocator table at each commit, rebuilding the allocator after a check, compaction, multimap tables, statistics. | True. The disk is below all of them. |
| **The theorem is false as stated:** its second hypothesis allowed any commit, its conclusion spoke of one answer. And the induction assumed that every read is a checked one. | The new theorem is relative to the content `C_k` with which the store was opened, the same calls and the same schedule. Its first lemma needs no assumption about the program. |
| **A reader in another process can be given a slot whose own checksum failed.** | True of redb 5.0.0, for its modes with several processes. The store uses the exclusive one, so it does not reach us. |
| **Errors do not stop redb:** after a failed check a caller can go on and commit. | True of the patch, whose error is not one of the disk. An error of the backend is final for the handle (`CheckedBackend`). |
| **"Passes every check in the file" is too strong.** | Proposition 3 names what the checker must accept. |
| **`999` stands for "no checksum yet", a checksum of 0 is compared,** and a page's type is read before it is checked. | All in the patch, which is not proposed any more. |
| **A lost write leaves at the new address anything that was there,** not the older version of the same leaf. | True. The sentence is gone. |
| **Why the two kinds of last commit differ after a kill:** redb closes with a commit of its own, and reuses pages after a commit. | Right in its direction. The experiment then showed that it hangs on the page cache, which the first version had turned off. |

### Our code and the experiment

| Finding | What came of it |
|---|---|
| **The judge took the worst outcome,** so an error could hide a wrong answer, and "older" was judged question by question. | A new judge, and all runs again. No result of the first version turned out wrong by it. |
| **The switches of the modes were not published,** so a reader could not tell whether the check was on. | `wiring.patch`, and each run prints what is on. |
| **A failed check came out as an I/O error of redb,** which does not stop the store. | In "If accepted": `StoreCorrupt` at every place. |
| **`D = F(P)` is not exact.** | A relation `R(P, D)`. |
| **The old implementations also guard sound inputs,** so they cannot simply go. | They stay until an independent reference has replaced that. |
| **An alternative was missing:** a backend with a table in memory. | It is the proposal now. |
| **Places in our code that lose a storage error.** | In "If accepted". |
| **The live view's tip is published after a failed update** (P6's branch). | P6 fixes it with its other findings. |

## The second version

`cb7863e06`, the remembering disk. Codex, with the same settings, was stopped twice by its own safety filter before it could write a report. Its log had stated three findings by then, and they are in the table. A fresh Opus agent then reviewed it read-only: it is of the same model family as the author, so **this is not a cross-model review**. Four blockers. The author repeated the first and the third in the experiment.

| Finding | What came of it |
|---|---|
| **A refused open wrote a table** (both reviewers). redb calls the backend's `close` then too, and the prototype asked only whether the header said "clean". The next open trusted the damaged page: 66 wrong answers of 154 refused opens. | The disk has three states, and only a sound one leaves a table. Lemma 2 is an induction over the sessions and uses it. The test opens a second time after every refusal. |
| **"From the first error on, redb answers with errors only" is false:** a page in redb's cache is still given, and one kind of failed write is not reported. | The disk itself is off after an error. The theorem's last step now treats the calls that were in flight, and H3 says that our store stops. |
| **"Two-phase commits turn all but the lost header into errors" is false:** bit 0 of byte 9 chooses the slot. | True, and measured. The sentence is corrected. |
| **S1 §1 was changed without being named.** | Named. A store that is being made leaves no table, so making one stays as it is. |
| **The length of the file was trusted,** and so were the sizes in the header (Codex). | The disk keeps the length. The sizes are compared at each open. |
| **A whole table that did not match was ignored,** so a closed store could go back to an older commit without a word. | Refused now. |
| **The judge excused a wrong answer after a restart** when a page was damaged with the table (both), and never opened again after a refusal. | Both mended, and all runs that use the disk were repeated. |
| **A failed write of the table failed the close** and kept the lock. | It costs a full check, and nothing else. |
| **The costs were those of another design:** 24 bytes an entry in a hash map, and the close was missing. | The prototype has the flat array now, 16 bytes a block, and the table of costs has the close. |
| **The disk must be above the wrapper that injects the tests' faults,** not below. | Corrected. |

### The answers

`d5cabb3f4`. Codex was stopped by its filter again, after its log had stated two findings: the header that is looked at was not remembered (B3 below), and two of the small tests judged a restart less strictly than the main one. A second fresh Opus agent then reviewed the answers, narrowly and read-only, with a model of its own. Four blockers; none changes the design, and it found no wrong answer from the store.

| Finding | What came of it |
|---|---|
| **B1. The theorem said that a call answered after the first error is not a write.** A write may have been synced just before it. | The step now says so. The conclusion is the same. |
| **B2. "Holds a commit" asked for more than redb's check proves:** its checksum covers the used bytes of a page. | The definition and H2 speak of those bytes. H1 ranges over the history of the store, since the table compares across sessions. |
| **B3. Without a table the prototype looked at the header and did not remember it,** so redb could get another one. | It does now. |
| **B4. The first cause was lost,** against P6: redb drops the error of one kind of write, and the store then met "the disk is off". A full disk was reported as damage. | The disk answers with its first error. A test with a full disk. |
| **A table that cannot be read refused the store for good.** | It counts as none. In the test. |
| **An old table beside a newer sound file:** a backup copied over an older one, a build without the mechanism, a new store in an old folder. | The way out is named and goes into the guide. `init` removes an old table. |
| **The table could be durable before the file's last change,** for a caller that catches a panic and closes later. | One more sync before the table is written. Whether a real file system can lose that change was not tried. |
| **Three statements had no output in the record.** | Two are recorded now, the third is marked. |
| **The small tests' judge** (Codex). | All use the main one now. The results did not change. |
