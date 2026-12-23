# What a damaged store may answer

- **Phase:** 2. It would land as a part of its own after P6's step 1, and before P8's phase exit.
- **Status:** a proposal of 2026-12-24, for the owner. Nothing of it is built in the product. The proofs are candidates until the cross-model review.
- **It would amend:** the error rule of D78 (`2-p5.md`, "Errors on a damaged store", accepted in D79) and one sentence of S1 §9 (`2-s1.md`).
- **Evidence:** [the experiment](../research/2026-12-24-damaged-store/README.md), on `be8fd7c13` with redb 5.0.0.

## The result in short

- **Today a damaged page gives wrong answers without a word.** Of 1,967 damaged files, today's code answered at least one question wrongly on 830. When the damage came while the store was open, on 1,194.
- **redb already stores what is needed to notice.** Each page's checksum lies in the page above it. redb compares them after a crash or when asked for a full check, never on an ordinary read.
- **Compare them when a page is loaded,** and each answer is the right one or an error. On the same files the prototype gave 0 wrong answers and 0 panics. No stored byte changes.
- **One theorem then replaces the rule per call site,** and the old implementations kept as test oracles can go.

## The problem

D78 promises for each changed call site: the intact store's answer, today's answer on the same damaged store, or a storage error, never a third. It is tested by deleting rows and comparing with the implementation from before D78.

The promise has three faults:

- **It names an implementation as its measure.** "Today's answer" may itself be wrong: with the row `heads(u)` alone missing, today's code answers with a version that lacks `u`.
- **It does not compose.** It speaks about one call site, one deletion and one state of the caches. R3-B1 of the parked replica spec needs two missing rows and a cold read: each site keeps its promise, the whole answer is a third one.
- **It cannot be completed site by site.** Wherever "no row" is a normal answer (`heads`, `grants_by_grantee`, `revocations_by_grant`, `intents`, `waiting`, `claim_ops`, `reach_L_revoke`, the default row of `docs`), a missing row and a true absence look the same to the reader.

So the question is what makes an absence certain.

## Three kinds of fault

Let `C_0, C_1, …, C_n` be the contents of all tables after each commit. `P` are the primary tables and `D` the derived ones. A sound writer keeps `D = F(P)`, where `F` is the projection that `rebuild_derived` computes.

| Fault | What went wrong | Who can notice |
|---|---|---|
| **Integrity** | The disk returns bytes the store did not write there: a flipped bit, a torn page, or an old page because a write was lost | The store, from the file alone |
| **Freshness** | The file is exactly an older `C_k`: a restored backup, or a lost write of the header | Nobody from the file alone (proposition 2) |
| **Derivation** | The file is what the store wrote, but `D ≠ F(P)`: a bug in our writer | Only a recomputation of `F(P)` |

**A lost row is an integrity fault in practice.** redb copies on write. If the write of a new leaf is lost, its place can still hold an older version of that leaf: a well-formed page that lacks the newest rows. A checksum stored inside the page would pass. The checksum in the page above does not. Deleting a row through the API is different: it leaves a valid file, so it models a bug in the writer.

## The theorem

**Setting.** A tree entry is a pair `e = (address, checksum)`. `W(e)` is the page as it was when `e` was written. A *checked load* of `e` reads the page at the address, and returns it only if its checksum equals the one in `e`. Otherwise it returns `⊥`, an error. The disk may return any bytes for any read at any time: the number, place and moment of the faults are not restricted.

**Hypotheses.**

- **H1 (checksum).** If a checked load of `e` returns a page, it is `W(e)` on the bytes that the checksum covers. This is xxh3 with 128 bits: it holds against accidents, not against someone who edits the file on purpose.
- **H2 (root).** A snapshot starts from the root entry of some `C_k` that the store wrote. While the store runs the root is in memory. At open it comes from a commit slot that carries its own checksum.
- **H3 (tree).** The trees the store writes are well-formed search trees of `C_k`. This is redb's own correctness.
- **H4 (errors absorb).** An operation is a deterministic program in its inputs (request, clock, entropy) and in the store's answers. The first `⊥` ends it and stops the store. No code turns `⊥` into an answer.

**Lemma 1 (a path is a certificate).** Under H1 to H3, a search with checked loads for a key `x` in the snapshot `C_k` returns `C_k(x)` or `⊥`, where "absent" is one of the values. A scan of an interval returns exactly the rows of `C_k` in it, or `⊥`.

*Proof.* By induction on the depth, each loaded page is the page that was written for its entry: the root by H2, a child because its entry stands in a page that is already known to be right, and by H1. So the search walks the written tree. By H3 that tree has one leaf where `x` can stand, and the search ends there. If `x` is not in that leaf, it is not in `C_k`. For an interval, the leaves visited are all the leaves that meet it. ∎

This is the authenticated search tree of the literature, with an accident instead of an adversary. It answers the question above: an absence is certain when the path to the empty place is checked.

**Theorem (two answers).** Under H1 to H4, whatever the disk does, each operation gives the answer it gives on the undamaged disk, or `⊥`.

*Proof.* Compare the run on the damaged disk with the run on the undamaged one, and use induction on the accesses to the store. As long as no `⊥` has come, all answers so far agree (lemma 1), so the memory of the program, its caches and replicas included, is equal, and so is its next access or commit. The first `⊥` ends the run by H4. ∎

The statement has no condition on the number of faults, on which rows are hit together, on the caches or on the budgets. It is needed once, for the store's reads, and not for each call site.

**Proposition 2 (what no check in the file can see).** For each `k < n`, the file as it was after commit `k` passes every check that uses only the file.

*Proof.* It passed them after commit `k`. ∎

So freshness needs a witness outside the file, such as a peer or the host's journal. D111 already asks for one: a device restored from an old backup must not go on signing.

## The mechanism

**A checked load in redb.** Where a tree descends from a page to its child, the child's checksum is at hand. It is compared when the page is loaded from the file into the page cache. A page in the cache was checked or written by us.

| | |
|---|---|
| Stored bytes | unchanged |
| Memory | unchanged |
| Work | one xxh3 over the used part of each page loaded from the file; nothing on a cache hit |
| Size of the prototype | 161 lines added, 45 removed, 8 files, all in redb's tree code |
| Upstream | redb 5.0.1 and the changelog of 5.0.2 have no such option (looked at on 2026-12-24) |

**Prior art.** RocksDB checks its blocks on reads by default, PostgreSQL its pages, and SQLite has an extension that does. All three keep the checksum with the block, which does not notice a lost write. redb's place for it, in the parent, is the stronger one.

**In our code.** Two things:

- `Store` turns the option on. An error from it is `StoreCorrupt` and stops the store, as today.
- **H4 becomes a rule for our code:** a storage error is never turned into an answer. I read the places in `deve-ledger` and `deve-core` that discard an error: `main` has none for a storage error. The branch of P6's step 1 has one, `keep_step` in `stream.rs`, and P6 is fixing it.

## What it replaces

- **D78's three answers become two** for faults of the disk: the right answer or an error.
- **The oracles go:** `pre_d78.rs` in both crates (218 lines), the switches that call them, and the row deletion tests built on them.
- **S1 §9's sentence** "Damage that stays in range cannot be detected without re-validation" gets its limit: damage by the disk is detected on the load.
- **R3-B1 closes for the disk.** The two rows can only vanish together by lost page writes, and each is refused. Step 2 of the one-replica work stays parked for its other reason: memory is measured first (D110).
- **What stays:** the counts at open, and that a missing row for a key known to exist is an error. They cost nothing and catch bugs.

**What is given up.** For a derivation fault, a bug in our writer, no promise about reads remains. Today's promise there was the old implementation's answer, right or wrong. The tests that compare the derived tables with a rebuild keep guarding the writer.

## What stays open, by its nature or by choice

1. **Freshness after a crash.** redb commits with one sync. After an unclean stop it cannot tell a damaged last commit from an unfinished one, and goes back to the commit before. In the experiment this happened to 30 of 548 flipped bits and to nearly all lost writes. The device then lacks a commit it had confirmed. Two-phase commits turned all of these into errors, for one more sync per commit; only the lost header stayed.
2. **Repair.** `rebuild_derived` frees the old tables by walking their pages, so it cannot repair a damaged derived page in place. A repair would write a new file from the primary tables, or fetch from a peer. Neither exists.
3. **A page written and read again inside one transaction** has no checksum until the commit. This arises only when a transaction outgrows redb's write buffer.
4. **Pages nobody reads** can rot unnoticed until they are read.

## Alternatives

| | Verdict |
|---|---|
| **redb's full check at open** (`set_check_integrity_on_open`, in 5.0.0) | Needs no patch. It walks the whole file at each open, which on iOS may be each resume (D111), and sees nothing afterwards: under an open store it gave the same 1,194 wrong answers as today |
| **Our own checksums under redb** (a `StorageBackend`) | Changes the file format, brings its own crash cases, and does not notice a lost write unless the checksums lie apart from the data |
| **Row counts per group or per table** | A count stored beside the rows is another row that can be lost or stale with them. It covers one table at a time and needs a proof for each caller |
| **A promise per call site** (P5's suggestion for R3-B1) | Keeps today's faults and the old implementations as oracles |

## Decisions for the owner

1. **The rule.** Two answers for faults of the disk, with the three kinds of fault as above. It amends D78 and S1 §9. *Recommended.*
2. **The patch.** Check on load inside redb. *Recommended:* a fork pinned to a commit and named as a direct dependency, so that another project that uses Deve's source gets it too (a `[patch]` section would not reach it), and the same change offered to redb, so that the fork can go once a release has it. The fork and the offer are public acts, each with its own go-ahead.
3. **Freshness after a crash.** *Recommended:* decide it together with D111's backup gate, since both need a witness outside the file. Until then it is a known limit.

## If accepted

- **redb:** the option on the `Builder`; the check at the load into the cache instead of at each access; the remaining tree walks (freeing a table, compaction), and multimap tables, which we do not use.
- **Test:** the experiment as a normal test, with the faults injected through the backend wrapper that the store's tests already have: flipped bits, lost writes and pairs of them, at rest and under an open store, for all questions and one write. Each outcome is the sound answer or an error. **Negative control:** with the option off it must find wrong answers.
- **A sound store is never refused:** both crates' tests with the option on and no page cache. The prototype passed all 828.
- **Matrix:** a row for a damaged page under the host, which reports `StoreCorrupt` and stops.
- **Then** the oracles go, in a commit of their own.
- **Reviews:** cross-model, of the patch and of the proofs.
