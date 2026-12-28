# The journal as one file

> Historical record. For current scope and status see [work/2-p7.md](../../work/2-p7.md).

The second check behind D101 (2026-12-23). The [two-file study](../2026-12-23-p7-journal-two-files/) held in the end, but it took six more rules, a second kind of file in `journal/` and four corrections. The orchestrating session then proposed to drop the outcome file: it is a second copy of something the host is the authority for. The owner adopted it ("Adopt it"), with one step more: [a command handles only its own action](#a-command-handles-only-its-own-action). The contract is [S2 §1.8](../../work/2-s2.md).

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

The cost: writes by one method to one document, and creates in one directory, go one after another on one user's machine. The host has a single writer anyway. As signed, every write to the instance waited, on the recovery lock.

**The reason it is simpler:** the unlink comes last, and every step before it can be repeated. A kill leaves the entry, or nothing to do.

| | Signed (D100) | Two files | One file |
|---|---|---|---|
| Kinds of file for a request | entry, note, rejected record, conflict record, suffixes | entry, outcome; in `rejected/` both | entry; in `rejected/` one record |
| Locks | recovery, journal, entry | entry, two modes | entry |
| Rows of crash windows | 10 | 11 | 3 |
| Length of S2 §1.8 | 3,452 words | 3,723 | 2,546 as proposed; 2,799 as adopted |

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
| A damaged entry | Never sent, reported. Only `abandon` removes it, as D51 has it. If the damage is in the head, a re-run may not recognize its own action, and the effect can repeat: the same as signed for an entry without a note. |
| A damaged rejected record | Replaced by the same bytes, in one step. The step that the two-file study left open is closed. |
| Names in `rejected/` | Key, request ID and the record's own checksum. Two digests under one ID, a conflict, and two judgments across a restore all differ in content, so in name. |
| D51: `waiting`, never sendable, `RequestConflict` | As signed, each under the lock from the first look |
| `--batch` | The run asks by the recorded request IDs, so it does not depend on what is left in `journal/`. How an action ends has [a section of its own](#a-rejected-batch-that-ends-its-action). |
| Drafts | Made from the rejected record, by the entry's own action. Unchanged otherwise. |
| `request list` | Shows entries as signed. The outcome needs `--status`, so a host. |
| Two agents on one journal | Neither consumes the other's result, but for the limit below |
| A paged detail | Streamed into the record while the lock is held. Nobody else fetches pages. |

## What becomes smaller

**As proposed, with a recovery before each write.** The adopted text has none, so points 1 to 3 no longer apply to a write.

1. **Two recoveries at once may send two orphans in either order.** Each carries its own base, and out of order the second is rejected, its text kept. Now only two `resend --all` at once can do it.
2. **An entry whose result waits costs something at each write:** a status call, and reading up to 16 MiB. Now one line, from the entry's head.
3. **Another command stops only if it sent the old request itself.** Now it never does.
4. **An unread result is gone if the host can no longer be asked:** the device key was changed, or the store was moved or lost. `abandon` then removes the entry without a result. **This one stays,** and S2 names it.
5. **`request list` without a host** shows no outcome. It stays too.

**The same in all three designs,** and worth knowing: another agent's write to the same target by the same method counts as the re-run. It is given the first agent's result, and the first agent's own re-run then finds nothing and repeats the effect.

## The models

- **[`onefile.py`](onefile.py),** by the orchestrating session: one request, one exclusive lock, a power loss, a restore. Up to 71,110 states. Its first version let a re-run that meets a held lock end there without a check, so the case above did not show; this one waits, and has a variant that skips. Its variant `no-lock` breaks nothing in its runs; the second model's does.
- **[`onefile_model.py`](onefile_model.py),** by the P7 session, of the adopted text. Run it with `python3 onefile_model.py`; it takes a few seconds and exits with 0.

| Model | Processes and budget | States | Broken |
|---|---|---|---|
| 1, one request | 10 runs of up to four processes; up to 2 restores, 2 power losses, 1 damaged file; two runs with a conflict | 5,983 to 68,009 | none; from every state at rest, undisturbed commands empty the journal |
| 2, a `grant` and the revocation of its device | 9 runs of up to four processes: the grant, its re-run, `revoke device`, the same with `--new-action`, a resumed `--batch`, `resend`; one restore; in three of them the store is moved to another path and back | 4,906 to 90,741 | none: once a revocation has said that nothing is left, the grant never takes effect; and a re-run of the grant makes no second one |
| Wrong on purpose | 12 runs of 9 variants of model 1, 6 of 5 of model 2 | | each is caught |

**Since the second review of the code (2026-12-24)** both models ask for the record of a rejection at the moment the result is given, in every state that a power loss could leave, and not only once the entry is gone. The variant without the record's fsync is now caught without a power loss.

**Since the review of those changes** a rejection has one record for each history of the store, where it had one slot for all. After a restore the host may judge anew, and the record of the first judgment then stood for the second one. So `material` is asked of an old answer too, and also after damage: an answer whose record is not durable breaks the design, whatever became of the entry. No state broke, and a new variant of each model leaves out just that fsync (`old-unsynced`, `old-no-fsync`). The numbers above are from these models.

**What "none" means:** each run visits every state that its processes and its budget can reach, in every order of their steps. It says nothing of more processes, of a larger budget, or of what is listed below. The same holds for the model in the code, `apps/deve/src/journal/tests/model.rs`.

**Where the checks are switched off.** The first study's misses were checks that did not look, not steps that were missing, so here is every exemption:

- once the entry was damaged: `repeat`, `lost`;
- after `abandon` of a `waiting` or damaged entry: `repeat`, `late`, `lost`, since abandoning withdraws nothing;
- `wrong`, once the store was restored after the answer;
- in model 2, a grant whose entry was made after the revocation's final check: it is a concurrent one; a second re-run of the grant, after the first was given the result; and what a revocation promised, once the store was restored after it, since that takes the revocation back too. **This one hides a cost, seen by taking it out:** the grant's entry is still there, so after a restore to before both, `resend` brings the grant back and nothing brings the revocation back. As signed, the entry was gone by then. S2 names it.

**Where they are blind.** Model 1 has one request, without a method or a target. Model 2 has one pair of actions, without a power loss or `abandon`, and without a re-run of the grant at the other path, which finds nothing there, as signed. Everything else between two actions was tried on paper only, in the table below.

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
3. Later `request resend --all` sends the grant. It is valid. K can write again, after its revocation.

As signed, step 2 sent the grant first and stopped, and the next `revoke device` covered it. The signed design has the gap too, if the grant was `waiting`.

**The rule: `revoke device` K first settles every `grant` to K.** A revocation must first settle what could still add to the thing it revokes. Two forms of it were tried in model 2:

| `revoke device` K, at a `grant` to K that settled | Result |
|---|---|
| gives the result, removes the entry and stops with `RecoveredPending`, as for an entry of its own action | **A flaw.** The next run revokes the grant. Then the grant's own user, whose reply was lost, runs `grant` again as told to, finds nothing, and K has rights once more. The signed design had this too: a recovery before a write left no note. And between the two runs K has rights that the first of them gave it. |
| **shows the result, leaves the entry, and goes on** | The cut comes after it, so the same run revokes the grant. The re-run of `grant` is given its result and stops. |

If the entry stays open, the guard asks. A resumed `--batch` run has its cut already, so its final check lists the grant.

**Two more cases of the same gap,** which the rule has to cover:

- **A restore** between the settled grant and the final check (the review's finding 5; now in model 2). The store no longer has the grant, and the entry could send it again. So the final check asks about each such entry anew, on the connection on which it then reads the cut.
- **A grant made at another store path.** The notebook moves from A to B, K is revoked there, and the notebook moves back. So the rule counts every entry for the repository, and one that cannot be sent from here asks.

### Every other pair on one target

Which later command could an older one undo or contradict, when it takes effect only then? By S2 §2.2 to §2.5 and §6, and the command table of `2-p7.md`:

| Later command, done | Older one, sent only now | What happens | Rule |
|---|---|---|---|
| `revoke device` K | `grant` to K | K has rights again, unseen | **the rule above** |
| `revoke grant` G, to K | another `grant` to K | K has the rights of the other one. The command revokes G and says nothing of K, and its line names the entry. | none |
| `grant` to K | `revoke device` K or `revoke grant` | It names its grants, so the new one stays | — |
| `grant` to K | another `grant` to K | The same action: settled first | — |
| `branch remove` X, which found nothing | `branch put` X `--new` | X exists. An alias command has no base, only the value it expects. | none; one command puts it right |
| `branch put` X | `branch put` or `remove` X with an older `expected` | `AliasChanged` | — |
| `tree delete` n, already in `TRASH` | `tree restore` n | n is back | none: visible, and the later command said "already achieved" |
| `tree restore` n, refused since n is not in `TRASH` | `tree delete` n | n is in `TRASH` | none: visible, and `restore` was refused |
| `doc edit` of d | `tree delete` d | d is in `TRASH` with the edit in it, as after any concurrent delete. A directory that gained something is refused (`DescendantsChanged`). | none: `restore` brings it back |
| `tree rename`, `move` or `delete` n | an older `rename` or `move` of n | `NodeChanged` or `NodeNotPlaced`, or both fields change, as designed | — |
| `tree delete` of n or its parent | `doc edit`, `doc create`, `rename`, `move` | `BaseConflict` or `NodeNotPlaced` | — |
| A path that does not exist, reported | `doc create` of it | It exists. The line named the entry. | none |
| `doc edit` | an older `doc edit`, `undo` or `redo` | Judged by its own base: merged, or `BaseConflict` | — |
| `redo` of an `undo` | that `undo` | Impossible: `redo` names the `undo`'s ID, which only its receipt gives | — |

**What sets the first row apart:** the later command succeeds, promises an end, and nothing visible shows that it did not come. In the other rows without a rule, it was refused, said that there was nothing to do, or the effect is in plain sight.

**Two smaller points for the text:**

- `resend` leaves the entry, so its line comes back with every write. Its result names `abandon`, or a reader would run `resend` again and again.
- The wait has a bound: 30 s, or `--deadline-ms`, and then `RequestInFlight`. Without one, a suspended command would hold up every write of its method to that document, where the signed design passed it.

**Not needed any more:** the whole entry's checksum at each write. `seq` is then read from the entry's head, unchecked. A damaged one can only misplace an entry in `resend --all`.

## A rejected batch that ends its action

The proposal: once the rejection was told, remove the batch records and the cut file, the cut file last. Checked against S2 §6.2, `2-p7.md` and `apps/deve/src/entries/batch.rs`, by reading.

- **Grants that committed batches of the ended action revoked** are no problem: a new cut takes only grants without an admitted revocation, and its first revocation chains on the new heads.
- **The order leaves a third state.** After the rejected batch's record is gone and before the cut file is, the next run finds a cut whose batches are all committed. `prepare` then signs a new batch at the old `F`, though the user was told that the action had ended.

**Adopted: the cut file goes first,** with an fsync, then the records. That leaves exactly two states, since the unlink of the cut file ends the action. The next action's files would have the same names, and old records would pass for its own. So a record's name holds the checksum of its cut file, which differs for each action by its random intent. A reader tells a leftover by its name, and no field is added.

**It also closes a gap in the text as signed: a dead end after a batch run that succeeded.** All records went with one fsync, so a power loss could bring record 2 back and not record 1. That is `JournalCorrupt`, and no command removed it.

**Still open, as signed:** a cut whose creating key is gone (`JournalKeyUnavailable`) cannot be ended by a command. `2-p7.md`, "Not in P7", has the way by hand.

## The review

**Round 1,** by the Antigravity CLI (`gemini-helium-high`, read-only, 2026-12-23), on the text at `978b98ca8`, asked to look at two different actions first. It stopped once at its quota, before an answer, and was resumed. It named one blocker, four should-fixes and four smaller points. Each was checked against the files.

| # | Finding | Checked | Answer |
|---|---|---|---|
| 1, blocker | `2-p7.md` lets the seam's `status` ask the host before it holds the entry's lock, and dequeue on that answer. After a restore during the wait, a result is told that the store no longer holds, and the entry is gone. | Real, in `2-p7.md` only: S2 §1.8 asks with the lock held | The seam does the work of §1.8, under the lock |
| 2 | A `waiting` batch whose entry was abandoned can never be sent again, though the text says it is prepared again | Real, by `batch.rs`; the same as signed | The sentence, and "Not in P7", with the way by hand |
| 3 | `2-p7.md` does not say that a resumed `--batch` run settles a grant, nor what a run without `--batch` does with a cut file | Real; S2 §6.2 has the first | Both are said |
| 4 | A head that cannot be read, and `seq` at the largest `u64`, have no rule | Real | Shown as `JournalCorrupt`; `seq` stays there |
| 5 | A restore between the settled grant and the cut | Real, and now in the model | The final check asks again |
| 6 | Where `revoked` appears; `list --status` and receipts; the exit code of `resend` for an entry in flight | Unclear, yes | Three half sentences |
| 7 | `revoke device --at V` may name a cut from before the settled grant | Real; the final check lists it | Said |
| 8 | A temporary file could get the random name of one that is being cleaned; two first `--batch` runs create the cut file at once | The first needs two equal 64-bit names: not changed. The second had no answer. | `RequestInFlight` |
| 9 | The hex of an ID in `input`; two creates in one directory wait for each other | Real | Lowercase; the cost is named above |

**Found beside it,** by the same reading: a rejected receipt lists no ops, so the record holds none; and the grant at another store path, above.

**Round 2,** the same model, read-only and narrow: only the answers, `978b98ca8..86a603984`, the grant at another store path and the record without ops among them. **No blocker.** Eight of the nine answers closed their point; the third brought a sentence that `batch.rs` does not bear out. Five should-fixes and three smaller points, all checked and all taken: that sentence; which entries the final check asks about, how often it starts again and what it says when it cannot finish; the scope of the first look; that a resumed `--batch` run does not ask; the digest in the seam's `status`; and three words. **No one has reviewed these last edits.**
