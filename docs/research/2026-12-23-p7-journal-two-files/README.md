# The journal as two files

> Historical record. For current scope and status see [work/2-p7.md](../../work/2-p7.md).

**Superseded before it reached `main`:** D101 is now [one file](../2026-12-23-p7-journal-one-file/) for each request. This study stays as evidence.

The first check behind D101 (2026-12-23). S2 §1.8 had an entry, a completion note, a rejected record, three locks and four invariants. The proposal of the orchestrating session: a request has at most two files, the request and its outcome, and its state is which of them exist. The contract is [S2 §1.8](../../work/2-s2.md); this is the evidence.

## Result

**The idea holds: in the cases below, no request is lost and no effect is repeated. It needed six rules that the proposal did not have.** Each came from a case that broke without it.

| Rule | What breaks without it | Control |
|---|---|---|
| The entry's lock has two modes: exclusive for its maker, shared for whoever settles an orphan | Two recoveries: the first holds entry A and has not sent it; the second takes A for in flight, skips it, and sends B first | `exclusive` |
| `abandon` asks the status under the shared lock, and takes the exclusive one only to remove | A recovery passes A while `abandon` holds it, and the answer is `unknown`, so A stays and goes after B | `abandon-asks-exclusive` |
| A result is given under the exclusive lock, after asking the host once more | The store is restored between the receipt and the lock, another process sends the request again and dies; the user is told "rejected", and then the request commits | `one-confirm`, `tells-under-shared` |
| `abandon` asks once more under the exclusive lock before it removes a `waiting` entry | Another process sends the entry in between, the host rejects or commits it, and the entry goes with neither its result nor its record | `abandon-asks-once` |
| A settled result is given only after the host has confirmed it | After a restore, the user is told of a commit that the store does not hold, and the request is gone | `tells-unconfirmed` |
| Both files are durable in `rejected/` before the entry goes, the outcome before the entry; a temporary file is locked, and its name is checked after the lock | A power loss leaves a rejected request without its outcome; a cleaner removes the file of a living publisher | `pair-no-fsync`, `one-fsync-pair`, `no-lock`, `no-check` |

The third rule was found by the model, not on paper. The fourth was found by the reviewer: the first version of the model did not check what `abandon` removes.

## The models

- **[`twofacts.py`](twofacts.py),** by the orchestrating session: one request, up to three processes, one lock, kills, lost replies, messages handled after their sender died, one restore. At most 3,340 states with the lock.
- **[`journal_model.py`](journal_model.py),** by the P7 session, has what the first leaves out: power loss, damaged files, the move to `rejected/`, files of an earlier history there, `abandon` and `RequestConflict`, two requests in order, temporary files, a host asked again. Run it with `python3 journal_model.py`; it takes about 5 s and exits with 0.

| Model | Processes and budget | States | Broken |
|---|---|---|---|
| 1, one request | 16 runs of up to four processes: the maker, another command's recovery, a re-run, `abandon`; up to 2 restores, 2 power losses, 1 damaged file; two of the runs with a conflicting record, three with a pair of an earlier history in `rejected/` | 3,657 to 298,573 | none; from every state at rest, undisturbed commands empty the journal |
| 2, two orphans | three processes at most: recoveries, a re-run, `abandon` | 16,298 at most | none out of order, but for an entry passed by the rules |
| 3, temporary files | one publisher, two cleaners | 59 | none |
| Wrong on purpose | 13 variants | | each is caught |

**What the models assume:**

- a restore stops the host, so no message survives it;
- a file is whole once it was fsynced before its `link`, and a directory keeps what it held at its last fsync;
- the host judges one request once and answers a second copy with the recorded receipt (S2 §4.3, row `ipc_multipart_race`);
- `flock` behaves as its manual says.

**Where the checks are switched off,** which the Rust test must not take over unseen:

- once the entry was damaged: `lost`, `material` and `repeat`, since a damaged entry can never be sent;
- once an outcome was damaged: `half`, for the rest of the run;
- after `abandon` of a `waiting` or damaged entry: `lost`, `repeat` and `late`, since abandoning withdraws nothing. `gave-up` checks what it may remove.

**Open: the replacement of a damaged file in `rejected/`.** The text gives no method, the model does it by an unlink and a link without an fsync between, and `half` is off there. The Rust test has to settle it.

**What they do not cover:**

- a restore between two orphans: the order is not promised across one (S2 §1.8);
- the check of the name after a lock on an entry, the first creation of the two directories, the integrity checks: they are for the tests on real files;
- an entry that cannot be sent for its key or its instance: its steps are those of a damaged entry;
- `--batch`, whose files and rules D101 leaves alone;
- the pages of a receipt, since an outcome gets its name only when it is whole;
- the creation order's numbers. The argument is short: an entry that is there when another one's making begins has been read, so the later one gets a larger number; equal numbers come only from two that overlapped, and the file name decides those the same way for every reader.

## The cases asked for

| Case | With two files | Against the design before |
|---|---|---|
| Power loss, for the entry | It is fsynced, and its directory, before anything is sent, by its maker or by whoever finds it | Same |
| Power loss, for the outcome | At worst it is missing: the status gives it again | Same |
| Power loss, in the move to `rejected/` | The entry in `rejected/` always has its outcome; until both are durable, both are in `journal/` | Same, without the rules for reuse and suffixes |
| A damaged entry | Never sent. With a good outcome, the result can still be shown and `abandon` keeps the pair. A re-run does not recognize its own action, since the method and the target are in the entry only. | The note had a copy of them. A file damaged after it settled is a little worse off. |
| A damaged outcome | Reported, and replaced by the next receipt | Simpler: the damaged file was kept beside a new one |
| `abandon`; `RequestConflict` | D51's cases are the same. A conflict is an outcome that only `abandon` writes. | Simpler |
| Two requests under one ID, with different digests | The names in `rejected/` hold the digest, so each has its own files | Same |
| The same request, judged once more after a restore and rejected again | One entry, and one outcome for each judgment, named by its checksum | Same: a second record with a copy of the material |
| Batches | `.cut` and `.cut-<k>` stay as signed. The progress comes from the host's status for each recorded batch. | Same |
| Two requests and their order | Kept, by the two modes of the lock. After a restore, a settled entry waits for its own action, so a later one may be judged first. | Same, and nobody waits. After a restore, a settled entry was gone from the journal and never came back by itself. |
| A receipt whose pages cannot be fetched after the outcome was begun | The temporary file is dropped, the entry stays open | Same. The pages now go straight to disk; before, they had to be held in memory. |
| Leftover temporary files without the journal lock | The file's own lock tells a living publisher from a dead one | New rule, instead of a lock for the whole directory |
| An outcome of an action that nobody runs again | It stays, and each write shows one line that names `deve request abandon ID`, which gives the result and clears it | A small note stayed for ever, and no command removed it |
| A restore after the outcome was written | The re-run of its action settles the request again | Same for that action. Before, a recovery by any write did so if the CLI had been killed just before the removal. |

## What a user notices

1. **A result waits for its own action.** Another command that settles an old request still stops and shows it, but no longer consumes it. Until the action is run again, or `request abandon ID`, each write shows one line, and the request's text stays in the private directory, at most 16 MiB.
2. **A rejected request leaves two files** in `rejected/`, no longer one. After a restore there can be more: a second outcome beside the entry, if the request was rejected again with another receipt; or an outcome alone, if the move was cut short and the request committed after the restore.
3. **`request abandon` also clears a settled request,** after giving its result.
4. **Nobody waits for another command's recovery.** Before, a suspended CLI could hold up every write to that notebook.

## What the old design had wrong

Two gaps are closed by the new one, and would have needed a rule of their own in the old one:

- **A repeated effect.** A recovery before a write by another action consumed the receipt and left no note. The original action, run again by its own agent, found nothing and ran twice.
- **Memory.** Every page of a detail was fetched before publishing, and nobody might call a host under the journal lock, so a detail that S1 bounds only by 2⁴³ bytes had to be whole in memory.

One gap was in the text, and D101 states the answer: an entry in flight does not count for the re-run guard, or two agents editing one document at once would stop each other.

**One is still open:** a rejected batch. `prepare` finds the same rejection on every later `--batch` run, and no command removes the cut file (S2 §6.2). `CapacityExceeded` can get there, and raising the limit does not help.

## Prior art

- **Maildir** keeps one uniquely named file for each message, writes it in `tmp`, and reads a message's state from where its file is, with "no locks" ([maildir](https://cr.yp.to/proto/maildir.html)).
- **rustc's incremental cache** uses a file lock as the sign of life of its writer, shared for readers and exclusive for collectors. It has the same gap between creating a file and locking it, and covers it by the file's age ([rustc_incremental](https://doc.rust-lang.org/nightly/nightly-rustc/rustc_incremental/persist/fs/index.html)). The check of the name after the lock does not depend on time.

## The review

Two rounds by the Antigravity CLI (`gemini-helium-high`, read-only, D94), 2026-12-23. **No third round was run: the stop rule ends after a second round with a blocker, and the fix of that one is not reviewed yet.** The reviewer had S2 §1.8 before and after, the change, this record and the code, and no verdict of the author beyond this record's own text. It could read files and nothing else.

**Round 1, on `2073ee5a7`: 3 blockers, 6 should-fix, 1 group of nice-to-have.** Every blocker was checked against the text and is real.

| # | Finding | What became of it |
|---|---|---|
| 1, blocker | `abandon` removes a `waiting` entry without asking again under the exclusive lock. The model hid it. | Taken: it asks twice. The model checks it, with a control. |
| 2, blocker | Without the digest in the names of `rejected/`, a second request under one ID can never be abandoned (D51) | Taken: the digest is in the names |
| 3, blocker | A `link` cannot replace the outcome of an interrupted move, and two sentences disagree on what then happens | Taken, then changed by round 2 |
| 4 | The order of two orphans has exceptions that the text does not name, and the model stops a scan where the text goes on | Taken: the text says what the order covers, and the model goes on |
| 5 | "The one whose outcome got the name" has no answer when two replace a file; a dropped file skips the fsync | Taken: whoever found the entry open and got its answer stops. The fsync comes in every case. |
| 6 | An entry that can never be sent, with an outcome: text and model differ | Taken: one path, as recorded, on to *dequeue* |
| 7 | An outcome alone in `rejected/` is removed without a check or an fsync | Taken by dropping the step: it stays |
| 8 | `2-p7.md`: O5's steps, `status` of a batch, `list --status` | The first two taken. `list --status` was consistent: its receipts are `settled` lines, and `entries` holds none. |
| 9 | Properties of the model too weak | Taken where the model has the state; the rest is listed above as not covered |
| 10 | Wording | Taken: which row counts, what "the same receipt" is, the name after the exclusive lock. Not taken: longer quotes for four new rows, since a quote is an anchor. |

**Round 2, on `77dd19ec8`, only the fixes: faults 1 and 2 closed, 3 not; 1 blocker, 3 should-fix, 1 nice-to-have.**

| # | Finding | What became of it |
|---|---|---|
| 1, blocker | The older pair in `rejected/` is unlinked without an fsync between the two files, so a power loss can leave its entry without its outcome | Real, and the replacing itself was wrong: ADR 0024 says that a record stays until the user disposes of it. Now no whole file there is replaced. A request has one entry, named by its digest, and one outcome for each judgment, whose name holds its checksum. The model checks that an entry there always has an outcome. No request of the present history was lost in the case. |
| 2 | A damaged entry that was filed already: the table and the model differ, and the name to look for is not said | Taken in both |
| 3 | The promise of the order is wider than what holds | Taken: the text names when an entry is passed, and the model has `abandon` holding the lock |
| 4 | A batch that is refused a lock may leave the entry open, not settled | Taken |
| 5 | `abandon`: what a refused lock and a missing second answer mean | Taken |

Closing the blocker showed two steps that the model had wrong and the text had right: a leftover outcome goes only after an fsync of `journal/` (rule 1), and a new request's own fsync makes the older unlinks durable before it is sent. An earlier attempt, with both files named by the checksum, lost the mark "filed" when the outcome was damaged; the digest in the entry's name keeps it.
