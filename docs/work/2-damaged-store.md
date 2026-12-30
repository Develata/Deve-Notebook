# What a damaged store may answer

> Phase 2 spec and implementation record. Read the rules here with [2-s2.md](2-s2.md). [P8](2-p8.md) tracks phase acceptance.

- **Phase:** 2, owned by P5 (D133), a part of its own after P6's step 1 and before P8's phase exit.
- **Status: accepted (D119, 2026-12-24),** all three decisions as recommended. Implemented for review on 2026-12-25. The first version patched redb. Two cross-model reviews found ways past that check and a flaw in the original theorem ([record](../research/2026-12-24-damaged-store/reviews.md)). Two Opus agents of the author's model family reviewed the replacement design and each found four blockers. The joint review of the code and proofs saw the last four fixes and gave a conditional result. A further cross-model review (2026-12-26) read the H3 paths and the later changes. It accepted the mechanism and asked for one fix, in `rebuild.rs`, which is a change of its own. Its other finding led to D138: [what a store leaves after it reported a fault](#after-a-reported-fault-d138). Three cross-model reviews of that change asked for corrections: a comparison of the whole file before the table of a fault is removed, a table that says itself how it was left, and hypotheses that the proofs had used in silence. The third led to no change of the mechanism. It found statements that claimed more than the code gives, two misleading steps in the guide and a gap in a test. All of this is corrected. **The owner closed the reviews with that (D148).** The integration session compared the last corrections with the code. **Full gates and acceptance measurements remain open.**
- **It amends,** with the code: the error rule of D78 (`2-p5.md`, "Errors on a damaged store", accepted in D79) one sentence of S1 §9, and S1 §1 (`2-s1.md`): opening and closing gain a step, and a closed store has a second file. Making a store also removes an old table.
- **Evidence:** [the experiment](../research/2026-12-24-damaged-store/README.md), on `be8fd7c13` with redb 5.0.0.

## The result in short

- **At the experiment baseline a damaged page gave wrong answers without a word.** Of 1,419 damaged files, the old code answered at least one question wrongly on 655. When the damage came while the store was open, on 992.
- **The remedy sits below redb, not inside it.** Our storage backend remembers a checksum of each block that the process has read or written. A block comes back as it was, or as an error. redb is used as released.
- **Then the disk is an honest one,** as far as any program above it can tell, and it is enough to be sure of the file once, when it is opened: nothing can change behind it.
- **On the same files: 0 wrong answers and 0 panics,** also for damage in the middle of a transaction, where the patched redb wrote wrong data down for good.

## The problem

D78 promises for each changed call site: the intact store's answer, today's answer on the same damaged store, or a storage error, never a third. It is tested by deleting rows and comparing with the implementation from before D78.

The promise has three faults:

- **It names an implementation as its measure.** "Today's answer" may itself be wrong: with the row `heads(u)` alone missing, today's code answers with a version that lacks `u`.
- **It does not compose.** It speaks about one call site, one deletion and one state of the caches. R3-B1 of the parked replica spec needs two missing rows and a cold read: each site keeps its promise, the whole answer is a third one.
- **It cannot be completed site by site.** Wherever "no row" is a normal answer (`heads`, `grants_by_grantee`, `revocations_by_grant`, `intents`, `waiting`, `claim_ops`, `reach_L_revoke`, the default row of `docs`), a missing row and a true absence look the same to the reader.

The first version of this proposal had the third fault too, one floor down: it checked redb's reads site by site.

## Three kinds of fault

Let `C_0, C_1, …, C_n` be the contents of all tables after each commit. `P` are the primary tables and `D` the derived ones. A sound writer keeps `R(P, D)`: `D` is one of the forms that a rebuild from `P` may give (chains may be numbered differently, and `delivery` depends on the order of arrival).

| Fault | What went wrong | Who can notice |
|---|---|---|
| **Integrity** | The disk returns bytes the store did not write there: a flipped bit, a torn page, or an old page because a write was lost | The store |
| **Freshness** | The file is, as a whole, an older `C_k`: a restored backup, or a last commit that was lost | Nobody from the file alone (proposition 3) |
| **Derivation** | The file is what the store wrote, but `R(P, D)` fails: a bug in our writer | Only a recomputation from `P` |

**A lost row is an integrity fault in practice.** Deleting a row through the API is different: it leaves a valid file, so it models a bug in the writer.

## The mechanism

A **remembering disk** stands between redb and the file. It is a `StorageBackend`, the interface that redb offers for this, and the store's tests already have one there.

- For each block of 4 KiB it keeps the checksum of what this process last wrote to it, or, if it never wrote, of what it first read from it. It also keeps the length of the file.
- A read whose checksum differs, or a length that differs, is an error of the disk.
- **It has three states.** It starts *unproven*. Our code makes it *sound* when redb has opened the store. The first error switches it *off*, and so does a call from a thread that is unwinding from a panic. Off, it carries out no more calls of redb and answers each with that first error, so the store stops with its true cause, as P6 asks: `StoreCorrupt` for what the disk itself found, and `StoreIo` for a full or a failing disk.
- **Opening makes sure of the first reads,** in one of two ways:
  - **With the table.** A sound disk that is closed writes its checksums into a file `ledger.sums` beside the store, with a checksum over them. So does one whose first error was a changed block, a changed length or a failed read ([D138](#after-a-reported-fault-d138)). The last checksum also covers a mark in that case, so the table says which of the two it is. It makes the file durable before that, so that the table never outlives a change of the file that was lost. The next opening reads the table, under the store's lock, and compares the length and the header block, and with that mark every recorded block. Then it removes it, durably, before anything is written, so a crash never leaves an old one.
  - **Without a table** redb checks the whole file (`set_check_integrity_on_open`), and the disk compares the three sizes in the header that no checksum of redb covers. It remembers the header that it looked at, so redb gets the same one. This happens after a crash, after a failed write, resize or sync, for a new store, and if the table is damaged, cannot be read or could not be written.
- **A whole table that does not match the file is refused** (`StoreCorrupt`), and stays. One of the two is not what was closed here: the header was damaged, or an older file was put in place of this one. Without the table redb could go back to an older commit without a word. A backup is a copy of the whole directory ([guide](../guide/host.md)), so it brings its own table.
- **The way out** is to remove `ledger.sums`. The next opening then checks the whole file, and nothing says any more whether it is the last one. It is needed when there is no backup for a store that reported damage (D138), and when a sound store has an old table: a backup was copied over an older backup in the same folder, or a build without this mechanism wrote to the store. The guide says to copy into an empty folder. `init` removes a table that has no store.

| | |
|---|---|
| Stored bytes of the ledger | unchanged; one new file beside it while the store is closed |
| Code | `deve-ledger/src/store/guard.rs` and `guard/table.rs`, using the existing SHA-256 implementation and the first 16 bytes of each digest. No change to redb or dependencies |
| Memory | 16 bytes for each block: 4 MiB for a file of 1 GiB |
| Work | one checksum for each block that redb reads from or writes to the file; nothing on a hit in redb's cache. Reads from several threads take turns; the product has one |
| Close | one more sync of the file, then the table is written, 1/256 of the file, with a sync of it and of the directory. On iOS that is each suspend (ADR 0027) |
| Open after a clean close | the table is read, and the directory synced |
| Open after a crash | redb's repair as today, which walks the file up to three times, and a checksum for each block it reads |

The [measurement below](#execution-and-resource-check) records the costs of a single workload.

## Why it is enough

**Setting.** A program (redb, our code, its caches and threads) reads and writes blocks of the disk and changes its length. An **honest disk** with the image `I`, a length and the bytes of each block, answers a read of block `b` with what the program last wrote to `b`, or with zeros if the file grew there, or else with `I(b)`. A real disk may answer anything, at any time.

**A commit in a file.** A file *holds* commit `k` if the sizes in the header are right, the slot that redb selects names the root of commit `k`, and in every page reachable from there the bytes that its checksum covers are as they were written. The flags in the header only decide which slot is selected and what is repaired.

**Hypotheses.**

- **H1 (checksums).** Among the blocks and pages that occur in the history of the store, no two different ones have the same checksum. It holds against accidents, not against someone who edits the file on purpose.
- **H2 (redb).** On an honest disk whose image holds commit `k`, redb answers and commits as on a sound store with content `C_k`. A read transaction sees one commit, whatever else runs or fails beside it. It may also stop after any of its writes, if all writes until then were carried out: the image then holds the last commit that was synced, or the one that was being made, and redb opens it with one of the two. If the header marks the commit of its primary slot as a two-phase one, redb opens that commit or fails. It does not look at the other slot, even if that one is newer and valid. This is redb's own correctness. It does not depend on what lies in pages that are not reachable, since redb writes a page before it reads it again, nor on the unused bytes of a page, which its checksum leaves out.
- **H3 (errors stop).** Our code makes no answer of a storage error. A call that meets one sets the store's stop, and no call begins after that. A call answers with success only if it asked, after its last access to redb, whether the disk has met an error, and there was none. A change is confirmed only after its commit was synced. Every other call ends in an error, which need not be the disk's: a concrete error that came earlier is kept. The question to the disk is needed: a reader can be admitted, the sync of a writer can then fail, and the reader can still take its snapshot from redb's cache. Without the question it would answer with the commit before, where a sound store on the same schedule shows the new one. In the code it is `Stop::checked`, through `read_result` for reads and `finish_write` for writes. It puts the first error of the disk in the place of a success, of `StoreStopped` and of what redb reports after a failure (an I/O error, `PreviousIo`, a poisoned transaction). It keeps every other error.
- **H4 (the table comes back as it was left).** A read of `ledger.sums` gives the table that was last put there, or bytes whose last checksum does not hold, or nothing. After its removal it gives nothing. H1 does not contain this. A sound and a suspect table (below) can agree in all checksums but the last. A disk that gives back the former last sector then makes a whole table of the other kind, without any collision. Limit 7 says what follows.

**Builds.** No released version has written `ledger.sums`. All statements here are about builds that write and read the last checksum as described [below](#after-a-reported-fault-d138). Changing back and forth between them and an earlier development build is not covered.

**Lemma 1 (a disk that remembers is honest).** Up to its first error, every run on the remembering disk is a run on an honest disk, with some image `I`. Afterwards every data access through that backend ends in the first error. Close still releases the file lock.

*Proof.* The calls reach the disk one after the other, by its lock. Let `I` have the length that was found first, and let `I(b)` be the first value read from `b`, if `b` was read before it was written; otherwise any value. By induction on the calls, a read that is answered has the checksum of the last value written to `b`, of zeros, or of `I(b)`, and by H1 it is that value. The second sentence is the state *off*. ∎

Nothing is assumed about the program. That is what the patch could not have: it had to find each place where redb reads.

**In the code.** [`Guard::call`](../../crates/deve-ledger/src/store/guard.rs) serializes length checks, reads, writes, resizes and syncs, including recording the first fault. Partial reads check whole enclosing blocks. For a partial write, check the old blocks, substitute just the bytes being written and remember the resulting whole blocks. After a shrink the suffix is forgotten. A later extension starts at zeros. Tentative entries made before a failed write or resize can never be used because the same lock covers switching off. The all-zero entry denotes an unseen block. Computing that value for a real block is an error. H1 covers the table's own checksum as well as block and page checksums. That the table is the last one left is H4. None of this covers damaged process memory.

**Lemma 2 (opening fixes the content).** If the store opens, the image `I` of lemma 1 holds a commit `k`. If it was opened with a table, `k` is the last commit before the table was written, or one that was being made then and was never confirmed.

*Proof.* By induction on the sessions of the store.

- *Without a table.* redb's full check has read every page reachable from the selected root and compared it with the checksum in the page above, and the root with the one in its slot. The sizes in the header were compared too; the counts of regions must give the length of the file, or redb computes them from it. By H1 the bytes that these checksums cover are those that were written for that commit, and by lemma 1 no later read gives anything else.
- *With a sound table.* It says so itself, and by H4 it is the last one that was left. Only a store that had opened and met no error of the disk leaves one. So redb had opened successfully and the remembering disk had met no data I/O or comparison error through the final ledger sync. By induction its image held a commit. So by H2 the file, as its disk saw it, held a commit `n` when it was closed: the last one that was confirmed, or one that was being made, since a commit can also end without an error of the disk, for example in a panic that the program catches. The table has the checksum of each block that was read or written since the last full check. A block without an entry was not, so it is not reachable in `n`: the check read what was reachable then, and what became reachable later was written. The first read of every other block is compared with its entry. So `I` holds `n`.
- *With a suspect table (D138).* That is every other one, and again the last one that was left (H4). Let `e` be the first error of that disk, and let `J` be the image that its checksums describe: in each block the last value written, or else the first one read, or else the one in the table with which it opened. The call that ended in `e` was a comparison, a read or a question for the length. It wrote nothing, and all writes before it were carried out. By lemma 1 the run up to `e` is a run on an honest disk, and to stop there leaves `J` on that disk. That is a crash without a lost write. Such a table is left only if redb had opened the store or the opening had a table itself. In both cases the image held a commit when the session began, by the full check or by induction. So by H2 `J` holds `n`, the last commit that was confirmed, or the one that was being made. The file was synced before the table was written, so no write is lost later. The same holds, without any `e`, for an opening that had a table and failed for another reason, for example on redb's lock.

  A block without an entry was never seen, so lemma 1 leaves its content in `J` open: the statement holds for `J` with any bytes there. In particular it holds with the bytes that the next opening finds. The pages of `n` all have entries, as above. A half-written commit may name an unseen block. If redb selects that commit and its checksums hold with the bytes that are there, these are the intended ones by H1, and redb opens it. If redb does not select it, or a checksum does not hold, redb opens `n`. A valid commit need not be the selected one. redb first writes the new slot and makes it the primary with a later write. If it stops in between and the primary is marked as two-phase, as after each clean close and each repair, redb keeps the primary (H2), whichever kind of commit was being made.

  Before the table is removed, the next opening compares the length and every block with an entry with `J`. A difference is an error, and the table stays. Otherwise each of these blocks was read once with the content of `J`, and lemma 1 with these first reads makes `I` equal to `J` there. So the opening gives one of the two commits, and a block that reads differently later is an error. If the opening ends in an error or fails, it leaves a suspect table again, for the same `J` or for one that redb's repair has reached from it, and this case applies again.

  This speaks of the bytes that were read, not of those on the disk. A read can return the right bytes once although the disk holds others. A kill after the removal of the table is a crash on `J` only if the disk keeps what the comparison read. If not, the next opening is one after a crash with a damaged file (limit 1 below). ∎

**Witness and publication order.** In the table case choose the previously witnessed bytes for the blocks lemma 1 left arbitrary that have an entry. In the full-check case rely on redb 5.0.0's verified root selection and traversal (H2). [Opening](../../crates/deve-ledger/src/store/lifecycle.rs) checks bytes 12–23 of the header for this builder's three fixed sizes and remembers the entire first block. Without a table at the start, only success of `create_with_backend` gives permission to leave one, and earlier redb cleanup cannot publish one. An opening that consumed a table also puts one back when it fails, unless a write, a resize or a sync failed, redb asked for something impossible or the thread is unwinding. redb locks the file before its first access and the lock lasts until the inner close, so after an error of the disk the file is still ours. If redb did not get its lock, the publication lock still keeps other writers out, and redb read and wrote nothing. A partial or unreadable table contributes no entries to the full check.

As in S1, this uses one store directory per ledger, working file locks, atomic same-directory rename and the specified durability of file and directory syncs. The directory publication lock serializes openers through acquisition of redb's lock. The data-file lock excludes another owner from a successful probe until close. With that lock held, close syncs the ledger before [publishing the table](../../crates/deve-ledger/src/store/guard/table.rs). A crash before rename leaves at most an ignored temporary file. After rename either the complete table or no table survives. At the next open the old name is durably absent before any ledger write. A crash before that point leaves the ledger unchanged. A deliberate file replacement outside the protocol can invalidate freshness even with checksums.

In redb 5.0.0, `db.rs::close_database` finishes the allocator work before `page_manager.rs::close`. The latter calls `flush_shutdown_header` when it has the writer lock and the allocator record was saved, then closes storage even on error. In `cached_file.rs` the I/O gate rejects new accesses and drains the old ones before calling the backend's `close`. Only cache disposal follows. Our backend syncs the ledger and attempts publication before the inner file releases its locks. An application-level stop, for example a missing row in a well-formed database, can still leave a table. It witnesses the physical image only. Opening with it leaves all logical checks in force.

**Theorem (two answers).** Let H1 to H4 hold, and let the store be open with content `C_k`. Every call that is answered has the answer of a sound store with content `C_k` to the same calls on the same schedule. Every other call ends in an error.

*Proof.* Let `e` be the first error of the disk. A call that is answered asked after its last access to redb whether there was an error, and there was none (H3). So all its accesses came before `e`, its snapshot and its commit included, even if the answer itself went out later. They belong to a run on an honest disk that holds commit `k` (lemmas 1 and 2), and no commit had failed until then. So its answer is that of the sound store (H2). ∎

**The theorem speaks of one open store.** It promises nothing about the next opening, which may select an older commit after a crash (limit 1 below). The exception is a table: with one, also after a reported fault, lemma 2 rules that out as far as H4 holds (limit 7).

A commit that ends in an error may have happened or not, as today.

**First error.** The writer and all readers share [`Stop`](../../crates/deve-ledger/src/store/stop.rs) with the backend. Its first disk failure rejects future admissions. A call in flight cannot turn a swallowed failure into an answer, even when redb reports only `PreviousIo` on close. A typed backend marker carries a comparison failure through redb's storage and commit errors. An OS I/O error retains its kind and any errno. This includes `InvalidData` from the file itself. The lock and close operations still release resources.

**H3 in the product.** Admission here means access to stored data. Metadata such as the repository pin, argument validation and shutdown need no new admission. These are the paths in [the store](../../crates/deve-ledger/src/store/) that the joint review asked to see.

| Path | Error boundary |
|---|---|
| `mod.rs::run_read`, `identity.rs::run_identity_read`, `reader.rs::read_txn_with` | Check the shared stop before starting. An existing Reader also checks on each admission. Identity lifts its store errors out of the identity result. All three pass their result to `Stop::read_result`. It puts the first disk error in the place of a success or of an error that redb reports after a failure, keeps an earlier concrete error, and latches corruption. The `at_cut` callback must propagate storage errors. |
| `commits/delivery.rs::advance_delivery` | An admitted read may still lose its result to the final disk check. N1 keeps proposed changes private until `Reader::read` returns success, preserving the caller's position and visible heads on every error. |
| `settlement.rs` and `command.rs` | `begin_settlement` checks admission before even a repository mismatch. The transaction returns through `finish_write`. This includes the early answers after an abort, to a repeated request or for a refusal that is not recorded: they confirm no new change and pass the same last question. Every transaction error stops the store and clears hot replicas. [Control](../../crates/deve-core/src/command/control.rs) propagates failed membership and preview reads. A failed trial keeps its error even if restoration also fails. |
| `rebuild.rs::rebuild_online` | Check the result against the disk stop. Both commit errors and corruption trigger `write_exit(true)`. After commit any reload error stops the store. A deliberately injected ordinary refusal before commit can leave the earlier state available. |
| `lifecycle.rs::recover` | A fresh stop checks the binding and primary tables, the same rebuild, and explicit close on success. An error returns immediately and drops the database. Recovery never returns a handle. |

**Proposition 3 (what no check of the file can see).** Let a checker look at the file only, and accept each file that the store may leave behind. Then it accepts the file as it was after an earlier commit.

*Proof.* It is one of those files. ∎

So freshness needs a witness outside the file. After a clean close the table is one, against a file that was put back alone. Against a directory that was put back whole it takes a peer or the host's journal. D111 already asks for one: a device restored from an old backup must not go on signing.

**Prior art.** Checking an untrusted memory with a small trusted one is a known problem ([Blum, Evans, Gemmell, Kannan and Naor 1994](https://link.springer.com/doi/10.1007/BF01185212)). Here the trusted memory may be as large as 1/256 of the other, so the simplest form will do: a checksum for each block.

## What it replaces

- **D78's three answers become two** for faults of the disk: the right answer or an error.
- **S1 §9's sentence** "Damage that stays in range cannot be detected without re-validation" gets its limit: damage by the disk is detected when it is read.
- **R3-B1 closes for the disk.** Step 2 of the one-replica work stays parked for its other reason: memory is measured first (D110).
- **The oracles can go later, not with this:** `pre_d78.rs` in both crates also carries a comparison on sound inputs. That is first replaced by an independent reference on the graph, and the row deletions that matter by direct assertions.
- **What stays:** the counts at open, and that a missing row for a key known to exist is an error. They cost nothing and catch bugs.
- **A switch for the embedded runtime.** ADR 0027 needs that nothing is written after a panic. That is the state *off*.

**What is given up.** For a derivation fault, a bug in our writer, no promise about reads remains. Today's promise there was the old implementation's answer, right or wrong. The tests that compare the derived tables with a rebuild keep guarding the writer.

## What stays open, by its nature or by choice

1. **Freshness after a crash.** This covers a kill before a store that reported a fault could leave its table, and a kill during a later opening if the disk gave the right bytes to the comparison and does not hold them (D138). redb commits with one sync. After an unclean stop it cannot tell a damaged last commit from an unfinished one, and goes back to the commit before. With the product's page cache it did so in the experiment for every lost write of the last commit, and for 8 to 11 of 137 flipped bits. The device then lacks a commit that it had confirmed. Two-phase commits cost one more sync each, and turn lost and damaged pages into errors. A lost header still goes back, and so does one flag in it that no checksum covers (byte 9, bit 0).
2. **Repair.** The store says that it is damaged, and does not mend itself. A repair would write a new file from the primary tables, or fetch from a peer. Neither exists.
3. **Harmless damage is refused too.** A block is checked as a whole, so a flipped bit in the unused end of a page is an error as well: 376 of 548 flipped bits in the closed file, against 209 for the patch. After a report such damage keeps the store closed, and so does damage in a page that no commit uses any more (D138).
4. **Pages nobody reads** can rot unnoticed until they are read.
5. **Memory that goes bad** is not covered: a page in redb's cache, or the table itself.
6. **Two faults during one repair can close a sound store.** redb's repair may read a block that has no entry, because a half-written commit names it. If this first read gives wrong bytes, their checksum is remembered. redb drops that commit, which was never confirmed. The wrong entry goes out with a table if all of the following holds. The opening had used up a table. redb has not written the block again. The opening then ends in one of the errors that leave a table: a changed block, a changed length, a failed read, or a failure without an error of the disk. And the ledger can be synced and the table written. Each later opening then refuses the block although it is whole. No data is lost, and the guide's way out opens the store. An opening that had no table to use up, as after a crash, leaves nothing when it fails, and the next one starts from the file alone. If the opening succeeds, with or without a table, the entry stays until redb writes the block again, also across a clean close. Until then `deve check` refuses, and so does an opening that has to compare. No code is added for this.
7. **A disk that gives back a former part of `ledger.sums`** (H4). A fault early in an opening leaves a suspect table with the same checksums as the sound one before it. If the disk later returns the former last sector, the table reads as sound. The next opening then does not compare, and redb may start without meeting the page that was reported. An answer is still the right one or an error, since every read is compared with the same checksums. But the store no longer refuses each time. If that opening is killed there is no table any more, and the next one is one after a crash (limit 1). So is an opening whose table reads as a bad one. Comparing every recorded block at each opening would do without the mark, and so without this case. It is not done, because each opening would read the whole file, and its time would grow with the store.

## Alternatives

| | Verdict |
|---|---|
| **A patch of redb that checks each page against its parent** (the first version) | It refuses less harmless damage, and needs no table. But it covers only the places that were found. A page that a transaction wrote and reads again has no checksum yet: of 276 such faults 22 gave wrong answers, and all 22 were committed with a fresh, valid checksum. redb's own walks (freeing a table at each commit, rebuilding the allocator, compaction, multimap tables) read past the check. It is a fork to maintain, and each new version of redb would have to be searched again |
| **redb's full check at open alone** | It sees nothing afterwards: under an open store the same 992 wrong answers as today |
| **The remembering disk without `ledger.sums`** | Simpler by about 60 lines and one file. Each open then walks the whole file, which on iOS is each resume (ADR 0027). On the store of spike 2 the repair after a kill took 14 s in a container ([K6](2-p2d.md)). It would also lose the witness of the last commit |
| **Checksums inside the file, beside each block** | Changes the file format, and does not notice a lost write |
| **Row counts per group or per table** | A count stored beside the rows can be lost or stale with them. It covers one table at a time and needs a proof for each caller |
| **A promise per call site** (P5's suggestion for R3-B1) | Keeps today's faults and the old implementations as oracles |

## Decisions of the owner (D119)

1. **The rule.** Two answers for faults of the disk, with the three kinds of fault as above. It amends D78 and S1 §9. *Recommended.*
2. **The mechanism.** The remembering disk, with `ledger.sums` beside the closed store, and an open that is refused when the two do not match. It amends S1 §1. *Recommended.* D138 amends it: a store that met a changed block leaves the file too. It replaces the fork of redb that the first version proposed; nothing public is needed.
3. **Freshness after a crash.** *Recommended:* decide it together with D111's backup gate, since both need a witness outside the file. Until then it is a known limit.

### H3 in the ledger (P5, 2026-12-25)

At `6cc988331` a rebuild discarded an error decoding an existing generation and returned success. A missing counter or table is still allowed. At first a malformed value failed before any table was dropped, online and in `recover_derived`. Since `10a35782b` it is replaced by a fresh generation, since the rebuild exists to mend derived rows. An error of redb on that table still ends the rebuild. With a missing height interrupting the control walk, asking the same closure about its own head then succeeded. That query now returns `StoreStopped` on every subsequent call. The command propagates the first error. Its sole production caller in `deve-core/src/command/control.rs` already returns on failure. The separate case of a failed trial and a failed restoration was fixed in `471a34995` and passed at the baseline.

On macOS arm64, `cargo test --locked -p deve-ledger --features store,testkit --test command --test integrity --test store_reference -- failed_control_membership rebuild_propagates a_failed_restoration group_e_` passed all seven cases before that change, including the four recovery controls.

## The work

- **Code:** the disk as a module of `deve-ledger`, between redb and the wrapper that the tests use to inject faults, so that it sees them. What it finds itself is `StoreCorrupt` at every place where it comes out; an error of the file below keeps its class. `recover` uses it too. A store that is being made uses it without a table, and an old table is removed, durably, before the store gets its name.
- **H3 in our code,** from the reviews: `rebuild.rs` drops an error of redb when it reads the generation, `command.rs` can lose the first of two errors, and a membership question of the cut cannot be asked again after an error. Each is fixed or shown harmless.
- **Test:** the experiment as a normal test: flipped bits, lost writes and pairs of them, at rest, under an open store and inside a transaction, for all questions and one write, and a damaged, unreadable, missing or foreign table. A full disk stays the cause when redb drops the first error. Each bit of the header's first 32 bytes. After every refused open, a second one. Each outcome is the sound answer or an error. **Negative control:** without the disk it must find wrong answers.
- **A sound store is never refused:** both crates' tests on it. Ten of them change the closed file with redb alone; they must take the table away with it.
- **Crash tests:** a kill at each step of opening and closing. The table is there only after a complete close, and a failure to write it costs a full check and nothing else.
- **The guide** (`host.md`): the new file, a backup into an empty folder, and the way out above.
- **Matrix:** a row for a damaged page under the host, which reports `StoreCorrupt` and closes that instance.
- **After a report (D138):** a row for a store that stays closed, and the tests [below](#d138-2026-12-26).
- **Measured once, at acceptance:** the memory of the table, a commit, an open and a close.
- **Review:** cross-model, of the code with the proofs beside it (D118).

## Implementation checks (macOS arm64, 2026-12-25)

**Negative controls.** On `6cc988331`, changing one bit of a recorded receipt's digest returned `RequestConflict` for the original request. Changing header byte 10 did not cause the required refusal. The two tests in [damage.rs](../../crates/deve-core/tests/commands/damage.rs) failed before the fix and pass with it. In a second control, temporarily skipping the remembered-block comparison in the test build made the real IPC reader receive a JSON result of `RequestConflict` instead of `StoreCorrupt`. Restoring the check restored the expected failure of the read. No comparison switch remains.

**Disk and transaction.** The normal tests use a small synthetic signed history and two different 4 KiB blocks of its last edit. Each block is unchanged, has a bit flipped or is put back to its previous contents. Each of the eight nonempty combinations gets 32 fresh first calls, both before and after open. These are the four product queries from the experiment, a scan of each of 27 tables including `meta`, and one signed write. There is also a sequence on one handle. Each successful answer is compared immediately. On restart the observed rows must all fit the same allowed commit. Missing and unreadable tables, corruption of the table alone and together with a page, and an older backup put over another close are covered. Each bit in header bytes 0–31 is tried with a table, without a table and on the file as it stood after a commit before closing. A refused open is tried again.

The [testkit probe](../../crates/deve-ledger/src/store/damage.rs) sets redb's cache to zero in its thread for the cold cases. It records a write if any block it touches is read before the next sync. An intervening overwrite can hide the injected fault. On this fixture there were 35 such writes. It tries a bit flip and a dropped write at each, also scheduling a second fault on the next write. Stopping on the first fault can prevent the second. The test checks that paired injections actually occur. This exposed `PreviousIo` on close. The tests now check the first cause on close as well as on the failed operation, including a full disk. The regression suite uses these bounded cases. The 1,419 files belong to the earlier experiment.

**Crash and host.** [The kill driver](../../crates/deve-ledger/tests/crash/tests.rs) checks the file names, the need for a full scan and all table rows after SIGKILL at nine points from reading the old table to syncing the new name. Creation also starts with a stale table. A failed table write still leaves the committed data. The required `ipc_damaged_page_stops_host` row is due by P8, the phase exit. It changes a stored receipt after the host is ready. The caller gets `StoreCorrupt`, the queued writer gets `StoreStopped` with that cause and both connections close with 1011. After the instance stops, undoing only the injected bit shows the original receipt and no queued write.

**Targeted runs.** The following commands reproduce the main checks. The old raw-edit fixture failures were observed before adapting them. The initial broader reference run was interrupted in unrelated P3 order shards after those failures had been recorded. Its affected cases were rerun with the fixes, including all three hot budgets. The fixture making a pre-P5 inspection now inspects a copy. Backups in host tests restore both files in place.

```sh
cargo test --locked -p deve-ledger --features store,testkit,store-metrics --lib --test store_reference --test derived_tables --test crash --test integrity --test command --test hot -- store::guard:: derived_ store_cases::lifecycle:: reachability::queries::group_c_unknown reachability::recovery::group_e_ settlement::storage:: crash_checksum crash_repair_modes crash_create failed_control_membership rebuild_propagates a_failed_restoration
cargo test --locked -p deve-core -p deve --test commands --test ipc_fatal --test ipc_commit_errors -- damage:: ipc_damaged_page_stops_host ipc_redb_corruption_stop ipc_commit_error_
cargo test --locked --config profile.test.package.redb.debug-assertions=false -p deve-core -p deve --test commands --test ipc_fatal -- damage::faults_ damage::a_changed_receipt damage::a_bad_page ipc_damaged_page_stops_host
```

At the first implementation, the first selection passed 117 checks. The second passed 10 damage tests and six IPC tests. The third omits redb's debug-only page walk and passed six checks. The full-disk creation test also passed with that walk off. In separate, partly overlapping selections, 19 host, wire, CLI and restore tests passed, as did eight lock, shutdown, panic and restore checks. The ignored real no-lock filesystem case needs `DEVE_NOLOCK_DIR` and was not run.

### Joint review follow-up

The first review covered `6cc988331..4bffb5bfd`. It could not verify all the H3 paths listed above from the excerpts. The [rebuild test](../../crates/deve-ledger/tests/integrity/checks.rs) now checks both a `counters` table of another type and a missing primary frame. Each returns the specific corruption before commit. Store reads, a previously acquired Reader, identity, delivery, settlement and another rebuild then stop. Two fresh offline recoveries each see the original defect even after a table was published.

Two testkit controls failed against `4bffb5bfd`. A dropped write at offset zero had no effect and reading the second block of a crossing write missed that write. Both are now covered. The fixture has one transaction header write. Dropping it is tested separately, including a file copy taken before close can rewrite the header. For that copy, with its only new header missing, each successful read must agree with the previous commit across all 27 tables. The ordinary close may also leave the new commit. An error is allowed in either case. A separate check compares the bytes at table publication with those after close and tests both directions of a mismatched backup.

[The permanent negative control](../../crates/deve-ledger/src/store/requests.rs) sends two copies with the same single changed bit through the same receipt lookup. Bare redb gives a false `RequestConflict`. The guarded path refuses the damage. Bare redb is confined to a separate file in the unit test. A synthetic zero digest tests rejection of the unseen marker at the comparison boundary.

**Resize cost.** In redb 5.0.0, `page_manager.rs::grow` requests at least twice the usable size while there is no full region, then fills the trailing region or adds a region. Under ordinary shrink policy `try_shrink` needs roughly half the last region free at its end. A ledger extension does not imply one reallocation per page. The vector still requests exact growth and releases spare capacity on shrink. [The capacity test](../../crates/deve-ledger/src/store/guard/tests.rs) checks retained payload on the pinned toolchain, including repeated changes around 262,144 blocks. Reallocation may copy the whole vector. There is no amortized cost claim for arbitrary grow/shrink sequences.

The two commands below passed on macOS arm64, 26 checks and one check respectively. Repeating both with `--config profile.test.package.redb.debug-assertions=false` passed the same cases. The host regression `ipc_damaged_page_stops_host` also passed directly after the probe changes. Targeted formatting and clippy checks passed, including the ledger library with only the `store` feature.

```sh
cargo test --locked -p deve-ledger -p deve-core --features deve-ledger/store,deve-ledger/testkit,deve-ledger/store-metrics --no-fail-fast --lib --test integrity --test commands -- store::damage:: store::guard:: bare_redb_returns checks::integrity_i5 checks::rebuild_propagates damage::faults_inside damage::a_whole_foreign damage::a_changed_receipt --nocapture --test-threads=2
cargo test --locked -p deve-ledger --features store,testkit,store-metrics --test store_reference -- a_full_disk_during_initialization --nocapture --test-threads=1
```

Matrix lint checks the binding only. For `B` ledger blocks, the checksum payload is `16 × B` bytes and the file holds `16 × (B + 1)` bytes including its checksum. This excludes allocator overhead, temporary resize space, I/O buffers and scratch for unaligned requests.

### The old-store check, 2026-12-25

Qwen4-Max via Qoder (xhigh requested) read the code and its H1–H3 arguments together, including the follow-up through `c54e15564`. The reviewer found no remaining blocker in the supplied code under those hypotheses. The review was static. Resource and environment checks need execution. On macOS arm64, `check --no-reuse --row ipc_damaged_page_stops_host` ran the required host case at that commit. An independent read checked the one binding, pass record and JUnit report.

The wider Linux arm64 run exposed a mismatch in P4b's pre-P2b fixture. Repeating it on macOS gave the same `StoreCorrupt`. It had put a pre-P2b database next to the new store's checksum table. The test now checks that this pair is refused and both files remain byte-for-byte intact. It then installs the old database without a table for each of the three original opens. They must give `DerivedMissing` and preserve every table, row and other file, as in [P4b](2-p4b.md). The redb open itself succeeded in these cases. Closing it adds the new checksum file. The 15 initialization tests and `cargo clippy --locked -p deve --all-targets -- -D warnings` passed on macOS arm64. This changes the test alone.

### Execution and resource check

On 2026-12-25 at `8c94520ae`, macOS arm64 passed 2,064 tests with 31
ignored in the command below. On Linux arm64 the same packages at
`c54e15564` had 2,063 passes, one failure (the old-store fixture above)
and 31 ignores. At the fix, the Linux library selection passed 375 with
two ignored, including the repaired fixture among the passes. A separate
selection of 50 named tests for [P8](2-p8.md#execution-of-the-cited-tests)
passed. The selections overlap the wider run. Each platform also ran
`check --no-reuse --row ipc_damaged_page_stops_host` at the fix. An
independent check bound each result to its sole test and JUnit report.
This leaves the full integration gates to run.

```sh
cargo test --locked --no-fail-fast -j 3 -p deve-ledger -p deve-core -p deve \
  --features deve-ledger/store,deve-ledger/testkit,deve-ledger/store-metrics \
  -- --test-threads=4
```

The resource probe ran once on macOS arm64, AC, low power mode off.
Two release builds of the ledger with `store` alone each opened a
fresh clone of spike 2's 1,140,854,784-byte ledger without a table
(SHA-256 `e7092df53afea7ae2d5a3976804d152c05077c7141169a3eb90a9a60a390f8f7`).
Each used default options, closed, reopened and delivered S2's first
355-byte frame. The operation went from absent to newly admitted.
It was still admitted on the next open. Times are in ms, from entry
to return of each call. The earlier build ran first.

| Operation | Before, `6fb684615` | With D119, `8c94520ae` |
|---|---:|---:|
| First open, no checksum file | 88.391 | 3,584.981 |
| Close without delivery | 18.344 | 31.672 |
| Open after that close | 26.819 | 95.397 |
| Deliver | 8.187 | 8.656 |
| Close after delivery | 12.859 | 29.698 |
| Open after delivery | 25.744 | 94.947 |
| Final close | 13.154 | 30.825 |

There were 278,529 blocks. The payload occupies 4,456,464 bytes. The
file had the expected 4,456,480 bytes after each close. An independent
reader checked its trailing checksum and all 227,938 remembered blocks
at the end. The other 50,591 entries were unseen. Each open left
the table absent and each close left no temporary file.

The increase in live allocations across the second open was 50,414,454
bytes before and 54,871,205 after, a difference of 4,456,751. Across
all calls the respective peaks were 50,823,119 and 74,471,935 bytes
counted through Rust's global allocator. The process peaks reported
by `/usr/bin/time -l` were 68,698,112 and 190,693,376 bytes RSS.
The allocator counts requested sizes. They exclude allocator overhead,
other mappings and the file cache. The first open with D119 had to
check the file in full. These single observations give no latency
percentile or host memory bound. A post-crash open on the final host
needs its own measurement.

### After a reported fault (D138)

A store that reported damage does not go back to an older commit by itself.
Before D138 it could. The disk was off, so the close left no table, and the
next opening took the damaged last commit for an unfinished one. In a probe
with a small redb cache, 31 of 32 blocks whose damage the running store had
reported cost the confirmed commit this way, and `deve check` passed on all 32.

**The rule.** The close leaves the table if the first error of the disk
changed none of the remembered checksums.

| First error of the disk | Table | Why |
|---|---|---|
| A block or the length differs from what is remembered | yes | The comparison comes before any change of the checksums. They still describe the file as it should be |
| A read, or the question for the length, fails | yes | The same holds. A sector that fails today and gives other bytes tomorrow would otherwise cost the commit. If the fault passes, the next opening finds all as it should be, and this has cost one pass over the file |
| A write, a resize or a sync fails, a full disk among them | no | The block may hold the old bytes, the new ones or a part of them. A table would refuse a store that is whole. The next opening checks the file. If nothing else is wrong with the disk, it goes back at most over a commit that nobody confirmed |
| A thread is unwinding, or redb asks for something impossible | no | Nothing is known about the program |

D138 names the first row. The second goes one step further, for the same
reason and by the same proof.

- **An opening that fails** leaves a table after such an error only if it had
  one itself. It has consumed it, so it puts back what it knows. It does the
  same if it fails without an error of the disk, for example because `deve
  check` took the lock in between. Without a table, nobody has checked the
  file yet, and one would let the next opening skip the full check.
- **The ledger is synced first,** as at every close. If the sync fails or the
  table cannot be written, there is none.
- **The table says how it was left.** A store that had opened and met no fault
  of the disk leaves a *sound* one. Everything else that may leave a table
  leaves a *suspect* one: a fault, or an opening that did not finish. The last
  checksum of a suspect table covers a mark as well, so the file does not grow.
  That a table is not read as one of the other kind needs H1 and H4: the disk
  must not give back the last sector of an earlier table (limit 7).
- **The next opening compares before it removes a suspect table.** It compares
  every recorded block, and a difference leaves table and ledger untouched.
  redb alone would not do: it may load its allocator state and start without
  the damaged page, or a kill could come after the table is gone and before
  redb meets the page. `deve check` and `deve recover` refuse as well.
- **The flags of redb's header play no part.** The first version of this rule
  read them, and took the header of a clean close as proof of one. A fault
  early in an opening leaves that header too. In the other direction the rule
  now does less. A sound table can lie beside a header that asks for a
  recovery, for example if a caught panic leaked a transaction. The first
  version compared such a file too. No fault was reported there, so damage
  that comes later and a kill during the next opening are the case of an
  unclean stop without a report, below. A probe on 2026-12-27 reached this
  state in `ExclusiveWriter`, the mode that the store uses. It caught a panic
  over a live transaction and closed the database without an error: the flag of
  the recovery was set, and the table was sound. The next opening ran redb's
  repair with the checksums at hand. A damaged block that it read ended it, and
  the table came back suspect. The program `deve` does not reach the state. Its
  panic hook ends the process, and a store that is dropped while its thread
  unwinds leaves no table. A program that catches the panic and goes on with
  the store does. No test of the suite covers it.
- **If the bytes are right again,** the store opens with its last commit.
- **What it costs.** One pass over the file and a buffer of 64 KiB, at the
  first opening after a report or after a failed opening. A clean close costs
  nothing more. Damage in the unused part of a page, or in a page that no
  commit uses any more, keeps the store closed, although no answer would have
  been wrong. The way out is above.

**What stays as it was (D119 (3)).** A kill between the report and the end of
the close leaves no table. The same goes for a table that cannot be written or
read back, or whose removal cannot be synced, and for an unclean stop without a
report. The
next opening is then one after a crash. The comparison sees the file as it is
at that moment: a page that goes bad later, or that was read right only once,
in an opening that is then killed, is such a case too.

### Checking a stopped store without changing it

D117 G5 and D135 add `deve check --store <dir> --repo <hex>` on Unix.
Check the recorded blocks and the selected commit on a private copy.
Leave the original files in place on success and on every refusal.
The command needs no host, device, journal or wire change. Both flags
are required. It follows the offline text and exit conventions of
`recover` without giving recovery advice. Exit 0 means the check
completed, 1 a refusal and 2 a usage error.

**Lock order.** Take a nonblocking shared lock over the whole ledger
through redb's own file backend. Probe the existing publication file
with a shared lock and release that probe immediately. No lock file is
created. A writer already past its database lock excludes the first
step. A writer between its earlier probe and real lock still holds the
publication lock and excludes the second. A later writer, including
one that has to create the publication file, cannot pass its exclusive
range probe. The checker never waits while holding one lock for the
other. The ledger descriptor lives through the copy's close. This
relies on the same working file locks and stable store names as D119.

**One image.** Read the header and table under those locks. A missing
table leaves only the header known. A present unreadable or invalid
table refuses the diagnostic, even when an ordinary open would fall
back to a scan. Read every source block in order and check each known
sum before copying that block. The same read records each unseen sum.
Check the final length. Retain that one vector for the copy, with no
publication directory. Under H1 a later scratch read must therefore
agree with those bytes or with a later guarded scratch write, or fail.
The checksum payload costs 16 bytes per block plus a 64 KiB copy buffer.
The normal cache and redb's repair work are additional. The file takes
about one ledger of temporary disk space, including space for sparse
regions. No dependency is added.

**Private scratch.** The host layer uses its existing descriptor-relative
directory operations, file mode and ACL checks. It refuses a temporary
directory inside the store. It unlinks the empty file before returning
its descriptor to the ledger. The ledger also rejects a linked or
nonempty file. A process kill before unlink can leave an empty file.
No ledger bytes go into a named scratch file.

**What passes.** On that copy force redb 5.0.0's
`set_check_integrity_on_open(true)`. In redb's `src/db.rs` this runs
the committed-page check and can write allocator and repair state.
A read-only redb open skips that check. Read the selected commit, verify
the descriptor, pinned ID, schema, limits, required tables and the
frame and admission counts. Check the close too. This does not establish
the latest commit after a crash or verify every application-level
relation. In particular, compensating count faults can survive, as in
[STORE-003a](2-p8.md#execution-of-the-cited-tests).

**Control.** Skip a recorded block after the header, skip the full page
walk, or open the original normally. The respective tests must catch
the wrong success or changed original. Check a live host, the gap under
the publication lock and a crash. Compare the source with its complete
before image on refusals as well as successful checks.

On macOS arm64, the four product cases on the previous binary each
failed at an assertion after the CLI rejected the unknown subcommand.
With the change, all five new tests in `cli_recover`, the three existing
tests in that target, the 21 tests in `cli_frame` and 11 guard tests
passed. One guard test compares both a recorded and an unseen final
block against a raw image for 2, 15, 16, 17 and 33 blocks. Changing the
scratch copy after the transfer has to fail even for an initially
unseen block. The product cases also cover an opaque value damaged in
both commit roots with no checksum file. Formatting, the two crates'
host and Linux target clippy checks, the host binary's clippy without
the owner feature and the matrix lint passed. The new row is
`cli_check_offline`. Execution receipts and the joint review are
separate from these development checks.

### Offline check follow-up

On macOS arm64 at `1884dec4d`, `check --no-reuse --row cli_check_offline`
ran all five bindings. Re-reading the JUnit file confirmed the five
test names and its digest. In an isolated checkout the unmodified binary
passed before and after the controls. Each of seven single changes
failed an assertion on the product binary. They skipped a recorded
block, the committed-page walk, publication exclusion, repository or
schema checks, tolerated an invalid table or consumed it on the source.

Qwen4-Max through Qoder (xhigh requested) reviewed the code and the
D119 arguments together. The review accepted the lock order and
preservation argument under H1 to H3. Both `cli` and `host` are
Unix-only in `apps/deve/src/lib.rs`. The review did not establish
a specific exit code for every possible panic in redb.

A reader closing stdout used to leave only `Broken pipe` after a
successful check. The new regression failed on that diagnostic. Stderr
now distinguishes a completed check from a failure to print its result.
A second regression limits the child process's regular-file writes,
forcing a partial scratch copy and a refusal (`EFBIG`). This test
does not fill the volume. Other cases cover read denial on a present
table when permissions are enforced, an inconsistent block count,
damage with a valid table, an empty ledger and a concurrent reader.
The seven check tests, three other recovery tests, 21 CLI frame tests
and 11 guard tests passed. Matrix lint, formatting and both target
Clippy checks passed, including the host binary without owner features.

### Offline execution and failure controls (2026-12-25)

At `4a5d3225e` both macOS arm64 and Linux arm64 ran
`check --no-reuse --row cli_check_offline`. Each report bound the seven
distinct names to one JUnit file. A separate reader checked the source
commit, file digest and the individual outcomes. Both platforms also
passed the 11 guard, 21 CLI frame and 10 recovery tests. The seven check
cases are included in those 10.

Additional controls used disposable copies of generated ledgers.

- Linux ran the product as an unprivileged user against a read-only
  561,152-byte ledger. A private 8 MiB tmpfs allowed the check, a
  64 KiB tmpfs independently shown to be full when copying the input
  gave exit 1 and `StoreIo`, and the first mount allowed a retry. The
  directory contents, file identity, change times and digest agreed.
- macOS stopped the checker after observing the lock on a read-only
  1,140,854,784-byte ledger. A fixed delay in the first attempt had
  failed to establish this precondition. The open copy had no link and
  71,761,920 bytes. An exclusive lock on the original was still refused.
  After `SIGKILL` the lock was available, the scratch directory was
  empty, the original digest, inode, size, mode and change times agreed,
  and the product succeeded on retry.
- A separate macOS caller of the product library passed unlinked files
  at lengths 0, 1 and 65,536. An empty file worked even with its cursor
  beyond EOF. Each nonempty file was rejected, including the single
  byte with its cursor at EOF. The original stayed unchanged.

The final joint read of G5 and the D119 argument by Qwen4-Max (xhigh
requested) found no blocker in the supplied material under H1 to H3.
One suggested concern was checked separately. In Rust `&mut [0]` offers
one byte to `Read`. A two-byte input returned one and left one unread.
The review did not execute tests. These controls make no claim about
freshness, all business rules, hostile path changes or cleanup on a
filesystem that violates the lock and unlink assumptions.

### D138, 2026-12-26

The rule and its proof are [above](#after-a-reported-fault-d138). The change is
in `guard.rs`, in `Failure`, `new`, `read_blocks` and `close`, and in
`guard/table.rs`, in `Left`.

| Test | What it shows |
|---|---|
| `damage_the_store_reported_does_not_undo_a_confirmed_commit` | One bit flipped in each block that the last of four commits wrote, with an open store and a cold cache. 19 of 24 blocks are reported. For each of them the check, the recovery and the opening refuse twice, all before redb starts, and the table is not touched. With the byte put back all 27 tables have the last commit. With the table removed, all 19 openings succeed with the commit before |
| `a_report_without_a_commit_keeps_the_store_closed_too` | A store that opens after a clean close, commits nothing and reports a damaged page. Each of the 34 reported blocks closes it, also with redb's debug assertions off, where redb loads its allocator state without a walk |
| `a_fault_early_in_an_open_is_remembered_by_the_table` | A damaged block at rest whose fault comes in the opening. For 39 blocks the header is still that of the clean close, and for 4 with redb's debug assertions off. The check, the recovery and the opening then refuse twice and leave the table alone. The same with the first page whole again and another recorded block damaged: an opening beside a sound table does not meet 29 of these, and 35 with the assertions off |
| `a_table_that_no_sound_close_left_is_compared_before_it_is_removed` | redb on the guard, ended in five ways: a sound close, no access at all, a failed first read of an opening, a failed read after a commit, and a failed read inside redb's repair, after it has cleared the recovery flag and before its two-phase commit. After the last four each recorded block refuses if it is damaged, before the table is removed. During every read of that comparison the table has its own name, so a kill there cannot cost it. With whole bytes the store opens with its last commit, and its close is trusted again |
| `a_mismatch_adds_no_first_sight_of_another_block` | A read and a partial write over unseen and changed blocks leave the checksums as they were |
| `a_reader_that_takes_the_lock_during_an_open_costs_no_table` | A shared lock between the probe and redb's lock, for an opening and a recovery: `StoreLocked`, the ledger and all recorded checksums unchanged, the table now suspect, then the store opens |
| `without_a_table_after_the_report_the_next_open_is_one_after_a_crash` | A copy of the files between the report and the close, and a table that cannot be written: no table, and all 19 openings of each kind succeed with the commit before. This is the limit of D119 (3), so it passes without D138 as well |
| `a_failed_call_leaves_a_table_only_if_it_changed_no_checksum` | Each kind of call of the disk fails, in a store without a proof, an open one and an opening with a table, and with a sync that fails as well |
| `a_store_that_reported_damage_does_not_start_again` | The product binary: `repo status`, `host`, `check` and `recover` refuse twice with `StoreCorrupt`. With the right bytes the host starts and still has the receipt. Row `cli_damaged_store_stays_closed` |

**Five older tests said the opposite** and are turned round: two of the guard,
`faults_after_open`, `faults_inside_a_transaction_losing_each_header_write` and
`ipc_damaged_page_stops_host`. The older commit is now allowed only where no
table was left or no answer was given. `late_disk_failure_does_not_advance_delivery`
also checks which faults leave a table.

**Negative control:** no table after a mismatch, that is, `kept_the_sums`
always false. Five of the damage tests, three of the guard and both product
tests fail. With a table after *every* fault, `faults_inside_a_transaction`
(a full disk) and two guard tests fail. With none after a failed opening,
`faults_at_rest`, `faults_after_open`, the first test of the table and two
guard tests fail. The source was restored after each.

**Controls of the follow-ups.** The tests of `deve-core` ran with and without
redb's debug assertions, with the same result.

| Change | Fails |
|---|---|
| Nothing is compared before the table is removed | `damage_the_store_reported…`, `a_report_without_a_commit…`, `a_fault_early…`, `a_table_that_no_sound_close_left…` and `concurrent_partial_writes…` |
| The header decides instead of the table, as in the version before | `a_fault_early…` and `a_table_that_no_sound_close_left…` |
| A fault leaves a sound table | The same five as in the first row |
| A failed opening leaves a sound table | `a_table_that_no_sound_close_left…` and `a_reader_that_takes_the_lock…` |
| Every table is suspect | `a_fault_early…`, `a_table_that_no_sound_close_left…` and `a_reader_that_takes_the_lock…` |
| No comparison beside a header without the recovery and the two-phase flag | `a_table_that_no_sound_close_left…`, at the fault inside redb's repair, and `concurrent_partial_writes…` |
| The table is renamed away for the comparison and put back after it | Only `a_table_that_no_sound_close_left…`, at the name during the reads. Its version before that check passes, and so do all 15 damage tests of `deve-core`, which look at the table before and after a call |
| A failed opening without a fault puts nothing back (run on `1960519fa`) | `a_reader_that_takes_the_lock…` and a guard test |
| A mismatch keeps the first sights before it (run on `1960519fa`) | `a_mismatch_adds_no_first_sight…` |

```sh
cargo test --locked -p deve-ledger --features store,testkit,store-metrics
cargo test --locked -p deve-core --test commands -- damage::
cargo test --locked -p deve --test cli_recover --test ipc_fatal
```

On macOS arm64, test profile, on 2026-12-27: 861 tests of `deve-ledger` passed
with 18 ignored. The 15 damage tests of `deve-core` passed with and without
redb's debug assertions. 122 of `deve` passed with 2 ignored, in `cli_recover`,
`ipc_fatal`, `entry`, `host`, `ipc_resume`, `ipc_commit_errors`, `cli_frame`
and `cli_faults`. The counts of blocks are from this platform and this store.
Clippy for both targets and formatting passed. The matrix lint reports one
ambiguous quote, of the row `test_bench_wire`, which came with the merge of
`1852f6e3d`. Not run: the heavy suites, Linux, the workspace, and the new row
through `check`. The kill was modelled by a copy of the files, not by a signal.
The lock test takes the shared lock of `deve check` itself and does not run the
command. The two faults of limit 6 were not reproduced.

**After the third review** the code is the same but for a comment. The test of
the ledger that watches the name of the table is new, with its control. The
tests of `deve-ledger` and the damage tests of `deve-core` ran again with the
counts above, and so did both clippy runs and formatting. The tests of `deve`
did not. Two probes ran once and are not in the suite. The leaked transaction
is [above](#after-a-reported-fault-d138). The other one broke every row of
`heights` in the store of `ipc_corruption_stop`: `deve check` passed before the
host started and after it had stopped with `StoreCorrupt`, and the test then
shows that one `deve recover` mends it. This is why the guide sends such a
store to `deve recover` and not round again. Limit 7 was not reproduced.
