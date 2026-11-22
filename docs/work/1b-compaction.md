# Phase 1b anchors, epochs and compaction (B4 spec, draft r1)

Status: **draft, awaiting cross-model review and owner sign-off** (`1b.md`, B4). No implementation starts before both.

- **Scope:**
  - the ledger ops for anchors, barriers and epoch manifests;
  - which ops form the main line after an epoch is sealed;
  - the undo horizon;
  - what a replica may reclaim from its hot layer, and in what crash-safe order;
  - the equivalence obligation that spike 3 tests.
- **Not in scope:**
  - the sync protocol, including how a new device bootstraps from a snapshot (Phase 4);
  - the review UI for rejoin proposals (Phases 4–5);
  - comments and cursors (later phases; this spec only leaves them a hook);
  - the on-disk snapshot layout. It is local storage, not an op, so it does not freeze with Op v1.

**Sources.**

- ADR 0019: named anchors are the compaction boundaries; hot layer and cold archive; epochs sealed by the owner key; offline rejoin.
- D6, D15 (6.1–6.3, 6.7).
- Architecture §6, "回收".
- CRDT report §4.1–4.4, with step 7 the acceptance theorem.
- GPT-6.2 report §4, "建议采用的协议", steps 1–6.
- [1b-undo.md](1b-undo.md): the undo semantics this spec bounds.

Report §4.4 is marked unproven, and this spec is new design. **Passing spike 3 is test evidence, not a proof.** The equivalence theorem stays a formalization target (ADR 0019).

## 1. Terms

- **DAGs.** Each document has its own text DAG (F4). The file tree has the tree DAG. Repository-level ops form the authorization chain: capability grants and revocations, anchors, barriers, manifests.
  - An op's **causal past** is the closure of all its dependencies: `text_parents` or tree parents, plus `auth_deps` (architecture §4).
  - `past_D(o)` is the closure within o's own DAG alone.
- **Frontier.** A set of `OpId`s, possibly from several DAGs, that is an antichain of the causal order. `closure(F)` is `F` with its causal past. `F|D` is its restriction to the DAG of document `D`, or to the tree.
- **Writer.** A **signer** that holds an active write capability in the repository. Writers are signers, not authors. An agent whose ops are signed by its host is covered by that host. An agent that signs with its own key is a writer itself.
- **Anchor.** A named frontier (§2.1). It is permanent in v1.
- **Epoch `k`.** It is sealed by manifest `M_k`, with sealed frontier `F_k`. Epoch 0 is the repository before the first manifest.
- **Hot layer.** What a replica keeps for materialization. **Cold archive:** every signed raw op, kept by one or more designated archive holders, the server by default (ADR 0019).
- **Retention roots.** Everything that can still need reclaimed content (§6.2).

## 2. Ledger ops

All are ordinary signed ops with the F11 envelope. Their validity depends only on their causal past.

### 2.1 Anchor

- **Payload:** `Anchor { name, message, frontier }`.
- **Validity:** `frontier ⊆ causal past`, and `frontier` is an antichain.
- **Meaning:** a permanent named view. Its text and tree at `frontier` remain viewable after any compaction (§6.2). Anchors are identified by their `OpId`. Names need not be unique.

### 2.2 Write membership and leases

The default (Q2) folds both into capability grants and revocations. That replaces F12's separate "membership" and "lease" kinds.

- **Grant.** A write grant carries a `lease_term`. The owner's host uses it to decide when to suspend a writer it has not heard from. The term never affects validity anywhere else (architecture §4: the wall clock only constrains the issuing host).
- **Suspension.** Lease expiry is recorded by an owner-signed revocation with reason `lease-expired`. A later grant renews the writer. Ops concurrent with the suspension are valid, as with any revocation (architecture §4). Whether they reach the main line is decided by §3.
- **The write members at a frontier `F`** are the writers whose grants are active in `closure(F)`.

### 2.3 Barrier

- **Payload:** `Barrier { epoch: k, candidate: F_k }`, signed by a writer `w`.
- **Validity:**
  - `w` is a write member at `F_k`;
  - the op's dependencies are exactly `F_k` (its causal past is `closure(F_k)`);
  - every op signed by `w` in that past is in `closure(F_k)`, which holds by construction.
- **Commitment.** This is honest-client behaviour that the sealer and the members rely on.
  - `w` signs only after persisting and delivering every op it has signed, and every op it holds but has not applied (parked ops). It also signs only if all of those are in `closure(F_k)`.
  - After signing, every op `w` signs has `closure(F_k)` in its causal past. For a text op in `D`, its `text_parents` also cover `F_k|D`. A client meets this by putting the barrier, or a later epoch op, in `auth_deps`.
  - A writer that breaks the commitment loses only its own non-conforming ops, to §3. It cannot corrupt anyone else's state.
- **Persistent lower bound** (from the ADR 0024 r3 review, B3).
  - `w` durably records its latest barrier `(k, F_k)`, per `(RepoId, signer key)`, before it sends that barrier. This holds even when `w` keeps no ledger, as in remote mode.
  - Every signing entry point that uses the key (windows, processes, a local host) reads the same record.
  - If `w` is given a view whose frontier does not contain `F_k`, it stays read-only. A server may serve an older Frontier (ADR 0024 §5), so this case is real.
  - A sealer counts a barrier only after it has persisted a copy it received.
- **Parking.** After signing, `w` parks any received op that is neither in `closure(F_k)` nor above it, until one of these:
  - `M_k` arrives, and the op is late (§3);
  - `w` signs a barrier for a new candidate, and re-evaluates against it.

### 2.4 Epoch manifest

- **Payload:** `EpochManifest { epoch: k, predecessor, sealed: F_k, barriers, archive_holders, undo_horizon: U_k }`.
- **Signer:** the owner key, or a signer holding an owner-granted `seal` capability (ADR 0019: the server executes sealing).
- **Validity:**
  - `predecessor` is `M_{k−1}`, or empty when `k = 1`. It is in the causal past.
  - `F_k ⊇ F_{k−1}`, and `M_{k−1} ∈ closure(F_k)`.
  - `barriers` holds exactly one barrier for `(k, F_k)` from each write member at `F_k`. Each of them is in the causal past.
  - `archive_holders` is non-empty, and each holder is a signer of one of the listed barriers.
  - `U_{k−1} ⊆ U_k ⊆ closure(F_k)`.
- **Uniqueness.** Two valid manifests for the same epoch are **fork evidence**. Both are kept, reclaim pauses (gate G1), and the owner must act. Equivalence (§7) assumes the owner key is honest, so manifests are unique.
- **Default policy:** `U_k = F_{k−1}`. Every op then stays undoable for at least one full epoch after it is sealed (§4).

## 3. Main line and late ops

Let `k` be the highest epoch with a unique valid manifest in a replica's ledger. An op `o` is **late** when both hold:

1. `o ∉ closure(F_k)`;
2. one of these:
   - its causal past does not contain `closure(F_k)`;
   - it is a text op in `D` and `past_D(o) ⊉ closure(F_k)|D`;
   - one of its dependencies is late.

Every other op is on the **main line**.

- **Late ops are valid ops.** They are archived and listed, never applied to the main line, and never silently dropped. They are surfaced as rejoin work: an exact rejoin from the archive, or a snapshot-rebuilt proposal (ADR 0019, D15 6.2). Turning them into proposals is Phase 4–5 work. In 1b, late ops only have to be retained and reported (`Obs.late`, §7).
- **Who produces them.** Every write member's ops are either in `closure(F_k)` or above it, by the barrier commitment. Late ops therefore come only from:
  - writers suspended before the seal, for example after lease expiry;
  - writers who break the commitment.
- **Determinism.** The rule is a function of the replica's op set. It applies to full and compacted replicas alike; the equivalence of §7 depends on that.
- **Stolen keys.** An op signed with a stolen key, on parents that do not include the revocation, is accepted while it is concurrent with the revocation (architecture §4). The ADR 0024 r3 review (B1) points out that no receiver can tell it from an honest op signed earlier. Once the device is suspended and the next epoch is sealed without it, every such op is late. The exposure therefore ends at the next seal.
- **Monotonicity.** Receiving `M_k` can exclude an op only if it is late. A write member never applies such an op: it parks it (§2.3). Only replicas outside the write membership can see a late op disappear from the main line. These are suspended devices and read-only mirrors, and they rebuild on rejoin.

## 4. Undo horizon

This replaces the open point Q5 of the undo spec ([1b-undo.md](1b-undo.md) §8, §12).

- **Covering filter (extends 1b-undo §1).** An undo op `u` does not cover any op in `closure(U_j)`, for any manifest `M_j` in `u`'s causal past. If nothing is left to cover, `u` is invalid (`EmptyUndo`, V1). This is deterministic.
- **The lag makes reclaim safe.** Compaction for epoch `k` frees undo retention only below `U_{k−1}`. Every main-line op that arrives after that compaction is above `F_k`, so it has `M_{k−1} ∈ closure(F_k)` in its causal past, and the filter applies to it. Ops inside `closure(F_k)` were applied before the compaction. Late ops never reach the main line.
- **After reclaim.** Ops below the horizon have a final undo state. The snapshot keeps only their resulting undone bit and drops their covering sets.
- **Unbounded undo is the alternative (Q1).** Every deleted character whose delete belongs to an undoable intent would stay a retention root for ever, so compaction would mainly save op envelopes.

## 5. Sealing protocol (for epoch `k`)

1. **Candidate.** The sealer chooses a candidate `F_k ⊇ closure(F_{k−1}) ∪ {M_{k−1}}` and sends it to every write member at `F_k`.
2. **Barriers.** Each member checks the §2.3 conditions. If any of its own ops, or any op it holds, is outside `closure(F_k)`, it delivers them and declines. The sealer then proposes a larger candidate. A member that lacks part of `closure(F_k)`, for example a member that is missing a parent, fetches it first.
3. **Waiting.** If a member does not answer, the sealer waits. Editing continues everywhere, and only reclaim is postponed (ADR 0019). Under the owner's lease policy, the owner's host may suspend the member (§2.2). The suspension must be inside the next candidate.
4. **Seal.** With every barrier present and at least one archive holder among their signers, the sealer signs `M_k` and publishes it.

## 6. Compaction `K` at a replica, for epoch `k`

### 6.1 What is kept (level 1: every identity survives)

For each document, at `F_k`:

- **The FugueMax tree** over every character inserted in `closure(F_k)`: its `CharId`, parent, side and right origin, run-length encoded. Tombstones and characters of undone inserts are included. No character identity is reclaimed, so **τ is the identity** and the three translation obligations of Zawirski et al. hold trivially (report §4.2).
- **Attribution:** the author and intent key of every insert op, as op runs.
- **State per character:** the visibility state at `F_k`. For ops that can still be covered (above `U_{k−1}`), the full record state of [1b-undo.md](1b-undo.md) §3.3: delete targets and covering sets.
- **Content** for every character in a retention root (§6.2). The content of all other characters is reclaimed.

For the file tree:

- the node map at `F_k`;
- the move log from the smallest timestamp of any move that can still be covered. Every later main-line move has a larger timestamp than every move in `closure(F_k)`, because a derived Lamport timestamp grows along causal chains. Only undo can reach back into the log.

For the repository:

- the authorization chain, which is not compacted in 1b;
- every anchor, barrier and manifest;
- the `OpId` set of `closure(F_k)`, as the dedup index. A re-sent old op must be recognized as already applied, not mistaken for a late one. Its memory cost is measured in spike 2.
- all raw ops above `F_k`, unchanged.

**Reclaimed:**

- the raw ops of `closure(F_k)`: envelopes, signatures and payloads, except those kept above. They stay in the cold archive.
- the content of characters outside every retention root;
- covering sets and delete-target lists of ops below `U_{k−1}`, folded into final bits;
- move-log entries below the retained suffix;
- the fine-grained intermediate states between anchors. The archive still holds them.

This is the "net change between anchors" of D6: the hot layer can show every anchor, and the head, but not every intermediate op.

**Level 2 is deferred (Q4).** It would also drop tombstone identities that no retention root needs, as Eg-walker's critical-version clearing does in memory. The 1a gates give test evidence that clearing preserves the order of later inserts: W2 with and without clearing equals the reference. Stored data needs more than that, and Attiya et al. show metadata must grow with deletes in the worst case anyway (report §4.2). v1 keeps every identity.

### 6.2 Retention roots

The content of a character is kept if any of the following holds:

- **R1.** It is visible at `F_k`.
- **R2.** It is visible at the frontier of any anchor.
- **R3.** An undo op could still make it visible:
  - a target of a delete above `U_{k−1}`;
  - a character of an insert above `U_{k−1}`, even if that insert is undone now.
- **R4.** It is in a later-phase reference: open proposal, comment, cursor. These are empty in 1b, but the gate checks them.

Under level 1, identities are never reclaimed, so references never dangle. No anchor or comment rewriting is needed (report §4.4 step 5).

### 6.3 Reclaim gate

Every check below uses local evidence only. Any failure pauses reclaim; editing continues.

- **G1.** No second valid manifest for epoch `k` is known.
- **G2.** The retention roots R1–R4 are computed from the replica's full current state.
- **G3.** `M_k` lists an archive holder, and if this replica is the archive holder, its own copy of `closure(F_k)` is persisted and verified.
- **G4.** This replica signed the barrier in `M_k`, or is not a write member.
- **G5.** The new snapshot has been reloaded and verified: a fresh replica built from it plus the raw ops above `F_k` has the same `Obs` (§7) as the current replica.

### 6.4 Crash-safe order

1. Check G1–G4.
2. Write the snapshot into new storage that the current root does not reference.
3. Reload and verify it (G5).
4. **Root switch:** one atomic store transaction that points the root at the new snapshot and marks the old segments as garbage.
5. Delete the garbage segments. This is idempotent and may be incremental.

- **Recovery on restart:**
  - If the root is the old one, unreferenced new storage is dropped.
  - If the root is the new one, garbage deletion resumes.
- **Invariant:** at every point, the replica's `Obs` equals that of either the full or the compacted state, never a mix.

## 7. Observation and the equivalence obligation

`Obs` of a replica, after every step:

- for each document: `visible()` and `undone()` ([1b-undo.md](1b-undo.md) U9);
- the tree: `nodes()`;
- for each anchor: its text and tree views;
- `late`: the set of late ops;
- the outcome of every op offered to the replica: applied, late, parked, or rejected with a stable error.

**Obligation.** τ is the identity. Let `H` be any sealed history with unique manifests `M_1 … M_k`. Let `Q` be any continuation, delivered in any causal order. Then, after every prefix of `Q`:

`Obs(full(H · Q)) = Obs(K_k(H) · Q)`

`Q` contains the following:

- main-line ops generated **from either replica's current view**, alternating, so that new ops are positioned against the compacted state too:
  - inserts in every gap next to tombstones and reclaimed characters;
  - deletes;
  - step-by-step undo of concurrent deletes;
  - undo and redo of intents above the horizon;
- undo attempts on intents below the horizon, which must be rejected identically;
- tree moves, including undo of a move;
- new anchors;
- late ops from a suspended writer;
- the next seal and compaction, so that compaction composes: `K_{k+1}(K_k(H) · Q′) ≡ K_{k+1}(H · Q′)`.

This is report §4.4 step 7. Spike 3 checks it on generated and scripted histories. It is not proven.

## 8. Spike 3 harness

- **Actors:**
  - the owner as sealer;
  - the server as archive holder and write member;
  - three writers: `W1` online; `W2` holding unsent edits made on an old anchor; `W3` holding a parked op whose parent it lacks.
- **Scenarios:**
  - **S1, normal seal.** W2 delivers, W3 fetches the missing parent, all sign, seal, compact.
  - **S2, W2 offline past its lease.** The owner suspends W2, and the epoch is sealed without it. W2 returns: its edits are late, archived, listed in `Obs.late`, and absent from the main line on every replica.
  - **S3, W3's missing parent never arrives.** Its author was suspended. W3 delivers the parked op to the sealer, and the op cannot be in `closure(F_k)`. It ends late, listed, and not lost.
  - **S4, fork evidence.** A second manifest for epoch `k` triggers G1 on every replica.
- **S5, restart after the barrier** (ADR 0024 r3 review, B3).
  1. A writer signs a barrier with an empty outbox and restarts.
  2. It is given an older snapshot.
  3. A second entry point with the same key tries to write.

  Both entry points must stay read-only until they have a view containing `F_k`.
- **Crash injection,** at each boundary of §5 and §6.4:
  - before and after the barrier is persisted;
  - before and after `M_k` is signed and published;
  - before and after the snapshot is written (persist);
  - before and after verification;
  - before and after the root switch;
  - during segment deletion.

  After each restart, the invariant of §6.4 holds, and the run continues to the §7 comparison.
- **Comparison:** a full replica (no compaction) and a compacted replica run the same `Q` (§7). The comparison covers every delivery order on small histories, and fixed-seed `testkit` histories on large ones.

## 9. Checkable rules

These are the gate for the B4 implementation and spike 3.

- **C1.** Anchor, barrier and manifest validity as in §2, deterministic from the causal past.
- **C2.** The main-line and late rule of §3, the same on full and compacted replicas.
- **C3.** Write members park ops that are neither below nor above a candidate they signed (§2.3).
- **C4.** The covering filter of the undo horizon (§4). Undo below `U_{k−1}` is rejected after compaction exactly as before it.
- **C5.** Compaction keeps every `CharId` and its tree structure (level 1, τ = identity).
- **C6.** Retention roots R1–R4 decide which content is kept. No content of a root is ever missing.
- **C7.** The gate G1–G5 and the crash-safe order of §6.4, with the restart invariant.
- **C8.** The equivalence obligation of §7, after every prefix and in every delivery order, including the next epoch.
- **C9.** Late ops are archived and listed, never applied, never dropped.
- **C10, mutation checks.** Each of the following must fail at least one test:
  - content of R3 reclaimed;
  - the undo filter applied without the one-epoch lag;
  - the root switched before verification;
  - segments deleted before the root switch;
  - late ops applied to the main line;
  - a barrier accepted with dependencies other than `F_k`.

## 10. Format consequences (for F11, F12 and B5)

- **Frontier** is encoded as a sorted set of `OpId`s across DAGs. The restriction to one DAG is derived.
- **Payloads:**
  - `Anchor { name, message, frontier }`;
  - `Barrier { epoch, candidate }`, whose dependencies must equal `candidate`;
  - `EpochManifest { epoch, predecessor, sealed, barriers, archive_holders, undo_horizon }`.
- **F12 change (Q2):** membership and lease become fields of capability grants (`lease_term`) and a revocation reason (`lease-expired`), instead of their own kinds.
- **Capability op types:** `seal` (owner-granted, for the server) and `archive`.
- **`auth_deps` must be able to name repository-level ops** (barriers, manifests), so that later ops carry `closure(F_k)` in their causal past (§2.3, §3).

## 11. Invariants for an ADR

These go beyond ADR 0019 and add invariants (AGENTS.md):

- the main-line rule and late ops (§3);
- the barrier commitment and parking (§2.3);
- the undo horizon and its lag (§4);
- level 1 compaction with τ the identity (§6.1);
- the reclaim gate and crash-safe order (§6.3–6.4);
- permanent anchors.

Proposed home: a new ADR, "Epochs, main line and reclaim", proposed together with the Op v1 ADR at B7 (Q6).

## 12. Owner questions (with defaults)

- **Q1.** Undo horizon `U_k = F_{k−1}`, giving at least one full epoch of undo (default). The alternative is unbounded undo (§4).
- **Q2.** Fold membership and lease into capability grants and revocations (default), or keep F12's separate kinds.
- **Q3.** Anchors are permanent in v1 (default). Retiring one would need a new op kind, which only relaxes retention and can come with a later rules version.
- **Q4.** Level 1 in v1, keeping every character identity (default). Level 2, which drops tombstones outside every retention root, comes later behind its own equivalence evidence.
- **Q5.** Ops of a suspended writer that arrive after the seal are never merged automatically. They become rejoin work for review (default, D15 6.2).
- **Q6.** Record §11 in a new ADR (default), or in the Op v1 ADR.

## 13. Rejected or deferred

- **Time-based GC.** Rejected (report §4.2, ADR 0019). Every expiry here is an owner-signed op.
- **Epochs signed by a majority of writers.** Rejected by D15 (6.3).
- **Per-document epochs.** Deferred. One repository-wide epoch keeps a single barrier round and a single main-line rule. Per-document sealing would let busy documents compact without waiting for quiet ones, at the cost of a barrier per document.
- **ID translation (τ ≠ identity).** Deferred with level 2.
- **Rewriting anchors and references to surviving neighbours** (report §4.4 step 5). Unnecessary under level 1.
