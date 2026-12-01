# Phase 1b anchors, epochs and compaction (B4 spec, draft r2)

> **Superseded as a 1b item by D31.** The epoch protocol moved to rules v2. This draft and its reviews are input to [epochs-v2.md](epochs-v2.md); rules v1 keeps only anchors (`1b.md`, B4).

Status: **draft r2, awaiting cross-model re-review and owner sign-off** (`1b.md`, B4). No implementation starts before both. The r1 review rejected the draft with 11 blockers ([record](../research/2026-11-22-compaction-spec-r1-codex-review.md)). "Changes in r2" at the end maps every finding to its fix.

- **In scope:**
  - the ledger ops for anchors, barriers, epoch manifests and archive receipts;
  - which ops form the main line after an epoch is sealed;
  - the undo horizon;
  - what a replica may reclaim from its hot layer, and in what crash-safe order;
  - the equivalence obligation that spike 3 tests.
- **Not in scope:**
  - sync, including snapshot bootstrap (Phase 4);
  - the rejoin review UI (Phases 4–5);
  - comments and cursors, which get only a hook here;
  - the on-disk snapshot layout. It is local storage, not an op, so it does not freeze with Op v1.

**Sources:**

- ADR 0019; D6; D15 (6.1–6.3, 6.7);
- architecture §4, §6 ("回收") and §7;
- CRDT report §4.1–4.4, whose step 7 is the acceptance theorem;
- GPT-6.2 report §4, protocol steps 1–6;
- [1b-undo.md](1b-undo.md) r2;
- the ADR 0024 r3 review, findings B1 and B3.

Report §4.4 is marked unproven, and this is new design. **Passing spike 3 is test evidence, not a proof.** The equivalence theorem stays a formalization target (ADR 0019).

## r3 worklist (from the r2 delta review)

Method: Tables A and B and a two-seal walk first, reviewed before prose (see `1b.md`, owner checkpoint).

- **B1, Revert past the horizon.** Owner item 1, shared with the undo spec.
- **B2, sealing liveness.** In Table A, give the anchor, barrier, receipt and manifest each a role: must enter the cut, bound to the round, or carried into the next. Also handle a writer that rejoins holding its own late ops.
- **B3, seal-evidence dependencies.**
  - Each epoch op needs `ledger_past ≽` what it attests.
  - The ops a manifest needs must be eligible for the next cut.
  - The walk constructs `M_{k+1}`.
- **B4, one eligibility function `E(F, o)`.** Name the cut used before signing, after the barrier and after the manifest, and the reclassification rule. Branch and adoption facts stay separate. Fork handling: a common prefix or an explicit branch.
- **B5, the order of checks.** Envelope, identity, duplicate, missing parent, then validity from the op's own past, then classification. The hot layer keeps pending-verification originals. S3 tests applied, late, rejected and never-arriving parents.
- **B6, anchors.** An old-version alias references the original anchor's ID (owner item 2). Define when a view must be persisted, and how late anchors are handled.
- **B7, the gate.** The root switch and each deletion batch re-check fork evidence and retention inside the same transaction. A segment's reachability is checked before it is deleted.
- **B8, receipts.**
  - A receipt binds the cut's originals and the side inventory it took over: late and unverified ops, with their verification state.
  - A handover checks continuity before the old holder is released.
- **S1.** Table B: which node IDs were created by `New`, the boundary height, and the intents and control targets of coverable moves.
- **S2.** A grant concurrent with the cut, renewal by the same key, and a non-empty outbox with a lost acknowledgement.
- **S3.** Rewrite Q7: the owner root key signs, the server executes, and there is one serializable issuance record. No ADR change.
- **S4.** Canonical positive and negative vectors for the four repository ops, stable errors, and the difference between op dedup and request receipts.
- **Smaller items:** the base case for `k = 1`, and durability and peak measurements in spikes 2 and 3.

## 1. Terms

- **DAGs and dependencies.** Each document has its own text DAG (F4), and the file tree has the tree DAG. Repository-level ops form the authorization chain: grants, revocations, anchors, barriers, manifests and receipts.
  - Each op names its **own-DAG parents** (`text_parents` or tree parents; none for repository-level ops) and its `auth_deps`.
  - `replay_past(o)` is the closure of `o`'s own-DAG parents within its DAG.
  - `ledger_past(o)` is the closure of all its dependencies (architecture §4).
- **Versions.** A version is a set of ops closed under all dependencies. A **frontier** is encoded as the set of maximal ops (heads) of a version; `closure(F)` is that version.
  - Versions are compared by inclusion: `A ≼ B` iff `closure(A) ⊆ closure(B)`. Every "contains", "covers" or "above" in this spec means `≼` on closures, never membership of heads. (`Frontier::contains` checks heads only; the B4 implementation adds the closure test.)
  - `F_0 = U_0 = ∅`, and there is no `M_0`.
- **Per-DAG lower bound.** For a version `V` and a DAG `X`, `low_X(V)` is the set of maximal elements of `V ∩ X` under `X`'s own parent edges.
- **Writer.** A signer that holds at least one active write grant in the repository. Writers are signers, not authors (§2.2).
- **Hot layer.** What a replica keeps for materialization and validation.
- **Cold archive.** Every signed raw op, kept by archive holders (ADR 0019).

## 2. Ledger ops

All of these are signed ops with the F11 envelope, and their validity depends only on `ledger_past`. Exact field order, tags and canonical examples (positive and negative) are fixed by B5.

### 2.1 Anchor

- **Payload:** `Anchor { name, message, frontier }`.
- **Validity:**
  - `frontier ≼ ledger_past`.
  - `frontier ≽ F_j`, where `M_j` is the latest manifest in `ledger_past`; or `frontier` equals the frontier of an existing anchor. This forbids naming a version whose content may already be reclaimed (review finding 5).
- **Meaning:** a permanent named view. Its text, tree and names at `frontier` stay viewable after every compaction (§6.2). Anchors are identified by `OpId`; names need not be unique.

### 2.2 Write grants, generations and leases

The default (Q2) folds membership and leases into capability grants and revocations. That replaces F12's separate "membership" and "lease" kinds.

- **Grants.** A write grant has an `OpId` (its generation), a scope (signer, authors, branch and op types; architecture §4), and a `lease_term`. The owner's host uses the term to decide when to suspend; it never affects validity elsewhere.
- **Suspension.** An owner-signed revocation **names one grant**, with reason `lease-expired`. A signer stops being a writer only when none of its write grants is active. A later grant renews it.
- **Write members at `F`:** the signers with an active write grant in `closure(F)`.
- **Inherited bound.** A signer whose first write grant lies above `F_k` inherits the lower bounds of `F_k`. Its ops are main-line only under §3, like everyone's.
- **Hosts and agents.** A host covers the agents whose ops it signs only if every one of those signing paths goes through the host's one signing discipline (§2.3). An agent that signs elsewhere is its own writer.

### 2.3 Barrier

- **Payload:** `Barrier { epoch: k, candidate: F_k }`, signed by a writer `w`.
- **Validity:**
  - the op's dependencies, of both kinds, are exactly the heads of `F_k`, with nothing else;
  - `w` is a write member at `F_k`, judged in `closure(F_k)`.
- **Before signing, `w` ensures all of the following:**
  - every op it has signed is in `closure(F_k)`;
  - every valid, main-line-eligible op it holds (§3) is in `closure(F_k)`;
  - no composition is open (ADR 0024).

  These do not block signing:
  - ops it holds that are late, or unverified (§3.2); it hands them to an archive holder instead;
  - barriers for the current candidate.
- **Persistent lower bound** (ADR 0024 r3 review, B3).
  - `w` durably records `(k, F_k)` for `(RepoId, signer key)` before it sends the barrier.
  - Signing a barrier and queueing any other signed op are serialized per `(RepoId, signer key)`, across every window, process and host that uses the key.
  - A device without a ledger keeps the record with its outbox's control metadata.
- **Commitment after signing.** Every op `w` signs is main-line-eligible (§3) with respect to `F_k`. `w` meets this by:
  - putting the barrier, or a later epoch op, in `auth_deps`;
  - keeping own-DAG parents at or above `low_X(closure(F_k))`.

  If `w` is shown a view below its bound (a server may serve an older Frontier, ADR 0024 §5), it stays read-only.
- **Parking.** After signing, `w` parks every received op that is neither in `closure(F_k)` nor main-line-eligible, until:
  - `M_k` arrives and the op is late; or
  - `w` signs a barrier for a new candidate.
- **Persisted copy.** A sealer counts a barrier only once it has persisted a copy it received.

### 2.4 Epoch manifest

- **Payload:** `EpochManifest { epoch: k, predecessor, anchor, sealed: F_k, barriers, receipts, undo_horizon: U_k }`.
- **Signer:** the owner root key (ADR 0019, D15 6.3). The server may collect barriers and prepare and publish the manifest, but it never signs one itself (review finding 9).
- **Validity:**
  - `predecessor` is `M_{k−1}`, or empty for `k = 1`.
  - `anchor` names an `Anchor` op whose frontier is exactly `F_k`. Seals happen only at named anchors (ADR 0019: anchors are the compaction boundaries).
  - `F_k ≽ F_{k−1} ∪ {M_{k−1}}`.
  - Every op in `closure(F_k) \ closure(F_{k−1})` is main-line-eligible with respect to epoch `k−1` (§3). Late ops therefore stay late in every later epoch (review finding 3).
  - `barriers` holds exactly one barrier for `(k, F_k)` from each write member at `F_k`.
  - `receipts` names one or more archive receipts (§2.5) whose coverage `≽ F_k`.
  - `U_{k−1} ≼ U_k ≼ F_k`.
  - Each listed op is in `ledger_past`.
- **Uniqueness.** Before publishing, the owner's host durably records `(RepoId, predecessor) → manifest`. A crash and retry re-sends the same manifest.
  - Two valid manifests with the same predecessor are **fork evidence**. They are persisted and checked along the whole predecessor chain (G1). Equivalence (§7) assumes the owner root key is not compromised.
- **Default policy:** `U_k = F_{k−1}`, so every op stays undoable for at least one full epoch after it is sealed.

### 2.5 Archive receipt

- **Payload:** `ArchiveReceipt { covers: F, commitment }`, signed by a holder of the `archive` capability.
- **What it states:**
  - every raw op in `closure(F)` is durably stored and verified by the holder;
  - so is every late or unverified op it was handed.
- **Commitment:** a hash over the sorted `OpId`s of `closure(F)`. B5 fixes its exact form.
- **Handover.** A new holder's receipt must cover the whole `closure(F)`, not only the delta. A holder that has only a compacted snapshot cannot issue a receipt.

## 3. Main line, late and unverified ops

### 3.1 Main-line eligibility

Let `k` be the highest epoch whose whole manifest chain `M_1 … M_k` is known and free of fork evidence. An op `o ∉ closure(F_k)` is **main-line-eligible** iff all of these hold:

1. `ledger_past(o) ≽ F_k`;
2. if `o` is in DAG `X` (a document or the tree), `replay_past(o) ⊇ closure(F_k) ∩ X`, that is, its own-DAG parents are at or above `low_X(closure(F_k))`;
3. every dependency of `o` is in `closure(F_k)` or main-line-eligible;
4. it passes the branch rule: proposal-branch ops are not on the main line until adopted (ADR 0018).

Ops in `closure(F_k)` that pass the branch rule are on the main line too. **Late** ops are valid ops in neither class.

- **The same predicate is used** for a writer's commitment, for parking, and for classification after a manifest arrives (review finding 2).
- **Tree timestamps.** Condition 2 makes every main-line tree op have every sealed tree op in its replay past. Its derived Lamport timestamp is therefore larger than that of every move in `closure(F_k)`, which is what log truncation needs ([T] §3.7; review finding 4).
- **Critical version.** By conditions 2 and 3, `low_X(closure(F_k))` is a critical version of the main line of `X`. That is where the hot layer can start (§6.1).
- **Late ops are kept, not applied.** They are archived and listed, never applied to the main line, never dropped. They become rejoin work (ADR 0019, D15 6.2); turning them into proposals is Phase 4–5 work.
- **Monotone for write members.** A write member parks non-eligible ops (§2.3), so a manifest never takes away text it showed. Replicas outside the write membership (suspended devices, read-only mirrors) can see a late op disappear and rebuild on rejoin.

### 3.2 Unverified ops

An op with a missing dependency cannot be validated (architecture §4: it is parked, neither admitted nor dropped).

- A write member persists such ops and hands them to an archive holder, which lists them in its next receipt. They do not block barriers: a member's own ops never lack a parent.
- When the missing dependency arrives, the op is validated and classified. An op made before the seal and not in `closure(F_k)` ends up late.
- Until then its outcome is `parked` everywhere (review finding 8).

### 3.3 Validation in a compacted hot layer

- An incoming op that is not main-line-eligible is classified `late` **before** any validity check. Its own-DAG parent version may be compacted. The archive validates it when it is taken up as rejoin work.
- Full and compacted replicas both follow this order, so they report the same outcome (review finding 7).
- Main-line-eligible ops are validated against versions at or above `low_X`, which the hot layer holds (§6.1).

### 3.4 Stolen keys (ADR 0024 r3 review, B1; corrected)

- Ops concurrent with a revocation are valid (architecture §4), including ops signed with a stolen key.
- Those that reach `closure(F_k)` stay on the main line.
- Once a seal includes the revocation and the signer is no longer a write member, a valid old-grant op that is not yet in the sealed version cannot cross it. It is late.
- This bounds the exposure only as far as sealing makes progress. A partition can delay sealing indefinitely.

## 4. Undo horizon

- **Covering filter.** This is the last condition of covering in [1b-undo.md](1b-undo.md) §1. An `Undo u` does not cover any op in `closure(U_j)`, for any manifest `M_j` in `ledger_past(u)`. If nothing is left to cover, `u` is invalid (`EmptyUndo`).
- **Lag.** Compaction for epoch `k` frees undo retention only below `U_{k−1}`. Every main-line op after that compaction is eligible with respect to `F_k`, so `ledger_past ≽ F_k ∋ M_{k−1}`, and the filter applies to it. Ops in `closure(F_k)` were applied before. Late ops never reach the main line, and they stay late (§2.4).
- **Frozen state is kept, not dropped.** For ops below the horizon, the snapshot keeps their final undo state *as observed*: the undone bit, the effective undos covering the op, and the effective bit of each control op ([1b-undo.md](1b-undo.md) U9). Only the data needed to *recompute* that state is reclaimed (review finding 6).
- **Unbounded undo is the alternative (Q1).** Every deleted character in an undoable intent would then be retained for ever.

## 5. Sealing protocol (epoch `k`)

1. **Anchor and candidate.** The sealer picks an anchor `A_k` with frontier `F_k ≽ F_{k−1} ∪ {M_{k−1}}`. Every new op in it must be main-line-eligible with respect to `k−1`. The sealer sends the candidate to every write member at `F_k`.
2. **Barriers.** Each member checks §2.3.
   - If any of its signed or eligible held ops is outside `closure(F_k)`, it delivers them and declines, and the sealer proposes a larger candidate.
   - A member missing part of `closure(F_k)` fetches it first.
3. **Archive receipt.** An archive holder issues a receipt covering `F_k`.
4. **Waiting.** While a member is silent, editing continues everywhere and only reclaim waits (ADR 0019).
   - Under the owner's lease policy, the owner may suspend the member's grants (§2.2). The suspension must be inside the next candidate.
5. **Seal.** The owner root key signs `M_k`, the owner's host records it (§2.4), and it is published.

## 6. Compaction `K_k` at a replica

### 6.1 What is kept (level 1: every identity survives)

**For each document `D`, at `low_D(closure(F_k))`:**

- **The FugueMax tree** over every character inserted in `closure(F_k) ∩ D`: `CharId`, parent, side, right origin. It is run-length encoded, and tombstones and characters of undone inserts are included.
  - No character identity is reclaimed, so **τ is the identity**: the ID map is trivially deterministic.
  - New and old IDs never collide, because `(OpId, offset)` is unique.
  - Order is preserved only because the full FugueMax structure and comparator are kept.
- **Per insert op:** its author and intent key.
- **Per op that can still be covered** (above `U_{k−1}`):
  - inserts, deletes and their intent keys;
  - each delete's exact target ranges;
  - the control ops that cover them and their effective state.
- **Per character:** its visibility state at the bound.
- **Frozen undo state as observed** (§4).
- **Content** of every character in a retention root (§6.2).

**For the file tree:**

- the node map at `low_tree(closure(F_k))`;
- the move log, including skipped moves, from the smallest timestamp of any move that can still be covered;
- the frozen undo state of moves.

**For each anchor:** a reloadable view at its frontier:

- for each document, the set of characters visible there, over the kept tree;
- the tree's node map with names and parents.

**For the repository:**

- the authorization chain, not compacted in 1b;
- every anchor, barrier, manifest and receipt;
- the fork evidence;
- the `OpId` set of `closure(F_k)`, as the dedup index. A re-sent old op is recognized as already applied. Its memory cost is measured in spike 2.

**Not reclaimed:**

- every raw op outside `closure(F_k)`: the tail, main line or not;
- every late and unverified op.

**Reclaimed:**

- the raw ops of `closure(F_k)` other than those kept above. The archive keeps them, as its receipt attests.
- the content of characters outside every retention root;
- recomputation data below `U_{k−1}`;
- move-log entries below the retained suffix;
- fine-grained intermediate states between anchors.

This is the "net change between anchors" of D6.

**Level 2 is deferred (Q4).** It would drop tombstone identities that no root needs. The 1a gates are evidence only for Eg-walker's in-memory clearing, which can be rebuilt from the event graph. That is a different obligation from durable compaction.

The Attiya et al. lower bound (metadata grows with deletes) holds under their protocol model and replica-count assumptions. Level 1 does not rely on beating it.

### 6.2 Retention roots

Content is kept for a character if:

- **R1:** it is visible at `F_k`;
- **R2:** it is visible at any anchor's frontier;
- **R3:** a control op could still make it visible:
  - it is a target of a delete above `U_{k−1}`;
  - it belongs to an insert above `U_{k−1}`, even an undone one;
- **R4:** a later-phase reference holds it (open proposal, comment, cursor; empty in 1b, but the gate checks it).

Identities are never reclaimed, so references never dangle.

### 6.3 Reclaim gate

Each check below uses local evidence. Any failure pauses reclaim, while editing continues.

- **G1.** No fork evidence along the whole predecessor chain of `M_k`. This is checked again before each batch of physical deletion and at recovery.
- **G2.** Retention roots R1–R4 are computed from the full current state.
- **G3.** `M_k` lists a receipt from an `archive` holder covering `F_k`, and the replica holds that receipt.
- **G4.** The replica signed the barrier listed in `M_k`, or it is not a write member.
- **G5.** The new snapshot has been reloaded and verified. A fresh replica built from it and the tail has the same reloadable `Obs` (§7) as the current replica.

### 6.4 Crash-safe order

1. Check G1–G4.
2. Write the snapshot into new storage that the current root does not reference, together with its root generation number.
3. Make it durable, then reload and verify it (G5).
4. **Root switch:** one store transaction, which does the following:
   - it checks that the root generation is still the one the snapshot was built against;
   - it points the root at the snapshot plus the tail;
   - it marks as garbage exactly the raw entries of `closure(F_k)` that §6.1 does not keep.

   Appends are store transactions too, so the switch sees every committed append. Every op not in `closure(F_k)` stays in the tail (review finding 11).
5. Delete garbage in batches. Before each batch, re-check G1. The deletion is idempotent.

- **Recovery:**
  - if the root is the old one, drop the unreferenced new storage;
  - if it is the new one, re-check G1, then resume deletion.
- **Late fork evidence.** If fork evidence arrives after the switch:
  - deletion stops;
  - the replica keeps serving its current view and flags that the owner must act;
  - any deleted raw ops are recoverable from the archive.
- **Invariant:** at every point, the replica's reloadable `Obs` equals that of either the full or the compacted state, never a mix.

## 7. Observation and the equivalence obligation

**Reloadable `Obs`** of a replica:

- for each document, `visible()` (each `(CharId, value, author)`), `undone()` and `control()` ([1b-undo.md](1b-undo.md) U9);
- the tree: `nodes()` and its undo state;
- each anchor's text and tree views;
- `late` and `unverified`: the sets of such ops, each retrievable as its original signed bytes from the replica or its archive.

**Delivery outcomes** are checked separately, because they are not part of the reloadable state. Each delivery of an op returns one of `applied`, `late`, `parked`, `duplicate`, or `rejected` with a stable error. A re-delivery returns `duplicate` once the op is known.

**Obligation.** τ is the identity. Let `H` be a sealed history with a fork-free chain `M_1 … M_k`, and `Q` a continuation, under any receive schedule. Then:

- after every prefix of `Q`, `Obs(full(H · Q)) = Obs(K_k(H) · Q)`;
- each delivery has the same outcome on both replicas.

`Q` contains:

- main-line ops generated **from either replica's current view**, alternating. For each such user action, the test also compares across the two replicas the constructed position, the parent version and the `CharId`s it hits. This catches "next insert ordered differently" and "next undo hits the wrong character" directly.
- inserts in every gap next to tombstones and reclaimed characters; deletes; step-by-step undo of concurrent deletes; undo and revert above the horizon;
- undo attempts below the horizon, rejected identically;
- tree moves and their undo;
- new anchors, including attempts to anchor a reclaimed version, which must be rejected;
- late ops from a suspended writer, a late undo of a frozen delete, and unverified ops;
- the next seal and compaction. Compaction must compose: `K_{k+1}(K_k(H) · Q′)` and `K_{k+1}(H · Q′)` give the same `Obs`, and late ops stay late.

This is report §4.4 step 7. Spike 3 checks it; it is not proven.

## 8. Spike 3 harness

- **Actors:**
  - the owner, with the root key, as sealer;
  - the server, as archive holder and write member;
  - three writers: `W1` online; `W2` holding unsent edits on an old anchor; `W3` holding an unverified op whose parent it lacks.
- **Scenarios:**
  - **S1, normal seal.** W2 delivers, W3 hands its op to the archive, everyone signs, the seal happens and the replicas compact.
  - **S2, W2 offline past its lease.** Its grant is suspended, and the epoch is sealed without it. When it returns, its edits are late, archived and listed. They are absent from the main line everywhere, and they stay late through the next epoch.
  - **S3, W3's missing parent arrives after the seal.** The op stays `parked` until the parent arrives, then becomes late. It is never lost, and it does not block sealing.
  - **S4, fork evidence.** A second manifest with the same predecessor is seen. Cases: before reclaim, during deletion, and on an ancestor epoch. G1 stops reclaim in each case.
  - **S5, restart after the barrier** (ADR 0024 r3 review, B3).
    1. A writer signs a barrier with an empty outbox, and a second entry point races to queue a write.
    2. The writer restarts and is given an older snapshot.

    Neither entry point writes below the bound.
  - **S6, appends during compaction.** An op is committed between G5 and the root switch. It is present after the switch and after a crash at any point.
  - **S7, stolen key.** One old-grant op is inside the cut and one outside. The inside op stays on the main line; the outside op is late.
- **Crash injection,** before and after each of these points:
  - the barrier is persisted;
  - the manifest is recorded and published;
  - the receipt is issued;
  - the snapshot is written and made durable;
  - verification;
  - the root switch;
  - each deletion batch.
- **Schedules.** Receive order is separate from apply order: children may be received before their parents. Small histories run every order; large ones run fixed-seed `testkit` histories.
- **Mutation witnesses.** Each C10 mutant has its own expected-failure fixture (table in §9).

## 9. Checkable rules

- **C1.** The validity rules of §2: anchor, barrier, manifest and receipt, deterministic from `ledger_past`. B5 supplies canonical positive and negative examples.
- **C2.** Main-line eligibility, late, unverified (§3), with the same predicate in every use and on full and compacted replicas.
- **C3.** Parking and the persistent, serialized lower bound (§2.3).
- **C4.** The undo-horizon filter and its lag (§4).
- **C5.** Level 1: every `CharId` and tree structure is kept (τ = identity).
- **C6.** Retention roots, anchor views and the frozen observable undo state.
- **C7.** The gate G1–G5 and the crash-safe order of §6.4, including root generations, the tail and late fork evidence.
- **C8.** The equivalence obligation of §7, including delivery outcomes and composition across epochs.
- **C9.** Late and unverified ops are retained, retrievable, never applied and never dropped.
- **C10.** Mutation checks, each with its own witness:

| Mutant | Witness |
|---|---|
| R3 content reclaimed | A delete target protected only by R3, and an undone insert. Revert or undo them, then compare `CharId`, value and author. |
| Undo filter without the lag | A target in `closure(U_k) \ closure(U_{k−1})`. An undo whose `ledger_past` passes `F_k` through a barrier but lacks `M_k`, delivered after compaction. The full replica must let it cover. |
| Root switched before verification | A snapshot that writes but fails reload, with a crash between switch and verification. The old root must still boot. |
| Segments deleted before the switch | Delete a segment only the old root references, crash, and recover with the archive unreachable. The last committed op must be present. |
| Late op applied | A late insert that would change the text. The text is unchanged, `late` has its ID, and its signed bytes are retrievable. |
| Barrier with extra dependencies | A barrier listing an ancestor of the candidate as an extra direct dependency. Its closure is the same, so the fixture checks for the stated error. |
| Late op re-admitted by the next epoch | A candidate for `k+1` that contains a late op. Its manifest is rejected. |
| Tree lower bound ignored | A move whose tree parents are older than `low_tree(F_k)`, with a sealed log whose last entry renames the node. The move is late, not applied. |

## 10. Format consequences (for F11, F12 and B5)

- **Frontier:** encoded as the sorted set of head `OpId`s across DAGs. Comparison is by closure.
- **Payloads:**
  - `Anchor { name, message, frontier }`;
  - `Barrier { epoch, candidate }`, whose dependencies are exactly the candidate heads;
  - `EpochManifest { epoch, predecessor, anchor, sealed, barriers, receipts, undo_horizon }`, signed by the owner root key;
  - `ArchiveReceipt { covers, commitment }`.
- **F12 change (Q2):** no separate membership or lease kinds. Grants carry `lease_term`, and revocations name one grant with reason `lease-expired`.
- **Capability op type:** `archive`. There is no `seal` capability; sealing is the owner root key's.
- **`auth_deps`** can name repository-level ops: barriers, manifests, receipts.
- **B5 fixes for each repository-level op:**
  - target, branch and issuing authority;
  - how its authorization is referenced;
  - the order of set fields and the rejection of duplicates;
  - types of the predecessor and horizon fields;
  - a canonical positive and negative signed example.

## 11. Invariants for an ADR

These go beyond ADR 0019:

- main-line eligibility per DAG, and late ops stay late (§3);
- unverified ops are parked and archived, never late by assumption;
- the barrier commitment, the persistent and serialized lower bound, and parking;
- seals only at named anchors, with the manifest signed by the owner root key;
- archive receipts before reclaim;
- the undo horizon with its lag, and frozen observable undo state;
- level 1 compaction with τ the identity;
- the gate, root generations and the crash-safe order;
- anchors are permanent and cannot name a reclaimed version.

Proposed home: a new ADR, "Epochs, main line and reclaim", which D31 moved to the rules v2 work (`epochs-v2.md`); the Op v1 ADR (0025) does not cover it.

## 12. Owner questions (with defaults)

- **Q1.** Undo horizon `U_k = F_{k−1}`: at least one full epoch of undo (default). The alternative is unbounded undo.
- **Q2. Decided (D30):** membership and lease are folded into grants and revocations.
- **Q3. Decided (D30):** anchors are permanent in v1. A version below the latest seal can be named only by referencing its original anchor.
- **Q4.** Level 1 in v1 (default). Level 2 comes later, behind its own evidence.
- **Q5.** Late ops are never merged automatically; they become rejoin work (default, D15 6.2).
- **Q6.** Record §11 in a new ADR (default), or in the Op v1 ADR.
- **Q7 (new).** Every seal needs the owner root key online (ADR 0019 as written). On a server-first deployment, reclaim therefore waits for an owner device. The alternative would amend ADR 0019 to allow a delegated sealing key, and r1 showed that this lets two holders fork epochs without any key being compromised.

## 13. Rejected or deferred

- **Time-based GC** is rejected (report §4.2, ADR 0019).
- **Majority-signed epochs** are rejected by D15 (6.3).
- **Per-document epochs** are deferred. A single repository-wide epoch keeps one barrier round and one eligibility rule.
- **ID translation (τ ≠ identity)** is deferred along with level 2.
- **Rewriting anchors to surviving neighbours** is unnecessary under level 1.

## Changes in r2 (from the r1 review)

| r1 finding | Fix |
|---|---|
| 1 Head inclusion makes a second epoch impossible | Versions compared by closure (`≼`); `F_0`, `U_0` (§1, §2.4) |
| 2 Lower bound by heads, not per DAG | `low_X`, one eligibility predicate for every use (§1, §3.1) |
| 3 Late ops re-admitted by a later epoch | New sealed ops must be eligible with respect to `k−1`; late stays late (§2.4); C10 |
| 4 Tree timestamps not above the truncated log | Per-DAG condition 2 (§3.1); C10 |
| 5 Anchors created after reclaim; seals not at anchors | Anchor validity (§2.1); seal at a named anchor (§2.4); anchor views (§6.1) |
| 6 Frozen undo state lost | Observed undo state kept (§4, §6.1) |
| 7 Hot layer cannot validate old-base ops | Classify before validating (§3.3); coverable delete and move intents kept (§6.1) |
| 8 Missing-parent ops; barrier livelock | Unverified class, hand-off to the archive, barriers excluded from the hold rule (§2.3, §3.2); S3 |
| 9 Delegated `seal` contradicts ADR 0019 | Owner root key only, durable uniqueness record (§2.4); Q7 |
| 10 No archive evidence for the deleting replica | `ArchiveReceipt` (§2.5), G3 |
| 11 Concurrent appends, late forks, ancestor forks | Root generation, tail, G1 along the chain and per batch (§6.3–6.4); S4, S6 |
| 12 Stolen-key bound overstated | Corrected (§3.4); S7 |
| 13 Grant generations, entry-point races, new members | Grant-named suspension, serialized signing, inherited bound (§2.2–2.3) |
| 14 Branch filter; delivery outcomes vs state | Branch rule in eligibility (§3.1); outcomes separate from reloadable `Obs` (§7) |
| 15 Mutants not guaranteed to be caught | Witness per mutant, separate receive schedules, per-action comparison (§7–9) |
| 16 No interoperable examples | B5 canonical examples per op; dependency rules made exact (§2, §10) |
| 17 Literature claims too broad | Assumptions stated (§6.1) |
| 18 Durability and space unmeasured | Spike 2 and spike 3 record roots, segments and peaks (§6.1, §8) |
