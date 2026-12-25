# What a damaged store may answer

- **Phase:** 2, a part of its own after P6's step 1 and before P8's phase exit.
- **Status: accepted (D119, 2026-12-24),** all three decisions as recommended. Nothing of it is built in the product yet. This is the second version, reviewed twice. The first version patched redb. Two cross-model reviews found that such a patch leaves ways past the check, and that the theorem was wrong as stated ([record](../research/2026-12-24-damaged-store/reviews.md)). This version has another mechanism. Two fresh Opus agents, the same model family as the author, reviewed it one after the other. Each found four blockers, none of the second four in the design; all are answered here, and the last answers have not been reviewed. Codex's safety filter stopped its three runs, so **no cross-model review of this version exists**. The code gets one (D118).
- **It amends,** with the code: the error rule of D78 (`2-p5.md`, "Errors on a damaged store", accepted in D79) one sentence of S1 §9, and S1 §1 (`2-s1.md`): opening and closing gain a step, and a closed store has a second file. Making a store also removes an old table.
- **Evidence:** [the experiment](../research/2026-12-24-damaged-store/README.md), on `be8fd7c13` with redb 5.0.0.

## The result in short

- **Today a damaged page gives wrong answers without a word.** Of 1,419 damaged files, today's code answered at least one question wrongly on 655. When the damage came while the store was open, on 992.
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
- **It has three states.** It starts *unproven*. Our code makes it *sound* when redb has opened the store. The first error switches it *off*, and so does a call from a thread that is unwinding from a panic. Off, it writes nothing and answers each call with that first error, so the store stops with its true cause, as P6 asks: `StoreCorrupt` for what the disk itself found, and `StoreIo` for a full or a failing disk.
- **Opening makes sure of the first reads,** in one of two ways:
  - **With the table.** A sound disk that is closed writes its checksums into a file `ledger.sums` beside the store, with a checksum over them. It makes the file durable before that, so that the table never outlives a change of the file that was lost. The next opening reads the table, under the store's lock, and compares the length and the header block. Then it removes it, durably, before anything is written, so a crash never leaves an old one.
  - **Without a table** redb checks the whole file (`set_check_integrity_on_open`), and the disk compares the three sizes in the header that no checksum of redb covers. It remembers the header that it looked at, so redb gets the same one. This happens after a crash, for a new store, and if the table is damaged, cannot be read or could not be written.
- **A whole table that does not match the file is refused** (`StoreCorrupt`), and stays. One of the two is not what was closed here: the header was damaged, or an older file was put in place of this one. Without the table redb could go back to an older commit without a word. A backup is a copy of the whole directory ([guide](../guide/host.md)), so it brings its own table.
- **The way out** is to remove `ledger.sums`. The next opening then checks the whole file, and nothing says any more whether it is the last one. It is needed when a sound store has an old table: a backup was copied over an older backup in the same folder, or a build without this mechanism wrote to the store. The guide says to copy into an empty folder. `init` removes a table that has no store.

| | |
|---|---|
| Stored bytes of the ledger | unchanged; one new file beside it while the store is closed |
| Code | about 200 lines of ours in `deve-ledger`; no change to redb and no new dependency (the prototype uses SHA-256, cut to 128 bits) |
| Memory | 16 bytes for each block: 4 MiB for a file of 1 GiB |
| Work | one checksum for each block that redb reads from or writes to the file; nothing on a hit in redb's cache. Reads from several threads take turns; the product has one |
| Close | one more sync of the file, then the table is written, 1/256 of the file, with a sync of it and of the directory. On iOS that is each suspend (ADR 0027) |
| Open after a clean close | the table is read, and the directory synced |
| Open after a crash | redb's repair as today, which walks the file up to three times, and a checksum for each block it reads |

Neither time nor memory was measured (D68).

## Why it is enough

**Setting.** A program (redb, our code, its caches and threads) reads and writes blocks of the disk and changes its length. An **honest disk** with the image `I`, a length and the bytes of each block, answers a read of block `b` with what the program last wrote to `b`, or with zeros if the file grew there, or else with `I(b)`. A real disk may answer anything, at any time.

**A commit in a file.** A file *holds* commit `k` if the sizes in the header are right, the slot that redb selects names the root of commit `k`, and in every page reachable from there the bytes that its checksum covers are as they were written. The flags in the header only decide which slot is selected and what is repaired.

**Hypotheses.**

- **H1 (checksums).** Among the blocks and pages that occur in the history of the store, no two different ones have the same checksum. It holds against accidents, not against someone who edits the file on purpose.
- **H2 (redb).** On an honest disk whose image holds commit `k`, redb answers and commits as on a sound store with content `C_k`. A read transaction sees one commit, whatever else runs or fails beside it. This is redb's own correctness. It does not depend on what lies in pages that are not reachable, since redb writes a page before it reads it again, nor on the unused bytes of a page, which its checksum leaves out.
- **H3 (errors stop).** Our code makes no answer of a storage error. A call that meets one sets the store's stop, and no call begins after that. A write is answered only after its commit was synced.

**Lemma 1 (a disk that remembers is honest).** Up to its first error, every run on the remembering disk is a run on an honest disk, with some image `I`. After it, each call ends in that error.

*Proof.* The calls reach the disk one after the other, by its lock. Let `I` have the length that was found first, and let `I(b)` be the first value read from `b`, if `b` was read before it was written; otherwise any value. By induction on the calls, a read that is answered has the checksum of the last value written to `b`, of zeros, or of `I(b)`, and by H1 it is that value. The second sentence is the state *off*. ∎

Nothing is assumed about the program. That is what the patch could not have: it had to find each place where redb reads.

**Lemma 2 (opening fixes the content).** If the store opens, the image `I` of lemma 1 holds a commit `k`. If it was opened with a table, `k` is the last commit before the table was written.

*Proof.* By induction on the sessions of the store.

- *Without a table.* redb's full check has read every page reachable from the selected root and compared it with the checksum in the page above, and the root with the one in its slot. The sizes in the header were compared too; the counts of regions must give the length of the file, or redb computes them from it. By H1 the bytes that these checksums cover are those that were written for that commit, and by lemma 1 no later read gives anything else.
- *With a table.* Only a sound disk writes one. So the session that wrote it had opened, and met no error. By induction its image held a commit, and by H2 the file, as its disk saw it, held the last one, `n`, when it was closed. The table has the checksum of each block that was read or written since the last full check. A block without an entry was not, so it is not reachable in `n`: the check read what was reachable then, and what became reachable later was written. The first read of every other block is compared with its entry. So `I` holds `n`. ∎

**Theorem (two answers).** Let H1 to H3 hold, and let the store be open with content `C_k`. Every call that is answered has the answer of a sound store with content `C_k` to the same calls on the same schedule. Every other call ends in an error.

*Proof.* Let `e` be the first error of the disk. A call that was answered before `e` belongs to a run on an honest disk that holds commit `k` (lemmas 1 and 2), so its answer is that of the sound store (H2). A call that is answered after `e` had begun before the stop and met no error itself (H3). If it writes, its commit was synced (H3), and so before `e`, since after `e` the disk is off. What it reads belongs to one commit that was complete before `e`, and comes from the disk before `e` or from redb's cache. So its answer is the same as if `e` had not come yet. ∎

A commit that ends in an error may have happened or not, as today.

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

1. **Freshness after a crash.** redb commits with one sync. After an unclean stop it cannot tell a damaged last commit from an unfinished one, and goes back to the commit before. With the product's page cache it did so in the experiment for every lost write of the last commit, and for 8 to 11 of 137 flipped bits. The device then lacks a commit that it had confirmed. Two-phase commits cost one more sync each, and turn lost and damaged pages into errors. A lost header still goes back, and so does one flag in it that no checksum covers (byte 9, bit 0).
2. **Repair.** The store says that it is damaged, and does not mend itself. A repair would write a new file from the primary tables, or fetch from a peer. Neither exists.
3. **Harmless damage is refused too.** A block is checked as a whole, so a flipped bit in the unused end of a page is an error as well: 376 of 548 flipped bits in the closed file, against 209 for the patch.
4. **Pages nobody reads** can rot unnoticed until they are read.
5. **Memory that goes bad** is not covered: a page in redb's cache, or the table itself.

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
2. **The mechanism.** The remembering disk, with `ledger.sums` beside the closed store, and an open that is refused when the two do not match. It amends S1 §1. *Recommended.* It replaces the fork of redb that the first version proposed; nothing public is needed.
3. **Freshness after a crash.** *Recommended:* decide it together with D111's backup gate, since both need a witness outside the file. Until then it is a known limit.

### H3 in the ledger (P5, 2026-12-25)

At `6cc988331` a rebuild discarded an error decoding an existing generation and returned success. A missing counter or table is still allowed. A malformed value now fails before any table is dropped, online and in `recover_derived`. With a missing height interrupting the control walk, asking the same closure about its own head then succeeded. That query now returns `StoreStopped` on every subsequent call. The command propagates the first error. Its sole production caller in `deve-core/src/command/control.rs` already returns on failure. The separate case of a failed trial and a failed restoration was fixed in `471a34995` and passed at the baseline.

On macOS arm64, `cargo test --locked -p deve-ledger --features store,testkit --test command --test integrity --test store_reference -- failed_control_membership rebuild_propagates_an_invalid_generation a_failed_restoration group_e_` passed all seven cases, including the four recovery controls.

## The work

- **Code:** the disk as a module of `deve-ledger`, between redb and the wrapper that the tests use to inject faults, so that it sees them. What it finds itself is `StoreCorrupt` at every place where it comes out; an error of the file below keeps its class. `recover` uses it too. A store that is being made uses it without a table, and an old table is removed, durably, before the store gets its name.
- **H3 in our code,** from the reviews: `rebuild.rs` drops an error when it reads the generation, `command.rs` can lose the first of two errors, and a membership question of the cut cannot be asked again after an error. Each is fixed or shown harmless.
- **Test:** the experiment as a normal test: flipped bits, lost writes and pairs of them, at rest, under an open store and inside a transaction, for all questions and one write, and a damaged, unreadable, missing or foreign table. A full disk stays the cause when redb drops the first error. Each bit of the header's first 32 bytes. After every refused open, a second one. Each outcome is the sound answer or an error. **Negative control:** without the disk it must find wrong answers.
- **A sound store is never refused:** both crates' tests on it. Ten of them change the closed file with redb alone; they must take the table away with it.
- **Crash tests:** a kill at each step of opening and closing. The table is there only after a complete close, and a failure to write it costs a full check and nothing else.
- **The guide** (`host.md`): the new file, a backup into an empty folder, and the way out above.
- **Matrix:** a row for a damaged page under the host, which reports `StoreCorrupt` and stops.
- **Measured once, at acceptance:** the memory of the table, a commit, an open and a close.
- **Review:** cross-model, of the code with the proofs beside it (D118).
