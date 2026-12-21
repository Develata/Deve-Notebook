# Partial adoption: design of the executable model

- **Status:** phase A design note, 2026-12-22. No model code exists yet.
- **For:** steps 1 and 2 of the method in [`docs/work/adoption.md`](../../docs/work/adoption.md).
- **Scope:** the model compares candidate designs. It does not choose one, and it is not a spec. §8 lists what needs an answer first.

## 1. What the model holds

**Ops.** An op is `(id, author, intent, branch, dag, parents, auth_deps, kind)`, with `dag` one of `Text(doc)`, `Tree` and `Repo`. The v1 kinds are `Insert`, `Delete`, `Move`, `Undo` and `Revert`. A candidate may add kinds (§5). The model has its own op type, a superset of v1, because `TextOp` and `TreeOp` are closed.

**Versions.** `past(o)` is `o`'s causal past over both dependency sets, `replay_past(o)` the one over `parents` alone. A *version* `V` is a finite set of ops closed under both.

**Three layers.** Candidates may differ only where marked.

| Layer | Contents | Differs by candidate |
|---|---|---|
| Semantics | Pure functions of `V`: visibility `vis_V(p, b)`, `view(V, b)`, undo state, FugueMax order, text, tree by sorted replay | `vis`, extra kinds |
| Admission | A judge per replica that takes ops one at a time and reads only `past(o)`: branch rule, undo validity, capabilities, version-monotonic dependencies (D31) | rules for the extra kinds |
| Commands | Functions from a replica's local version `K` to ops: propose, decline, adopt, restore, undo the agent, undo the adoption, edit `MAIN` | yes |

**Reuse visibility** (candidates 1, 2 and 4): `vis_V(p, MAIN)` holds iff `branch(p) = MAIN`, or some receipt `R ∈ V` has `src(R) = branch(p)` and `p ∈ closure(F(R))`. For a proposal `b`, `vis_V(p, b)` holds iff `branch(p) = b` or `vis_V(p, MAIN)`.

**Two replicas.** A state is `(S₁, S₂)`: two versions, one per replica. A step runs one command at a replica or delivers one op whose dependencies are present. Replica 1 hosts the agent `A` and a second reviewer `Q`. Replica 2 hosts the person and reviewer `P`.

**Ghost labels.** Properties read them; semantics never do. Each inserted character has a content label. A copy or a retyped character made by a candidate's own command inherits the label of its source. Each op has a role: base, agent, review or person.

## 2. Agreement with v1

On histories without extra kinds, after every event:

- text: `visible()`, `undone()` and `control()` equal those of `ReferenceText` and `UndoTextModel`;
- tree: `nodes()`, `undone()` and `control()` equal those of `MoveTree`.

Inputs are the `testkit` generators with undo, plus every history of up to 3 events. The FugueMax order is written from `1a-semantics.md` §2, not borrowed from `ReferenceText`, so the two can disagree.

**An oracle for declines** (*conjectured; tested in phase B*). Give every primary op an intent of its own. A decline of the set `T` then has the same effect as one v1 `Undo` per op of `T`, and an `Undo` of an intent the same effect as one per covered op. So the unmodified kernels can check histories with declines.

## 3. Properties

`H` ranges over histories in bounds, `V` over versions in `H`. `MAIN(V)` is the visible sequence of `(character, value)` plus the tree's placements. An *approving op* `z` is a receipt, a restore or a copy. `shown(z) = MAIN(past(z) ∪ {z})`.

| | Statement | Negative control |
|---|---|---|
| **P1** Convergence | For all `V`, `b`: (a) `view(V, b)` is closed under own-DAG parents; (b) every causal delivery order of `V` gives the same verdicts, and the incrementally kept `MAIN` equals the definition; (c) two characters visible in both `V` and `V′` have the same order in both. | (a) a receipt that adopts only `F`; (b) a judge that reads the replica's whole set, so that "closed" depends on arrival; (c) order by timestamp |
| **P2** At most once | For all `V` and labels `ℓ`, at most one character labelled `ℓ` is visible on `MAIN(V)`. *Hypothesis:* the agent writes a unit again only if the design offers no other way to bring it (Q1). | r1; a closing receipt with a rewrite |
| **P3** Person's edits survive | For all `V` and every person's op `m` on `MAIN` that is not undone: (insert) a character of `m` is hidden only by a `MAIN` op, or by a proposal op approved by some `z` with `m ∈ past(z)`; (delete) no label `m` deleted is visible; (move) if a proposal move places `m`'s node instead, the op that approved it has `m` in its past. | r2 item 9; a restore that retypes text |
| **P4** Undo restores the base | Let `U` be the ops of "undo the agent" issued at `K`. In `K ∪ U` no agent label is visible, and a base or person's label is visible iff no effective person's edit on `MAIN` hides it. In every `V ⊇ K ∪ U`, an agent label visible on `MAIN(K)` shows again only through an op with `U` in its past. | r1 (`ab23`), r2 (`PP` for `PPQQ`) |
| **P5** Author and approver | For all `V` and every proposal effect on `MAIN(V)` (a character shown, a base character hidden, a node placed): the author is the source op's, and the approvers are the signers of the `z ∈ V` that hold `ADOPT` and have the effect in `shown(z)` but not in `MAIN(past(z))`. That set is non-empty. | "the approver is the receipt's author", on a restored part |
| **P6** Nothing lost silently | For all `V`, each proposal op in `V` is exactly one of adopted, declined (by whom) or pending, as a function of `V`. If it is pending, `adopt` at `V` gives valid ops that adopt it and keep every earlier decline. A character in `shown(R)` that a decline concurrent with `R` hides is reported as *disputed*. | a closing receipt |
| **P7** No unseen content | For every `z` signed at `K`: `MAIN(K ∪ {z}) = shown(z)`, so the signed bytes determine what the reviewer saw. A `MAIN` op concurrent with `z` that breaks an approved run or its neighbours is then detectable from `V`. | a receipt without the reviewed `MAIN` heads (`dogr`) |
| **P8** Rights | (a) Each command passes with its stated capabilities and fails with every strict subset. (b) An op that first shows a proposal effect on `MAIN` needs `ADOPT`. | `Revert` of a decline with an undo right only |

P7's detector, and P6's *disputed*, hold by definition once their inputs are in `V`. The model checks the inputs, not the definitions.

## 4. Controls r1 and r2

Both are encoded from their §B.6 text (`bd9c99359`, `ffba41f8a`) and must fail as recorded:

- **r1:** `ab23` after undoing the agent (P4); both `x2` and its rewrite `y1` visible (P2); `ab1123` or `ab2311` by ID order.
- **r2:** items 3, 4 (`EmptyUndo`), 5, 8 (both choices hidden), 9 and the paragraph start (`ab3112`).

## 5. Candidates

| | Decline | Receipt | Restore | New in the format |
|---|---|---|---|---|
| **C1** audit | `Decline{ops}` on the proposal | `{src, F, reviewed MAIN heads}`; later ones extend; none closes | `Revert`, with `ADOPT` | receipt, `ADOPT`, decline |
| **C2** ordinary edits | The reviewer's own `Delete`, `Insert`, `Move` | as C1 | `Undo` of the reviewer's intent | receipt, `ADOPT` |
| **C3a** linked copies | None: what is not copied is declined | Writes `MAIN` ops, each linked to its source. An `Undo` of the source's intent covers the copy. | Copy it later | linked ops, `ADOPT`, a changed undo rule |
| **C3b** one identity | as C3a | as C3a; copies of one source character count as one character | as C3a | as C3a, plus a changed visibility rule |
| **C4** one intent per part | v1 `Undo` of that part's intent, on the proposal | as C1 | v1 `Revert`, with `ADOPT` | receipt, `ADOPT` |

- **C4 is added** because it is simpler: the host gives each part of an agent's edit its own intent, and v1's control ops do the rest. The price is that one agent action spans several intents, so undoing it takes several `Undo`s.
- **Splitting.** C1 and C4 need the host to split an edit into parts. The model runs every agent edit both split and as one op, since a foreign signer may never split. C1 also runs with declines that name character ranges.
- **C3 keeps node identity:** a copied creating move places the source's `NodeId`. Otherwise adopting a new document would change its `DocId`.

## 6. Scenarios (default tests)

Each runs on every candidate, over every pair of sync prefixes, with minimal `auth_deps` (S2 §2.6):

1. spike 4 end to end, with the person's edit at the end and at the start of the kept paragraph, in both ID orders;
2. both paragraphs in one `Insert`, one `Delete` and one replacement, split and unsplit;
3. r2 items 3, 4, 5, 8, 9 and 10 (size, by counting);
4. a late op, a late withdrawal and a concurrent rewrite; a declined part proposed again;
5. text typed inside a declined part; a document kept in a declined directory;
6. two reviewers with opposite choices; two declines of one part, restored separately;
7. a concurrent `MAIN` edit inside a replacement (`dog`, `cart`, `dogr`);
8. undoing the agent, then restoring and redoing; undoing an adoption as one action;
9. an agent's control op that acts on `MAIN` text; a new document with text, across the tree and text DAGs.

## 7. Exhaustive search

**Bounds.** Base text `ab`. Six seeds, each a proposal: two chained inserts; one insert, one delete and one replacement for two parts; a split replacement; a delete with a dependent insert. Then `n` free commands at either replica, each from any version its replica can hold. Edits touch one character, at every valid position. IDs take every order relative to the concurrent inserts or moves. The tree search is the same over directories `P`, `Q`, `R` and a node `n`.

**Estimate** of command histories per seed and candidate. The count comes from a small script that assumes two parts and every command enabled, so it is close to an upper bound:

| Tier | Commands allowed | `n` | Histories |
|---|---|---|---|
| Default | everything: a late agent edit, a withdrawal, a person's edit, an undo, 2 declines, 2 adoptions, 1 restore | 2 | 1.8 × 10³ |
| Default | no late agent edit | 3 | 1.3 × 10⁴ |
| Release | everything | 4 | 1.1 × 10⁶ |
| Release | no late agent edit | 5 | 2.9 × 10⁶ |
| Release | spike 4's commands: 1 decline, no withdrawal | 6 | 1.6 × 10⁶ |
| Release | everything but edits, with 2 restores | 6 | 2.7 × 10⁶ |

- **Order.** Histories are enumerated by length, so the first failure is a smallest one. Each history checks only the versions that contain its newest op.
- **Dependencies.** In these tiers an op names everything its replica holds, so a replica knows a prefix of the other's chain. One more run at `n = 3` uses minimal `auth_deps` and every closed subset.
- **Cap.** Each run panics above 4 times its estimate. Release runs use at most 4 threads. Running time is not measured yet; if a tier takes over 30 minutes, I lower `n` and say so.

**Not covered:** three or more writing replicas, more than one document in the search, longer edits, the undo horizon (Q4), byte encoding, performance, and sync itself. A pass is a proof within the bounds only.

## 8. Questions before phase B

Each has the default I will use without another answer.

1. **Re-proposal.** An agent proposes declined text again, then the decline is reverted: the text appears twice. *Default:* report it per candidate, but count it as a P2 failure only when the design forced the rewrite.
2. **Paragraph start.** A person's edit at the start of the kept paragraph lands before the restored one (`ab3112`). No text is lost. *Default:* an observation in its own column, not a failure.
3. **Opposite choices.** `P` keeps X and declines Y; `Q` does the reverse. *Default:* require only that the dispute is reported, and show each candidate's outcome. Which side wins is the owner's choice.
4. **Undo horizon.** The v1 kernels take no horizon, so nothing could check a modelled one. *Default:* derive, per command, which ops must still be unfrozen, and mark it as derived.
5. **A part.** *Default:* a part is a paragraph, and a replacement splits only when both sides have the same number of paragraphs. Otherwise the whole hunk is one part.
6. **C4 and `intent`.** The undo spec names "an agent transaction" as an example of one intent. C4 would change that reading, not the bytes. *Default:* model it, and leave the reading to the owner.
