# Phase 1b undo semantics (B3 spec, draft r1)

Status: **draft, awaiting cross-model review and owner sign-off** (`1b.md`, B3). No implementation starts before both.

- **Scope:** per-actor undo and redo for text and for the file tree, as ledger ops. It defines what the replicas compute and what makes an undo op valid.
- **Not in scope:**
  - which intent a client undoes next (an editor's undo stack);
  - undo of adopted proposals (spike 4, Phase 5);
  - how long an intent stays undoable after compaction (B4, §8).

**Sources.**

- ADR 0017: per-actor undo is a signed op naming the intent it reverts. Undoing a delete restores the original element. A character stays hidden until every concurrent delete of it is undone.
- ADR 0018: undo one actor's work amid others' edits.
- CRDT report:
  - §5, the per-author undo row: inverse by ID, appended as a new signed op, keeping others' characters written inside;
  - §6.7: un-delete keeps the original ID and author, and the undoer is recorded separately.
- GPT-6.2 report §5, the per-author undo row: target by stable ID; when A's inserted paragraph is undone, B's characters inside it keep their identity and relative order; recompute the validity of affected tree moves.
- [1a-semantics.md](1a-semantics.md): the text and tree semantics this spec extends. Every rule there still holds unless this file changes it.

No published semantics covers persistent, cross-device, per-actor undo over a FugueMax list. Stewen and Kleppmann (2024) treat a multi-value register. This spec is new design, and passing its tests is evidence, not proof.

## 1. Terms

- **Intent.** Every op carries an `intent: IntentId` (16 bytes) chosen by its author for one user action, such as a typing burst, a paste, or an agent transaction. An intent may span several documents and the tree.
- **Intent key.** The pair `(author, intent)`. Intents are scoped by author, so two authors who pick the same `IntentId` have different intents.
- **Primary op.** A text insert, a text delete, or a tree move.
- **Undo op.** An op whose payload is `Undo { target: IntentKey, action: Undo | Redo }`.
  - Its envelope target says where it acts: one document, or the tree.
  - Like every op, it has its own author and intent. It sits in the same DAG as the ops it acts on: `text_parents` within that document, or tree parents.
- **Past.** `past(e)` is the set of events strictly before `e` in its DAG: the closure of its parents.
- **Covering.** An undo op `u` *covers* a primary op `o` when:
  - `o` and `u` are in the same document, or both in the tree;
  - `key(o) = u.target`;
  - `o ∈ past(u)`.

  An undo op acts only on what its author had seen.

## 2. Undo state

For a version `V` and a primary op `o ∈ V`:

- `C_V(o)` is the set of undo ops in `V` that cover `o`.
- `M_V(o)` is the set of causally maximal elements of `C_V(o)`: the elements with no other element of `C_V(o)` in their future.
- `o` is **undone at `V`** iff `M_V(o)` is non-empty and contains at least one op with `action = Undo`.

Consequences:

- **Causal order decides.** An undo op always overrides every covering op in its own past.
- **Concurrent undo and redo: undo wins.** Suppose `M_V(o)` holds both an `Undo` and a `Redo`, issued without seeing each other. Then `o` is undone. A party who still wants it redone issues a new `Redo` after seeing the result, and that `Redo` dominates both. Reason: the main use is a person undoing an agent's work (ADR 0018). A concurrent redo the person never saw must not silently override it. (Owner question Q1.)
- **Repeated actions are idempotent.** Two concurrent `Undo`s give the same state as one.
- **No counters.** The state depends only on the set `V` and its causal order. Nothing is counted or stored (F6).
- **Undo ops are not undoable.** Covering applies only to primary ops. Redo is expressed as an explicit `Redo` of the original intent, not as an undo of the undo op's own intent (§9).

## 3. Text

### 3.1 Visibility

A character `c` inserted by op `ins(c)` is **visible at `V`** iff all three hold:

1. `ins(c) ∈ V`;
2. `ins(c)` is not undone at `V`;
3. no delete `d ∈ V` with `c ∈ targets(d)` is active at `V`. A delete is **active** when it is not undone at `V`.

`targets(d)` is the set of characters visible at `parents(d)` in `[pos, pos + len)`. It is fixed once and for all by `d`'s parent version, so later undos never change which characters a delete names. Visibility at `parents(d)` is itself undo-aware. The recursion is well-founded, because `parents(d)` is a strictly smaller version.

Consequences, each a requirement of ADR 0017 or the reports:

- **Un-delete.** Undoing a delete makes its targets visible again, unless another active delete or an undone insert still hides them. The character comes back with its original `CharId` and author.
- **Concurrent deletes.** A character deleted by `d1` and `d2` stays hidden until both are undone.
- **Others' text survives.** Undoing an insert hides only that op's characters. Characters of other ops inserted inside or around it stay visible.
- **Undo never moves a character.** The FugueMax tree is a function of the insert ops and their origins alone. Undo changes visibility, never parent, side or sibling order. Redo therefore restores every character to its original place, and others' text keeps its identity and relative order.

### 3.2 Positions

An insert or delete is interpreted at `V = text_parents`, exactly as in 1a, using the undo-aware visibility of §3.1:

- `leftOrigin` is the `(i−1)`-th character visible at `V`.
- `rightOrigin` is the next node after `leftOrigin` in the traversal of `tree(V)` including every invisible node: tombstones and characters of undone inserts alike.

This answers what a later position-based op means. Its positions count exactly what its author saw, undos included.

### 3.3 Optimized replay obligations (Eg-walker, W2)

The optimized replay must equal §3.1–3.2 on every input. Its internal state changes as follows; the data layout is the implementer's choice.

- **Record state.** Each character record holds, for the prepare version and for the effect version:
  - whether its insert is applied, and whether it is undone;
  - the number of active deletes that target it.

  A character is visible iff its insert is applied, the insert is not undone, and the active delete count is 0.
- **Per-op undo state.** For each primary op covered by any applied undo op, keep its covering set, or enough of it to recompute `M` after a retreat.
  - **Advance of `u`.** For each op `o` that `u` covers, recompute `o`'s undone bit. If it changes, flip `o`'s effect:
    - for an insert, the undone flag of its characters;
    - for a delete, ±1 on the active delete count of each target.

    A delete's targets are recorded when the delete is first integrated.
  - **Retreat of `u`.** Recompute `M` without `u`. Ops that `u` dominated can become maximal again, so this is not the inverse of a counter.
- **Effect version.** Applying `u` emits, to the output document, the visibility changes of the characters it flips: a removal for each character that becomes hidden, and a re-insertion at its tree position for each that becomes visible.
- **Critical versions.** [E] clears internal state at critical versions. An undo applied after a critical version can target ops before it, including tombstones that must reappear at their original position. The replay must still apply it correctly, by one of:
  - (a) keeping the records of characters whose ops can still be covered;
  - (b) rebuilding from a critical version at or before the earliest op the undo covers.

  The choice is the implementer's. Tests must cover undo across one and several critical versions (U13).

## 4. File tree

- **Definitional semantics.** The tree at `V` is the sorted replay of 1a-semantics §3 over the moves in `V` that are **not undone at `V`**. Undo ops are tree events with parents and derived timestamps, but they do not take part in the replay themselves. They only filter it.
- **Consequences:**
  - Undoing a move returns its child to wherever the remaining moves place it. That is unplaced if the undone move created the node (F7: the node's ID is that move's `OpId`).
  - A later move of the same child, by anyone, still wins over an earlier undone one.
  - Undo recomputes the validity of affected moves. A move skipped because it would have made a cycle becomes effective once the move that caused the cycle is undone (example E6).
- **Incremental semantics.** Apply an undo op by undo–do–redo from the smallest timestamp among the moves whose undone bit changed. The result must equal the definitional semantics in every delivery order.

## 5. Validity

All of these depend only on the op and its past, so every replica decides the same way (architecture §4).

- **V1, coverage.** An undo op that covers no primary op is invalid. Its target intent has no primary op, in its document or the tree, in its past. The replicas return `EmptyUndo`, after `DuplicateEvent` and `MissingParent` in the error precedence.
- **V2, scope.** Covering never crosses documents, or the boundary between a document and the tree. Undoing a multi-document intent takes one undo op per document, plus one for the tree, all sharing the undoer's own intent. This follows from F4, because `text_parents` stay within one document.

  How undo interacts with branches and adoption is settled with branches (ADR 0018, Phase 5). In 1b, the covering rule is the only rule: an undo op covers the matching ops in its past, whatever their branch.
- **V3, authorization (ledger rule, B5).**
  - An undo op whose author equals `target.author` needs the capability op type `undo-own` on the target.
  - Any other author needs `undo-any`.
  - The owner holds both. An agent's token grants `undo-own` by default.

  (Owner question Q2.)
- **Not a validity rule:**
  - A no-op action, such as `Undo` of an op that is already undone in `u`'s view, is valid. It is idempotent.
  - Ops added to an intent after it was undone are valid. They are not covered by the earlier undo, because it did not see them (E4).

## 6. Worked examples (these become fixtures)

IDs are written as small integers. `A`, `B`, `H` are authors, and `a1` means intent 1 of author `A`. Text results list the visible string.

- **E1, concurrent deletes (ADR 0017).**
  1. `A` inserts `ab` (`o1`, `a1`).
  2. `B` deletes `b` (`d1`, `b1`); `C` concurrently deletes `b` (`d2`, `c1`).
  3. `B` undoes `b1` (`u1`, after `d1`): the result is `a`, because `d2` is still active.
  4. `C` undoes `c1`: the result is `ab`. `b` keeps `CharId (o1, 1)` and author `A`.
- **E2, others' text survives.**
  1. `A` inserts `hello` (`o1`, `a1`).
  2. `B` inserts `X` at position 2 (`o2`): `heXllo`.
  3. `H` undoes `a1`: the result is `X`.
  4. `H` redoes `a1`: `heXllo`. Every `CharId` is unchanged.
- **E3, undo wins a conflict.**
  1. `A` inserts `x` (`o1`, `a1`).
  2. `H` undoes `a1` on device 1 (`u0`), and `A` redoes after seeing `u0` (`r`).
  3. `H` on device 2, having seen `o1` but neither `u0` nor `r`, undoes `a1` (`u`).
  4. `M = {u, r}`, so the result is undone: empty text.
  5. With "highest generation wins" the result would be `x`. That rule is rejected (§9).
- **E4, coverage is the past.**
  1. `A` writes `o1` in `a1`.
  2. `H` undoes `a1` (`u1`, seeing `o1`).
  3. `A` concurrently writes `o2` in `a1`.
  4. After merging, `o1` is hidden and `o2` is visible.
- **E5, intents are author-scoped.**
  1. `A` and `B` both write with `IntentId` 7.
  2. `H` undoes `(A, 7)`: only `A`'s characters are hidden.
- **E6, tree: undo makes a skipped move effective.**
  1. `x` and `y` are under `ROOT`.
  2. `m1` moves `x` under `y`; `m2`, concurrent with a larger timestamp, moves `y` under `x`, and is skipped as a cycle.
  3. Undo `m1`'s intent: `x` is back under `ROOT`, and `m2` now applies, so `y` is under `x`.
- **E7, undo of an early delete after many critical versions.** A long sequential history deletes a word early. Undoing that delete at the end brings the word back at its original position, in both replicas and in the optimized replay with and without clearing.
- **E8, insert and delete in one intent.**
  1. `A` inserts `abc` and then deletes `b`, both in `a1`.
  2. Undo `a1`: the result is empty.
  3. Redo `a1`: `ac`.

## 7. Checkable rules

These are the gate for the B3 implementation, in `ReferenceText`, `EgWalkerText` and `MoveTree`.

- **U1.** Undo state is §2: maximal covering ops, undo wins.
- **U2.** Text visibility is §3.1. `targets(d)` is computed once, at `parents(d)`.
- **U3.** Positions are interpreted against undo-aware visibility (§3.2).
- **U4.** Undo and redo never change the FugueMax tree. Take any version `V` and any undo op `u` whose parents are in `V`. The full traversal of `V ∪ {u}`, invisible nodes included, equals that of `V`. Removing undo ops from a whole history is not the same test: later inserts were positioned against undo-aware visibility, so their origins would change.
- **U5.** Un-delete keeps `CharId` and author.
- **U6.** The tree is the sorted replay of the moves that are not undone (§4).
- **U7.** `EmptyUndo` is returned as V1 defines it, and `apply` leaves the replica unchanged on every error.
- **U8, convergence.** Every causal delivery order gives the same `visible()`, the same `undone()` and the same tree.
- **U9, compared output.** `visible()` as in 1a, plus `undone()`: each primary op that is undone, sorted, with its maximal covering ops. The undoer is attributed there, separately from the author.
- **U10, differential.**
  - `ReferenceText` and `EgWalkerText` agree after every event, in 4 causal orders, on `testkit` histories extended with undo ops: random `Undo` or `Redo` of a random intent whose ops are in the past.
  - `MoveTree` agrees with the sorted replay of §4.
- **U11, exhaustive.** Extend the 1a bounds with undo ops:
  - text: up to 4 events, at most 2 of them undo ops;
  - tree: up to 3 moves plus 1 undo op over 3 nodes.

  The author now matters, but only through intent keys: the replicas compare keys for equality. So the generator enumerates each primary op's **intent key** from `{(A, 0), (A, 1), (B, 0)}` and derives the author from the key. It does not enumerate authors as their own axis.

  Three keys suffice. At most two undo ops target at most two keys. The remaining primary ops behave the same however they are split among untargeted keys. The pair `(A, 0)`, `(B, 0)` gives equal ids under different authors (E5).

  The undo ops' own author and intent are derived from the op ID. Undo ops cannot be covered, and authorization is a ledger rule, not a replica rule.
- **U12, fixtures.** E1–E8.
- **U13.** Undo across one and several critical versions (E7), with and without the clearing optimization.
- **U14, mutation checks.** Each of the following must fail at least one test:
  - redo wins conflicts;
  - coverage ignores the past;
  - intents ignore the author;
  - un-delete creates a new character;
  - undo of an insert also hides characters inserted inside it.

## 8. Interplay with compaction (input to B4)

An intent can be undone at any later time: undo validity has no clock. Compaction must therefore keep everything a later undo or redo can bring back:

- tombstones targeted by deletes whose intent can still be undone;
- the characters of undone inserts, which a redo shows again;
- the covering sets.

B4 either keeps these in the hot layer, fetching from the cold archive when needed, or defines an undo horizon. An undo horizon would make undo ops that target intents sealed below a manifest invalid, which is deterministic when the manifest is in the undo op's past. Spike 3 compares undo results across compaction (Obs), so this choice is settled in the B4 spec.

## 9. Rejected alternatives

- **Toggle with a derived count**, the Zed-style undo count, with odd meaning undone and a redo as a second toggle. A toggle cannot say what the user meant when the intent is partly undone: some of its ops are covered and later ones are not (E4). There, the same click would be derived as "redo". An explicit `action` costs one byte and removes the ambiguity.
- **Highest generation wins** for concurrent undo and redo, with the generation counted along causal chains. It lets a chain of steps the other party never saw override that party's explicit undo (E3).
- **Undo of the undo op's own intent as redo.** This chains intents, needs undo ops to be coverable, and gives nothing an explicit `Redo` does not.
- **A single repository-level undo op for a multi-document intent.** It needs `text_parents` across documents, which contradicts F4.
- **Redo as a new element linked to the original** (Yjs). Rejected by report §6.7: attribution drifts and anchors break.
- **Intent id equal to the `OpId` of the intent's first op.** Ops in other documents would have to reference a non-ancestor, which needs cross-document dependencies.

## 10. Format consequences (for F11, F12 and B5)

- **Envelope:** a mandatory `intent: IntentId` of 16 bytes, interpreted together with `author`. Every op belongs to exactly one intent.
- **Payload:** `Undo { target_author: ActorId, target_intent: IntentId, action: Undo | Redo }`. It is used with a document target (text DAG) or the tree target (tree DAG). There are no counters or covered-op lists, because both are derived from the past.
- **Capability op types:** `undo-own` and `undo-any` (V3).
- **Model types (Claude, at the start of the B3 implementation):**
  - `IntentId`;
  - an `intent` field on `TextEvent` and `TreeEvent`;
  - `TextOp::Undo`;
  - `TreeEvent.op` becomes `enum TreeOp { Move, Undo }`;
  - `ReplayError::EmptyUndo`.

## 11. Invariants for an ADR

These add invariants (AGENTS.md):

- undo is by ID and never moves a character (U4);
- an undo op acts only on ops in its past (§1, covering);
- concurrent undo and redo resolve to undone (U1);
- intents are scoped by author.

Proposed home: the Op v1 ADR at B7, unless the owner wants a separate ADR (Q4).

## 12. Owner questions (with defaults)

- **Q1.** Concurrent undo and redo of the same op: **undo wins** (default), or redo wins.
- **Q2.** Undoing another actor's intent needs `undo-any`. The owner holds it. Agents get only `undo-own` by default.
- **Q3.** A multi-document intent is undone by one undo op per document plus one for the tree (default, forced by F4). The alternative would reopen F4.
- **Q4.** Record §11 in the Op v1 ADR (default) or in its own ADR.
- **Q5.** Whether intents stay undoable for ever, or up to an undo horizon tied to compaction: decided in the B4 spec (§8).
