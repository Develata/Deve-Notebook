# What a damaged store may answer

- **Phase:** 2. It would land as a part of its own after P6's step 1, and before P8's phase exit.
- **Status:** a proposal of 2026-12-24, second version, for the owner. Nothing of it is built in the product. The first version patched redb. Two cross-model reviews found that such a patch leaves ways past the check, and that the theorem was wrong as stated ([record](../research/2026-12-24-damaged-store/reviews.md)). This version has another mechanism, and its proofs have not been reviewed.
- **It would amend:** the error rule of D78 (`2-p5.md`, "Errors on a damaged store", accepted in D79) and one sentence of S1 §9 (`2-s1.md`).
- **Evidence:** [the experiment](../research/2026-12-24-damaged-store/README.md), on `be8fd7c13` with redb 5.0.0.

## The result in short

- **Today a damaged page gives wrong answers without a word.** Of 1,419 damaged files, today's code answered at least one question wrongly on 655. When the damage came while the store was open, on 992.
- **The remedy sits below redb, not inside it.** Our storage backend remembers a checksum of each block that the process has read or written. A block comes back as it was, or as an error. redb is used as released.
- **Then the disk is an honest one,** as far as any program above it can tell, and one check of the whole file is enough: nothing can change behind it.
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

- For each block of 4 KiB it keeps the checksum of what this process last wrote to it, or, if it never wrote, of what it first read from it.
- A read whose checksum differs is an error of the disk. redb then refuses every later call on that handle, commits included (`CheckedBackend`, `PreviousIo`). The store reports `StoreCorrupt` and stops, as today.
- **Opening makes sure of the first reads,** in one of two ways:
  - **After a clean close** the table of checksums lies beside the store, in a file `ledger.sums` with a checksum of its own. It is written as the last act of the close. Opening reads it and removes it, durably, before anything else, so a crash never leaves an old one. A table whose entry for the header block does not match the file belongs to another file or moment, and is ignored.
  - **Without a table** redb checks the whole file once (`set_check_integrity_on_open`). After a kill it does most of that today.

| | |
|---|---|
| Stored bytes of the ledger | unchanged; one new file beside it while the store is closed |
| Code | about 180 lines of ours in `deve-ledger`; no change to redb and no new dependency (the prototype uses SHA-256, cut to 128 bits) |
| Memory | 16 bytes for each block: 4 MiB for a file of 1 GiB |
| Work | one checksum for each block that redb reads from or writes to the file; nothing on a hit in redb's cache |
| Open after a clean close | the table is read: 1/256 of the file |
| Open after a kill | about what redb's repair costs today |

Neither time nor memory was measured (D68).

## Why it is enough

**Setting.** A program (redb, our code, its caches and threads) sends reads and writes of blocks to the disk. An **honest disk** with the image `I` answers a read of block `b` with what the program last wrote to `b`, or with `I(b)`. A real disk may answer anything, at any time.

**Hypotheses.**

- **H1 (checksums).** Among the blocks and pages that occur in the run, no two different ones have the same checksum. It holds against accidents, not against someone who edits the file on purpose.
- **H2 (redb).** On an honest disk whose image holds a commit of the store with content `C_k`, meaning that every page reachable from its root is as it was written, redb answers and commits as on a sound store with content `C_k`. This is redb's own correctness; it does not depend on what lies in unreachable pages.
- **H3 (errors absorb).** Our code never turns a storage error into an answer.

**Lemma 1 (a disk that remembers is honest).** Up to the first error, every run on the remembering disk is a run on an honest disk, with some image `I`.

*Proof.* The calls reach the disk one after the other, by its lock. Let `I(b)` be the first value read from `b`, if `b` was read before it was written; otherwise any value. By induction on the calls, a read that is answered has the checksum of the last value written to `b`, or of `I(b)`, and by H1 it is that value. ∎

Nothing is assumed about the program. That is what the patch could not have: it had to find each place where redb reads.

**Lemma 2 (opening fixes the content).** If the store opens, the image `I` of lemma 1 holds a commit of the store, with content `C_k`. With a table, it is the commit that was the last one when the table was written.

*Proof.* Without a table, redb's full check has read every page reachable from the root and compared it with the checksum in the page above, and the root with the one in its slot. By H1 these are the pages that were written for that commit, and by lemma 1 no later read returns anything else. With a table, each entry is the checksum of what the previous session's disk held for that block at its close, and the first read is compared with it. So on the blocks of the table `I` is the image of the previous session at its end, whose content was `C_n`. A block that is not in the table was neither read nor written since the last full check, so it is not reachable in `C_n`. ∎

**Theorem (two answers).** Under H1 to H3, once the store is open with content `C_k`, every operation gives the answer that it gives on a sound store with that content, the same calls and the same schedule, or an error.

*Proof.* Up to the first error the run is one on an honest disk (lemma 1) that holds `C_k` (lemma 2), so its answers are those of the sound store (H2). From the first error on, redb answers with errors only, and by H3 no answer is made of one. An operation that was already answered from memory at that moment falls under the first case. ∎

A commit that ends in an error may have happened or not, as today.

**Proposition 3 (what no check of the file can see).** Let a checker look at the file only, and accept each file that the store may leave behind. Then it accepts the file as it was after an earlier commit.

*Proof.* It is one of those files. ∎

So freshness needs a witness outside the file, such as a peer or the host's journal. D111 already asks for one: a device restored from an old backup must not go on signing.

**Prior art.** Checking an untrusted memory with a small trusted one is a known problem ([Blum, Evans, Gemmell, Kannan and Naor 1994](https://link.springer.com/doi/10.1007/BF01185212)). Here the trusted memory may be as large as 1/256 of the other, so the simplest form will do.

## What it replaces

- **D78's three answers become two** for faults of the disk: the right answer or an error.
- **S1 §9's sentence** "Damage that stays in range cannot be detected without re-validation" gets its limit: damage by the disk is detected when it is read.
- **R3-B1 closes for the disk.** Step 2 of the one-replica work stays parked for its other reason: memory is measured first (D110).
- **The oracles can go later, not with this:** `pre_d78.rs` in both crates also carries a comparison on sound inputs. That is first replaced by an independent reference on the graph, and the row deletions that matter by direct assertions.
- **What stays:** the counts at open, and that a missing row for a key known to exist is an error. They cost nothing and catch bugs.
- **A switch for the embedded runtime.** ADR 0027 needs that nothing is written after a panic. The same disk can refuse.

**What is given up.** For a derivation fault, a bug in our writer, no promise about reads remains. Today's promise there was the old implementation's answer, right or wrong. The tests that compare the derived tables with a rebuild keep guarding the writer.

## What stays open, by its nature or by choice

1. **Freshness after a crash.** redb commits with one sync. After an unclean stop it cannot tell a damaged last commit from an unfinished one, and goes back to the commit before. With the product's page cache it did so in the experiment for every lost write of the last commit, and for 7 to 11 of 137 flipped bits. The device then lacks a commit that it had confirmed. Two-phase commits turn all but the lost header into errors, for one more sync per commit.
2. **Repair.** The store says that it is damaged, and does not mend itself. A repair would write a new file from the primary tables, or fetch from a peer. Neither exists.
3. **Harmless damage is refused too.** A block is checked as a whole, so a flipped bit in the unused end of a page is an error as well: 372 of 548 flipped bits in the closed file, against 209 for the patch.
4. **Pages nobody reads** can rot unnoticed until they are read.
5. **Memory that goes bad** is not covered: a page in redb's cache, or the table itself.

## Alternatives

| | Verdict |
|---|---|
| **A patch of redb that checks each page against its parent** (the first version) | It never refuses harmless damage, and needs no table. But it covers only the places that were found. A page that a transaction wrote and reads again has no checksum yet: of 276 such faults 22 gave wrong answers, and all 22 were committed with a fresh, valid checksum. redb's own walks (freeing a table at each commit, rebuilding the allocator, compaction, multimap tables) read past the check. It is a fork to maintain, and each new version of redb would have to be searched again |
| **redb's full check at open alone** | It sees nothing afterwards: under an open store the same 992 wrong answers as today |
| **The remembering disk without `ledger.sums`** | Simpler by about 60 lines and one file. Each open then walks the whole file, which on iOS may be each resume (D111). The repair after a kill, which walks it three times, took 14 s on the store of spike 2 |
| **Checksums inside the file, beside each block** | Changes the file format, and does not notice a lost write |
| **Row counts per group or per table** | A count stored beside the rows can be lost or stale with them. It covers one table at a time and needs a proof for each caller |
| **A promise per call site** (P5's suggestion for R3-B1) | Keeps today's faults and the old implementations as oracles |

## Decisions for the owner

1. **The rule.** Two answers for faults of the disk, with the three kinds of fault as above. It amends D78 and S1 §9. *Recommended.*
2. **The mechanism.** The remembering disk, with `ledger.sums` beside the closed store. *Recommended.* It replaces the fork of redb that the first version proposed; nothing public is needed.
3. **Freshness after a crash.** *Recommended:* decide it together with D111's backup gate, since both need a witness outside the file. Until then it is a known limit.

## If accepted

- **Code:** the disk as a module of `deve-ledger`, below the wrapper that the tests use to inject faults. Its errors are `StoreCorrupt` at every place where they come out. `recover` and the store's creation use it too.
- **H3 in our code,** from the reviews: `rebuild.rs` drops an error when it reads the generation, `command.rs` can lose the first of two errors, and a membership question of the cut cannot be asked again after an error. Each is fixed or shown harmless.
- **Test:** the experiment as a normal test: flipped bits, lost writes and pairs of them, at rest, under an open store and inside a transaction, for all questions and one write, and a damaged, missing or foreign table. Each outcome is the sound answer or an error. **Negative control:** without the disk it must find wrong answers.
- **A sound store is never refused:** both crates' tests on it.
- **Crash tests:** a kill at each step of opening and closing. The table is there only after a complete close.
- **Matrix:** a row for a damaged page under the host, which reports `StoreCorrupt` and stops.
- **Measured once, at acceptance:** the memory of the table, a commit, an open and a close.
- **Reviews:** cross-model, of the proofs before the code, and of the code.
