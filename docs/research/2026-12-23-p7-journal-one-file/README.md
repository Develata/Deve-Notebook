# The journal as one file

The second check behind D101 (2026-12-23). The [two-file study](../2026-12-23-p7-journal-two-files/) held in the end, but it took six more rules, a second kind of file in `journal/` and four corrections. The orchestrating session then proposed to drop the outcome file: it is a second copy of something the host is the authority for. The draft contract is [S2 §1.8](../../work/2-s2.md). **It has had no review.**

## Result

**One file holds, with one change to the proposal: the lock needs two modes.** With a single, exclusive mode a re-run repeats its effect after nothing more than one kill:

1. Agent A's edit is sent, commits, and A's process is killed before the reply.
2. Agent B writes to another document. Its recovery locks A's entry and asks the host.
3. A runs its edit again. The entry is locked, so it counts as in flight, and A's command goes on as a new request. The edit is there twice.

If A stopped at every locked entry of the same action instead, two agents editing one document at once would stop each other. So the lock has to say who holds it: an entry's own action takes it exclusively, every other command shared. That is one sentence more, and it brings the creation order back for nothing.

**The reason it is simpler:** the unlink comes last, and every step before it can be repeated. A kill leaves the entry, or nothing to do.

| | Signed (D100) | Two files | One file |
|---|---|---|---|
| Kinds of file for a request | entry, note, rejected record, conflict record, suffixes | entry, outcome; in `rejected/` both | entry; in `rejected/` one record |
| Locks | recovery, journal, entry | entry, two modes | entry, two modes |
| Rows of crash windows | 10 | 11 | 3 |
| Length of S2 §1.8 | 3,452 words | 3,711 | 2,555 |

In both new designs a temporary file is locked too, by the process that writes it.

## The six rules of the two-file study

| Rule | The case behind it | With one file |
|---|---|---|
| The lock has two modes | Two recoveries reorder two orphans | **Still needed,** and for more: the repeated effect above |
| `abandon` asks under the shared lock | A recovery passes the entry meanwhile, and `abandon` then finds `unknown` and leaves it | Dropped. The entry counts as in flight while its own action is at work, and may be passed. |
| A result is given under the exclusive lock, after a second question | A restore between the receipt and the lock | Gone: the lock is exclusive from the first look, so nobody else can send in between |
| `abandon` asks twice before it removes a `waiting` entry | Another process sends it in between | Gone, for the same reason |
| A settled result is confirmed first | The stored outcome is from before a restore | Gone: nothing is stored |
| Two files durable in `rejected/`, in order | A record without its other half | Gone: one file, one `rename`. The part about temporary files stays. |

## The cases asked for

| Case | With one file |
|---|---|
| Kill between any two steps | The entry is there, or the matter is ended |
| Power loss | An entry is fsynced, and its directory, before anything is sent. An unlink that is lost gives the result once more. A new request's own fsync makes older unlinks durable before it is sent. |
| A restore at each step | The host is asked in the new history each time. A result given just before the restore stays given, as in every design. |
| A damaged entry | Never sent, reported. Only `abandon` removes it, as D51 has it. A re-run cannot recognize its own action in it, so the effect can repeat: the same as signed for an entry without a note. |
| A damaged rejected record | Replaced by the same bytes, in one step. The step that the two-file study left open is closed. |
| Names in `rejected/` | Key, request ID and the record's own checksum. Two digests under one ID, a conflict, and two judgments across a restore all differ in content, so in name. |
| D51: `waiting`, never sendable, `RequestConflict` | As signed, each under the exclusive lock from the first look |
| `--batch` | Unchanged. The run asks by the recorded request IDs, so it does not depend on what is left in `journal/`. |
| Drafts | Made from the rejected record, by the entry's own action. Unchanged otherwise. |
| `request list` | Shows entries as signed. The outcome needs `--status`, so a host. |
| Two agents on one journal | Neither consumes the other's result, but for the limit below |
| A paged detail | Streamed into the record while the lock is held. Nobody else fetches pages. |

## What becomes smaller

**For the owner to decide:**

1. **An entry whose result waits costs one status call, and one line, at each write** to its instance, until its own action or `abandon`. An answer is at most 256 KiB.
2. **Another command stops only if it sent the old request itself and that committed just now.** Signed, any old receipt stops it once. With one file "once" cannot be remembered, so an entry settled earlier gives a line and no stop. What could go wrong is small: `doc edit` always names its base, and the other commands resolve theirs after the recovery.
3. **An unread result is gone if the host can no longer be asked:** the device key was changed, or the store was moved or lost. `abandon` then removes the entry without a result. Signed, the first command that saw it printed it, and kept the record of a rejection. With two files it was kept whole.
4. **`request list` without a host** shows no outcome.

**Not smaller, though the proposal expected it: the creation order.** With the shared mode two recoveries keep it. An entry is passed only while it is in flight, gave no answer, cannot be sent or is `waiting`. The order matters after a restore: two edits that were both committed, the second based on the first, are both sent again. A command never waits for its base (S2 §1.5), so out of order the second is rejected. *Not verified:* whether in order it commits, which needs the host to build the first one's ops with the same IDs.

**Better than both:** after a restore, any write brings back every request whose result was not given yet, in order.

**The same in all three designs,** and worth knowing: another agent's write to the same target by the same method counts as the re-run. It is given the first agent's result, and the first agent's own re-run then finds nothing and repeats the effect.

## The models

- **[`onefile.py`](onefile.py),** by the orchestrating session: one request, one exclusive lock, a power loss, a restore. Up to 86,114 states. A re-run that meets a held lock ends there without a check, so the case above does not show.
- **[`onefile_model.py`](onefile_model.py),** by the P7 session. Run it with `python3 onefile_model.py`; it takes about a second and exits with 0.

| Model | Processes and budget | States | Broken |
|---|---|---|---|
| 1, one request | 10 runs of up to four processes; up to 2 restores, 2 power losses, 1 damaged file; two runs with a conflict | 4,221 to 43,177 | none; from every state at rest, undisturbed commands empty the journal |
| 2, two orphans | three processes at most | 16,298 at most | none out of order, but for an entry passed by the rules |
| Wrong on purpose | 9 variants, `one-mode` in both models | | each is caught |

**Where the checks are switched off.** The first study's misses were checks that did not look, not steps that were missing, so here is every exemption:

- once the entry was damaged: `repeat`, `lost`, `material`;
- after `abandon` of a `waiting` or damaged entry: `repeat`, `late`, `lost`, since abandoning withdraws nothing;
- two processes of the entry's own action at once: `repeat`. It is the limit that §1.8 names. Counted as a fault, it shows at once;
- `wrong`, once the store was restored after the answer.

**What the models assume** is what the two-file study lists: a restore stops the host; an fsynced file is whole; the host judges a request once; `flock` behaves as its manual says.

**What they do not cover:** the integrity checks and the inode check, on which tests with real files are due; temporary files, whose rule is unchanged and has its model in the first study; `--batch`; pages; `seq`.

## Recommendation

One file, with the two lock modes. It needs a review before any code: both rounds on the two-file text found blockers that its model had not shown.
