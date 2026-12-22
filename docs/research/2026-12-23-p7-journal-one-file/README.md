# The journal as one file

The second check behind D101 (2026-12-23). The [two-file study](../2026-12-23-p7-journal-two-files/) held in the end, but it took six more rules, a second kind of file in `journal/` and four corrections. The orchestrating session then proposed to drop the outcome file: it is a second copy of something the host is the authority for. The draft contract is [S2 §1.8](../../work/2-s2.md). **It has had no review.**

## Result

**One file with one lock holds, with one change to the proposal: a command waits for a held entry of the same action.** The proposal skips every held entry. Then a re-run repeats its effect after nothing more than one kill:

1. Agent A's edit is sent, commits, and A's process is killed before the reply.
2. Agent B writes to another document. Its recovery locks A's entry and asks the host.
3. A runs its edit again. The entry is locked, so it counts as in flight, and A's command goes on as a new request. The edit is there twice.

What the re-run could do instead:

| At a held entry of the same action, the command | Result |
|---|---|
| goes on (the proposal, and the two-file text) | Repeats, as above. So do two re-runs at once if the first is killed, which was right as signed. |
| stops with `RequestInFlight` | Safe, but two agents editing one document at once stop each other |
| tells the two cases apart by a shared and an exclusive mode | Closes the case above, but not the one of two re-runs. This session's first draft; its model had an exemption that hid the rest. |
| **waits for the lock** | Closes both. Afterwards the entry is gone, or it is there and gives its result. |

The cost: writes by one method to one document, from one user's machine, go one after another. The host has a single writer anyway. As signed, every write to the instance waited, on the recovery lock.

**The reason it is simpler:** the unlink comes last, and every step before it can be repeated. A kill leaves the entry, or nothing to do.

| | Signed (D100) | Two files | One file |
|---|---|---|---|
| Kinds of file for a request | entry, note, rejected record, conflict record, suffixes | entry, outcome; in `rejected/` both | entry; in `rejected/` one record |
| Locks | recovery, journal, entry | entry, two modes | entry |
| Rows of crash windows | 10 | 11 | 3 |
| Length of S2 §1.8 | 3,452 words | 3,723 | 2,546 |

In both new designs a temporary file is locked too, by the process that writes it.

## The six rules of the two-file study

| Rule | The case behind it | With one file |
|---|---|---|
| The lock has two modes | Two recoveries reorder two orphans | Dropped, and the case arises: see "What becomes smaller". One wait replaces it. |
| `abandon` asks under the shared lock | A recovery passes the entry meanwhile, and `abandon` then finds `unknown` and leaves it | Dropped, with the order |
| A result is given under the exclusive lock, after a second question | A restore between the receipt and the lock | Gone: the lock is held from the first look, so nobody else can send in between |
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
| D51: `waiting`, never sendable, `RequestConflict` | As signed, each under the lock from the first look |
| `--batch` | Unchanged. The run asks by the recorded request IDs, so it does not depend on what is left in `journal/`. |
| Drafts | Made from the rejected record, by the entry's own action. Unchanged otherwise. |
| `request list` | Shows entries as signed. The outcome needs `--status`, so a host. |
| Two agents on one journal | Neither consumes the other's result, but for the limit below |
| A paged detail | Streamed into the record while the lock is held. Nobody else fetches pages. |

## What becomes smaller

**For the owner to decide:**

1. **Two recoveries at once may send two orphans in either order.** Two such entries exist together only if two commands were in flight when the machine or the host died, if the first got no answer or is `waiting`, or after a restore. Each carries its own base. The worst case is after a restore: two edits, the second based on the first, are both sent again; out of order the second is rejected, since a command never waits for its base (S2 §1.5). Its text is kept, in the record and the draft. *Not verified:* whether it commits in order, which needs the host to build the first one's ops with the same IDs. **A shared mode for other commands would keep the order,** for one more rule.
2. **An entry whose result waits costs something at each write** to its instance, until its own action or `abandon`: one line, one status call with an answer of at most 256 KiB, and reading and hashing the entry, at most 16 MiB. Nothing bounds how many wait. With two files the reading was the same, without the call.
3. **Another command stops only if it sent the old request itself and that committed just now.** Signed, any old receipt stops it once. With one file "once" cannot be remembered, so an entry settled earlier gives a line and no stop. What could go wrong is small: `doc edit` always names its base, and the other commands resolve theirs after the recovery.
4. **An unread result is gone if the host can no longer be asked:** the device key was changed, or the store was moved or lost. `abandon` then removes the entry without a result. Signed, the first command that saw it printed it, and kept the record of a rejection. With two files it was kept whole.
5. **`request list` without a host** shows no outcome.

**Better than both:** after a restore, any write brings back every request whose result was not given yet.

**The same in all three designs,** and worth knowing: another agent's write to the same target by the same method counts as the re-run. It is given the first agent's result, and the first agent's own re-run then finds nothing and repeats the effect.

## The models

- **[`onefile.py`](onefile.py),** by the orchestrating session: one request, one exclusive lock, a power loss, a restore. Up to 86,114 states. A re-run that meets a held lock ends there without a check, so the case above does not show.
- **[`onefile_model.py`](onefile_model.py),** by the P7 session. Run it with `python3 onefile_model.py`; it takes about a second and exits with 0.

| Model | Processes and budget | States | Broken |
|---|---|---|---|
| 1, one request | 10 runs of up to four processes; up to 2 restores, 2 power losses, 1 damaged file; two runs with a conflict | 4,221 to 34,308 | none; from every state at rest, undisturbed commands empty the journal |
| 2, two orphans | three processes at most | 13,444 at most | one recovery keeps the order; two do not, as said above; with a shared mode they do |
| Wrong on purpose | 11 runs of 8 variants | | each is caught |

**Where the checks are switched off.** The first study's misses were checks that did not look, not steps that were missing, so here is every exemption:

- once the entry was damaged: `repeat`, `lost`, `material`;
- after `abandon` of a `waiting` or damaged entry: `repeat`, `late`, `lost`, since abandoning withdraws nothing;
- `wrong`, once the store was restored after the answer.

**What the models assume** is what the two-file study lists: a restore stops the host; an fsynced file is whole; the host judges a request once; `flock` behaves as its manual says.

**What they do not cover:** the integrity checks and the inode check, on which tests with real files are due; temporary files, whose rule is unchanged and has its model in the first study; `--batch`; pages; `seq`.

## Recommendation

One file, one lock, with the wait. It needs a review before any code: both rounds on the two-file text found blockers that its model had not shown.
