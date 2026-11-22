# Phase 1b undo semantics (B3 spec, draft r3)

Status: **draft r3, awaiting cross-model re-review and owner sign-off** (`1b.md`, B3). No implementation starts before both.

**Review history:**

- r1 was rejected ([record](../research/2026-11-22-undo-spec-r1-codex-review.md)).
- The r2 delta review kept the `Revert` model and named two remaining blockers ([record](../research/2026-11-22-undo-spec-r2-codex-review.md)).
- r3 applies the owner's D30: redo is a `Revert` of specific undo ops, and the undo horizon freezes state. "Changes in r3" at the end maps each r2 finding to its fix.

**Scope:**

- **In scope:** per-actor undo and redo for text and for the file tree, as ledger ops. The spec defines what the replicas compute and what makes these ops valid.
- **Out of scope:**
  - which intent a client undoes next (an editor's undo stack);
  - undo of adopted proposals (spike 4, Phase 5);
  - where the undo horizon lies ([1b-compaction.md](1b-compaction.md) §4). This spec only says how the horizon acts.

**Sources:**

- ADR 0017: per-actor undo is a signed op naming the intent it reverts. Undoing a delete restores the original element. A character stays hidden until every concurrent delete of it is undone.
- ADR 0018: undo one actor's work amid others' edits.
- CRDT report:
  - §5, the per-author undo row: inverse by ID, appended as a new signed op, keeping others' characters written inside;
  - §6.7: un-delete keeps the original ID and author, and the undoer is recorded separately.
- GPT-6.2 report §5, the per-author undo row.
- [1a-semantics.md](1a-semantics.md). Every rule there still holds unless this file changes it.

This spec is new design. Stewen and Kleppmann (2024) treat a multi-value register, not a list with persistent, per-actor undo. Passing the tests below is evidence, not proof.

## 1. Terms

- **Intent.** Every op carries an `intent: IntentId` (16 bytes) for one user action, such as a typing burst, a paste or an agent transaction. A client draws a fresh random value for each new action.
  - Deliberate reuse means "the same action" and is the author's responsibility.
  - Accidental reuse merges two of that author's own actions. It never touches another author's ops, because intents are scoped by author.
- **Intent key.** The pair `(author, intent)`.
- **Primary op.** A text insert, a text delete, or a tree move.
- **Control op.** One of:
  - `Undo { target: IntentKey }`;
  - `Revert { targets: [OpId] }`, which cancels the listed control ops.

  A user's "redo" is a `Revert` of the undo ops it cancels (D30). "Undo the redo" is a `Revert` of that `Revert`.
- **Scope.** A control op acts in one DAG: a document's text DAG, or the tree DAG. The envelope target names which (§10).
- **Two notions of past** (architecture §4):
  - `replay_past(e)` is the closure of `e`'s own-DAG parents (`text_parents` or tree parents). Covering, targets and positions use it.
  - `ledger_past(e)` is the full causal past: own-DAG parents plus `auth_deps`, closed. Authorization and the horizon use it.
- **Horizon of a control op.** `H(c)` is the union of `closure(U_j)` over every epoch manifest `M_j` in `ledger_past(c)` ([1b-compaction.md](1b-compaction.md) §4).
  - The ledger resolves `H(c)` once per control op and passes it to the replica together with the op.
  - `P`, `E` and snapshots all use that one resolved value (r2 review, finding 5).
  - A primary op `o ∈ H(c)` is **frozen for `c`**.
- **Covering.** An `Undo u` *covers* a primary op `o` when all of these hold:
  - they are in the same DAG;
  - `key(o) = u.target`;
  - `o ∈ replay_past(u)`;
  - `o` is not frozen for `u`.

## 2. Undo state

Every materialized version `V` is finite and closed under each DAG's parents. All definitions below are evaluated in reverse topological order of `V`: a control op's value depends only on the later ops that target it, which are evaluated first. The solution is therefore unique (r2 review, finding 10).

For a primary op `o ∈ V`, let `C_o` be the control ops `c ∈ V` for which `o` is **not** frozen.

- A control op `c ∈ C_o` is **effective for `o`** iff no `Revert r ∈ C_o` that is effective for `o` lists `c` among its targets.
- `o` is **undone at `V`** iff some `Undo u ∈ C_o` covers `o` and is effective for `o`.

Without manifests, `C_o` is every control op, and "effective for `o`" is simply "effective": no effective `Revert` lists it. That is the common case; the per-op filter only matters across the horizon.

Consequences:

- **An undo stays until someone who saw it reverts it.** A `Revert` cancels exactly the ops it names. With two concurrent undos of one intent, reverting one leaves the other effective (E10).
- **No conflict rule is needed.** A new `Undo` concurrent with a `Revert` of an older undo is itself effective (E3).
- **A specific undo can be reverted** (E9).
- **The horizon freezes state** (D30). Control ops for which `o` is frozen are ignored for `o`, whether they act directly or through a `Revert` chain.
  - The state of a frozen op is decided by the control ops that saw it as unfrozen. Those were all applied before the compaction that froze it, so later ops cannot change it (E16).
  - Product consequence: an undo older than the horizon cannot be redone.
- **Idempotence holds per covered op.** Two concurrent undos that cover the same primary ops hide the same text as one. In general they are two signed events with different futures, and neither may be dropped or merged (E10). Two undos of one intent can also cover different ops (E4).
- **Nothing is counted on the wire** (F6). Replicas may derive counts in memory, such as active deletes (§3.3).
- **Control ops are not coverable.** An `Undo` acts on primary ops. A control op is cancelled only by a `Revert`.

## 3. Text

### 3.1 Visibility

A character `c` inserted by `ins(c)` is **visible at `V`** iff all three hold:

1. `ins(c) ∈ V`;
2. `ins(c)` is not undone at `V`;
3. no delete `d ∈ V` with `c ∈ targets(d)` is active, that is, not undone, at `V`.

**Targets of a delete.** `targets(d)` is the set of characters visible at `parents(d)` in `[pos, pos + len)`.

- It is fixed once, by `d`'s parent version.
- Visibility at `parents(d)` is itself undo-aware. The recursion is well-founded, because `parents(d)` is strictly smaller than any version containing `d`.

Consequences:

- **Un-delete.** Undoing a delete makes its targets visible again, unless another active delete or an undone insert still hides them. The original `CharId` and author come back.
- **Concurrent deletes.** A character deleted by `d1` and `d2` stays hidden until both are undone.
- **Others' text survives.** A hidden character does not hide characters placed around or under it in the tree.
- **Undo never moves a character.** The FugueMax tree depends only on the inserts and their origins.

### 3.2 Positions

An insert or delete is interpreted at `V = text_parents` exactly as in 1a, using the visibility of §3.1:

- `leftOrigin` is the `(i−1)`-th visible character.
- `rightOrigin` is the next node after `leftOrigin` in the traversal of `tree(V)`, counting every invisible node.

### 3.3 Optimized replay obligations (Eg-walker, W2)

The optimized replay must equal §2–3.2 on every input.

- **Two versions, kept apart.**
  - **Prepare version `P`:** moved by retreat and advance.
  - **Effect version `E`:** everything applied.
  - Each version has its own control-op effectiveness, primary-op undone bits, and per-character state (insert applied and undone, number of active deletes).
- **Postcondition of `apply(e)`.**
  1. `P` is moved to `parents(e)`, and `e` is interpreted there.
  2. `P` becomes `parents(e) ∪ {e}`, and `E` becomes `E ∪ {e}`.
  3. Output is emitted only from `E`: the net visibility change of each character over the whole event. One control op can flip an insert and a delete of the same character, and only the net result is emitted.
- **Advance or retreat of a control op `c` in `P`.** Recompute, in `P`, every control op that `c` targets:
  - each from **all of its incoming `Revert`s that are still effective**;
  - propagating along `Revert` chains only where a value changed;
  - then recomputing the undone bits of the primary ops whose effective covering undos changed.

  A retreated `Revert` does not simply re-enable its targets. A target stays cancelled while another effective `Revert` lists it (E15; r2 review, finding 2).
- **Exact delete ranges.** A delete records the exact `CharId` ranges it targeted. Run-length records split along them.
- **Replaced invariant.** "Deleted in `P` ⇒ deleted in `E`" no longer holds, because `E` may contain a `Revert` that `P` lacks.
- **Rebuild bases.** A base `B` is usable for replaying a suffix `S` only if, for every control op in `S`, everything that can influence its effect is at or after `B`, or is held by stable ID. That includes:
  - every op it covers or transitively targets;
  - every **competing** `Revert` of those control ops, including ones on other branches of the DAG;
  - their horizons;
  - every character such an op can restore, with `CharId`, value, author, tree structure and delete targets.

  A placeholder for a visible range is not such a record. The empty base always works.

## 4. File tree

- **Definitional semantics.** The tree at `V` is the sorted replay of 1a-semantics §3 over the moves in `V` that are not undone at `V`.
  - Timestamps are derived on the full tree DAG, control ops and filtered moves included.
  - Filtering happens only at `do_op`.
- **Consequences.** Each holds only through that definition:
  - Undoing a move returns its child to wherever the remaining moves place it. A later move of the same node places it, **if that move passes `do_op`'s self and ancestor checks in the filtered replay** (E11).
  - A node whose parent is unplaced stays listed with that parent (E12).
  - A move skipped as a cycle can become effective once the move causing the cycle is undone, if it then passes the cycle check (E6).
- **Incremental semantics.** Apply a control op by undo–do–redo from the smallest timestamp among the moves whose undone bit changed.

## 5. Validity

All rules depend only on the op and its past.

- **V1, shape** (`replay_past`; the horizon from `ledger_past`).
  - **`Undo`.** It must cover at least one primary op. Otherwise `EmptyUndo`.
  - **`Revert`.** Its targets are one or more distinct control ops, each in its `replay_past` and its DAG.
  - **Reach of a `Revert`.** The primary ops it *reaches* are those covered by the `Undo`s reachable from its targets through `Revert` chains.
    - If every one of them is frozen for it, it is invalid (D30).
    - With mixed targets, it acts only on the unfrozen ones (§2).
    - Either violation of the `Revert` rules returns `InvalidRevert`.
  - Both errors come after `DuplicateEvent` and `MissingParent`. Archive availability never affects them.
- **V2, scope.** Covering never crosses DAGs.
  - A multi-document intent is undone by one `Undo` per document, plus one for the tree. They share the undoer's own intent, and each takes effect on its own.
  - A replica that has received some of them shows them partly applied.
- **V3, authorization** (ledger rule, B5; `ledger_past`).
  - `required(author, c)` is defined as follows:
    - for an `Undo` with `target.author = author`: `undo-own`; otherwise `undo-any`;
    - for a `Revert` of a control op `c` written by `author`: `required(author, c)`; otherwise `undo-any`.
  - A `Revert` needs the union of `required` over all its targets, checked once on its own ledger past, target and branch (r2 review, finding 8).
  - `undo-any` implies `undo-own`.
  - Signer and author must match the grant (architecture §4).
  - An op with missing authorization dependencies is parked.
  - So an agent holding only `undo-own` cannot cancel a person's undo of its work, alone or mixed into a batch.
- **V4, tree creation** (F7 as amended by D30).
  - A creating move encodes `child = New`, and the node ID is the `OpId` derived after hashing.
  - A later move names `Existing(id)`, where `id` is a node created in its `replay_past`, even if that node is currently unplaced.
  - `new_parent` is `ROOT`, `TRASH`, or such a node.
  - The reserved-node checks of 1a still apply to the decoded child.
- **Branches.** A control op belongs to its branch. Main-line materialization excludes proposal-branch ops until adoption (ADR 0018). Interaction with adoption is settled in Phase 5.
- **Not validity rules:**
  - a no-op `Undo`;
  - ops added to an intent after it was undone, which are not covered by that undo (E4, E9).

## 6. Worked examples (these become fixtures)

**Notation.** `→` is causal order and `∥` concurrency. `A`, `B`, `C`, `H` are authors, and `a1` is intent 1 of `A`. Fixtures encode each op's parents, intent key and grant. When `H` undoes another author's intent, it holds `undo-any`.

- **E1, concurrent deletes.**
  1. `A` inserts `ab` (`o1`, `a1`).
  2. `B` deletes `b` (`d1`, `b1`) ∥ `C` deletes `b` (`d2`, `c1`).
  3. `u1` undoes `b1`, after `d1`. With `d1, d2, u1` applied, the text is `a`.
  4. `u2` undoes `c1`. The text is `ab`, and `b` keeps `(o1, 1)` and author `A`.
- **E2, others' text survives.**
  1. `A` inserts `hello` (`o1`, `a1`).
  2. `B` inserts `X` at position 2 (`o2`): `heXllo`.
  3. `H` undoes `a1` (`u`): `X`.
  4. `H` reverts `u`: `heXllo`, with every `CharId` unchanged.
- **E3, a new undo beats a concurrent revert of an older one.**
  1. `A` inserts `x` (`o1`, `a1`).
  2. `H` undoes on device 1 (`u0`); `A` reverts `u0` (`r`, holding `undo-any`).
  3. `H` on device 2 undoes `a1` (`u`, with `u ∥ u0` and `u ∥ r`).
  4. All applied: the text is empty.
- **E4, coverage is the replay past.**
  1. `A` inserts `p` (`o1`, `a1`).
  2. `H` undoes `a1` (`u1`).
  3. `A` inserts `q` in `a1` (`o2`, with `o2 ∥ u1`).
  4. All applied: `q`. The fixture runs both delivery orders.
- **E5, author-scoped intents.**
  1. `A` inserts `m` and `B` inserts `n`, both with `IntentId` 7.
  2. `H` undoes `(A, 7)`: the text is `n`.
- **E6, tree.**
  1. `x` and `y` are created under `ROOT` (`cx`, `cy`; intents `x0`, `y0`).
  2. `m1` moves `x` under `y` (`k1`). `m2` is concurrent with `m1`, has a larger timestamp, and moves `y` under `x` (`k2`); it is skipped.
  3. Undo `k1`: `x → ROOT`, `y → x`.
- **E7, an old delete undone across critical versions.**
  1. A long sequential history has `L w R`: a left neighbour `L`, a word `w` (`ow`) and a right neighbour `R`, each inserted by a different intent.
  2. Another intent deletes `w` (`dw`). No other delete targets `w`, and no op ever undoes `L`, `R` or `ow`, or deletes `L` or `R`. The gaps `L|w` and `w|R` are never edited.
  3. Many unrelated edits elsewhere create several critical versions.
  4. Undoing `dw`'s intent yields `L w R` again, with `w`'s original `CharId`s. This runs with clearing on and off, and statistics show the rebuild path was taken.
- **E8, insert and delete in one intent.**
  1. `A` inserts `abc`, then deletes `b`, both in `a1`.
  2. Undo `a1`: the text is empty.
  3. Revert that undo: `ac`.
- **E9, revert one specific undo.**
  1. `a1` inserts `x`, and `U0` undoes `a1`.
  2. `a1` inserts `y` at position 0, and `U1` undoes `a1`: the text is empty.
  3. `Revert(U1)`: `y`.
- **E10, concurrent undos are distinct.**
  1. `i` inserts `x`, and `U1 ∥ U2` undo its intent.
  2. `R` reverts `U1`, after `U1` only.
  3. All applied: `x` is hidden. With only `i, U1, R`: `x` is visible.
- **E11, undo of a creating move.**
  1. `cp` creates `p` under `ROOT`, and `c` creates `x` under `ROOT`.
  2. `m`, of another intent, moves `Existing(x)` under `p`.
  3. Undo `c`'s intent: `x → p`.
  4. Variant: `m` instead requests `x → x`. It is skipped as a self-move, so after the undo `x` has no entry.
- **E12, child of an unplaced node.**
  1. `c = New(ROOT)` with intent `K` creates `x`. Then `z = New(x)` with intent `J ≠ K` creates `z` under `x`.
  2. Undo `K`: `x` has no entry, and `z → x` is still listed.
  3. Variant: if `z` also has intent `K` and the undo saw it, both are filtered, and `z` has no entry either.
- **E13, the prepare and effect versions differ.**
  1. Take E10's history.
  2. An insert `y` at position 1 with parents `{R}` is valid, because `x` is visible there.
  3. At a replica holding everything, `y` follows `x` in the tree, and the visible text is `y`.
- **E14, a three-level chain.**
  1. `i` inserts `x`, then `u` undoes it, `r` reverts `u`, and `s` reverts `r`.
  2. After each step the text is `x`, empty, `x`, empty.
- **E15, retreat of one of two competing reverts.**
  1. `i` inserts `x`, and `u` undoes it.
  2. `r1 ∥ r2` each revert `u`. With both applied, `x` is visible.
  3. An insert `y` at position 1 with parents `{r2}` is valid.
  4. To reach that insert, the walker must retreat `r1`. After the retreat, `u` must stay cancelled, because `r2` is still effective.
  5. An unrelated event first merges both branches, so the retreat is really executed.
  6. Expected result: `xy`.
- **E16, the horizon freezes state** (with [1b-compaction.md](1b-compaction.md)).
  1. `i` inserts `x`, and `u` undoes it. Both fall below `U_{k−1}`.
  2. Epoch `k` is compacted.
  3. A main-line `Revert([u])` whose ledger past contains `M_{k−1}` is `InvalidRevert`. Full and compacted replicas agree.
  4. Variant: a `Revert` targeting `u` and a newer undo `u′` of an unfrozen op acts only on `u′`'s op.

## 7. Checkable rules

These are the gate for the B3 implementation, in `ReferenceText`, `EgWalkerText` and `MoveTree`.

- **U1.** Undo state is §2, including the per-op horizon filter.
- **U2.** Visibility is §3.1, with `targets(d)` fixed at `parents(d)`.
- **U3.** Positions are interpreted against undo-aware visibility.
- **U4.** For any version `V` and control op `c` with parents in `V`, the full traversal of `V ∪ {c}`, invisible nodes included, equals that of `V`.
- **U5.** Un-delete keeps `CharId` and author.
- **U6.** The tree is §4, with timestamps from the full tree DAG.
- **U7.** `EmptyUndo` and `InvalidRevert` are returned as V1 defines them, and V4 holds. `apply` leaves the replica unchanged on every error.
- **U8, convergence.** Every causal delivery order gives the same U9 output.
- **U9, compared output.**
  - `visible()` as in 1a.
  - `undone()`: each undone primary op, with the effective undos covering it.
  - `control()`: each control op with its effective bit.

  Undoers and redoers are attributed in these, separately from authors. [1b-compaction.md](1b-compaction.md) keeps all three across compaction.
- **U10, differential.**
  - `ReferenceText` and `EgWalkerText` agree after every event, in 4 causal orders, on `testkit` histories with random `Undo` and `Revert` ops.
  - `MoveTree` agrees with §4.
- **U11, exhaustive.**
  - Text: up to 4 events, at most 2 of them control ops.
  - Tree: up to 3 moves plus 2 control ops over 3 nodes.
  - Report any bound that takes more than 60 s in a debug build.
  - Intent keys come from `{(A, 0), (A, 1), (B, 0)}`, with the author derived from the key. This argument covers only the covering predicate.
  - Attribution is tested separately: three authors, invariance under renaming, and an independent undoer.
  - Longer control chains are covered by fixtures E14 and E15.
- **U12, fixtures.** E1–E16.
- **U13.** Undo across critical versions (E7), with and without clearing. Statistics show the rebuild path was taken.
- **U14, mutation checks.** Each of the following must fail at least one test:

| Mutant | Witness |
|---|---|
| `Revert` as intent-level redo | E9 |
| Coverage ignoring the replay past | E4 |
| Intents ignoring the author | E5 |
| Un-delete creating a new character | E1, exact `CharId` |
| Undoing an insert also hides characters inside it | E2 |
| `P` and `E` sharing one undo state | E13 |
| A retreated `Revert` re-enables its targets unconditionally | E15, position probe |
| Rebuild from a visible-only base | E7 |
| Horizon not applied to `Revert` | E16 |
| Lamport recomputed on the filtered tree DAG | `c → U(c) → R(U) → m` and `c → n`, where `m` and `n` rename the same node and `id(n) > id(m)`. On the full DAG `m` replays last; on the filtered DAG both have the same height and `n` replays last. |

## 8. Interplay with compaction

[1b-compaction.md](1b-compaction.md) owns:

- where the horizon lies and when it is reclaimed;
- what a replica keeps:
  - delete targets, restorable characters, the move log including skipped moves, and the creation index of `New` moves;
  - the frozen state as observed through `undone()` and `control()`.
- the rule that validity never depends on archive availability.

Under D30, a frozen op's state never changes again, so compaction keeps its observed state and drops what would recompute it.

## 9. Rejected alternatives

- **Redo as an intent-level action** (r1). It cannot revert one specific undo: E9, and the concurrent variant in the r1 review record.
- **Undo counts** (Zed's undo map). It loses which undo a redo cancels, and needs counts on the wire or derived per op. E3 separates its conflict policy from this spec's.
- **One repository-level undo carrying a frontier per document.** F4 does not strictly forbid it, but it costs extra encoding, per-document authorization and partial-arrival handling.
- **Intent id equal to the hash of the intent's first op.** The first op cannot contain its own hash, and the id would take 32 bytes instead of 16.
- **Redo as a new element** (Yjs). It breaks the `CharId` and attribution contract of report §6.7. Yjs follows `redone` links for relative positions, with documented limits across clients.
- **Unbounded `Revert` across the horizon.** The owner rejected it in D30. It would keep the content and control history of every undone op for ever.

## 10. Format consequences (for F11, F12 and B5)

- **Envelope:** a mandatory `intent: IntentId` (16 bytes), read with `author`.
- **Target:** a document (text DAG) or the tree (its own target value, with tree parents).
- **Payloads:**
  - `Undo { target_author, target_intent }`;
  - `Revert { targets: [OpId] }`, non-empty, sorted and without duplicates.
- **Tree move:** `child: New | Existing(NodeId)` (V4).
- **Capability op types:** `undo-own` and `undo-any`, where `undo-any` implies `undo-own`.
- **B5 fixes:**
  - tags and illegal combinations;
  - the batch-authorization vectors: a mixed target list, a same-author revert after the author's capability was reduced, and legal co-signing;
  - positive and negative encoding vectors.
- **Model types** (Claude, at the start of the B3 implementation):
  - `IntentId`;
  - `intent` on `TextEvent` and `TreeEvent`;
  - `TextOp::{Undo, Revert}`;
  - `TreeOp { Move, Undo, Revert }`;
  - `NodeRef`;
  - a horizon input on control ops;
  - `ReplayError::{EmptyUndo, InvalidRevert}` and a V4 error.

## 11. Invariants for an ADR

- Undo is by ID and never moves a character.
- A control op acts only on ops in its replay past, and never on ops frozen for it.
- An `Undo` stays effective until a `Revert` that saw it cancels it.
- Intents are scoped by author.
- A node's ID is the `OpId` of its creating move, which encodes `New`.

Proposed home: the Op v1 ADR at B7 (Q4).

## 12. Owner questions

- **Q1. Decided (D30):** redo reverts specific undo ops, and the horizon freezes state.
- **Q2.** Undoing another actor's intent, or reverting another actor's control op, needs `undo-any`. The owner holds it, and agents get `undo-own` by default.
- **Q3.** A multi-document intent is undone by one op per document, plus one for the tree (default).
- **Q4.** Record §11 in the Op v1 ADR (default) or in its own ADR.

## Changes in r3 (from the r2 delta review)

| r2 finding | Fix |
|---|---|
| 1 `Revert` past the horizon (blocker) | Per-op horizon filter for every control op (§1, §2); `InvalidRevert` when every reached op is frozen (V1); E16; D30 |
| 2 Retreat re-enables targets (blocker) | Recompute from all remaining effective incoming `Revert`s, and propagate only on change (§3.3); E15 |
| 3 Audit output lost across compaction (blocker) | U9 kept across compaction ([1b-compaction.md](1b-compaction.md)); frozen state is final under D30 (§8) |
| 4 Tree log after a seal (blocker, B4) | Per-DAG lower bound in [1b-compaction.md](1b-compaction.md) §3.1; the creation index is kept (§8) |
| 5 Horizon input undefined | `H(c)` resolved by the ledger and passed with the op (§1) |
| 6 Rebuild base not sufficient | Competing `Revert`s and horizons are part of the condition (§3.3) |
| 7 Consequences missing preconditions | Idempotence per covered op (§2); tree consequences conditional on `do_op` (§4); E11 variant |
| 8 Batch `Revert` authorization | `required` and its union; `undo-any` implies `undo-own` (V3); B5 vectors |
| 9 Fixture gaps and unobservable mutants | E7, E11 and E12 completed; E14 to E16 added; a witness per mutant, including the Lamport vector (§7) |
| 10 Well-foundedness wording | Finite versions, reverse topological order; "no counters" limited to the wire (§2) |
