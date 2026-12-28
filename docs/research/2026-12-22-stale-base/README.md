# An edit on an older version: where its view comes from

> Historical record. For current scope and status see [work/2-p5.md](../../work/2-p5.md).

Status: **approved by the owner on 2026-12-22 (D93).** Written by Claude on 2026-12-22 after a study with Codex (`codex-report.md`) and P5's counts (`counts.md`). Base commit `8cc457279`.

## The problem

A command names the version it was written against, `B`. The document may have moved on to `C`. The engine must know the text at `B`, because the positions in the command are positions in `B`.

Today it builds that text by replaying the document's whole log (S1 §8, "A version at a stale base"), on the writer's thread, inside the write transaction. Under concurrent editing `B ≠ C` is the normal case: an agent's next `B` is its own last op, which need not be any state the server was ever in.

Counts, final (P5, `e0a671b94`; S1 and C2 are the two pinned traces):

| One edit | S1, 166,000 ops | C2, 161,000 ops |
|---|---|---|
| `B = C`, view loaded | no replay | no replay |
| `B` one commit behind, `C`'s view loaded | 1 replay, 166,301 ops | 1 replay, 160,705 ops |
| As the host runs today (both cache budgets 0), `B = C` | 2 replays | 2 replays |
| The same, `B` one commit behind | 3 replays | 3 replays |

Times are provisional (busy machine): one replay takes 2.5 s on S1 and 3 s on C2. What this proposal does instead takes microseconds in the usual case, and at most 74 ms and 281 ms in the worst one measured. The gap is wide enough that a quieter machine cannot change the choice.

## What needs no approval (P5 does it now)

1. **A replay checks each distinct signer key once.** 56% of a replay is one check, decompressing the row's Ed25519 key, repeated for the same few keys. The check stays for every distinct key. It helps every cold load.
2. **A command keeps the current view it had to load,** under the existing cache's rules and budget. Today a document that nobody reads is replayed on every edit, whatever the budget.

The first changes `deve-ledger`, so it lands with tests that compare it with today's replay and with the review D92 asks for. The second keeps a view past the preparation only if it fits the budget, so no extra copy lives beside the judging replica.

They make a replay cheaper and rarer. The cost of a stale edit still grows with the history.

## The proposal: derive `B` from `C`

`C`'s replica already holds every op of `B`, every character ever inserted, and an algorithm that can place itself at an older version: the kernel does so for each concurrent op it applies. So ask it for the difference between the two versions.

### The interface

New in `deve-crdt`, on `EgWalkerText`, passed through by the ledger's `TextView`:

```rust
/// One run of the merged order of the characters visible in the older
/// version, in the current one, or in both.
pub enum DiffRun {
    /// Visible in both.
    Same { len: u32 },
    /// Visible only in the older version. With `first`, the run is
    /// consecutive offsets of one insert starting there. `None`: the
    /// identities were not looked up, and the run can span several inserts.
    /// Two `Lost` runs can follow each other.
    Lost { first: Option<CharId>, len: u32 },
    /// Visible only in the current version.
    New { len: u32 },
}

/// The runs, in document order, between the version whose text heads are
/// `heads` and the applied one. The replica does not change.
pub fn diff_since(&self, heads: &Frontier) -> Result<Vec<DiffRun>, LogCorrupt>;

/// The same characters in the same order, with every `Lost` identity known.
pub fn diff_since_named(&self, heads: &Frontier) -> Result<Vec<DiffRun>, LogCorrupt>;

/// Number of visible characters, in constant time.
pub fn visible_len(&self) -> u32;

/// The visible runs `(op, offset, len)` of a range of positions.
pub fn visible_runs_in(&self, range: Range<u32>) -> impl Iterator<Item = (OpId, u32, u32)> + '_;
```

`Same` and `New` need no identity: their characters are visible in `C`, so their position there finds it. The result is owned, so the kernel's temporary state is gone before the caller goes on.

**`heads` are the text's own heads at `B`,** not the command's base, whose members can be ops of the tree or of other documents. `deve-core` already computes them for the new op's parents (`base::parents`); that call moves before the range check. A refused edit then pays it too: one op read per op of `C \ B`.

Everything the command needs follows from the list and `C`'s view:

| Need | Source |
|---|---|
| `B`'s length, for the range check | sum of `Same` and `Lost` |
| The slots where `B` and `C` differ | the stretches between two `Same` runs |
| On which side of a hidden target a new character sits | the order of `Lost` and `New` inside a slot |
| Whether an edit sent as splices goes through, its ops, and the overlaps a `--merge` commit records | the three rows above, so `diff_since` is enough |
| The missing characters a refusal lists | `diff_since_named`, only when a refusal is due and a `Lost` run has no name |
| `B`'s characters, for a whole text's diff | `Same` from `C`'s text, `Lost` through its identity and `text_of`; the named list if a name is missing |

The list is not `B`'s runs: a `New` inside a deleted run splits a `Lost` that S1 §3 writes as one `Run`. The caller joins neighbours again before it writes a detail (vector I6-5 is the test), or the receipt's bytes would change.

The third row is what `order_in_slot` was made for (P5-3, owner item 6). The list already answers it. So `order_in_slot`, `full_order`, `FullOrder` and `SlotRun` lose their only caller in the product, and with them goes a second rebuild from the empty version. **They are removed in the same change.** The rule they served (S1 §3, vector X2) and every receipt stay as they are.

### How the kernel answers

Notation: the applied ops are numbered `0..v`; `prefix(k)` is the first `k`; a prefix is critical if every later op has all of it in its past. `B` is the ops at or below `heads`.

1. Take the largest critical prefix contained in `B` (`latest_critical`, existing), and lower it until it passes the kernel's base check for undo (B1 and B2 in `egwalker`'s module docs; `admissible`, existing).
2. Rebuild a temporary state from `prefix(k)` (`rebuild`, existing) and move its prepare version to `heads` (`move_to`, existing).
3. Walk its records once. The prepare version says whether a character is visible in `B`, the effect version whether it is visible in `C`. Skip what is visible in neither.

`diff_since_named` also lowers `k` in step 1 until `k ≤ low(d)` for every delete `d` in `C \ B`, where `low(d)` is the kernel's lower bound on the insert index of `d`'s targets. `admissible(at, low)` already takes such a bound.

The empty prefix always passes, so there is always an answer and no fallback path. A head the replica does not hold, an op of `B` that is not in `C`, or a base character that is visible in `C` alone means that the caller's proof or the replica is wrong: that is `LogCorrupt`, not a reason to try something else. It names the head the replica does not hold; any other contradiction names the smallest head, or if `heads` is empty the smallest head of `C` (the zero op ID on an empty replica).

### Why it is right

- **Order.** The state's sequence is the FugueMax order of its characters. The characters of the base text stand in it by position, and later ones are placed correctly between them (`walker`'s module docs, "Base characters"). Characters already hidden at `prefix(k)` are absent.
- **What is absent is not needed.** A character inserted before `k` and hidden at `prefix(k)` is hidden in every version that contains `prefix(k)` (base check, point 4), so in `B` and in `C`.
- **Visibility is exact** for every character present, in both versions (invariants I2 and I3; for base characters, point 5). So the kinds, lengths and order of the runs are right, whichever admissible `k` was taken.
- **No base character is `New`.** A base character is visible in a version `V ⊇ prefix(k)` iff no delete in `V \ prefix(k)` targets it (point 5). `B ⊆ C`, so what is visible in `C` is visible in `B`.
- **Names.** A base character has no identity in the state, only a position. If one were visible in `B` and hidden in `C`, some delete `d` in `C \ B` would target it, and then `low(d) < k`. `diff_since_named` excludes that, so there every `Lost` character comes from an op at or after `k` and has its identity.

An independent review checked the steps against the code and built a prototype of the named form. Claude then added the unnamed form, and the reviewer checked that in a second, narrow round with a stronger test. Against `ReferenceText` and a cold trusted replay at `B`:

| | Versions `B` compared | Differences | Negative controls: versions they got wrong |
|---|---|---|---|
| Named form (the reviewer's run), on three builds of the replica | 65,289 | 0 | no bound from deletes 6,734; bound from `B`'s deletes 6,399; no undo check 5,922; versions swapped 49,256 |
| Both forms, new random seeds (Claude's run) | 154,161 | 0 | unnamed form: no undo check 15,115; versions swapped 116,838 |
| Unnamed form from **every** admissible `k`, not only the chosen one (the reviewer's run) | 59,150, with 276,742 pairs of version and `k` | 0 | of 232,774 prefixes that fail the base check, 229,299 gave an error |

A copy of today's comparison gave the same rows, slots and inner gaps from the list, and the six vectors of owner item 6 pass, X2 included.

### What it costs

Let `w = v − k`. Time: `w` ops applied in memory, with the moves between concurrent branches the kernel makes for them, plus one walk of the records they leave.

The pinned traces, `B` one op behind `C`. S1 is one long chain; C1 and C2 have two writers. About 2,000 versions each for `w` and 45 for the times, all from the second half of the trace; median / p90 / most:

| | S1 | C1 | C2 |
|---|---|---|---|
| `w`, `diff_since` | 1 / 1 / 1 | 7 / 54 / 122 | 6 / 43 / 173 |
| `w`, `diff_since_named` | 1,266 / 38,210 / 52,532 | 11 / 69 / 5,158 | 8 / 45 / 913 |
| Time, `diff_since` | 1 / 4 / 5 µs | 2 / 16 / 69 µs | 2 / 24 / 93 µs |
| Time, `diff_since_named` | 0.24 / 11 / 15 ms | 5 / 37 / 11,431 µs | 4 / 25 / 47 µs |

- **This is why there are two forms.** Deleting one old character is enough to make the named form replay from that character's insert, and people correct old text all the time. The unnamed form does not care. Only a refusal or a whole text asks for names.
- **The named form's worst case is the whole history, in memory:** the rebuild alone took at most 74 ms on S1 and 281 ms on C2 after a commit that rewrote 400 old characters (`counts.md`), against seconds today. Two concurrent deletes of one character can cause it too, since the kernel then only knows `low = 0`.
- **What still makes the unnamed form long:** an undo of old text since the last critical prefix; `B` empty; a client that keeps typing on its own version without taking the others' edits. In the last case the cost grows with the square of its lead (1,000 rounds: 68 ms); applying that edit costs the kernel about the same.
- **Memory:** about 175 bytes a record on C2. The worst case, the whole history, peaked at 25.9 MB on C2 and 15.8 MB on S1, about one more replica of the document. Today's way loads that second replica every time.

At budget 0 a stale edit falls from three replays to two, since `C`'s view is the only one loaded. With both budgets set (P6 part 9) and fix 2 above, it falls to none.

## Alternatives

| Alternative | Why not |
|---|---|
| Undo the visible edits since `B` | Wrong. Two concurrent deletes of `x`: `B` holds the second, `C` both. The first had the visible effect, so undoing it shows `x`, which `B` does not have. |
| Keep copies of recent versions | An agent's next `B` is usually no version the server ever had. Each copy costs a whole replica. |
| Always rebuild from the empty version | Simplest proof, but every stale edit then costs up to 74 ms on S1 and 281 ms on C2. Kept as a test oracle. |
| Only the named form | One function less, but on S1 a tenth of the stale edits would take over 11 ms, for names nobody reads. |
| Write checkpoints to disk | New stored bytes, versions and recovery rules, for a cost that disappears without them. |
| Move the replay to a reader thread | Protects other clients, not this one, and doubles the memory at the peak. Later, if a measured slow case remains. |
| Remember the characters each recent delete removed | Would make the named form as short as the other. New state with its own bound; only if refusals and whole texts prove too slow in the final measurement. |

The tree is a separate matter: 232 ms for a stale rename against 219 ms for the plain edit beside it, on 10,000 nodes, provisional. It is measured and decided apart.

## What the owner is asked to approve

1. **The direction.** The replay stays the definition of `B`'s view; an implementation may derive it from `C`'s replica.
2. **The kernel's public surface,** and the ledger's `TextView` that passes it on: add `DiffRun`, `diff_since`, `diff_since_named`, `visible_len`, `visible_runs_in`; remove `order_in_slot`, `full_order`, `FullOrder`, `SlotRun`. This replaces the part of owner items 6 and 10 of P5 that names `order_in_slot`; the rule decided in item 6 stays.

The signed texts that change with it:

| Text | Change |
|---|---|
| S1 §8, "A version at a stale base" | "`B`'s view … **is defined as** a replica fed `view(closure(B), branch)` … An implementation may derive it from the replica of `C`, if whatever the command reads of `B`'s view equals what that replica gives, and the order of its characters among `C`'s is the one `1a-semantics.md` §2 defines at `C`." |
| S1 §8, "Hot and cold replicas" | "… the tree, and a stale base's view, however it is made." |
| S2 §2.9, the NV1 bullet | "where `B`'s view is **defined by** a replica fed …" |
| P5: R2, the summary of S1 §8, and the stale case of "View wrappers" | the same |
| P5-3, "The hidden-order query", with D70's erratum | replaced by `diff_since`: a list on every stale edit, without the characters hidden in both versions; the trigger and its zero-call counter go; the ranges, vectors and receipts stay |
| P5-6, "Ranges next to a hidden target", and the control that calls the query outside its condition | the same |
| P5-7, `nv1`'s phases and `hidden_order` | "replay of `B`" becomes "the older version"; `hidden_order` measures `diff_since_named` for a refusal and `diff_since` for a `--merge` commit, on the same slots and histories |

Four existing acceptance rows change with it and none is added (D86): `library_hidden_order_runs` (outcome, quote, control and tests), `engine_hidden_order_measurement` (outcome and quote), `commands_step3_tests` (its test `slot_trigger_zero_and_shared_once` counts calls of the old query), and the control of `engine_partly_hidden_model`.

Not touched: the op format, stored bytes, answers to clients, receipts, dependencies, crate directions, invariants.

## Order of work and evidence

1. The kernel: both forms with their tests, before anything calls them.
   - **Oracles:** a cold trusted replay at `B` (runs, text), the same call forced to the empty prefix, and `ReferenceText`'s order restricted to the characters visible in `B` or `C`.
   - **Histories:** random delivery orders with concurrent heads, and `heads` that are not reduced; undo, redo and revert in `B` and in `C \ B`; deletes of characters older than the latest critical prefix; two deletes of one character, one on each side; `B = C`; `B` empty; `C` without one middle op; a `B` that is the client's own op and never was a server state.
   - **Negative controls:** the prototype's, for both forms.
   - **Counts, not timings:** `w` for each form on a fixture where one old character is deleted (D68).
2. `deve-core`: the comparison reads the list. Old and new comparison run side by side in tests, on ranges, gaps, details, receipt bytes and built ops, before the old one goes. A branch with `MAIN` ops (`k1`), heads of other documents and the tree in `B`, whole texts and splices, I6-5's split run. A count shows that splices that go through, `--merge` commits included, never ask for names.
3. Remove the old query, move its contract tests to `diff_since`, adjust the bench's `hidden_order` case and hooks.
4. Measure once, on the real path (`nv1`, `keystroke`), after P6 part 9 has set the budgets.

Risk and way back: no stored byte depends on this. If a defect shows up, the command can go back to the replay in one place.

**Reviews.** This text: an independent review by a fresh Opus agent and a narrow second round, neither with a blocker; the findings are worked in (`review.md`). Changes to `deve-crdt` and `deve-ledger` need a cross-model review before they land (`AGENTS.md`). While Codex's quota is out, the owner accepts an independent review instead (D92) and keeps the last credit for especially important design: the kernel change here is the proposed use of it.
