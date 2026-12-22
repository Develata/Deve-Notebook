# The journal as two files

The check behind D101 (2026-12-23). S2 §1.8 had an entry, a completion note, a rejected record, three locks and four invariants. The proposal of the orchestrating session: a request has at most two files, the request and its outcome, and its state is which of them exist. The contract is [S2 §1.8](../../work/2-s2.md); this is the evidence.

## Result

**The idea holds: no case loses or repeats an effect. It needed five rules that the proposal did not have.** Each came from a case that broke without it.

| Rule | What breaks without it | Control |
|---|---|---|
| The entry's lock has two modes: exclusive for its maker, shared for whoever settles an orphan | Two recoveries: the first holds entry A and has not sent it; the second takes A for in flight, skips it, and sends B first | `exclusive` |
| `abandon` asks the status under the shared lock, and takes the exclusive one only to remove | A recovery passes A while `abandon` holds it, and the answer is `unknown`, so A stays and goes after B | `abandon-asks-exclusive` |
| A result is given under the exclusive lock, after asking the host once more | The store is restored between the receipt and the lock, another process sends the request again and dies; the user is told "rejected", and then the request commits | `one-confirm`, `tells-under-shared` |
| A settled result is given only after the host has confirmed it | After a restore, the user is told of a commit that the store does not hold, and the request is gone | `tells-unconfirmed` |
| Both files are durable in `rejected/` before the entry goes, the outcome before the entry; a temporary file is locked, and its name is checked after the lock | A power loss leaves a rejected request without its outcome; a cleaner removes the file of a living publisher | `pair-no-fsync`, `one-fsync-pair`, `no-lock`, `no-check` |

The third rule was found by the model, not on paper.

## The models

- **[`twofacts.py`](twofacts.py),** by the orchestrating session: one request, up to three processes, one lock, kills, lost replies, messages handled after their sender died, one restore. At most 3,340 states with the lock.
- **[`journal_model.py`](journal_model.py),** by the P7 session, has what the first leaves out: power loss, damaged files, the move to `rejected/`, `abandon` and `RequestConflict`, two requests in order, temporary files, a host asked again. Run it with `python3 journal_model.py`; it takes about 15 s and exits with 0.

| Model | Processes and budget | States | Broken |
|---|---|---|---|
| 1, one request | 13 runs of up to four processes: the maker, another command's recovery, a re-run, `abandon`; up to 2 restores, 2 power losses, 1 damaged file; two of the runs with a conflicting record | 4,029 to 270,001 | none; from every state at rest, undisturbed commands empty the journal |
| 2, two orphans | three processes at most: recoveries, a re-run, `abandon` | 6,147 at most | none out of order |
| 3, temporary files | one publisher, two cleaners | 59 | none |
| Wrong on purpose | 12 variants | | each is caught |

**What the models assume:**

- a restore stops the host, so no message survives it;
- a file is whole once it was fsynced before its `link`, and a directory keeps what it held at its last fsync;
- the host judges one request once and answers a second copy with the recorded receipt (S2 §4.3, row `ipc_multipart_race`);
- `flock` behaves as its manual says.

**What they do not cover:** `--batch`, whose files and rules D101 leaves alone; the pages of a receipt, since an outcome gets its name only when it is whole; the creation order's numbers. For those the argument is short: an entry that is there when another one's making begins has been read, so the later one gets a larger number; equal numbers come only from two that overlapped, and the file name decides those the same way for every reader.

## The cases asked for

| Case | With two files | Against the design before |
|---|---|---|
| Power loss, for the entry | It is fsynced, and its directory, before anything is sent, by its maker or by whoever finds it | Same |
| Power loss, for the outcome | At worst it is missing: the status gives it again | Same |
| Power loss, in the move to `rejected/` | The entry in `rejected/` always has its outcome; until both are durable, both are in `journal/` | Same, without the rules for reuse and suffixes |
| A damaged entry | Never sent. With a good outcome, the result can still be shown and `abandon` keeps the pair. A re-run does not recognize its own action, since the method and the target are in the entry only. | The note had a copy of them. A file damaged after it settled is a little worse off. |
| A damaged outcome | Reported, and replaced by the next receipt | Simpler: the damaged file was kept beside a new one |
| `abandon`; `RequestConflict` | D51's cases are the same. A conflict is an outcome that only `abandon` writes. | Simpler |
| Batches | `.cut` and `.cut-<k>` stay as signed. The progress comes from the host's status for each recorded batch. | Same |
| Two requests and their order | Kept, by the two modes of the lock | Same, and nobody waits |
| A receipt whose pages cannot be fetched after the outcome was begun | The temporary file is dropped, the entry stays open | Same. The pages now go straight to disk; before, they had to be held in memory. |
| Leftover temporary files without the journal lock | The file's own lock tells a living publisher from a dead one | New rule, instead of a lock for the whole directory |
| An outcome of an action that nobody runs again | It stays, and each write shows one line that names `deve request abandon ID`, which gives the result and clears it | A small note stayed for ever, and no command removed it |
| A restore after the outcome was written | The re-run of its action settles the request again | Same for that action. Before, a recovery by any write did so if the CLI had been killed just before the removal. |

## What a user notices

1. **A result waits for its own action.** Another command that settles an old request still stops and shows it, but no longer consumes it. Until the action is run again, or `request abandon ID`, each write shows one line, and the request's text stays in the private directory, at most 16 MiB.
2. **A rejected request leaves two files** in `rejected/`, no longer one.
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


