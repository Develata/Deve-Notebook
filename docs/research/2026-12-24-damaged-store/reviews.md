# Reviews of the first version

The first version (`cf02f6092`) checked each page against its parent, by a patch of redb. Codex reviewed it twice on 2026-12-24, `gpt-6.3-astra` at max, read-only, with neutral briefs: once the proofs and the patch, once our own code, the experiment and what was given up. It read source; it ran nothing. Both ended with blockers. The author checked those named here in the source, and tried the first one.

## The proofs and the patch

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

## Our code and the experiment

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
