# Phase 1b undo semantics (B3 spec, draft r2)

Status: **draft r2, awaiting cross-model re-review and owner sign-off** (`1b.md`, B3). No implementation starts before both.

- **r1 review:** rejected, 3 blockers ([record](../research/2026-11-22-undo-spec-r1-codex-review.md)).
- **The main change in r2:** redo no longer targets an intent. It reverts specific undo ops (§2). "Changes in r2" at the end maps every finding to its fix.

**Scope.**

- **In scope:** per-actor undo and redo for text and for the file tree, as ledger ops. It defines what the replicas compute and what makes these ops valid.
- **Not in scope:**
  - which intent a client undoes next (an editor's undo stack);
  - undo of adopted proposals (spike 4, Phase 5);
  - the undo horizon, which [1b-compaction.md](1b-compaction.md) §4 defines.

**Sources.**

- ADR 0017: per-actor undo is a signed op naming the intent it reverts. Undoing a delete restores the original element. A character stays hidden until every concurrent delete of it is undone.
- ADR 0018: undo one actor's work amid others' edits.
- CRDT report:
  - §5, the per-author undo row: inverse by ID, appended as a new signed op, keeping others' characters written inside;
  - §6.7: un-delete keeps the original ID and author, and the undoer is recorded separately.
- GPT-6.2 report §5, the per-author undo row.
- [1a-semantics.md](1a-semantics.md): every rule there still holds unless this file changes it.

No published semantics covers persistent, cross-device, per-actor undo over a FugueMax list. Stewen and Kleppmann (2024) treat a multi-value register. Passing the tests below is evidence, not proof.

## r3 worklist (from the r2 delta review)

- **Without owner input:**
  - retreat of a `Revert` recomputes each target from the remaining effective `Revert`s (finding 2);
  - `apply(e)` states its postcondition on both `P` and `E`;
  - effectiveness is defined on finite versions in reverse topological order, and "nothing stored" is limited to wire fields (10);
  - the ledger passes each `Undo`'s resolved horizon to the kernel (5);
  - a non-empty rebuild base needs every competing incoming `Revert` to be recoverable (6);
  - idempotence holds per covered primary op, and the tree consequences hold only if `do_op` passes (7);
  - batch `Revert` authorization is the union over its targets, and `undo-any` implies `undo-own` (8);
  - the preconditions of E7, E11 and E12 are fixed; a three-level control chain and a position probe for retreat are added; the Lamport mutant gets a fixed vector (9).
- **After owner item 1:** the horizon rule for `Revert` (finding 1), and the frozen audit output shared with B4 (3).
- **With B4:** the tree lower bound and the retained log (4).

## 1. Terms

- **Intent.** Every op carries an `intent: IntentId` (16 bytes) for one user action, such as a typing burst, a paste or an agent transaction. A client draws a fresh random value for each new action.
  - Reusing a value deliberately means "the same action". The author is responsible for it.
  - An accidental reuse merges two of that author's own actions. It never reaches another author's ops, because intents are scoped by author.
- **Intent key.** The pair `(author, intent)`.
- **Primary op.** A text insert, a text delete, or a tree move.
- **Control op.** One of:
  - `Undo { target: IntentKey }`;
  - `Revert { targets: [OpId] }`, which cancels the listed control ops.

  A user's "redo" is a `Revert` of the undo ops it cancels. "Undo the redo" is a `Revert` of that `Revert`.
- **Scope.** A control op acts in one DAG: a document's text DAG, or the tree DAG. The envelope target names which (§10).
- **Two notions of past** (architecture §4):
  - `replay_past(e)` is the closure of `e`'s parents within its own DAG: `text_parents`, or tree parents. Covering and position interpretation use it.
  - `ledger_past(e)` is the full causal past: own-DAG parents plus `auth_deps`, closed. Authorization uses it (V3).
- **Covering.** An `Undo u` *covers* a primary op `o` when all of these hold:
  - `o` and `u` are in the same DAG;
  - `key(o) = u.target`;
  - `o ∈ replay_past(u)`;
  - `o` is not below the undo horizon of any epoch manifest in `ledger_past(u)` ([1b-compaction.md](1b-compaction.md) §4).

## 2. Undo state

For a version `V` (closed under each DAG's parents):

- A control op `c ∈ V` is **effective at `V`** iff no effective `Revert r ∈ V` lists `c` among its targets.

  This is well-founded: a `Revert` may only target control ops in its `replay_past` (V1), so the recursion runs along a finite chain into the past.
- A primary op `o ∈ V` is **undone at `V`** iff some effective `Undo` in `V` covers it.

Consequences:

- **Every undo stays until someone who saw it reverts it.** A `Revert` cancels exactly the undo ops it names, and nothing it did not see. Take two concurrent undos of the same intent: reverting one leaves the other effective (E10).
- **No conflict rule is needed.** A new `Undo` concurrent with a `Revert` of an older undo is itself effective, so the op is undone (E3). This is r1's "undo wins" outcome, now a consequence rather than a tie-break. r1's owner question Q1 is gone.
- **Redo can target a specific undo** (E9).
  1. Intent `K` inserts `x`, and `U0` undoes `K`.
  2. `K` then inserts `y`, which is allowed: ops added later are not covered. `U1` undoes `K`.
  3. `Revert(U1)` gives `y`, with `x` still hidden by `U0`.
- **Idempotence covers only the current visible state.** Two concurrent undos hide the same text as one. They remain two signed events with different futures (E10), so neither may be dropped or merged.
- **No counters.** The state depends only on `V` and its parent relation. Nothing is counted or stored (F6).
- **Control ops are not coverable.** An `Undo` acts only on primary ops. A control op is cancelled only by a `Revert`.

## 3. Text

### 3.1 Visibility

A character `c` inserted by op `ins(c)` is **visible at `V`** iff all three hold:

1. `ins(c) ∈ V`;
2. `ins(c)` is not undone at `V`;
3. no delete `d ∈ V` with `c ∈ targets(d)` is active at `V`. A delete is **active** when it is not undone at `V`.

`targets(d)` is the set of characters visible at `parents(d)` in `[pos, pos + len)`.

- It is fixed once and for all by `d`'s parent version. Later control ops never change which characters a delete names.
- Visibility at `parents(d)` is itself undo-aware. The recursion is well-founded, because `parents(d)` is a strictly smaller version.

Consequences:

- **Un-delete.** Undoing a delete makes its targets visible again, unless another active delete or an undone insert still hides them. The character comes back with its original `CharId` and author.
- **Concurrent deletes.** A character deleted by `d1` and `d2` stays hidden until both are undone.
- **Others' text survives.** Undoing an insert hides only that op's characters. A hidden character does not hide the characters placed around or under it in the tree.
- **Undo never moves a character.** The FugueMax tree depends only on the insert ops and their origins. Control ops change visibility, never parent, side or sibling order.

### 3.2 Positions

An insert or delete is interpreted at `V = text_parents`, exactly as in 1a, using the undo-aware visibility of §3.1:

- `leftOrigin` is the `(i−1)`-th character visible at `V`.
- `rightOrigin` is the next node after `leftOrigin` in the traversal of `tree(V)` including every invisible node: tombstones and characters of undone inserts alike.

### 3.3 Optimized replay obligations (Eg-walker, W2)

The optimized replay must equal §2–3.2 on every input. The data layout is the implementer's choice, but the following must hold.

- **Two versions, kept apart.**
  - The prepare version `P` moves by retreat and advance. The effect version `E` is everything applied.
  - Each version keeps its own state:
    - which control ops are effective;
    - which primary ops are undone;
    - for each character, whether its insert is applied and undone, and how many active deletes target it.
  - Advance and retreat change `P` only. Applying an event changes `E`.
  - Output is emitted only from `E`, as the net visibility change of each character after the whole event. A control op can affect both the insert and a delete of the same character; only the net result is emitted.
- **Advance and retreat of a control op.**
  - When a control op enters or leaves `P`, recompute the effectiveness of the control ops it targets, transitively along `Revert` chains. Then recompute the undone bit of every primary op whose covering undos changed.
  - Retreat must restore what the op had cancelled: retreating a `Revert` makes its targets effective again.
- **Delete targets are exact.** A delete records the exact `CharId` ranges it targeted, when it is first integrated. Run-length records must split along those ranges: undoing one of two deletes that each hide one character of `ab` restores only that character.
- **The 1a invariant "deleted in `P` ⇒ deleted in `E`" no longer holds**, because `E` may contain a `Revert` that `P` lacks. It is replaced by the per-version state above.
- **Rebuild bases.** [E] clears internal state at critical versions and later rebuilds from a base `B`. With control ops, `B` is usable for replaying a suffix `S` only if, for every control op in `S`:
  - every op it covers or transitively targets is at or after `B`, or its record is still held by stable ID; the record holds the `CharId`, value, author, tree structure and delete targets;
  - every character such an op can restore is held the same way.

  A placeholder that stands for a visible range at `B` is not such a record. Replaying from the empty version is always a correct base.

## 4. File tree

- **Definitional semantics.** The tree at `V` is the sorted replay of 1a-semantics §3 over the moves in `V` that are not undone at `V`.
  - Timestamps are derived on the full tree DAG, control ops and filtered moves included. Filtering happens only at `do_op`.
  - Control ops do not take part in the replay themselves.
- **Consequences.** Each holds only through that definition, and with its conditions:
  - Undoing a move returns its child to wherever the remaining moves place it. A later move of the same node still places it, even when the undone move created the node (E11).
  - A node whose parent is unplaced stays listed with that parent, as in 1a (E12).
  - A move skipped as a cycle can become effective once the move causing the cycle is undone (E6), if it passes the cycle check in the filtered replay.
- **Incremental semantics.** Apply a control op by undo–do–redo from the smallest timestamp among the moves whose undone bit changed. The result must equal the definitional semantics in every delivery order.

## 5. Validity

All rules depend only on the op and its past, so every replica decides the same way (architecture §4).

- **V1, shape** (`replay_past`).
  - An `Undo` must cover at least one primary op. Otherwise the replicas return `EmptyUndo`.
  - A `Revert` must list one or more distinct control ops, each in its `replay_past` and in its DAG. Otherwise the replicas return `InvalidRevert`.
  - Both come after `DuplicateEvent` and `MissingParent` in the error precedence.
  - Whether the archive is currently reachable never affects these rules.
- **V2, scope.** Covering never crosses DAGs. Undoing a multi-document intent takes one `Undo` per document, plus one for the tree. They share the undoer's own intent, and each takes effect on its own. A replica that has received only some of them shows them partly applied; the shared intent does not prove that the group is complete.
- **V3, authorization** (ledger rule, B5; `ledger_past`).
  - **Undo.** An author undoing its own intent (`target.author = author`) needs the op type `undo-own` on the target and branch. Anyone else needs `undo-any`.
  - **Revert.** Reverting a control op written by the same author needs the capability that op needed. Reverting anyone else's needs `undo-any`. So an agent cannot cancel a person's undo of its work with only `undo-own`.
  - Signer and author must match the grant, as for every op (architecture §4).
  - An op whose authorization dependencies are missing is parked.
- **V4, tree creation (F7).** The ID of a new node is the `OpId` of the move that creates it. A move cannot encode its own hash, so:
  - a creating move encodes `child = New`, and the node ID is derived after hashing;
  - any later move names it as `Existing(id)`, where `id` is a node created in its `replay_past`;
  - `new_parent` is `ROOT`, `TRASH`, or such a node.

  This settles 1a's open point "moving under a node that was never placed".
- **Branches.** A control op belongs to its branch like any op. Materializing the main line excludes proposal-branch ops until adoption (ADR 0018), so a capability on a proposal branch cannot change the main-line view. How control ops interact with adoption is settled with branches in Phase 5, and checked again then.
- **Not a validity rule:**
  - A no-op `Undo`, of an op already undone in `u`'s view, is valid.
  - Ops added to an intent after an undo of it are valid and are not covered by it (E4, E9).

## 6. Worked examples (these become fixtures)

IDs are small integers; `→` is causal order and `∥` is concurrency. `A`, `B`, `C`, `H` are authors, and `a1` is intent 1 of `A`. Fixtures encode each op's parents, intent key and grant. Where `H` undoes another author's intent, `H` holds `undo-any`.

- **E1, concurrent deletes.**
  1. `A` inserts `ab` (`o1`, `a1`).
  2. `B` deletes `b` (`d1`, `b1`) ∥ `C` deletes `b` (`d2`, `c1`).
  3. `B` undoes `b1` (`u1`, after `d1`). With `d1, d2, u1` applied, the result is `a`.
  4. `C` undoes `c1` (`u2`). The result is `ab`, and `b` keeps `CharId (o1, 1)` and author `A`.
- **E2, others' text survives.**
  1. `A` inserts `hello` (`o1`, `a1`).
  2. `B` inserts `X` at position 2 (`o2`, after `o1`): `heXllo`.
  3. `H` undoes `a1` (`u`, after `o2`): `X`.
  4. `H` reverts `u`: `heXllo`, with every `CharId` unchanged.
- **E3, a new undo beats a concurrent revert of an older one.**
  1. `A` inserts `x` (`o1`, `a1`).
  2. `H` undoes `a1` on device 1 (`u0`), and `A` reverts `u0` (`r`, after `u0`, holding `undo-any`).
  3. `H` on device 2, having seen `o1` only, undoes `a1` (`u`, `u ∥ u0`, `u ∥ r`).
  4. With everything applied, `u` is effective, and the result is empty.
- **E4, coverage is the replay past.**
  1. `A` inserts `p` (`o1`, `a1`).
  2. `H` undoes `a1` (`u1`, after `o1`).
  3. `A` inserts `q` in `a1` (`o2`, after `o1`, `o2 ∥ u1`).
  4. With all applied, only `q` is visible. The fixture runs `o2` both before and after `u1`.
- **E5, intents are author-scoped.**
  1. `A` inserts `m` and `B` inserts `n`, both with `IntentId` 7.
  2. `H`, after both, undoes `(A, 7)`. Only `n` is visible.
- **E6, tree: undo makes a skipped move effective.**
  1. `x` and `y` are created under `ROOT` by `cx` and `cy`, with intents `x0` and `y0`.
  2. `m1` moves `x` under `y` (intent `k1`). `m2` is concurrent with it and has a larger timestamp: it moves `y` under `x` (intent `k2`) and is skipped as a cycle.
  3. Undo `k1` only: `x → ROOT`, `y → x`.
- **E7, undo of an old delete across critical versions.**
  1. A long sequential history inserts a word `w` (`ow`, kept effective).
  2. Another intent deletes `w` (`dw`). No other delete ever targets `w`.
  3. Many unrelated edits follow, creating several critical versions.
  4. Undoing `dw`'s intent at the end makes `w` visible again, with its original `CharId`s, between the same visible neighbours.

  This runs with clearing on and off. Statistics must show that the clearing and rebuild path was actually taken (U13).
- **E8, insert and delete in one intent.**
  1. `A` inserts `abc` and then deletes `b`, both in `a1`.
  2. Undo `a1`: empty.
  3. Revert that undo: `ac`.
- **E9, revert one specific undo.**
  1. `a1` inserts `x`, then `U0` undoes `a1`.
  2. `a1` inserts `y` at position 0, then `U1` undoes `a1`, which leaves the text empty.
  3. `Revert(U1)` gives `y`.
- **E10, concurrent undos are distinct.**
  1. `i` inserts `x`.
  2. `U1 ∥ U2` both undo `i`'s intent.
  3. `R` reverts `U1`, after `U1` only.
  4. With all applied, `x` is hidden, because `U2` is effective. With only `i`, `U1`, `R` applied, `x` is visible.
- **E11, undo of a creating move.**
  1. `c` creates `x` under `ROOT`.
  2. `m`, of another intent, moves `x` under `p`.
  3. Undo `c`'s intent: `x → p`, because `m` still places it.
- **E12, child of an unplaced node.**
  1. `c` creates `x`, and `z` is moved under `x`.
  2. Undo `c`'s intent: `x` has no entry, and `z → x` is still listed.
- **E13, the prepare and effect versions differ.**
  1. Take E10's history: `i` inserts `x`, `U1 ∥ U2`, `R` after `U1`.
  2. An insert `y` at position 1 has parents `{R}`. Under those parents `x` is visible, so the insert is valid.
  3. At a replica holding everything, `y` is placed after `x` in the tree. The visible result is `y`.

## 7. Checkable rules

These are the gate for the B3 implementation, in `ReferenceText`, `EgWalkerText` and `MoveTree`.

- **U1.** Undo state is §2: effective control ops, and undone iff covered by an effective `Undo`.
- **U2.** Text visibility is §3.1. `targets(d)` is computed once, at `parents(d)`.
- **U3.** Positions are interpreted against undo-aware visibility (§3.2).
- **U4.** Control ops never change the FugueMax tree. Take any version `V` and any control op `c` whose parents are in `V`. The full traversal of `V ∪ {c}`, invisible nodes included, equals that of `V`. This is checked on the full traversal, not only on `visible()`.
- **U5.** Un-delete keeps `CharId` and author.
- **U6.** The tree is the sorted replay of the moves that are not undone (§4), with timestamps from the full tree DAG.
- **U7.** `EmptyUndo` and `InvalidRevert` are returned as V1 defines them, and V4 holds. `apply` leaves the replica unchanged on every error.
- **U8, convergence.** Every causal delivery order gives the same output (U9).
- **U9, compared output.**
  - `visible()` as in 1a.
  - `undone()`: each undone primary op, sorted, with the effective undos covering it.
  - `control()`: each control op with its effective bit. This is where undoers and redoers are attributed, separately from authors.
- **U10, differential.**
  - `ReferenceText` and `EgWalkerText` agree after every event, in 4 causal orders, on `testkit` histories extended with control ops: `Undo` of a random intent whose ops are in the past, and `Revert` of a random set of earlier control ops.
  - `MoveTree` agrees with the sorted replay of §4.
- **U11, exhaustive.**
  - Text: up to 4 events, at most 2 of them control ops.
  - Tree: up to 3 moves plus 2 control ops over 3 nodes, so `Undo` followed by `Revert` is included.
  - If a bound takes more than 60 s in a debug build, state the bound reached.
  - Each primary op's intent key is enumerated from `{(A, 0), (A, 1), (B, 0)}`, and its author is derived from the key. **This argument is limited to the covering predicate:**
    - at most two control ops target at most two keys;
    - the remaining primary ops are covered the same however they are split among untargeted keys;
    - `(A, 0)` and `(B, 0)` give equal ids under different authors.
  - Attribution is observable in `visible()` and `control()`, so it is tested separately:
    - three authors in one history;
    - invariance under renaming authors;
    - an undoer who differs from every author.
- **U12, fixtures.** E1–E13.
- **U13.** Undo across one and several critical versions (E7), with and without clearing. Statistics show that the rebuild path was taken.
- **U14, mutation checks.** Each of the following must fail at least one test:
  - `Revert` treated as an intent-level redo (E9);
  - coverage ignoring the replay past (E4);
  - intents ignoring the author (E5);
  - un-delete creating a new character (E1, exact `CharId`);
  - undoing an insert also hiding characters inside it (E2);
  - `P` and `E` sharing one undo state (E13);
  - retreat of a `Revert` not restoring its targets (E10 in several orders);
  - rebuild from a base holding only visible ranges (E7);
  - Lamport recomputed on the filtered tree DAG (a tree fixture with two control ops).

## 8. Interplay with compaction

[1b-compaction.md](1b-compaction.md) owns the following:

- **The undo horizon.** It is per op, through the covering rule of §1, so an intent with ops on both sides of a seal is well defined.
- **What a replica must keep.** That includes delete targets, the characters that a control op can still restore, and the move log including skipped moves.
- **The rule that undo validity never depends on archive availability.**

## 9. Rejected alternatives

- **Redo as an intent-level action** (r1). It cannot revert one specific undo: E9, and the concurrent variant in the r1 review record.
- **Undo counts** (Zed's undo map: a count per edit, maximum wins, odd means undone). It suits Zed's model. Here it would lose which undo a redo cancels, exactly as intent-level redo does. It would also need counts on the wire, or a per-op derivation. E3 separates its conflict policy from this spec's.
- **One repository-level undo carrying a frontier per document.** F4 does not strictly forbid it. It costs extra encoding, authorization per document and partial-arrival handling, so per-document control ops were chosen (V2).
- **Intent id equal to the hash of the intent's first op.** It works as an opaque id. The first op cannot contain its own hash, though, and it would cost 32 bytes instead of 16.
- **Redo as a new element linked to the original** (Yjs). It breaks the `CharId` and attribution contract of report §6.7. Yjs does follow `redone` links for relative positions, with limits it documents across clients.

## 10. Format consequences (for F11, F12 and B5)

- **Envelope:** a mandatory `intent: IntentId` of 16 bytes, read together with `author`.
- **Target:** a document (text DAG) or the tree. The tree target is its own envelope target value, and its ops take tree parents. A tree control op may act on moves of several nodes.
- **Payloads:**
  - `Undo { target_author: ActorId, target_intent: IntentId }`;
  - `Revert { targets: [OpId] }`, non-empty, sorted, with no duplicates.

  There are no counters or covered-op lists; both are derived.
- **Tree move:** `child: New | Existing(NodeId)` (V4).
- **Capability op types:** `undo-own` and `undo-any` (V3).
- **B5 fixes:** the target and action tags, the illegal combinations, and positive and negative encoding vectors.
- **Model types (Claude, at the start of the B3 implementation):**
  - `IntentId`;
  - an `intent` field on `TextEvent` and `TreeEvent`;
  - `TextOp::{Undo, Revert}`;
  - `TreeEvent.op` becomes `enum TreeOp { Move, Undo, Revert }`;
  - `TreeMove.child` becomes `NodeRef`;
  - `ReplayError::{EmptyUndo, InvalidRevert}` and an error for V4.

## 11. Invariants for an ADR

- Undo is by ID and never moves a character (U4).
- A control op acts only on ops in its replay past.
- An `Undo` stays effective until a `Revert` that saw it cancels it.
- Intents are scoped by author.
- A node's ID is the `OpId` of its creating move, which encodes `New`.

Proposed home: the Op v1 ADR at B7, unless the owner wants a separate ADR (Q4).

## 12. Owner questions (with defaults)

- **Q1.** Redo reverts specific undo ops (default). The alternative is r1's intent-level redo, accepting that E9 gives `yx`.
- **Q2.** Undoing another actor's intent, or reverting another actor's control op, needs `undo-any`. The owner holds it. Agents get only `undo-own` by default.
- **Q3.** A multi-document intent is undone by one op per document, plus one for the tree (default).
- **Q4.** Record §11 in the Op v1 ADR (default) or in its own ADR.

## Changes in r2 (from the r1 review)

| r1 finding | Fix |
|---|---|
| 1 Redo cannot revert a specific undo (blocker) | `Revert` of control ops (§1, §2); E9; r1 Q1 removed; new Q1 |
| 2 Rebuild base too late (blocker) | Base condition over the whole replayed suffix; the empty base always works (§3.3); U13 asserts the path taken |
| 3 Covering and authorization use different pasts (blocker) | `replay_past` and `ledger_past` (§1), V3 on `ledger_past`, parking, branch note (§5) |
| 4 Prepare and effect updates conflated | Two versions kept apart, net output, exact delete ranges, invariant replaced (§3.3); E13 |
| 5 Idempotence overstated | Limited to the current visible state (§2); E10 |
| 6 Undo of a creating move does not unplace | Consequences made conditional (§4); E11, E12 |
| 7 Tree target and F7 self-reference | Tree target, `child: New` (§5 V4, §10) |
| 8 Intent reuse, seals, skipped moves | Fresh ids per action (§1); horizon per op; B4 owns retention (§8) |
| 9 U11 argument too broad | Limited to covering; separate attribution tests; tree bound with 2 control ops; more mutations (§7) |
| 10 Rejection reasons overstated | Reworded (§9) |
