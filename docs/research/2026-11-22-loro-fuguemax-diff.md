# Loro 1.18.0 versus FugueMax: character-order comparison

> Historical record. For current scope and status see [adr/0025-op-v1.md](../adr/0025-op-v1.md).

Work item W5 (`docs/work/1a.md`). This is evidence for ADR 0017's Loro fallback condition and for the open question in the CRDT report §8 ("is Loro's `FugueSpan` equal to FugueMax?"). It is not a verdict on either implementation.

## Result

Loro 1.18.0 does not order text like FugueMax. On every history compared, it orders text like **plain Fugue**, which is [F] Algorithm 1 without the FugueMax change of §5.3 item 2.

- **Fixtures.** Loro differs from FugueMax on exactly one of the 22 shared fixtures: "[F] Fig. 7 with Y's id below X's". That fixture was written to tell FugueMax and plain Fugue apart. FugueMax gives `AXYBC`; Loro gives `AYXBC`, which is plain Fugue's order.
- **Random histories.** Loro differs from FugueMax on 61 of 4,500 histories. These are exactly the 61 on which plain Fugue differs from FugueMax. Loro and plain Fugue agree on all 4,500, and on all 23 fixtures and probes.
- **Cause.** Every difference shrinks to one 4-event pattern, possibly followed by one delete. In that pattern, two characters are right siblings with different right origins:
  - FugueMax orders them by right origin, in reverse list order.
  - Loro orders them by peer, which is our op ID here.
- **No mapping artifacts.** None of the differences come from the ID mapping, the position unit or the API.

## Setup

- `loro = "=1.18.0"`, with default features. `loro-internal` therefore has no `wasm` feature (checked with `cargo tree -e features -i loro-internal`). Source read from `~/.cargo/registry/src/index.crates.io-*/loro{,-internal}-1.18.0`.
- Rust 1.97.0, the pinned toolchain. Base commit: main `0bacbbc3d`.
- Tool: `tools/loro-diff`. It is outside the workspace and has its own lockfile. `cargo run --release` prints the full report in about 40 s.
- Oracles:
  - `deve_crdt::text::ReferenceText`, the FugueMax reference (W1), run through `deve_crdt::text::replay`;
  - `tools/loro-diff/src/fugue.rs`, a plain-Fugue interpreter written for this work item, used only to classify differences.

## Method

### Replaying a history in Loro (`loro_visible`)

Events are taken in `deve_crdt::causal_order`. For each event `e`:

1. **Fork at the parents.** `e.text_parents` is reduced to an antichain, because our `Frontier` allows redundant entries. This is a precaution: whether Loro accepts a non-antichain frontier was not checked. Each parent becomes the Loro ID of its last op, and the accumulated document is forked there with `LoroDoc::fork_at` (`loro/src/lib.rs:180`). An event with no parents uses a fresh `LoroDoc`.
2. **Set the peer.** `set_peer_id(1 + rank(e.id))` (`loro/src/lib.rs:1305`). `rank` is the position of `e.id` among all op IDs of the history, in ascending byte order. `u64::MAX` is reserved (`loro-internal/src/loro.rs:263`); peer 0 is avoided only for readability.
3. **Apply the edit.** `LoroText::insert(pos, text)` or `delete(pos, len)`, both in Unicode scalar positions (`loro/src/lib.rs:2923`, `:2940`). Then `commit`.
4. **Record the event's frontier.** The fork's oplog frontier must be one ID with peer `1 + rank(e.id)`. Otherwise the run fails, so the ID is read, not assumed.
5. **Merge back.** `export(ExportMode::updates(&acc.oplog_vv()))` from the fork, then `import` into the accumulated document. The run fails if the `ImportStatus` reports pending changes.

**Mapping back.**

- For each visible position `i`, `LoroText::get_cursor(i, Side::Middle).id` gives the character's Loro ID `(peer, counter)`. `get_editor_at_unicode_pos` uses the same call (`loro/src/lib.rs:3339`).
- `get_cursor` takes an event index (`loro-internal/src/handler.rs:2835`), which is the Unicode index without the `wasm` feature (`loro-internal/src/state/richtext_state.rs:993`).
- The peer gives back the event, and so the `OpId` and the author. The counter is the `CharId` offset, because every peer makes exactly one change holding one op.
- As a check, the character at that offset of the event's text must equal the visible character.

### Why the peer mapping matches our `CharId` order

- Loro integrates a concurrent insert in `CrdtRope::insert` (`loro-internal/src/container/richtext/tracker/crdt_rope.rs:63–245`). Its only ID comparisons are `other_elem.id.peer > content.id.peer` at `:187` (same origins) and `:217` (equal right-parent positions). In both cases the new element is placed before an element with a larger peer, so smaller peers go first. No counter or Lamport timestamp takes part.
- Under the mapping, ascending peer is ascending op ID. That is the direction of ascending `CharId` when two characters come from different ops, the only case where FugueMax compares IDs between siblings.
- Characters of one op form a chain of right children, in both models, so they never tie with each other.
- Tests pin the direction:
  - `concurrent_root_inserts_order_by_op_id`, in both ID orders;
  - `peers_follow_full_id_byte_order`;
  - the fixtures "[F] Table 1 forward" (both ID orders) and "ids compare on all 32 bytes, not the low 64 bits".

### Position units

`TextOp` positions count Unicode scalar values, and so does Loro's `insert`/`delete`/`get_cursor` API. No conversion is needed. Tests check this with:

- `counters_count_unicode_scalars` (U+1F600, outside the BMP, and a combining mark);
- `deletes_use_unicode_scalar_ranges` (an emoji with a skin-tone modifier);
- the "spike 1" fixtures.

### Histories compared

- **The 22 shared fixtures**, re-expressed in `tools/loro-diff/src/fixtures.rs` under their original names from `crates/deve-crdt/tests/common/text_fixtures.rs`. A test checks that the reference still reaches each fixture's expected text, which guards against transcription errors.
- **One probe:** the fixture "a right origin of end sorts after every character", with y's ID below x's.
- **Random histories** from `history::text_history`. It has the contract and signature of W4's `testkit::text_history`, which is still a `todo!()`:
  - each edit is made by one replica at its own heads;
  - positions are in range at those heads;
  - op IDs are random and unrelated to creation order;
  - a merge step makes one replica learn everything another replica knows.

  The switch to `testkit::text_history` is the one line in `history::source`.

| config | replicas | steps | max insert | max delete | merge % | delete % | alphabet | seeds |
|---|---|---|---|---|---|---|---|---|
| default | 3 | 30 | 3 | 3 | 30 | 30 | `a b c é 中 😀 U+0301 space` | 1..=1000 |
| small-ascii | 3 | 12 | 2 | 2 | 35 | 25 | `a b c` | 1..=3000 |
| wide | 5 | 40 | 4 | 3 | 25 | 30 | as default | 1..=500 |

### Shrinking and classification

**Shrinking.** Each differing history is shrunk greedily (`diff::shrink`) while it keeps the same kind of difference. The moves are:

- remove an event, with its children inheriting its parents, optionally shifting descendants' positions to undo its effect;
- drop one parent;
- shorten an insert or delete by one character at either end;
- move an edit one position left.

Every candidate must be valid under the reference. The result is 1-minimal for these moves. It is then renumbered so that op IDs become `1..n`, preserving their order, and relabelled: each op's characters become one letter, and each event's author is the actor with the op's number. Neither labels nor authors affect order. Up to 40 differences per config and target are shrunk; this run had at most 25 per config, so all were shrunk.

**Kinds.**

- **Order:** the same visible characters in a different order.
- **Content:** different visible characters. For these, `differs_at_delete_base` checks whether the parent version of a delete already differs.
- **LoroFailed:** Loro could not replay the history.

**Swap probe.**

1. Take the first pair of characters whose order differs, and swap the two ops' IDs throughout the history.
2. If FugueMax keeps the pair's order and Loro flips it, Loro decides by ID where FugueMax decides by structure: a real difference.
3. If both flip, both decide by ID in opposite directions: a mapping artifact.

**Plain-Fugue check.** Each history is also compared with the plain-Fugue interpreter. A difference from plain Fugue would be unexplained by the hypothesis, and would be shrunk and reported separately.

## Counts

Shared fixtures and probe: 23 compared. Two differ from FugueMax ("[F] Fig. 7 with Y's id below X's" and the probe); none differ from plain Fugue. The other 21 fixtures match FugueMax exactly, including character IDs and authors. Among them:

- the Table 1 interleaving cases;
- App. A.1.2;
- Figs. 6, 7 and 10 (all three ID orders);
- [E] Figs. 1–2 and 4;
- the "two dependency sets" fixtures;
- the Unicode fixtures;
- the concurrent-delete fixture.

Random histories (column order: what the history exercises, then the comparison):

| config | histories | events | with concurrent inserts | concurrent insert pairs | merge events | FugueMax ≠ plain Fugue | Loro ≠ FugueMax: Order | Content | LoroFailed | Loro ≠ plain Fugue |
|---|---|---|---|---|---|---|---|---|---|---|
| default | 1000 | 20,806 | 1000 | 46,353 | 3,884 | 18 | 16 | 2 | 0 | 0 |
| small-ascii | 3000 | 23,374 | 2954 | 32,052 | 2,362 | 25 | 25 | 0 | 0 | 0 |
| wide | 500 | 15,005 | 500 | 80,502 | 2,353 | 18 | 17 | 1 | 0 | 0 |
| **total** | **4500** | **59,185** | 4454 | 158,907 | 8,599 | **61** | 58 | 3 | 0 | **0** |

"Concurrent insert pairs" counts pairs of insert events where neither is an ancestor of the other, so the histories exercise concurrency heavily. Differences are rare even so: 1.4% of histories. They need a specific shape, described below.

### Rerun with the shared generator (Claude, 2026-11-22)

After W4 landed `testkit::text_history`, `history::source` was switched to it, keeping the same configs and seeds, and `cargo run --release` was rerun (exit 0, 14.7 s). Results:

| config | seeds | events | histories with concurrent inserts | FugueMax ≠ plain Fugue | Loro ≠ FugueMax (order) | Loro ≠ FugueMax (content) | Loro failed | Loro ≠ plain Fugue |
|---|---|---|---|---|---|---|---|---|
| default | 1..=1000 | 20,993 | 1000 / 1000 | 25 | 24 | 1 | 0 | 0 |
| small-ascii | 1..=3000 | 23,242 | 2934 / 3000 | 16 | 15 | 1 | 0 | 0 |
| wide | 1..=500 | 14,941 | 500 / 500 | 28 | 27 | 1 | 0 | 0 |

The conclusion is unchanged:

- Loro differs from FugueMax on 69 of the 4,500 histories.
- It never differs from plain Fugue.
- The differences shrink to the same 9 minimal histories.
- On the fixtures, 2 of 23 differ from FugueMax and 0 from plain Fugue.

## Minimal differing histories

The 63 differing histories (61 random, 2 fixtures) shrink to **9 distinct minimal histories**: 6 of kind Order and 3 of kind Content. All 9 are one pattern.

**The pattern.**

- `L` and `R` are concurrent inserts at position 0 of the empty text. `L` has the smaller ID, so the text is `LR` in all three models.
- `X` inserts after `L` having seen only `L`. Its left origin is `L` and its right origin is `end`.
- `Y` inserts after `L` having seen `L` and `R`. Its left origin is `L` and its right origin is `R`.
- `L` has no right child in either event's version, so `X` and `Y` are both right children of `L`, with different right origins.
- **FugueMax** ([F] §5.3 item 2; `1a-semantics.md` §2) orders right siblings by right origin in reverse list order, with `end` after every character. `X` therefore always comes first: `L X Y R`.
- **Plain Fugue and Loro** order them by ID. Whenever `id(Y) < id(X)`, they give `L Y X R`.
- The six Order histories are exactly the six ID orders of four ops with `id(L) < id(R)` and `id(Y) < id(X)`.

Notation as in the fixtures: `ins(id, author, &[text_parents], pos, text)`. Output: the text, then the `CharId`s as `op.offset`.

### Order 1: L=1, R=2, Y=3, X=4 (11 histories, including the fixture "[F] Fig. 7 with Y's id below X's" and the probe)

```text
ins(1, 1, &[], 0, "a")
ins(2, 2, &[], 0, "b")
ins(3, 3, &[1, 2], 1, "c")
ins(4, 4, &[1], 1, "d")
FugueMax:    "adcb" [1.0 4.0 3.0 2.0]
plain Fugue: "acdb" [1.0 3.0 4.0 2.0]
Loro:        "acdb" [1.0 3.0 4.0 2.0]
```

### Orders 2–6: the other ID orders

| # | L | R | Y | X | first seen | hits | FugueMax | Loro = plain Fugue |
|---|---|---|---|---|---|---|---|---|
| 2 | 1 | 4 | 2 | 3 | default seed 80 | 9 | `acbd` [1.0 3.0 2.0 4.0] | `abcd` [1.0 2.0 3.0 4.0] |
| 3 | 1 | 3 | 2 | 4 | default seed 901 | 10 | `adbc` [1.0 4.0 2.0 3.0] | `abdc` [1.0 2.0 4.0 3.0] |
| 4 | 2 | 4 | 1 | 3 | default seed 267 | 9 | `bcad` [2.0 3.0 1.0 4.0] | `bacd` [2.0 1.0 3.0 4.0] |
| 5 | 2 | 3 | 1 | 4 | default seed 606 | 9 | `bdac` [2.0 4.0 1.0 3.0] | `badc` [2.0 1.0 4.0 3.0] |
| 6 | 3 | 4 | 1 | 2 | default seed 425 | 12 | `cbad` [3.0 2.0 1.0 4.0] | `cabd` [3.0 1.0 2.0 4.0] |

The events have the same shape as Order 1, with the IDs in the table: `ins(L, &[], 0)`, `ins(R, &[], 0)`, `ins(Y, &[L, R], 1)`, `ins(X, &[L], 1)`. `cargo run --release` prints each one in full.

**Classification of all six: a real ordering difference.**

- In every case the swap probe gives "FugueMax flips: false, Loro flips: true". FugueMax's order of `X` and `Y` does not depend on their IDs; Loro's does.
- The FugueMax rule Loro departs from is §5.3 item 2: right siblings are ordered by right origin in reverse list order, ties by `CharId` (1a-semantics §2, the "Right siblings" rule).

**Trace in Loro's source** (`crdt_rope.rs`):

- `X` has `origin_left = L` and `origin_right = None` (end).
- `Y` has `origin_left = L` and `origin_right = R`. `R`'s own `origin_left` is `None`, so `R` is not `Y`'s "parent right" (`:131–137`), and `Y`'s `parent_right` is `None`.
- When the second of the two is integrated:
  - the origins differ on the right (`:183–184`);
  - both right parents are `None`;
  - `cmp_pos(None, None)` is `Equal` (`:478–490`);
  - the peer comparison at `:217` decides.
- So in this pattern, Loro's right-origin comparison is the right-parent comparison of Fugue's list form, not FugueMax's comparison of right origins.

### Content 7–9: the same pattern followed by a delete

```text
ins(1, 1, &[], 0, "a")
ins(3, 3, &[1], 1, "c")
ins(5, 5, &[], 0, "e")
ins(2, 2, &[1, 5], 1, "b")
del(4, 4, &[2, 3], 1, 1)
FugueMax:    "abe" [1.0 2.0 5.0]
plain Fugue: "ace" [1.0 3.0 5.0]
Loro:        "ace" [1.0 3.0 5.0]
```

- The delete's parent version is Order 2: FugueMax orders it `acbe`, Loro `abce`. Deleting position 1 hides `c` in FugueMax and `b` in Loro.
- History 8 (wide seed 423) is Order 5 followed by `del(5, &[1, 4], 1, 1)`. History 9 (default seed 375) has the ID order of Order 3 (`L < Y < R < X`, with IDs 2, 3, 4, 5), followed by a delete at position 1.
- For all three, `differs_at_delete_base` reports that the delete's parent version already differs in order.

**Classification of all three: a consequence of the same ordering difference, not a position-unit mismatch.** The delete names a position in a version that the two order differently.

No history showed a Content difference whose delete base agreed, and none showed a Loro failure.

## What this means

### CRDT report §8: is Loro's `FugueSpan` FugueMax?

No. On every history compared, Loro 1.18.0 orders text like plain Fugue. The two differ only where FugueMax's §5.3 item 2 matters.

This is consistent with:

- the report's own description of Loro's text as "based on Fugue" (§3.2);
- the integration code, which orders by peer when the right parents are not comparable.

### ADR 0017's fallback condition (report §6.5)

Condition (ii) requires Loro's order to match FugueMax on the §8 counterexample set. **It is not met:** Loro fails the shared fixture "[F] Fig. 7 with Y's id below X's" and 58 random Order differences.

As things stand, a Loro materializer fed from the ledger would show a different character order from the authority whenever this pattern occurs, and so different targets for deletes. That means divergent visible text, not just a cosmetic difference.

The fallback remains possible only if one of these holds, and each one is an owner decision:

- **Switch the semantics to plain Fugue.** This reverses report §6.4. Plain Fugue keeps [F]'s non-interleaving results for forward and backward insertion (Table 1), but it is not maximally non-interleaving: on Fig. 7 with swapped IDs it gives `AYXBC`, while the only maximally non-interleaving order is `AXYBC` (Theorems 9 and 10, as the shared fixture cites them).
- **Find a peer assignment that makes Loro reproduce FugueMax.** This is open, see below.
- **Drop the Loro fallback.** Keep Loro as a differential oracle for the plain-Fugue-equivalent part of the semantics only: every history where FugueMax and plain Fugue agree. That part was 98.6% of the random histories here.

## Verified, inferred, not verified

**Verified** (by running the tool and its tests at this commit):

- The fixture and random counts above, with fixed seeds.
- Loro equals the tool's plain-Fugue interpreter on all 4,500 random histories and 23 fixtures and probes.
- Loro differs from FugueMax on exactly the histories where plain Fugue does.
- Every difference shrinks to the pattern above. The swap probe ran on the six minimal Order histories and classifies all six as real.
- Arrival order does not explain the differences. `causal_order` imports the smallest ready ID first, so in Orders 2, 4 and 6, `X` reaches the accumulated document before `Y`, and in Orders 1, 3 and 5 after it. In all six, Loro puts the smaller peer first.
- The peer mapping gives ascending-ID order on same-origin ties; positions are Unicode scalars; counters equal `CharId` offsets.
- Each event's Loro frontier was a single ID of its own peer, and no import left pending changes.

**Inferred:**

- That Loro implements plain Fugue in general, beyond the 4,523 histories. This rests on the agreement above and on reading `crdt_rope.rs:63–245`, not on a proof.
- That differences stay rare in real editing. 1.4% of random histories is a property of these generators, not of real workloads.

**Which conclusion rests on which oracle.**

- "Loro differs from FugueMax on 61 random histories and on the Fig. 7 swapped-ID fixture", the minimal histories and the swap probes rest only on `ReferenceText` (W1, reviewed) and Loro.
- "Loro equals plain Fugue" and the "FugueMax ≠ plain Fugue" column also rest on `fugue.rs`.

**Not verified:**

- The plain-Fugue interpreter (`fugue.rs`) is new, written in this work item, and not independently reviewed. Its checks:
  - it matches FugueMax on the 21 fixtures where the two agree;
  - it gives the plain-Fugue results the fixtures' comments state ("AYXBC", "ayxb");
  - it agrees with Loro, an independent implementation, everywhere.
- Loro's convergence under other import orders. Every history was imported in one causal order (`deve_crdt::causal_order`), each change as soon as it was made.
- W4's `testkit::text_history`. It is still `todo!()`, so the random histories come from the tool's own generator, and the run with W4's generator is still owed.
- Peer assignments other than op-ID rank. Loro's behaviour with merged multi-op changes, or with several events per peer (the default 1000 s merge interval).
- Undo, rich-text styles, shallow snapshots and `checkout` memory: out of scope.

## Open questions

1. Does any peer assignment make Loro match FugueMax? This is a conjecture in both directions, neither argued to a conclusion here.
   - **Chosen when an op is created.** Each creator knows its own right origin. `Y`'s creator could therefore encode `Y`'s right origin in `Y`'s peer, so the simple argument "`X`'s creator cannot know `Y`'s right origin" does not rule this out.
   - **Chosen over the whole history.** Pairwise demands such as "`X` before `Y`" might be cyclic. A new event could also force existing peers to be renumbered, which means rebuilding the Loro document.
   - This decides whether condition (ii) can be repaired without changing semantics.
2. Should the Phase 1a semantics stay FugueMax (report §6.4) now that the only full-library fallback implements plain Fugue? This is an owner decision.
3. Rerun this comparison with `testkit::text_history` once W4 lands: switch `history::source`.

## Reproduce

```bash
cd tools/loro-diff
cargo test           # 14 tests; pins the Fig. 7 difference and Loro = plain Fugue
cargo run --release  # the full report: fixture table, counts, minimal histories
```
