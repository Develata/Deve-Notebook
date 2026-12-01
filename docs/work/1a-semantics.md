# Phase 1a semantics

The rules every Phase 1a implementation follows. Implementers read this file and the papers it cites, not each other's code. Rules marked **provisional** are 1a choices that the Phase 1b format freeze may change ([1a.md](1a.md), "Open details").

Sources:

- **[F]** M. Weidner, M. Kleppmann, *The Art of the Fugue: Minimizing Interleaving in Collaborative Text Editing*, arXiv 2305.00583.
- **[E]** J. Gentle, M. Kleppmann, *Collaborative Text Editing with Eg-walker: Better, Faster, Smaller*, arXiv 2409.14252.
- **[T]** M. Kleppmann, D. P. Mulligan, V. B. F. Gomes, A. R. Beresford, *A highly-available move operation for replicated trees*, IEEE TPDS 2021, https://martin.kleppmann.com/papers/move-op.pdf.

## 1. Common rules

- **Events and versions.** An event is a `TextEvent` or a `TreeEvent` (`crates/deve-model`). A version is the closure of a `Frontier` under parents. For text, only `text_parents` count; `auth_deps` never order replay or interpret positions (architecture.md §4).
- **Causal delivery.**
  - `apply(e)` requires every parent of `e` to be applied already. Otherwise it returns `MissingParent`, naming the smallest missing parent ID.
  - Applying an ID twice returns `DuplicateEvent`.
  - An error leaves the replica unchanged.
- **Convergence.** The state after applying a set of events depends only on the set, never on the delivery order. Every test that compares implementations runs over several causal delivery orders.
- **IDs and order.** `OpId`, `ActorId` and `NodeId` are compared as byte strings. `CharId` is compared by `(op, offset)`. Phase 1a tests build IDs with `from_u64`, which preserves numeric order.

## 2. Text

**Definitional semantics (FugueMax over the event set, [F] Algorithm 1 with the §5.3 changes).**

- **Tree.** Every inserted character is a node of one tree with a virtual root. A node records its parent, its side (left or right), and for right children its right origin (a character or `end`). Traversal is depth-first in-order: left children, the node, right children ([F] Alg. 1 lines 12–20).
  - Left siblings: ascending `CharId`.
  - Right siblings: by right origin in *reverse* list order, where `end` comes after every character; ties by ascending `CharId` ([F] Definition 6 and §5.3 item 2).
  - List order is the traversal including deleted characters (tombstones).
- **Version view.** `tree(V)` is the tree restricted to characters inserted by events in the version `V`. Its visible characters are those not deleted by any delete in `V`.
- **Insert** at visible position `i`, interpreted at `V = text_parents` ([F] Alg. 1 lines 21–28):
  - `leftOrigin` is the `(i−1)`-th visible character of `tree(V)`, or the root when `i = 0`.
  - `rightOrigin` is the node after `leftOrigin` in the traversal of `tree(V)` including tombstones, or `end`.
  - If `leftOrigin` has no right child in `tree(V)`, counting tombstones, the new character is a right child of `leftOrigin` with that right origin. Otherwise it is a left child of `rightOrigin`, which then exists.
- **Multi-character insert.** Character 0 follows the insert rule. Character `k ≥ 1` is the right child of character `k−1`, with the same right origin as computed for character 0. This equals inserting the characters one by one at `i, i+1, …`.
- **Fugue versus FugueMax.** The fixture "[F] Fig. 7 with Y's id below X's" distinguishes FugueMax from plain Fugue.
- **Optimized replay (W2).** W2 follows [E] §3.2–3.6. Its output must equal the definitional semantics on every input. Where [E]'s listing and prose disagree, the following holds:
  - an insert at zero-based `i` skips `i` visible prepare-version records;
  - a delete whose target is already deleted in the effect version changes nothing visible;
  - the effect index is taken after integration;
  - retreat and advance of a delete act on the deleted character's record;
  - retreats run in reverse topological order;
  - origins are computed against the prepare version: records with `s_p ≠ NotInsertedYet`, tombstones included.

Fixed already:

- **Position unit (frozen in Op v1, ADR 0025).** Positions and lengths count Unicode scalar values (`char`).
- **Character IDs (frozen in Op v1, ADR 0025).** Character `i` of an insert op `o` is `CharId { op: o, offset: i }`.
- **Validation.**
  - An insert needs `pos ≤ visible length` of its parent version.
  - A delete needs `pos + len ≤ visible length`.
  - Otherwise `apply` returns `OutOfRange`. Empty text or zero length returns `EmptyOperation`.
  - An insert of more than `u32::MAX` characters returns `InsertTooLong`, because `CharId` offsets are `u32`.
  - **Error precedence.** `DuplicateEvent`, then `MissingParent` (smallest missing parent), then `EmptyOperation`, then `InsertTooLong`, then `OutOfRange`. An implementation may return `CapacityExceeded` after all of these when a document reaches `u32::MAX` events, inserted characters or parent links (B2); that is a replica limit, not a validity rule.
- **Deletes.**
  - A delete hides the visible characters in `[pos, pos + len)` of its parent version.
  - A character deleted by several concurrent deletes is hidden once.
  - Phase 1a has no undo; un-delete (ADR 0017) comes later.
- **Compared output.** `visible()` lists the visible characters in document order as `(CharId, value, author)`. `author` is the author of the inserting event.

## 3. File tree (move operation, [T])

- **State.** A map from each placed node to `(parent, name)`, plus the log of applied moves. Reserved nodes `ROOT` and `TRASH` have no parent and are never listed. `nodes()` lists every node that is currently placed.
- **Timestamps (derived, not stored; frozen in Op v1, ADR 0025).**
  - For a set of tree events, `lamport(e) = 1 + max{lamport(p) : p ∈ e.parents}`, with the maximum over the empty set being 0.
  - The timestamp is `ts(e) = (lamport(e), e.id)`, ordered lexicographically.
  - This order is total, because IDs are unique. It is consistent with causality, because a parent has a smaller `lamport`. It is the order [T] needs: "globally unique and totally ordered" (§3.1, p. 4).
  - With causal delivery, a later-arriving concurrent event can still have a smaller timestamp than events already applied. That is why the undo–do–redo of [T] §3.4 is needed.
- **Definitional semantics (sorted replay).** The tree for a set `S` of events is defined as follows: start from the empty tree, take the events of `S` in increasing `ts`, and apply `do_op` to each. For a move of child `c` under `p` with name `m`:
  - if `c = p`, or `c` is an ancestor of `p` in the current tree, the tree is unchanged (the move is skipped) ([T] Fig. 4 lines 26–30);
  - otherwise `c`'s entry becomes `(p, m)`, which creates `c` if it was not placed before.

  `c` is an ancestor of `p` if walking parent links up from `p` reaches `c`.
- **Incremental semantics.**
  - `apply` must give exactly the tree of sorted replay over the applied set, whatever the causal delivery order.
  - [T]'s method: keep the log in descending `ts`. To apply an event, undo every logged move with a greater `ts`, `do_op` the new event, then redo the undone moves; redo recomputes each old parent ([T] Fig. 4 lines 32–52, §3.4).
  - Skipped moves are logged too, because a later lower-`ts` move can make them valid ([T] §3.5, p. 7).
- **Reserved nodes.**
  - A move whose `child` is `ROOT` or `TRASH` returns `ReservedNode`.
  - `new_parent` may be any node. Moving under `TRASH` deletes a node, and its children stay under it ([T] §3.6, p. 7).
  - Moving under a node that was never placed is applied as is, as in [T]. Whether such a move is valid is a ledger rule for Phase 2. **Superseded in Phase 1b (B3, V4):** a child or new parent must be reserved or created by a `New` move in the op's past, otherwise `UnknownNode`; a node is created only by `NodeRef::New`, and its ID is the creating move's `OpId` (`1b-undo.md` §5).
- **Names.** The name is the move's metadata. Two nodes with the same name under one parent are both kept. Disambiguating them belongs to Phase 2 materialization ([T] §3.5, p. 7).
- **Not in 1a:** log truncation at causal stability ([T] §3.7), garbage collection of the trash, and sibling ordering.
