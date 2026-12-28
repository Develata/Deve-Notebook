# Phase 1b undo semantics (B3 spec, draft r5)

Status: **r5, signed off by the owner (2026-11-22, D32)**; implementation in [1b-b3.md](1b-b3.md) (`1b.md`, B3). No implementation starts before both.

**Review history:**

- r1 was rejected ([record](../research/2026-11-22-undo-spec-r1-codex-review.md)).
- The r2 delta review kept the `Revert` model and named two remaining blockers ([record](../research/2026-11-22-undo-spec-r2-codex-review.md)).
- r3 applied the owner's D30: redo is a `Revert` of specific undo ops, and the undo horizon freezes state.
- The r3 delta review found the semantics well-defined ([record](../research/2026-11-22-undo-spec-r3-codex-review.md)). Its blockers concern how the per-op state is reported and summarized.
- r4 fixed them.
- The r4 review ([record](../research/2026-11-22-undo-spec-r4-codex-review.md)) passed the rules v1 single-DAG kernel with no blocker, and found two local blockers. r5 fixes both: multi-document scope (V2), and the tree target encoding for F11. "Changes in r5" at the end maps each finding to its fix.

**Rules v1 and v2 (D31).**

- Under rules v1 no epoch manifest can exist, so `H(c) = ∅` for every control op. The horizon clauses below have no effect.
- The v1 kernel takes no horizon input. With an empty horizon a control op is effective for all of its reach or none, so one bit per control op suffices (U9's `effective_on` is then all of `reach` or empty). Rules v2 adds the horizon input and the per-pair relation as a kernel extension. This replaces an earlier sentence promising no kernel change in v2 (B3 skeleton, D32 note).
- E16 and E17 are rules v2 fixtures.
- Every other rule here is rules v1.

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
  - This is the one way `auth_deps` affect replay: through the resolved horizon, never through positions. Architecture §4 records it as a consequence of D30.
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

**Effectiveness is a relation on pairs `(c, o)`, not a bit per control op.** Across the horizon, one control op can be effective for one primary op and not for another (E17):

1. `u` covers `x` and `y`.
2. `r = Revert([u])` sees a manifest that freezes `x` only.
3. `r` cancels `u` for `y` but not for `x`.
4. The text shows `y`, and `x` stays hidden.

Outputs, propagation and snapshots all use the pair relation (U9, §3.3, §8).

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
- **Advance or retreat of a control op `c` in `P`.** For each primary op `o` that `c` reaches, recompute, in `P`, the pairs `(t, o)` for every control op `t` that `c` targets:
  - each from **all of its incoming `Revert`s that are still effective for `o`**;
  - propagating along `Revert` chains only where a pair changed;
  - then recomputing `o`'s undone bit.

  An implementation may share one value across the primary ops whose horizons agree. Without manifests, all of them do.

  A retreated `Revert` does not simply re-enable its targets. A target stays cancelled while another effective `Revert` lists it (E15; r2 review, finding 2).
- **Exact delete ranges.** A delete records the exact `CharId` ranges it targeted. Run-length records split along them.
- **Equivalent representations** (accepted at B3 integration, after the U2 review). The two obligations above may be met by an equivalent representation, provided the outputs are identical:
  - the effect side may keep a per-character `deleted` bit, recomputed from the exact targets of all active deletes when a delete flips, instead of a count;
  - exact delete targets may be recovered by replaying from a base that passes the rebuild-base condition, instead of being stored across clearing.

  The costs are documented in the kernel: a rescan per delete flip, and possibly a long replay to undo an old delete. B6 measures the latter.
- **Replaced invariant.** "Deleted in `P` ⇒ deleted in `E`" no longer holds, because `E` may contain a `Revert` that `P` lacks.
- **Rebuild bases.** A base `B` is usable for replaying a suffix `S` only if, for every control op in `S`, everything that can influence its effect is at or after `B`, or is held by stable ID. That includes:
  - every op it covers or transitively targets;
  - every **competing** `Revert` of those control ops, including ones on other branches of the DAG;
  - every still-effective `Undo` that covers a primary op the suffix reaches, even one the suffix does not name (r4 review: with `u1 ∥ u2` both covering `i`, reverting `u1` must not re-show `x`, because `u2` still hides it);
  - each such character's active-delete contributions, as a count or an index;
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
  - If no undone bit changed, no replay is needed. This happens, for example, when a second concurrent undo covers an already undone move.
  - The audit relation (U9) is still updated.

## 5. Validity

All rules depend only on the op and its past.

- **V1, shape** (`replay_past`; the horizon from `ledger_past`).
  - **`Undo`.** It must cover at least one primary op. Otherwise `EmptyUndo`.
  - **`Revert`.** Its targets are one or more distinct control ops, each in its `replay_past` and its DAG.
  - **Reach of a `Revert`.** The primary ops it *reaches* are those covered by the `Undo`s reachable from **any** of its targets through `Revert` chains.
    - Freezing is judged against the `Revert`'s own `H(r)`.
    - If every op in that union is frozen for it, it is invalid (D30; `docs/work/1b.md`, owner checkpoint item 1).
    - Otherwise it is valid and acts only on the unfrozen ops (§2). A target whose own reach is entirely frozen may still appear in a valid batch.
    - Either violation of the `Revert` rules returns `InvalidRevert`.
  - Both errors come after `DuplicateEvent` and `MissingParent`. Archive availability never affects them.
- **V2, scope.** Covering never crosses DAGs.
  - A multi-document intent is undone by one `Undo` per DAG in which the undoer's base holds at least one primary op of that intent, and only those. An intent that touched two documents and no tree move takes two `Undo`s; one that also moved a node takes a third, for the tree (E19). The `Undo`s share the undoer's own intent, and each takes effect on its own.
  - A replica that has received some of them shows them partly applied.
- **V3, authorization** (ledger rule, B5; `ledger_past`).
  - **Capability level of a control op.**
    - For an `Undo`: `undo-own` if `target.author` is its own author, otherwise `undo-any`.
    - For a `Revert`: the highest of `edge(author, t)` over its targets `t`.
  - **Edge rule.** `edge(a, t)` is `level(t)` if `t` was written by `a`, and `undo-any` otherwise.
  - **Check.** A new `Revert` by author `a` needs the highest `edge(a, t)` over its targets. It is checked once, on its own ledger past, target and branch.
  - **Retention.** `level(c)` is fixed when `c` is applied. Together with `c`'s author, it is kept for every control op for ever, including after compaction (§8). A later `Revert` that names a frozen control op is then authorized exactly as before compaction (r3 review, finding 3).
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
  4. Undoing `dw`'s intent yields `L w R` again, with `w`'s original `CharId`s. This runs with clearing on and off.
  5. The fixture fixes a non-empty rebuild base after `dw`, where `w` is not visible. The test checks that this base is either rejected, or used with `w`'s record fetched by stable ID. A rebuild from the empty base does not satisfy it.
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
  5. A neutral merge comes first: `r3 = Revert([u])` with parents `{r1, r2}`, which changes no text. The probe is applied after it, so the retreat of `r1` is really executed.
  6. Expected result: `xy`.
- **E16, the horizon freezes state** (with [1b-compaction.md](1b-compaction.md)).
  1. `i` inserts `x`, and `u` undoes it. Both fall below `U_{k−1}`.
  2. Epoch `k` is compacted.
  3. A main-line `Revert([u])` whose ledger past contains `M_{k−1}` is `InvalidRevert`. Full and compacted replicas agree.
  4. Variant: a `Revert` targeting `u` and a newer undo `u′` of an unfrozen op acts only on `u′`'s op.
- **E17, one undo across the horizon** (r3 review, finding 1).
  1. One intent inserts `x`, then `y`.
  2. `u` covers both.
  3. `x` falls below `U_j`, and `y` does not.
  4. `r = Revert([u])` sees `M_j`. The text is `y`.
  5. `control()[u]` is effective for `x` only. `control()[r]` is effective for `y`.
  6. After a further seal and compaction freeze `y` too, full and reloaded replicas give the same output.
  7. Two companion `Revert`s of a frozen-target control op differ only in whether their `auth_deps` reach `M_k`. The one that does not reach `M_k` is accepted, and the one that does is `InvalidRevert`.
- **E18, a batch `Revert` over a chain** (rules v1).
  1. `i` inserts `x`, then `u` undoes it, and `r = Revert([u])`.
  2. `s = Revert([u, r])`.
  3. `r` is cancelled, but `s` cancels `u` directly, so `x` stays visible.
  4. Expected: `control()[u] = {}`, `control()[r] = {}`, `control()[s] = {x}`.
  5. The same history is also encoded with every ID order, and the result must not depend on the order in which targets are visited.
- **E19, multi-document scope** (rules v1).
  1. Intent `K` inserts `x` in `D1` and `y` in `D2`, and makes no tree move. Undoing `K` takes exactly two `Undo`s, and a tree `Undo` would be `EmptyUndo`.
  2. With one tree move in `K` as well, it takes three.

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
  - `control()`: every control op, including those with an empty set, with its ID, its author and `effective_on(c) = { o ∈ reach(c) ∩ V | c is effective for o }`.
    - `reach(Undo u)` is the set of primary ops `u` covers.
    - `reach(Revert r)` is the union of `reach(t)` over its targets `t`.
    - This is the pair relation of §2 restricted to the pairs that can matter. An `Undo` of `x` alone reports `{x}` even though, by §2, it is also "effective" for an unrelated `y` it does not cover (r4 review).
  - For the tree, `nodes()` as in 1a.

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
- **U12, fixtures.** E1–E15, E18 and E19 are rules v1. E16 and E17 are rules v2 (D31).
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
| Horizon not applied to `Revert` | E16 (**rules v2 only**) |
| One effective bit per control op instead of per pair | E17 (**rules v2 only**: with an empty horizon the two are equivalent, so no v1 history can kill it) |
| Batch `Revert` toggling targets one by one | E18 |
| Lamport recomputed on the filtered tree DAG | `c → U(c) → R(U) → m` and `c → n`, where `m` and `n` rename the same node and `id(n) > id(m)`. On the full DAG `m` replays last; on the filtered DAG both have the same height and `n` replays last. A second vector catches a mutant that drops only undone moves and keeps control nodes: `c → d → m` and `c → n`, with `m` and `n` renaming the same node, `id(n) > id(m)`, and only `d` undone at the end. The correct heights are 3 and 2; with `d` contracted they are 2 and 2, and the final names differ. |

## 8. Interplay with compaction

> **Changed by D162, D166 and D167 (ADR 0028).** The first release has no horizon and no archive. A device can delete a document's old history from itself. What an undo means does not change by it: a device does not sign one that reaches into what it has deleted, and for one that it receives it gets that history back ([5b-cut.md](5b-cut.md)). Of the list below, which control op acted on what in the deleted part is not kept. The rest of this section describes the older design.

[1b-compaction.md](1b-compaction.md) owns:

- where the horizon lies and when it is reclaimed;
- what a replica keeps:
  - delete targets, restorable characters, the move log including skipped moves, and the creation index of `New` moves;
  - the frozen state as observed through `undone()` and `control()`, as the pair relation of §2;
  - for every control op, for ever: its author and `level` (V3), and its reach, with the first horizon that freezes each reached op. A new `Revert` is then judged against its own `H(r)`. A single "entirely frozen" bit is only a shortcut, valid relative to the guaranteed reclaim line;
  - for every character, the number of frozen active deletes, combined with the deletes that can still change.
- **The order of checks for an incoming op**, shared with B4 (`1b-compaction-tables.md` §2):
  1. validity from the op's own past, wherever the hot layer can decide it;
  2. otherwise `pending` until the archive decides;
  3. then classification.

  An old-base `Revert` that names a primary op is therefore `InvalidRevert`, never `late` (r3 review, finding 6).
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
- **Target:** `Doc(DocId)` for the text DAG of one document, or `Tree` for the repository's tree DAG.
  - A tree op's parents are tree ops.
  - The moved node is in the payload (`child: New | Existing`), never in the envelope target. A creating move cannot name its own ID (F7), and one tree `Undo` can act on moves of several nodes.
  - So F11's `NodeId` target is replaced by `Tree` (a consequence of D30's F7 amendment).
  - B5 fixes the tag, the illegal combinations (a text payload with `Tree`, tree parents on a `Doc` op) and signed vectors: a tree `New`, a tree `Undo` over moves of two nodes, and a target–parent mismatch.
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
- **Q3.** A multi-document intent is undone by one op per DAG it touched (default; V2).
- **Q4.** Record §11 in the Op v1 ADR (default) or in its own ADR.

## Changes in r5 (from the r4 review)

| r4 finding | Fix |
|---|---|
| Multi-document scope demands an impossible tree `Undo` (blocker, v1) | One `Undo` per DAG the intent touched (V2, Q3); E19 |
| No unique envelope target for tree ops (blocker, F11 only) | `Doc(DocId)` or `Tree`; the node goes in the payload (§10); F11 updated |
| U9 is not literally the §2 relation | `effective_on` defined over `reach` (U9) |
| Non-empty rebuild base misses independent covering undos | Added to the condition (§3.3) |
| No fixed vector for a batch `Revert` | E18 |
| U12 and U14 rows that cannot hold in v1 | Marked rules v2 (U12, U14) |

## Changes in r4 (from the r3 delta review)

| r3 finding | Fix |
|---|---|
| 1 `control()` cannot express per-op effectiveness (blocker) | Effectiveness as a pair relation (§2); U9 `control()` reports it; propagation per pair (§3.3); E17 |
| 2 One frozen bit cannot answer different `H(r)` (blocker) | Reach over the union of targets, judged against `H(r)` (V1); reach kept with freeze points; the bit is only a shortcut (§8) |
| 3 Authorization of frozen targets in a mixed batch (blocker) | One recursive edge rule; `level(c)` and author kept for ever (V3, §8) |
| 4 Frozen deletes per character | Count of frozen active deletes per character kept (§8) |
| 5 `auth_deps` affect replay | Stated in §1 and recorded in architecture §4 |
| 6 Old-base invalid `Revert`: two outcomes | One order of checks, shared with B4 (§8) |
| 7 Empty tree replay interval; tree missing from U9 | Skip replay, still update audit (§4); `nodes()` in U9 |
| 8 Witnesses that pass without the fault | E7 fixes the base; E15 neutral merge; second Lamport vector (§6–7) |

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
