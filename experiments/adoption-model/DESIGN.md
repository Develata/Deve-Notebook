# Partial adoption: design of the executable model

- **Status:** phase A design note, revision 3, 2026-12-22. [The study](../../docs/research/2026-12-22-adoption-model/README.md), §8 and the recorded numbers describe that experiment. The current model also checks the [rules 2 draft](../../docs/work/adoption-spec.md) in §4 below. The historical tiers have not been rerun under these rights.
- **For:** the original comparison and the [adoption acceptance cases](../../docs/work/adoption.md).
- **Scope:** §§1–8 record the original comparison. The [amended rules](../../docs/work/adoption-spec.md) govern implementation. The interpreter below checks the amendment.
- **Labels:** *candidate proof* marks an argument that nobody has checked independently. *Derived* marks a result not run.

## Checking the amendment

[rules2.rs](src/rules2.rs) interprets whole frames. Its small integers stand for distinct OpIds in
ID order. A version is a set of frame IDs. A projected control slot has a separate local index in
the earlier judge. The inverse map recovers the frame and global item ordinal. Only that judge
reads slots, with each group's own parents and the complete line view supplied by the interpreter.
It computes text, placement and per-item rights. The event checks one grant before publication.
The existing judge calls a mask a Decline. Groups and receipts never generate new primary ops.

The fixtures use up to 64 frames and 64 slots, resolved live grants, one selected proposal per fixture grant and
document-creating moves. They abstract signature verification, grant lifecycle, body decoding,
local capacity, filesystem durability, user interfaces and transport. In these cases an old
control and a one-item decision have the same projection. The byte fixtures distinguish them.
Scope can combine MAIN, the proposal, the author's own forks and named forks. Two devices
may supply different verified grants for the same author. The interpreter abstracts signer IDs.
It checks outcomes on valid histories and isolated failures. It does **not** arbitrate §3's
first failure when several checks fail. It may resolve a target before BranchViolation,
check scope before group validity or check a capability during the stage 11 loop.

[cut.rs](src/rules2/cut.rs) checks the per-document replay condition and original-frame
availability against an intact oracle. It abstracts statements, source retention, storage
and the actual rollback protocol. The restore case checks the writing lines for one refusal.
The relay cases keep the same signed origins across starts, imports and repeated approvals.
At every delivery prefix, check each non-MAIN control in MAIN for an approving receipt.
Recompute crossing and the OWN edge from covers and cancellation targets, independently
of the stored flags and the import check. This includes inactive and repeated items.
The mutant omitting the final crossing check accepts a weak approval and must fail its test.

Run `gtimeout 600 cargo test --locked --lib rules2 -- --nocapture` in this directory.
[Delivery](src/rules2/delivery.rs) explores the permutations of each successful example.
It merges prefixes only with identical received sets and admission sequences. Those fix both
the pending frames and all derived facts by deterministic replay. At each prefix compare the
admitted IDs with the available closed pasts. At every leaf check characters by identity,
tree entries, memberships, anchor cuts, heights and control facts against the authored execution.
The count must be n factorial. This finite check does not prove convergence for arbitrary graphs.
Run `gtimeout 300 python3 -B amendment_mutants.py` to compile the clean unit model and each
single-rule change outside the source tree. Each changed build must fail an assertion.

`gtimeout 600 cargo test --locked --test vectors -- --nocapture` regenerates the
connected bodies and IDs in [rules2-vectors.txt](tests/rules2-vectors.txt), one
`name id body signature` row per original. [signatures.py](signatures.py) uses the
B5 generator's Ed25519 library and public fixture seeds. Run
`gtimeout 60 uv run --no-project --with cryptography==44.0.0 python -B signatures.py`
to reproduce and verify the signatures and reject a one-bit change in every body.
For regeneration pipe the Rust output to the same command with `--print`.
`gtimeout 60 python3 -B store_vectors.py` checks the [byte annex](../../docs/work/adoption-store.md).
Its compact rows pin the encodings independently of product code. The Rust test recomputes the
hashes, typed redo, Decision header and all sync digests from the signed example bodies.
The one-MiB counting test checks shape and size only. Its synthetic addresses
can be spread over many preceding events in a real history.

## 1. The model

### 1.1 Ops and versions

An op is `(id, rules, author, intent, branch, dag, parents, auth_deps, kind)`, with `dag` one of `Text(doc)`, `Tree`, `Repo`.

- **Kinds.** v1 has `Insert`, `Delete`, `Move` (the *primary* ops), `Undo` and `Revert` (the *control* ops). Candidates add kinds (§3). The model has its own op type, because `TextOp` and `TreeOp` are closed.
- **Past.** `past(o)` is the causal past over both dependency sets, `replay_past(o)` the one over `parents`. Neither contains `o`. `past⁺(o) = past(o) ∪ {o}`, and `closure(F) = ⋃ past⁺(f)` over `f ∈ F`.
- **Version.** A finite set of admitted ops closed under both dependency sets. Parked ops are not modelled.
- **Rules.** `rules(o) = 2` iff the kind of `o` is new or a dependency has `rules = 2`. So no v1 op depends on a receipt (D31).
- **Piece.** One character of an `Insert`, one target of a `Delete`, a `Move`, or a control op. Status and approvers are defined on pieces, since some designs decline half an op.

### 1.2 Views

Only text and tree ops have a view. Receipts are `Repo` ops on `MAIN`, as in B5 §B.3. A receipt `R` names a source branch `src(R) ≠ MAIN` and a frontier `F(R) ⊆ past(R)`, not empty, of text and tree ops on `src(R)`. Its own-DAG parents are the `Repo` heads its author holds, as in B5 §B.1, so the receipts of one replica form a chain.

- `adopted(R) = { p ∈ closure(F(R)) : p is a text or tree op, branch(p) = src(R) }`.
- For `p ∈ V`: `vis_V(p, MAIN)` iff `branch(p) = MAIN` or `p ∈ adopted(R)` for some receipt `R ∈ V`.
- For `b ≠ MAIN`: `vis_V(p, b)` iff `branch(p) = b` or `vis_V(p, MAIN)`.
- `view(V, b)` is the set of text and tree ops `p ∈ V` with `vis_V(p, b)`.
- C3 changes both `vis` rules (§3.1).

**Admission** of `o` reads only `past(o)`:

- every own-DAG parent `q` has `vis_{past(o)}(q, branch(o))`;
- a text op's document has its creating move `d ∈ past(o)` with `vis_{past(o)}(d, branch(o))`;
- the undo spec's V1 to V4, the rules-version rule and the rights of §4 hold.

**Closure theorem** (*candidate proof*; P1(a) checks it). `view(V, b)` is closed under own-DAG parents, and it contains the creating move of the document of each of its text ops.

*Proof.* Let `p ∈ view(V, b)`, and let `q` be a parent of `p` or that creating move. Admission gives `vis_{past(p)}(q, branch(p))`, and `vis` only grows with the version. If `branch(p) ∈ {b, MAIN}`, then `q ∈ view(V, b)`. Otherwise `p ∈ adopted(R)` with `branch(p) = src(R)`. Either `branch(q) = src(R)`, so `q ∈ closure(F(R))` and `q ∈ adopted(R)`, or `vis_{past(p)}(q, MAIN)`. Since `past(p) ⊆ V`, that gives `vis_V(q, MAIN)`. ∎

The argument needs `closure` over `past`, because a creating move may be reached only through `auth_deps`.

**Output.** `MAIN(V)` is, for each document, the visible sequence of `(CharId, value, author)`, and the tree as a map from `NodeId` to `(parent, name)`.

### 1.3 Replicas, commands and ghosts

- **State.** `(S₁, S₂)`, two versions. A step runs one command at a replica, or delivers one op whose dependencies are present. A command reads only its replica's version `K` and appends all its ops at once. A peer can receive some of them.
- **Hosting in the search.** Replica 1 hosts the agent `A`, a second reviewer `Q` and a second device `D`. Replica 2 hosts the person and reviewer `P`. So `Q` and `D` are never out of step with `A` there. In the scenarios of §6 each actor has its own replica.
- **Ghost data** is read by properties and never by semantics, status or detectors:
  - a *label* per character. A copy or a retyped character takes its source's label, and so does text that the agent proposes again;
  - a *role* per op, from the command that wrote it: base, agent (copies included), review (declines in any form), control (restore, merge, undo, redo) or person;
  - the reviewer's *choice* per approving op: for each piece that `K` shows, keep or refuse.

## 2. Agreement with v1

On v1 histories, after every event, `visible()`, `undone()` and `control()` equal those of `ReferenceText` and `UndoTextModel`, and `nodes()`, `undone()` and `control()` equal those of `MoveTree`. Inputs are the `testkit` undo generators and every history of up to 3 events. The FugueMax order is written from `1a-semantics.md` §2, not borrowed from `ReferenceText`.

**Oracle for C1's declines** (*conjectured*). Give every primary op an intent of its own. A decline of the ops `T` then equals one v1 `Undo` per op of `T`. If so, the unmodified kernels can check histories with declines.

## 3. Candidates

| | Decline | Receipt | Restore | New in the format |
|---|---|---|---|---|
| **C1** audit | `Decline{ops}` on the proposal | `{src, F}` with MAIN heads in the past. Later receipts extend, none closes | `Revert` | receipt, `ADOPT`, `Decline` |
| **C2** ordinary edits | the reviewer's `Delete`, retyping `Insert` or `Move` on the proposal, each with a fresh intent | as C1 | `Undo` of that intent | receipt, `ADOPT` |
| **C3** linked copies | none: a piece of `adopted(R)` without a copy is declined | as C1, after the copies it approves | copy it later | receipt, `ADOPT`, four kinds of linked copy, an `Undo` that covers by source and outside its past, a changed V4, a changed closure theorem, a narrower proposal view |
| **C4** one intent per part | v1 `Undo` of the part's intent on the proposal; C2's edits for anything finer than an intent | as C1 | v1 `Revert` | receipt, `ADOPT` |

For C1r the [rules 2 draft](../../docs/work/adoption-spec.md) §6 requires evidence for Tree and affected Docs. The study can include more, even all known heads under `Deps::Full`. [The byte test](tests/vectors.rs) checks the draft's two-field receipt against the published vector.

**What counts as a decline.** An op `d` on a proposal branch `b` whose target originated on `b`. Except for an explicit C1 `Decline`, the target must have a different author.

- C1: a `Decline`, which names primary ops or ranges of them. A control op is refused by a v1 `Revert` that lists it;
- C2: a `Delete` that targets a character of another author's insert on `b`, or a `Move` of a node that another author has moved on `b`. It refuses every such move in `replay_past(d)`, since it replaces the entry they gave;
- C4: an `Undo` with `target_author ≠ author(d)`, or C2's form.

This is decidable from `past⁺(d)`. The author's own `Undo` on `b` is a *withdrawal*. An `Undo` on `MAIN` is neither.

- **C2 cannot tell** a retyped `Insert` from any other insert, nor a reviewer's typo fix from a decline.
- **The `ADOPT` rule.** The study checked direct targets and corrections by hand. The current rule follows the control chain (§4, D176). Any guarded control on `MAIN` depends on a receipt, so has `rules = 2` (D31).
- **C4 and the review's two histories** (*derived*; §6 runs them). By that rule, `D` cannot restore a declined part with `UNDO_ANY` alone. An `Undo` of the agent on `MAIN` is no decline, so merging in full leaves it alone.
- **C4 departs from `adoption.md`,** where undoing the agent is one step on one transaction, and from the undo spec, where an agent transaction is one intent. One agent action becomes several intents, and undoing it takes one atomic request of several `Undo`s. The signed facts no longer say which intents formed one action.

**`2-p6.md` part 7.** Under C1, C2 and C4 a `MAIN` op can take a proposal op as parent, so a parent path can leave a branch and return. Under C3 it cannot.

**Merge in full** at any `K`. Restore live proposal declines absent from `MAIN` on the proposal, sign a receipt if a piece is pending, then restore declines still live in the resulting `MAIN` view on `MAIN`. In C1 the refusal of a control op stays (§8). In C3 copy every piece that has no copy in `K`, then sign a receipt.

### 3.1 C3 in full

- **Copy.** An op on `MAIN` with a link `src(o)` to a proposal op in `past(o)`. Its author and signer are the approver, and the link gives the author to display.
  - *Insert:* a range of the source's characters. Its text must equal theirs. The copies get new `CharId`s.
  - *Delete:* its targets are read at its own parents, as for any `Delete`. Each must be a target of the source, or a copy of one.
  - *Move:* the source's node, parent and name. A copied creating move places the source's `NodeId`, so the document keeps its `DocId`. V4 changes: `Existing(n)` may name a node created by the linked source. The closure theorem changes: the view holds the creating move or a copy of it.
  - *Control op:* the same op, signed by the reviewer on `MAIN`.
- **Views.** `vis(p, MAIN)` iff `branch(p) = MAIN`. For a proposal, `vis(p, b)` iff `branch(p) = b`, or `branch(p) = MAIN` and `replay_past⁺(p)` holds no copy of an op on `b`. Otherwise the agent would see each copied paragraph twice. The cost is that a proposal stops following `MAIN` in a document once a part of it there has been copied.
- **Place.** `parents` are the `MAIN` heads in `K`. A part that deletes a run is written as S2 §2.2 writes a replacement. Any other insert goes right after the nearest character to its left, in the proposal's full order with hidden characters, that is visible on `MAIN` itself or through a copy. If there is none, it goes to position 0.
- **Undo.** `u = Undo(k)` covers a copy `o ∈ V` iff `key(src(o)) = k`, `src(o) ∈ past(u)` and `u ∉ past(o)`. So it also covers a copy concurrent with `u`, but not one made by someone who saw `u`. This breaks the undo spec's rule that a control op acts only on its replay past. V1 changes with it: `u` is an `EmptyUndo` unless `replay_past(u)` holds an op of key `k`, or a copy whose source has key `k`. The source alone is not enough, since `MAIN` then shows nothing to undo.
- **Command.** The copies form a chain, the receipt comes last, and all share one intent. Every command takes a fresh intent.
- **Concurrent copies** of one insert piece are both visible.

**C3b is dropped.** It would show each source character once, at the place of one of its copies. *Hypotheses:* each copy is an insert of its own, placed by its approver as above, and the merged order is FugueMax's. Then no rule for choosing the copy keeps the order of *labels* stable. The `CharId` order stays stable, so P1(c) as stated does not see this. It is a *candidate proof*; the merged order in step 3 was run in the audit's scratch model. Base `ab`; the source character is `S`.

1. `P` copies `S` after `b` (`c₁`), then types `m` right after it: `abSm`.
2. Concurrently `Q` types `k` after `b`, copies `S` after `b` (`c₂`), then types `n` right before it: `abnSk`.
3. With `c₁ < k` in ID order, the merged order is `a b c₁ m n c₂ k`.
4. `P` saw `S` before `m`, and `Q` saw it after `n`, but `m` comes before `n`. No single place agrees with both.

So under these hypotheses, when two people adopt one piece concurrently, linked copies either show it twice or move it past text that a person placed relative to it. C3 shows it twice (P2). I found no other placement rule for C3b that is precise within a page.

## 4. Rights

Signers and grants are not modelled. The actors hold:

- `A`: `TEXT`, `TREE`, `UNDO_OWN` on proposals. `A₂` can also undo other authors' ops on proposals.
- `P`, `Q`: everything everywhere.
- `D`: `UNDO_OWN` and `UNDO_ANY` on `MAIN`.
- `R`: `ADOPT` alone on `MAIN`.
- `E`: `TEXT`, `TREE` and `UNDO_OWN` on `MAIN`. `E` takes the place of `P` as the person who edits in the added tier of §7, since nothing refuses `P`.

Minimal capabilities per command, where `b` is the proposal and `EDIT` is `TEXT` or `TREE`, by the op's DAG:

| Command | C1 | C2 | C3 | C4 |
|---|---|---|---|---|
| Propose | `b`: `EDIT` | same | same | same |
| Withdraw | `b`: `UNDO_OWN` | same | same | same |
| Decline | `b`: `UNDO_ANY` | `b`: `EDIT` | part of the receipt | `b`: `UNDO_ANY`; fallback `EDIT` |
| Adopt | `MAIN`: `ADOPT` and `E` | same | same | same |
| Restore, decline on `MAIN` | `MAIN`: `ADOPT`, `UNDO_ANY` | `MAIN`: `ADOPT`, with `UNDO_OWN` for one's own decline, else `UNDO_ANY` | `MAIN`: `ADOPT` | as C1; fallback as C2 |
| Restore, decline only on `b` | `b`: `UNDO_ANY` | `b`: `UNDO_OWN` or `UNDO_ANY`, likewise | not applicable | as C1; fallback as C2 |
| Undo the agent, undo an adoption, redo either | `MAIN`: V3 level and, if guarded, `ADOPT` | same | same | same |
| Person's edit | `MAIN`: `EDIT` | same | same | same |

**Current model (D176).** Every proposal control is guarded. On `MAIN` an `Undo` is guarded iff it covers a correction by hand (§3, including a C1 delete or move). A `Revert` there is guarded iff any listed control is guarded. Only guarded controls on `MAIN` add `ADOPT` to V3. Store the bit even for ordinary operations by an approver, independently of rights held. The optional C1ru uncover check remains separate.

**Receipt level.** `E` is the highest V3 `edge(receipt author, c)` over all adopted controls that cross their original branch, or none. An Undo crosses if a covered primary is foreign. A Revert crosses if any target is foreign or itself crosses. A Decline never crosses. Count previously adopted and ineffective controls too. Merging in full needs the rights for each restore and the receipt.

In [the rights tests](tests/rights.rs), a second proposal cancels an adopted Decline, and a proposal cancels a MAIN Undo of its own insert. Both receipts need `UNDO_ANY` as well as `ADOPT` in those histories. Looking only at v1 reach missed both. The correction changes the receipt calculation alone, leaving the reach of a Decline empty.

On the same proposal, `A₂` can cancel `P`'s adopted Decline with `UNDO_ANY`. The tests show that `R` can merge that cancellation with `ADOPT` alone. Taking instead would renew the refusal and needs a writer such as `Q` who can sign the extra Decline. A proposal Delete of text originating on MAIN also has a separate test. Undoing that Delete on MAIN needs no hand-correction approval.

## 5. Properties

`H` is a history in bounds, `V` a version in `H`, and `b` a branch.

- An *approving op* `z` is a receipt, an op on `MAIN` that the `ADOPT` rule of §3 names or, in C3, a copy. So bringing back a part that its author withdrew is approving too.
- `Z(z)` is `{z}`. In C3 it is the ops of `z`'s command in `past⁺(z)`.
- `shown(z) = MAIN(past⁺(z))` and `before(z) = MAIN(past(z) ∖ Z(z))`.

### 5.1 Definitions they use

**Acting.** A piece `p` of a proposal *acts* at `V` iff it is in `view(V, MAIN)`, is not undone and has no *live decline*. A live decline is a decline of `p` that is in `view(V, MAIN)` and effective, if it is a control op, or not undone, if it is a `Delete` or `Move`. In C3, `p` acts iff some copy of it is in the view and not undone.

**Status.** The first line that applies decides, so `status(p, V)` is total and single-valued. It reads signed facts only.

| `status(p, V)` | C1, C2, C4 | C3 |
|---|---|---|
| `pending` | no `R ∈ V` has `p ∈ adopted(R)` | the same, and `V` has no copy of `p` |
| `declined(by)` | `p` has a live decline; `by` are the authors of all of them | `V` has no copy of `p`; `by` are the signers of the receipts that adopt `p` |
| `adopted` | otherwise | otherwise |

An undo or a `Revert` of `p` itself does not change its status. It is reported beside it.

| Case | Status |
|---|---|
| A decline `d` of `x` without a receipt | `x` and `d` pending |
| `d` adopted with `x`, then reverted on `MAIN` | `x` adopted |
| `d` adopted with `x`, then reverted on the proposal, without a new receipt | `x` declined, the `Revert` pending |
| The agent withdraws an adopted `x`, without a new receipt | `x` adopted and acting, the `Undo` pending |
| The same, with a new receipt | both adopted, `x` undone |
| C2: the reviewer retypes a character the agent deleted | the delete is adopted: C2 cannot see the decline |

**Approvers.** A receipt `z` *newly adopts* `q` iff `q ∈ adopted(z)` and `q ∉ view(past(z), MAIN)`. `z` *releases* a piece `p` iff `z` newly adopts `p`, or cancels a decline or a withdrawal of `p`, or newly adopts an op that does, or, in C3, `Z(z)` holds a copy of `p`. So a later receipt that extends the frontier does not make its signer an approver of what was adopted before.

An approving `z` *keeps* `p` if `p` acts at `past⁺(z)`, and *refuses* it if `status(p, past⁺(z))` is `declined`. If `p` acts at `V`, its approvers are the signers of the releasing `z ∈ V` that keep `p` and have no approving op after them in `V` that refuses `p`. If there is no such `z`, they are the signers of all releasing `z ∈ V`, marked *joint*.

**Dispute detector.** It reads signed facts only. Let `M(p, V)` be the maximal elements, by `past`, of the approving `z ∈ V` that keep or refuse `p`. The detector fires for `p` iff `M(p, V)` holds both a keep and a refusal, or `p` acts at `V` and no element of `M(p, V)` keeps it. A refusal is read from:

- C1: a live `Decline`;
- C2: a live decline edit;
- C3: a receipt that adopts `p` while its past has no copy of `p`;
- C4: a live `Undo` that is a decline, or a live decline edit.

**Interference detector.** Let `W = V ∖ {o : past⁺(o) ∩ Z(z) ≠ ∅}`. It is a version, and it holds everything in `V` that is neither in `Z(z)` nor after an op of it: other receipts, chains, control ops and moves. Take the hunks from `before(z)` to `shown(z)` by `CharId` and `NodeId`. The detector fires for `z` at `V` iff one of these conditions holds. The first three are S2 §2.2's rule, judged by IDs on `MAIN(W)` without the characters that `z` itself shows.

- *Deleted run or replacement:* the run's IDs are no longer all visible, consecutive and in order.
- *Insertion:* its two neighbours in `before(z)` are no longer both visible and adjacent.
- *Placed node:* its entry, or the entry of its new parent or of one of that parent's ancestors, is not as in `before(z)`.
- *Tree after the adoption:* in `MAIN(W ∪ Z(z))`, a node that `z` places does not have its entry of `shown(z)`, or any other node does not have its entry of `MAIN(W)`. The first half covers a concurrent move that wins over the adopted one. The second covers a move that was skipped as a cycle and takes effect only because of the adoption.
- *Text hunk:* an effective op of `view(W ∪ Z(z), MAIN)` that was not on `MAIN` at `past⁺(z)` targets, covers or cancels an op behind the hunk.

### 5.2 The properties

| | For all `H`, `V`, `b` | Negative control |
|---|---|---|
| **P1** Convergence | (a) The closure theorem holds. (b) Every causal delivery order of `V` gives the same verdicts, and the incremental state equals the definition: `MAIN`, `undone()`, `control()`. (c) Two characters, by `CharId`, have the same order in the full FugueMax order, hidden characters included, of every version that holds both. | (a) `closure` over `parents` only, with a document created on `b`; (b) a judge that reads the replica's whole set; (c) order by timestamp |
| **P2** At most once | Each label is visible at most once on `MAIN(V)`. Every violation is recorded with its cause: proposed again, concurrent copies, retyped, or rewritten because the design left no other way. | r1; a closing receipt |
| **P3** Person's edits survive | Let `m` be an effective person's op on `MAIN`, and `X_m` the proposal ops and copies on `MAIN` that no `z ∈ V` with `m ∈ past(z)` releases or keeps. (insert) Characters of `m` are hidden only by base or person's ops, or by ops outside `X_m`. (delete) A label that `m` deleted is visible only if some `z ∈ V` with `m ∈ past(z)` has it in `shown(z)`. (move) `m`'s node has the same entry in the tree of `V` and in that tree replayed without the ops of `X_m` that `m`'s author did not have on `MAIN`, or interference fires on that node for some `z ∈ V`. This covers review moves and cycle skips. | (insert) positions read in the receiver's text; (delete) a restore that retypes; (move) r2 item 9 |
| **P4** Undo restores the base | Let `U` be the ops of "undo the agent" issued at `K`, and `N` the agent's primary ops in `view(K, MAIN)`, declined ones included. (a) At `K ∪ U` every op of `N` is undone, a base or person's label is visible exactly once if no effective base or person's op hides it and not at all otherwise, and the tree is that of the effective base and person's moves alone. (b) At every `V ⊇ K ∪ U`, a label of `N` is visible only if some `o ∈ V` that restores, reverts or adopts it has `U ⊆ past(o)`. | r1 (`ab23`); C1 with declines of whole ops (`QQ` for `PPQQ`); C3 with `Undo` limited to its past |
| **P5** Author and approver | Each acting piece has its source's author and a non-empty approver set, and every approver holds `ADOPT` and, unless *joint*, kept the piece by its ghost choice in some approving op. A proposal op is on `MAIN` only through a receipt whose `src` is its branch. In C3, only through a copy linked to it. | the receipt's author as the approver of a restored part; a receipt without the branch filter, with an op of `B` that has an op of `C` in its past |
| **P6** Nothing lost silently | (a) If `p` is pending at `V`, `adopt` at `V` gives admitted ops after which it is not, and every declined piece stays declined. (b) Let `M′(p, V)` be `M(p, V)` taken with the reviewers' ghost choices. If all of `M′` keep `p`, then `p` acts at `V` or is undone. If all refuse it, then `p` does not act, or the dispute detector fires. If they differ, the detector fires. (c) If `V` holds a piece of the proposal, `merge in full` at `V` gives admitted ops after which every piece of it in `V` acts or is undone. | (a) a closing receipt; (b) a detector that ignores other reviewers' declines; (c) r2 items 4 and 5 |
| **P7** No unseen content | (a) For `z` signed at `K`: `MAIN(K ∪ Z(z)) = shown(z)`. (b) If a hunk of `shown(z)` is broken in `MAIN(W ∪ Z(z))`, interference fires for `z`. *Broken:* an inserted run and its two neighbours are not contiguous; one of a deleted run is visible, or a character that `z` did not show lies between its ends; a placed node, or an ancestor, has another entry. | (a) a receipt without the reviewed `MAIN` heads; (b) a detector that asks only that the run is visible, not consecutive (misses `dogr`) |
| **P8** Rights | (a) Each command passes with its row of §4 and fails with every strict subset. (b) An op on `MAIN` needs `ADOPT` if it shows a proposal's label or placement that no `shown(z)`, `z ∈ past(o)`, had. | `Revert` of a decline with an undo right only |
| **P9** Proposal order | Two labels of one proposal that are both visible on `MAIN(V)` have the order that the characters written on `b` have in the full order of `view(V, b)`, hidden ones included. Only labels count that occur once among those and are visible once on `MAIN(V)`, and no text that a person retyped on `MAIN`. | r1 (`ab2311`) |

- **P7(a) is empty with full dependencies,** where `K = past(z) ∖ Z(z)`. Only runs with minimal `auth_deps` test it.
- **P8(b) reads text, not pieces,** on purpose. Say an agent writes `11`, deletes it in a later intent, and both are adopted. An `Undo` of the second intent on `MAIN` shows text that no reviewer saw. The `ADOPT` rule of §3 does not catch this (*derived*), and §6 runs it.
- **P9 is new.** Revision 1 mapped r1's "ordering left to chance" to no property.
- **Opposite choices.** P6 requires only that the dispute is reported. The results show each candidate's outcome; which side wins is the owner's choice.
- **False alarms** of both detectors are counted and reported. They are not failures.
- **The start of a paragraph** (`ab3112`) has its own column in the results, marked "for the owner". It counts neither way.

**Controls r1 and r2** are encoded from their §B.6 text (`bd9c99359`, `ffba41f8a`), which has no detector. They must fail as recorded:

- **r1:** `ab23` (P4), both `x2` and its rewrite `y1` (P2), `ab2311` (P9), and the generated op without its receipt (P8);
- **r2:** items 3 (P2, P4), 4 (`EmptyUndo`, P6), 5 and 8 (P6), 9 (P3), and the paragraph start. Item 10 is a count, item 11 the horizon, item 12 is P1(a), and item 13 is P8. With minimal dependencies r1 also fails P7(a) and, in one ID order, P7(b), since its receipts do not name the reviewed `MAIN` heads. Neither do r2's, but no recorded history shows it. `tests/controls.rs` holds the exact list of failing properties per history, and the cause of each failure that no review recorded.

## 6. Scenarios

Default tests, on every candidate, at every version, with minimal `auth_deps` (S2 §2.6) and as many replicas as actors:

1. spike 4 end to end, with the edit at the end and at the start of the kept paragraph, in both ID orders;
2. two paragraphs in one `Insert`, one `Delete` and one replacement, split and unsplit; a replacement of two paragraphs by three; two ops under one intent, of which the reviewer wants one; a wish inside one paragraph;
3. r2 items 3, 4, 5, 8, 9 (at adoption and by a late restore) and 10;
4. a late op, a late op that carries an already declined intent, a late withdrawal, a concurrent rewrite, a part proposed again;
5. text typed inside a declined part; a document kept in a declined directory;
6. two reviewers with opposite choices; two declines of one part, each reverted by its own author concurrently (joint approvers), also when a receipt had shown the part before the declines were adopted;
7. a concurrent `MAIN` edit inside a replacement (`dog`, `cart`, `dogr`); a chain `Insert(0, "XXXX")`, `Delete(5, 1)` beside an adoption; a concurrent `Undo`;
8. undoing the agent, then restoring and redoing; undoing an adoption; `D` tries every restore without `ADOPT`; `Q` undoes the agent on `MAIN`, then merges in full; undoing the agent's own delete;
9. `A₂` signs, on `b`, an `Undo` of the person's intent on `MAIN`. `P` adopts it, and a reviewer with `ADOPT` alone is refused;
10. a new document with text, across the tree and text DAGs; two proposal branches, with an op of one in the past of the other;
11. a reviewer's typo fix on the proposal, then a merge in full.

A *part* is a paragraph. A replacement splits only when both sides have the same number of paragraphs, and is one part otherwise. For a wish finer than an op, C1 is also run with declines of character ranges. For one finer than an intent, C4 uses C2's edits. The results list the properties this costs.

## 7. Exhaustive search

**Bounds.** Base text `ab`. Six seeds for text: two chained inserts; one insert, one delete and one replacement for two parts; a split replacement; a delete with a dependent insert. Two seeds for the tree, over directories `P`, `Q`, `R` and a node `n`: `n` moved twice; `n` moved into a directory that then moves. Then `n` commands at either replica. Edits touch one character, at every valid position.

Command histories per seed and candidate, from [`estimate.py`](estimate.py). It assumes two parts and every command enabled:

| Tier | Commands allowed | `n` | Histories |
|---|---|---|---|
| Default | everything: 1 late agent edit, 1 withdrawal, 1 person's edit, 1 undo, 2 declines, 2 adoptions, 1 restore | 2 | 2.1 × 10³ |
| Default | spike 4's: no late edit or withdrawal, 1 decline | 3 | 1.4 × 10⁴ |
| Release | everything, with 1 undo of one intent and 2 redos | 4 | 4.4 × 10⁶ |
| Release | spike 4's | 5 | 2.3 × 10⁶ |
| Release | everything but edits, with 2 restores and 1 redo | 5 | 2.0 × 10⁶ |
| Release | undos of single intents: 1 decline, 2 undos of one intent, 1 redo of one undo; no withdrawal, person's edit or undo of all | 5 | 5.3 × 10⁶ |
| Added | the default tier's "everything", with 1 undo of a person's own edit and 1 refusal of a control op on the proposal | 4 | 2.3 × 10⁶ |

**What ran.** The default tiers on all six designs and both controls, with eight seeds. The release tiers and the added one on `C1ru` and on `C1r`, which has no uncover rule and serves as its control. A failure in a small bound is final, so more histories could tell nothing new about C1, C2, C3 and C4.

**What the count covers.** It fits C1 and C4's main path, where a review command writes no insert. C2's retyping, C3's copies, C4's fallback and r1's generated ops are inserts, and each takes an ID rank too, so those designs have more histories.

**Caps.** A release run panics above 4 times its estimate. The other tiers panic above 4 times their estimate for C1 and C4's main path, and above 10⁷ histories per seed and tier for the rest. There is no visited set, so memory stays small.

**Dependencies.** In these tiers an op names everything its replica holds. One more run of spike 4's commands at `n = 3` uses minimal `auth_deps` and lets a replica hold any closed subset. It records `K(c)` explicitly, since the past of a command no longer gives it.

### 7.1 Reductions

The search lists histories, not executions. *Candidate proof* that this loses nothing:

1. **Properties read the history.** Each one is a statement about `H`, its versions, and the version `K(c)` that each command `c` read. With full dependencies `K(c)` is the past of `c`'s first op. No property mentions step order.
2. **What commutes.** Two consecutive commands at different replicas, where neither read an op of the other, give the same ops in either order: a command's ops depend only on its arguments, `K` and the ID chosen. A delivery creates no op. It only enlarges the `K` available to later commands. So the search picks `K` directly, as any version that contains the replica's own ops and what it held before, half-delivered commands included. Executions with equal `H` and `K(·)` differ by such swaps, and the search takes the one whose sequence of replica numbers is lexicographically least.
3. **IDs do not depend on step order.** A new op takes a rank among the IDs that exist. Inserting at every rank yields every total order, whatever the creation order. IDs are compared only between sibling inserts and between moves of equal Lamport value. Both pairs are concurrent: such moves by definition of the Lamport value; siblings in the sense of `replay_past`, because FugueMax makes an insert the right child of its left neighbour only if that has no right child in its replay past, and otherwise the left child of the next character, which then has no left child there. So a rank relative to the concurrent inserts or moves suffices.
4. **Every version is checked.** Let `c` be the last command of `H`. A version without ops of `c` lies in `H ∖ c`, which is also in bounds and was checked earlier. So for one-version properties, `H` checks each version that contains an op of `c`, including those with only some of them. This covers every state after a delivery, whether or not a replica stops there.
5. **Pairs.** For P1(c), compare the full FugueMax order, hidden characters included, of each such version with that of `H`, and that of `H ∖ c` with that of `H`. By induction every version agrees with the order of `H`, so any two agree. For P4, each version that contains an op of `c` is checked against every undo command in `H`.
6. **P1(b) is not used above.** For the model's own judge, it is enough that delivering a maximal op `t` to the state of `V ∖ {t}` gives the state of `V`, for every such `t`. Every order follows by induction, since the whole state is compared. `EgWalkerText` keeps internal state that depends on the order, so it is run in every delivery order, in the default tiers and the scenarios only, for the histories that v1 can express. That is all of them for r1, r2, C1, C2 and C4. A decline of a range (C1r, C1ru) and an `Undo` that covers copies (C3) have no v1 equal. For C3 the run stops at `n = 2`.

**Check of the argument.** The default tier at `n = 2` for every seed, and one seed at `n = 3`, also run without reductions: every step order with explicit deliveries, every ID rank, every version and every pair. That is about 5.5 × 10⁴ and 5.0 × 10⁶ states per seed and candidate. For C1ru the tier of single undos runs so too: every seed at `n = 2`, and one at `n = 4` without declines. So does the added tier: every seed at `n = 2`, and one at `n = 3` without late edits, declines and restores. The two kinds of run must give the same set of pairs (property, history class). A class is `H` with `K(·)`, up to step order and to ID changes that keep every order the judge reads: between two inserts with equal origins, and between two moves of equal Lamport value.

### 7.2 Not covered

- **Only the scenarios reach:** two proposal branches; a document in a declined directory; three actors mutually out of step; rights other than `D` undoing the agent; typo fixes, repeated proposals and `A₂`; unequal paragraph counts. The default tiers do not reach spike 4 in full. The release tiers do.
- **Minimal dependencies** run in the default tiers only. In the release tiers P7(a) and the witnesses are not tested.
- **`Q` and `D` share a replica with the agent,** so in no tier does either miss an op of the agent that its own replica holds.
- **Ranges** are not modelled. A `Decline` in the model lists single characters and targets, so their encoding and the canonical form of touching ranges are untested.
- **Nothing here covers:** the undo horizon, which is derived per command as the list of ops that must still be unfrozen; byte encoding, performance and sync itself; three or more writing replicas in the search; edits longer than one character after the seed.
- A pass is a proof within the bounds only.

## 8. Changes since revision 3

Each change holds for every candidate and both controls, wherever they have the thing it speaks of. *Before* names the commit whose recorded results still use the old definition.

**Corrections that a result prompted.** None of them changed the list of failing properties of r1 or r2 in `tests/controls.rs`.

| Change | Prompted by | Before |
|---|---|---|
| P3 (move): what `m`'s author already had on `MAIN` is not in `X_m`. | The agent moves `n` to `Q`, then to `R`; `Q` adopts; `P`, who has seen that, moves the directory `P` into `n`. Without the adoption, `P`'s move is a cycle, so P3 failed although nothing surprised `P` (360 histories in C1). | `a7a227c17` |
| P8(b): a placement counts as a proposal's only if the op that gives the node its entry is a proposal's op or a copy. The text said so; the model did not. | Undoing the agent puts `n` back where the base had it, and that counted as an unseen placement (2,432 histories in C1). | `a7a227c17` |
| Restore in C3 copies only pieces whose status is `declined`, as in the other designs. | `restore` copied pieces that already had a copy, or were pending. So one character could show three times (427,138 histories). It no longer does; two concurrent adoptions still show it twice. | `d13819eb0` |
| `adopt` keeps what `MAIN` declines declined: it writes the decline again if someone cancelled it on the proposal. All designs but C3, and r2. | P6(a), as written, asks this. `Q` declines `1`, adopts; `P`, who has not seen the receipt, cancels the decline on the proposal; `Q` adopts what is new, and `1` appears (3,364 histories of C1r in the release tiers at `n − 1`). | `541e49220` |
| P3 (move): a person's move that placed nothing where it was signed, and places nothing now, has lost nothing. | A move that closed a cycle for its own author counted as lost (70 histories of C1r at `n − 1`; r1 936 instead of 896, r2 1,696 instead of 1,648, C3 1,620 instead of 864 in the default tiers). | `541e49220` |
| The ghost choice of a restore covers a part only if no decline of it is left on `MAIN`. A decline that is only on the proposal does not count. | `Q` restored its own decline on `MAIN` beside a decline of `P` that no receipt had adopted yet, and no wish was recorded (32 histories of C1r at `n − 1`). | `541e49220` |
| Who uncovers text (C1ru) wants all that the op brings back, not only what was hidden. | `P` redoes the insert of `12` under an undone delete of `1`. That approves `1` and `2`, and only `1` counted as wanted (P5, 144 histories in the release tiers). | `0a76c6544` |
| *Merge in full* signs its receipt before it cancels declines on `MAIN`. The receipt records no wish for a part that is still declined there. C1, C1r, C1ru, C2, C4. | §8.1, cause 5: C1ru showed unapproved text in 36 histories and an unseen place in 236, now 0 and 84. In the default tiers one count moved: C1, P6(b) *kept, and it does not act*, 1,936 to 1,952. | `0a76c6544` |
| Interference detector, *text hunk*: the op need only be new on `MAIN` to `z`, not concurrent with `z` ([both side by side](results/detector-clause.md)). | `P` declines `1` on the proposal; `Q`, who knows that, restores `1` on `MAIN`; `P`'s receipt then brings the decline to `MAIN`. `Q`'s text broke without a report (967 histories of C1ru in the release tiers, two causes). The change reports them. Measured alone, without the row above, it leaves 1,313 fewer histories unreported over four causes, with 112 more false reports among 5 million. | `0a76c6544` |
| P8(b): a cause of its own, *which `MAIN` had shown before*, for text that no approver signed for and that is shown at `past(z)` or `past⁺(z)` for some `z` in the past of `o`. It still counts as a failure. The comparison of the uncover rule with P8(b) leaves it out: it asks for the op that shows the text *first*. | The next row: whoever undoes their own `Delete` of such text shows it again. In C1r's release tiers 720 of 29,672 histories move to the new cause. | `19639152d` |
| Condition 3 of the uncover rule: *no op in the past of `o` had shown `c`*, whatever its rights. It was: *no op that needed `ADOPT`*. C1ru only. | The review of the study. Two cancellations side by side show `1`, and no op with `ADOPT` did. A person who deletes `1` was then refused the undo of their own `Delete` (`tests/closing_rules.rs`). No count of a tier changed: none gets there in so few commands. | `19639152d` |
| A `Decline` names parts of primary ops, each once, in order and inside its op. It could name a control op too, and then cancelled it. C1, C1r, C1ru. | The review of the study. A v1 `Revert` on the proposal does the same (below). No tier had such a command, so no recorded count changed. | `19639152d` |
| *Merge in full* leaves the refusal of a control op on the proposal as it is. It cancelled it. C1, C1r, C1ru. | The same change: a `Revert` there can be a refusal, and as well a second author's redo. | `19639152d` |
| A frontier is not empty. | The second review of the study: the text left it open. No command signs such a receipt, so no count changed. | `e40fd68eb` |
| The ghost choice of a receipt says *refuse* for a part that an earlier edit by hand refused: a character typed again (r2, C2, C4), or text deleted (C1). | "Decline, then adopt" recorded *keep* for a part that the reviewer had just refused, because no signed fact ties the edit to the part. P5 and P6(b) therefore passed in C1, C2 and C4 where the reviewer's wish was lost. | `d13819eb0` |

**Definitions that the text left open,** settled in `cd0fe871b` and `cbf8905f5` with the controls and the scenarios, before the default tiers first ran:

- **P5:** an approver who is not *joint* kept the piece by a ghost choice at least once.
- **P8(b):** `shown(z)` is taken after the last op of a command, and the command of `o` itself has shown nothing.
- **`X_m` for a copy** (C3), linked control ops included: some approving op saw both `m` and the copy, and left the copy standing.
- **"Undo the agent"** also covers the agent's declined and already undone ops on `MAIN`.
- **A ghost choice** covers no part that its author has withdrawn, nor one that an undo on `MAIN` hides: the signer does not see it. This note used to name the first case only; the model had both from the start. The 16,320 histories of §8.1, cause 1, rest on it: `P`'s receipt under the undo records no wish about `1`.
- **`is undone` in C3:** a piece without a copy counts as undone if it is withdrawn on the proposal, or undoes what was not copied.
- **P1(a) in C3:** a copy of the creating move serves for the move.
- **Declines in C1.** A `Decline` names whole ops. For a finer wish the reviewer deletes the refused text of an insert, and declines a delete whole and then deletes the wanted rest again. A second column, `C1r`, declines ranges.
- **Restore** by name also finds such edits by hand, since the reviewer sees the text. Merge in full does not, since it is a command over signed facts.
- **C4 beside its fallback:** an intent that is refused whole is undone. Every other refused piece is declined by C2's edits.

**Bounds.** Two tree seeds were added. C3 runs the same tiers at the same `n`, but its copies take ID ranks, so it has 5 times as many histories in the first tier and about 35 times as many in the other two. Its run takes minutes and is `#[ignore]`d.

**The added tier** ran first with the rules of `19639152d`: 7,927,117 histories, and 7,926,603 now ([`results/own-C1ru.md`](results/own-C1ru.md)). The six causes are the same. Two counts of P7(b) went from 5,716 and 52,291 to 5,720 and 52,347; the other four are equal. That first run has no file.

**More bounds.** The release tiers of §7 gained undos and redos of single intents, a second redo, and a fourth tier. The text says there which designs they run on.

**One cause split in three.** P8(b) now says who had asked for the content. Plain: nobody. *Restored by an approver under an undo:* an op with `ADOPT` brought it back while an undo still hid it. *Shown only between two ops of an approver's command:* an op with `ADOPT` showed it, and the rest of its command hid it again.

**A new variant, `C1ru`.** C1r with the *uncover rule*. A control op `o` on `MAIN` *uncovers* a character `c` that a proposal wrote iff

1. `MAIN` shows `c` at `past⁺(o)` and not at `past(o)`;
2. a proposal's `Delete` of `c` is undone at `past⁺(o)`, and that target of it is not declined;
3. `MAIN` shows `c` neither at `past(z)` nor at `past⁺(z)` for any `z ∈ past(o)`.

An op that uncovers a character needs `ADOPT`. Its author is an approver of what it brings back. With 1, condition 3 says that `o` is the first op to show `c`.

- **Against P8(b).** Over the control ops on `MAIN` that need no `ADOPT`, the rule names every one that is the first to show proposal text that no approver signed for, and no other. This holds in every tier it ran in (`tests/closing_rules.rs`, `results/release-C1r.md`).
- **`past(z)` counts,** because two ops that do not know each other can show `c` together, and the next op may be a `Delete` of it. Then neither `past⁺` shows `c`.
- **A `Delete` on `MAIN` that names `c` proves nothing.** The review's repair was to exempt what such a `Delete` names, since it could only name what `MAIN` showed. It can name more: its author picks its parents, and can leave out the agent's `Delete`. Then undoing both deletes in a row would show text that `MAIN` never showed (`a_delete_of_hidden_text_does_not_count_as_shown`).
- **`Undo` alone is not enough.** After the insert and the delete are both undone, the redo of the insert shows the deleted text too.
- **Condition 3 asks what was shown,** not what was adopted: an adopted character can be declined, and nobody saw it then.
- **Without condition 2** the rule also stops a redo that shows what an approver restored under the undo, and nothing else. (Run on one seed, *two inserts*, in the two tiers of `tests/closing_rules.rs`.)
- **It is no security boundary.** `D` holds an undo right and no `ADOPT`. It signs `w = Undo(insert)`, `u = Undo(delete)` after it, and `v = Revert(w)` that leaves `u` out. Each is admitted, and together they show the deleted text (`an_undo_right_alone_can_fork_past_the_rule`). The same comes about unintended, if `v` is signed by a peer that has only `w` (§8.1, cause 3). *Derived:* so does every rule that reads only the past of one op, and that lets an undo right undo the agent and take that back. What a rule cannot refuse, an engine can report: `closing::unapproved` reads signed facts and names such text in a version. In the release tiers it names some in 26,055 histories of C1r and in 828 of C1ru ([`results/unapproved-text.md`](results/unapproved-text.md)). The 828 are also what C1r has left if its engines refuse such an undo by the same predicate: no op of the search is written without an engine.
- **What clears that report.** At `19639152d` and up to `e40fd68eb`, any op that needed `ADOPT` and had `c` on `MAIN` cleared it. The second review of the study: a receipt for something else does so too. Now `z` must be *about* `c`: `MAIN` does not show `c` at `past(z)`, or `z` releases `c` (§5.1). To ask only that `z` *adopts* `c` is not enough, since every later receipt for the same proposal does. And the signer must have *held* `ADOPT`, whether or not `z` needed it. In C1r an undo needs none; `P`, who holds `ADOPT` and undoes the agent's delete, would otherwise be reported for good. The counts went from 48,020 to 26,055 in C1r, and stayed 828 in C1ru.
- **For places** no rule as simple was found. The counterpart for a later move of the same node misses a move that was skipped as a cycle, and takes effect when another node's move is undone. A rule that names those too also stops "undo the agent" for someone with an undo right alone.

**A refusal of a control op** (`tests/control_refusals.rs`). The two forms, `Decline` and v1 `Revert`, ran in lockstep on C1r and C1ru: all eight seeds at `n = 3` and one at `n = 4`, with two such refusals, two declines, two adoptions, a restore, an undo and a withdrawal. In 242,995 histories, 24,136 of them with such a refusal ([`results/control-refusals.md`](results/control-refusals.md)), readings, undo state, rights, status, approvers, disputes and failures agree at every version. This takes one rule in the review layer: a `Revert` on the proposal of a control op that *someone else* wrote is a refusal. Left out are 1,901 histories in which a *merge in full* comes after the refusal. The forms differ in two ways.

- **What the kind tells.** A `Decline` of the agent's `Undo` could only be a refusal. A `Revert` of it can also be the redo of a second author. So the agent writes `1` and withdraws it, a reviewer refuses that, and someone merges in full: with `Decline` the refusal was cancelled and `MAIN` showed `ab`; with `Revert` it stays, and `MAIN` shows `ab1`. Whoever wants `ab` cancels the `Revert` by name. The other choice is that *merge in full* cancels every `Revert` by someone else. Then nothing changes with one author per proposal, but with two it can take back the redo of one of them.
- **The right.** `edge` follows a `Revert`, and did not follow a `Decline`. With `Decline`, someone could take along the refusal of their own `Undo` of `MAIN` with `UNDO_OWN`. With `Revert` that needs `UNDO_ANY`, as in v1.

**Tried and not taken**

- A detector with fewer false reports, [`results/false-alarms.md`](results/false-alarms.md).
- The uncover rule read on the proposal's own ops, without declines and without what `MAIN` deletes (`closing::frees`). It stops one of two cancellations side by side. It also refuses to undo an adoption in which the agent replaced a part while a reviewer declined it, where nothing would show. The fork above passes it too.

### 8.1 What the release tiers found in C1ru

None of this is closed by a rule. `tests/release_causes.rs` holds causes 1 to 5 by hand, `results/release-C1ru.md` the shortest history of each.

1. **An undo hides what is decided under it.** While the agent is undone, a receipt can bring a decline, or a `Revert` a restore. `MAIN` shows neither to its signer. Both take effect at the redo. P6(b) *kept, and it does not act*, and *both kept and refused, and it does not act*; P8(b) *restored by an approver under an undo*. In the second, the dispute is reported once the redo shows the part.
2. **An approval that knows a dispute settles it,** also one about another part: from then on the newest approving op shows the part. P6(b) *both kept and refused, and it acts*.
3. **Two ops side by side** that show the agent's deleted `1` only together (828 histories). One actor undoes the delete, another cancels the decline of `1` (396; in 48 of them P7(b) fails too: *other text directly beside the new text of an insertion*). Or one actor undoes the agent, the insert first, and a peer that has only that half redoes it (432). Neither op shows `1` at its past, so neither the uncover rule nor P8(b) sees it.
4. **Half of "undo the agent".** It is one `Undo` per intent. A peer that has only the first can redo it. P4(b).
5. **A restore before its receipt** shows text that the whole command does not show, and the uncover rule then takes it as seen. With the receipt first it never shows, and *merge in full* now writes that order.
6. **Places** that an undo of one move sets free: P8(b), and P3 where that move then wins over a person's. In the added tier a person's undo of their *own* move does it too: the move had closed a cycle with the agent's.
7. **An insertion that touches a replaced run** is one change with it for the detector, which then asks only for the run. S2 §2.2 would judge it as a splice of its own. P7(b) *the new text of a replacement is not whole*.
8. **Half of *merge in full*** (added tier). `P` declines on the proposal again what `Q` had restored there. `Q` merges: the receipt brings `P`'s op, and a `Revert` on `MAIN` cancels it. A peer that has only the receipt sees the part hidden, and nothing reports it. P6(b) *kept, and it does not act*.
