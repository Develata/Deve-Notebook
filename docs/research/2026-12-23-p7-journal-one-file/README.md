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

- **[`onefile.py`](onefile.py),** by the orchestrating session: one request, one exclusive lock, a power loss, a restore. Up to 85,916 states. Its first version let a re-run that meets a held lock end there without a check, so the case above did not show; this one waits, and has a variant that skips.
- **[`onefile_model.py`](onefile_model.py),** by the P7 session. Run it with `python3 onefile_model.py`; it takes about a second and exits with 0.

| Model | Processes and budget | States | Broken |
|---|---|---|---|
| 1, one request | 10 runs of up to four processes; up to 2 restores, 2 power losses, 1 damaged file; two runs with a conflict | 5,402 to 40,960 | none; from every state at rest, undisturbed commands empty the journal |
| 2, two orphans | three processes at most | 13,444 at most | one recovery keeps the order; two do not, as said above; with a shared mode they do |
| Wrong on purpose | 11 runs of 8 variants | | each is caught |

**Where the checks are switched off.** The first study's misses were checks that did not look, not steps that were missing, so here is every exemption:

- once the entry was damaged: `repeat`, `lost`, `material`;
- after `abandon` of a `waiting` or damaged entry: `repeat`, `late`, `lost`, since abandoning withdraws nothing;
- `wrong`, once the store was restored after the answer.

**What the models assume** is what the two-file study lists: a restore stops the host; an fsynced file is whole; the host judges a request once; `flock` behaves as its manual says.

**What they do not cover:** the integrity checks and the inode check, on which tests with real files are due; temporary files, whose rule is unchanged and has its model in the first study; `--batch`; pages; `seq`.

## A command handles only its own action

After the adoption (2026-12-23), the orchestrating session proposed one step more: no recovery before a write. A write works only on an entry of its own action, shows a line for every other one, and goes on. `request resend` sends others. Tried here on paper, and in model 1 where one request is enough: `resend` is its other process.

| Case | Result |
|---|---|
| The maker's reply is lost, another agent writes | The entry stays, with one line. The next run of the action is given the result. |
| Two re-runs at once; `resend --all` beside a re-run | The re-run waits, then is given the result, or finds nothing after the first was. In the model. |
| A re-run after a restore | The host answers `unknown`, the entry goes out again, one effect. In the model. |
| The reader is gone when the result is printed | Nobody is told, the entry stays, and the waiting re-run is given it. In the model since this step. |
| P6's cases moved by D62, with a changed path or input file | The same command line matches by its input, and `resend` needs no match. All four hold. |
| `init` | It has no entry and shows no lines. Unchanged. |
| An agent under `--json` that sees only the notice | Enough, if the notice carries the ID, the method, the target or input and the time, and comes **also when the command itself fails.** After a lost `doc create`, a `doc edit` of that path fails with a missing path, and the notice is the reason. |
| Another command whose base is older than the forgotten request | The host judges the late request by its own base, as it does any concurrent write |
| **`grant` to K, never sent; then `revoke device` K** | **A gap,** below |

**The gap.** A signed entry has no base that could have become stale.

1. The owner runs `grant` for device K. The process dies after the entry is durable and before it is sent.
2. The owner runs `revoke device` K. The host does not know the grant, so the cut `F` does not hold it. The revocation commits, and the final check lists nothing outside `F`.
3. Later `request resend --all` sends the grant. It is valid: grants outside the cut "have their own life" (S2 §6.2). K can write again, after its revocation.

As signed, step 2 sent the grant first and stopped with `RecoveredPending`, and the next `revoke device` covered it. **The signed design has the gap too, if the grant was `waiting`:** a waiting entry does not stop a write, and a later one sends it again by itself.

**A rule that closes both:** for `revoke device` K, an entry that is a `grant` to K counts as its own action. If the grant commits, the command stops with `RecoveredPending`, and its next run covers it. If the grant stays open, the guard asks, and `abandon` ends it. With `--batch`, a first run does the same. A resumed run has its cut already, so it sends the grant, goes on, and its final check lists the grant outside `F`, or names the entry if it is still open.

**Other pairs of methods,** by the command table of `2-p7.md`: every host-signed command but the alias ones carries a base, `doc create` and `dir create` included, and a late revocation names the grants it revokes. An alias command carries only the value it expects. So a `branch put X --new` that was never sent can still create `X` after a `branch remove X` that found nothing. That is a visible name, put right by one command, and no rule is proposed for it.

**This was found on paper.** Model 1 has one request, without a method or a target. It cannot show a case between two actions, and its "broken: none" says nothing about them.

**Two smaller points for the text:**

- `resend` leaves the entry, so its line comes back with every write. Its result has to name `abandon`, or a reader runs `resend` again and again.
- The wait has no bound of its own. A suspended command holds up every write of its method to that document, where the signed design passed it. A default bound as for a starting host, 30 s, and then `RequestInFlight`, would do.

**Not needed any more:** the whole entry's checksum at each write. `seq` is then read from the entry's head, unchecked. A damaged one can only misplace an entry in `resend --all`.

## A rejected batch that ends its action

The proposal: once the rejection was told, remove the batch records and the cut file, the cut file last. Checked against S2 §6.2, `2-p7.md` and `apps/deve/src/entries/batch.rs`, by reading.

- **Grants that committed batches of the ended action revoked** are no problem: a new cut takes only grants without an admitted revocation, and its first revocation chains on the new heads.
- **The order leaves a third state.** After the rejected batch's record is gone and before the cut file is, the next run finds a cut whose batches are all committed. `prepare` then signs a new batch at the old `F`, though the user was told that the action had ended.

| Order | A kill in the middle | Cost |
|---|---|---|
| As proposed: the records from the highest down, the cut file last | The old cut with its committed batches. The next run goes on at the old `F`. That is valid, but not one of the two states; grants made after `F` are only listed. | An fsync after each record (next item) |
| The cut file first, with an fsync, then the records | Exactly two states: the unlink of the cut file ends the action | One field in `.cut-<k>`, which D100 signed (O7): the checksum of its cut file. The next action's files have the same names, so without it old records would pass for its own. The next run removes them before it publishes one. |

**A gap in the signed text, whatever is chosen: a dead end after a batch run that succeeded.** All records go with one fsync, so a power loss may bring record 2 back and not record 1. That is `JournalCorrupt`, and no command removes it. An fsync after each unlink closes it, and so does the cut file going first.

**Still open, as signed:** a cut whose creating key is gone (`JournalKeyUnavailable`) cannot be ended either.

## Recommendation

One file, one lock, with the wait. It needs a review before any code: both rounds on the two-file text found blockers that its model had not shown.
