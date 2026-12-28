# Compaction r3 design tables (B4, for review before the r3 prose)

> Superseded design for the first release. See [ADR 0028](../adr/0028-deleting-old-history.md) and [local deletion](5b-cut.md) (D167).

Status: **reviewed, verdict no** ([record](../research/2026-11-22-compaction-tables-codex-review.md)): 10 blockers. The walk has an error at step 12: `M1 ∈ auth_deps(u)`, so the heads of `F₂` are `{u}`, and steps 13–15 must be re-signed. Not revised pending the owner's decision on the scope of B4. This file fixes the two classes of finding that recurred across both reviews of [1b-compaction.md](1b-compaction.md) ([r1](../research/2026-11-22-compaction-spec-r1-codex-review.md), [r2](../research/2026-11-22-compaction-spec-r2-codex-review.md)):

- ops that serve the epoch protocol itself, judged by the rule they establish;
- post-seal ops that reach pre-seal state by an unlisted path.

Once Tables A and B and the walk in §3 survive review, the r3 prose of the spec is rewritten from them. Every term not defined here is defined in [1b-compaction.md](1b-compaction.md) r2 §1. D30 applies throughout: the horizon freezes state, and old versions are named only by referencing their original anchor.

## 0. One eligibility function

For a version `F` and an op `o ∉ closure(F)`, `E(F, o)` holds iff all of these hold:

1. `ledger_past(o) ⊇ closure(F)`;
2. if `o` is in a DAG `X` (a document or the tree), `replay_past(o) ⊇ closure(F) ∩ X`;
3. every dependency `d` of `o` is in `closure(F)` or satisfies `E(F, d)`;
4. if `o` is an anchor, its frontier `≽ F`, or it aliases an anchor in its `ledger_past` (§2, row B9).

Further conventions:

- `E` is a function of `F` and of `o` with its past only.
- The **branch filter** (proposal ops off the main view until adopted, ADR 0018) is applied separately and never makes an op late.
- `E(∅, o)` holds for every op whose dependencies are present. So epoch 0 has no late ops.
- **Late** with respect to `F` means valid, `∉ closure(F)` and `¬E(F, o)`.
- Condition 2 is not implied by condition 1. The architecture §4 two-dependency fixture (`Xa`) has a text op whose `auth_deps` reach a text op absent from its `text_parents`.

## 1. Table A: op kind × the cut

**Call sites and the cut each one uses.**

| Site | Who | Cut |
|---|---|---|
| A1 | a member before signing a barrier for candidate `F` in epoch `k` | the floor `F_{k−1}` (latest fork-free sealed version), for "must my op be in `closure(F)`?" |
| A2 | a member after signing `B(F)`, before `M_k` | `F`: its own new ops satisfy `E(F, ·)`, and it parks every received `o ∉ closure(F)` with `¬E(F, o)` |
| A3 | any replica holding a fork-free `M_k` | `F_k`: main line is `closure(F_k)` plus the ops with `E(F_k, ·)`; the rest are late |
| A4 | the sealer validating `M_k` | every op in `closure(F_k) \ closure(F_{k−1})` satisfies `E(F_{k−1}, ·)`; every listed epoch op satisfies `E(F_k, ·)` |
| A5 | a replica holding fork evidence for epoch `k` | the common prefix `F_{k−1}`, until the owner resolves the fork |

**Transitions:**

- **A2 → A3.** On receiving `M_k` sealing the `F` it signed, a member classifies its parked ops as late.
- **A2 → A2′.** On signing `B(F′)` for a new candidate, it re-evaluates them against `F′`.

**Rows.** "Pre" says whether the op must be in `closure(F)` before its signer, or a member holding it, may sign `B(F)`. "Validity floor" is what its own past must contain. "Carried" says whether it must enter `closure(F_{k+1})`.

| # | Op kind | Pre (A1) | Validity floor | Classified at A3 | Carried |
|---|---|---|---|---|---|
| A-1 | Text, tree and control ops; grants, revocations; adoption receipts; anchors not named by this round | yes, if `E(F_{k−1}, ·)`. Its own late or unverified ops are exempt and handed to an archive holder | its kind's rules | main iff in `closure(F_k)` or `E(F_k, ·)` | only if main |
| A-2 | The round's seal anchor `A_k` (frontier = candidate) | **exempt**: it names `F`, so it cannot be inside it | dependencies `≽ F`; frontier `= F` | main: it satisfies `E(F_k, ·)` by its validity floor | **yes**, since `M_k` depends on it |
| A-3 | Barrier `B(k, F)` for the current candidate | **exempt** | dependencies are exactly the heads of `F` | main | **yes** |
| A-4 | Barrier `B(k, F_old)` for an abandoned candidate | **exempt** | the same, for `F_old` | inside `closure(F′)` if a later op of its signer depends on it (it must then be delivered before `B(F′)`); otherwise late, harmless | if main |
| A-5 | `ArchiveReceipt` covering `F` | **exempt** | `ledger_past ⊇ closure(F)`; every dependency in `closure(F)` or `E(F, ·)` | main | **yes** |
| A-6 | `EpochManifest M_k` | n/a | every listed op and `M_{k−1}` in its dependencies | main | **yes**: `F_{k+1} ≽ {M_k}` |
| A-7 | A second manifest with the same predecessor | n/a | valid in itself | fork evidence, A5 for every replica | n/a |
| A-8 | A late op, its signer suspended or a violator | **exempt**, handed over | its kind's rules | late; stays late in every later epoch (A4) | never |
| A-9 | An unverified op (missing dependency) | **exempt**, handed over | not yet decidable | `parked` until the dependency arrives, then validated, then classified | if it becomes main |

**Why this closes r2's B2 and B3.**

- Every op the round itself creates (A-2, A-3, A-5, A-6) is exempt from "Pre". Its validity floor puts its whole past at or above `F`, so A3 admits it, and A4 for round `k+1` can include it.
- No round-`k` epoch op can be late with respect to `F_k`. A receipt or anchor with a dependency outside `closure(F) ∪ E(F, ·)` is invalid, not late.
- A writer that rejoins holding its own late ops is not blocked: A-8 is exempt.

**Remote devices (ADR 0024).**

- An outbox entry blocks a barrier only until reconciliation tells it whether its ops are in `closure(F)`. Entries whose ops are inside are committed, so their lost acknowledgements are resolved.
- The device signs only with an empty outbox after reconciliation and no open composition.

**Sealer issuance.**

- Only the owner root key signs `M_k`.
- On a server-first deployment, the server runs the round: candidate, barriers, receipts, publication. It obtains the root signature from an owner device and publishes the signed bytes.
- Each owner device that holds the root key keeps a durable issuance record `(RepoId, predecessor) → manifest`. A retry re-sends the same bytes.
- Two owner devices sealing the same predecessor concurrently produce fork evidence (A-7). Reclaim then pauses, but no data is lost. Clients therefore seal through one issuance point: the server lock on a server-first deployment, or a single designated owner device on LAN.

## 2. Table B: backward references from main-line ops after `K_k`

For every reference a main-line op made after compaction `k` can make into `closure(F_k)`, this table says what the hot layer keeps or which rule forbids the reference. "Frozen" uses `H(c)` from [1b-undo.md](1b-undo.md) §1. After `K_k`, every main-line control op has `M_{k−1}` in its `ledger_past`, so everything in `closure(U_{k−1})` is frozen for it.

| # | Reference | Kept, or forbidden by |
|---|---|---|
| B1 | Insert origins: `leftOrigin` visible at the parents, `rightOrigin` the next node counting invisible ones | The full FugueMax tree over `closure(F_k)`, every `CharId` and structure (level 1), plus visibility state at `low_D` |
| B2 | Delete targets: characters visible at the parents | The same |
| B3 | `Undo` coverage of ops in `closure(F_k) \ closure(U_{k−1})` | For each such primary op: its DAG, intent key and effect (the character ranges of an insert, the target ranges of a delete, a move's record) |
| B4 | `Undo` coverage of ops in `closure(U_{k−1})` | Forbidden: frozen (covering rule), so `EmptyUndo` if nothing else is covered |
| B5 | `Revert` targets in `closure(F_k)` whose reach includes unfrozen ops | The control op record: target, incoming `Revert`s, effective state |
| B6 | `Revert` targets whose whole reach is frozen | Forbidden: `InvalidRevert`. The hot layer keeps one bit per control op, "reach entirely frozen", to decide this |
| B7 | Tree move `Existing(id)` as child or parent | A creation index: every node ID created by a `New` move in `closure(F_k)`, placed or not |
| B8 | Tree Lamport height from tree parents | The height of each head of `low_tree(F_k)`. Antichain parents cannot name a non-head inside `closure(F_k)` together with a head |
| B9 | Anchor frontier below `F_k` | Allowed only as an alias of an anchor in the op's `ledger_past` (D30). Otherwise the anchor fails condition 4 of `E` and is late. Kept: every anchor record and each anchor's view |
| B10 | Anchor view content | R2: the characters visible at each main-line anchor's frontier, with tree and names. A view `≽ F_k` needs only characters visible at `F_k`, restorable by R3, or in the tail |
| B11 | Undo of a delete or insert above the horizon (content comes back) | R3: delete targets and characters of inserts in `closure(F_k) \ closure(U_{k−1})` |
| B12 | Undo or revert of a move above the horizon | The move log from the smallest timestamp of any move in `closure(F_k) \ closure(U_{k−1})`, including skipped moves, with their intent keys |
| B13 | `auth_deps` to grants, revocations and epoch ops | The authorization chain and all epoch ops, not compacted in 1b |
| B14 | A re-sent op of `closure(F_k)` | The `OpId` set of `closure(F_k)`, returning `duplicate` |
| B15 | A new op whose own-DAG parents lie inside `closure(F_k)` below the heads (an old base) | Classification only needs parent membership (B14) and `E`: the op is late. Its validity is decided against the archive: it stays `pending` in a compacted replica until the archive verdict arrives, then becomes late or `rejected` |
| B16 | Frozen observable state (`undone()`, `control()`) for ops in `closure(U_{k−1})` | Kept as observed: the undone bit, the effective covering undo IDs and each control op's effective bit. Recomputation data is dropped |

**Retention does not depend on the tail.** R1–R3 are determined by `closure(F_k)` and `U_{k−1}` alone:

- a later main-line op needs reclaimed content only through B1–B12;
- each of those rows is kept or forbidden;
- tail anchors are `≽ F_k` (B9).

So an op appended between G5 and the root switch can never change what had to be kept. The switch transaction only re-checks the root generation and fork evidence (r2's B7). R4, the later-phase references, is the exception and gets a re-check hook.

**Order of checks for an incoming op** (r2's B5):

1. envelope and signature;
2. duplicate (B14);
3. missing dependency (`parked`);
4. validity from the op's own past, where the hot layer can decide it, and otherwise `pending` (B15);
5. classification by `E`;
6. the branch filter.

Reloadable `Obs` equality between full and compacted replicas is required once no op is `pending`. A full replica never reports `pending`.

## 3. Walk: two consecutive seals, from `k = 1`

**Setup:**

- **Actors:** the owner `O` holds the root key and is not a writer. `S` is the server: a writer and archive holder. `W` is a writer.
- **Repository:** one document `D` and the tree.
- **Policy:** the default `U_k = F_{k−1}`, with `U_0 = U_1 = ∅`.
- **Notation:** heads are written `{…}`.

**Epoch 0 to 1.**

1. `O` signs grants `gS`, `gW` and `gZ`, then `rZ`, which revokes `gZ` with reason `lease-expired` (authorization chain). Writer `Z` is therefore not a write member at `F₁`.
2. `t1`: `W` inserts `ab` in `D` (no parents; `auth_deps` `{gW}`, intent `w1`).
3. `t2`: `W` deletes `b` (parents `{t1}`, intent `w2`). The text is `a`.
4. The candidate is `F₁ = {t2, gS, rZ}`. `W` signs `A1 = Anchor(F₁)` with dependencies `{t2, gS, rZ}`.
5. Barriers:
   - **A1 site, `W`:** its signed ops `t1` and `t2` are in `closure(F₁)`, and `A1` is exempt (A-2). It signs `BW1`, with dependencies exactly `{t2, gS, rZ}`.
   - **A1 site, `S`:** it holds no ops outside `closure(F₁)`. It signs `BS1`.
6. `S` signs `R1 = ArchiveReceipt(F₁)` with dependencies `{BS1}`, so `ledger_past ⊇ closure(F₁)`, and an empty side inventory.
7. `O` signs `M1 = EpochManifest(1, ∅, A1, F₁, {BW1, BS1}, {R1}, U₁ = ∅)` with dependencies `{A1, BW1, BS1, R1}`.
   - **A4 check:** `closure(F₁) \ closure(F₀)` is every op so far, and `E(∅, ·)` holds for all of them.
   - The listed ops `A1`, `BW1`, `BS1` and `R1` each have `ledger_past ⊇ closure(F₁)`, so `E(F₁, ·)` holds for each.
8. **`K₁`** at `S` and `W`:
   - nothing is frozen: compaction 1 frees retention only below `U₀ = ∅`;
   - R1 keeps `a`; R2 (the view of `A1`) keeps `a`; R3 keeps `b`, the target of `t2`, which is still coverable;
   - only the raw envelopes of `t1` and `t2` are reclaimed;
   - the creation index and the tree are empty.

**Epoch 1 to 2.**

9. `t3`: `W` inserts `c` at position 1 (parents `{t2}`, `auth_deps` `{BW1}`, intent `w3`).
   - `E(F₁, t3)` holds: `ledger_past ⊇ closure(F₁)` through `BW1`, and `replay_past ⊇ {t1, t2}`.
   - The left origin is `a` and the right origin is the tombstone `b`, and `a` already has a right child, so `c` becomes the left child of `b`. The text is `ac`.
10. `u`: `W` writes `Undo(W, w2)` (parents `{t3}`, `auth_deps` `{M1}`).
    - `H(u) = closure(U₁) = ∅`, so `t2` is covered. The text is `acb`.
11. `x`: the suspended writer `Z` delivers an insert with parents `{t1}` and `auth_deps` `{gZ}`, signed offline before `rZ`. It is valid: `rZ` is not in its past.
    - `x ∉ closure(F₁)`, and `replay_past(x) ⊉ {t2}`, so `¬E(F₁, x)`: it is late (A3).
    - `S` hands it to the archive. It is never on the main line.
12. The candidate is `F₂ = {u, M1}` (`M1` is not an ancestor of `u`'s parents, so it is a head).
    - **A4 check:** the new ops are `t3`, `u`, `A1`, `BW1`, `BS1`, `R1` and `M1`. Each satisfies `E(F₁, ·)`: `t3` and `u` by their parents, the epoch ops by their validity floors. `x` is not included.
    - `W` signs `A2 = Anchor(F₂)`.
13. Barriers `BW2` and `BS2`, with dependencies exactly `{u, M1}`. `W`'s signed ops are `t1`, `t2`, `t3`, `u`, `A1` and `BW1`. All are in `closure(F₂)`, and `A2` is exempt.
14. `R2 = ArchiveReceipt(F₂)` from `S`, with side inventory `{x: late}`.
15. `M2 = EpochManifest(2, M1, A2, F₂, {BW2, BS2}, {R2}, U₂ = F₁)`.
    - Its validity requires `U₁ ≼ U₂ ≼ F₂`: `∅ ≼ F₁ ≼ F₂`.
16. **`K₂`:**
    - compaction 2 frees retention only below `U₁ = ∅`, so still nothing is frozen;
    - R1 keeps `acb`; R2 keeps `a` (the view of `A1`) and `acb` (the view of `A2`); R3 keeps `b`;
    - the raw envelopes of `t3` and `u` are reclaimed, while every epoch op is kept.

**Epoch 2 onward: the horizon acts.**

17. `u2`: after `M2`, `W` tries `Undo(W, w2)` again (`auth_deps` `{M2}`).
    - `H(u2) ⊇ closure(U₂) = closure(F₁) ∋ t2`, so `t2` is frozen and nothing is covered: `EmptyUndo`.
    - A full replica decides the same from `u2`'s past alone.
18. `r`: `Revert([u])` after `M2`.
    - Its reach is `{t2}`, which is frozen, so `InvalidRevert` (D30).
    - `b` stays visible: its state is frozen as observed (B16).
19. **`K₃`** (after `M3` with `U₃ = F₂`) frees retention below `U₂ = F₁`.
    - `t2` is frozen, but `b` is visible at `F₃`, so R1 keeps it.
    - `t2`'s recomputation data (its intent and covering set) is dropped. Its observed state is kept: the undone bit, with `u` as the effective covering undo.
20. **Late stays late.** `x` reaches `W` after `M2`.
    - Classification uses `F₂`, and `x` is still late.
    - A candidate `F₃` containing `x` fails A4, because `¬E(F₂, x)`.

**What the walk checks.**

- Sealing completes at `k = 1` and `k = 2` with every actor online and no edits in between (r2's B2).
- The epoch ops of round `k` enter round `k+1` (r2's B3).
- The horizon acts only from the second seal onward. That matches the one-epoch lag: an op stays undoable for at least one full epoch after it is sealed.
- A late op is never re-admitted (r1's 3).

## 4. Open points for the review

- **A5, fork handling.** A replica that compacted at one branch of a fork cannot serve ops that the common-prefix rule admits but its snapshot cannot. The proposal is that it parks them until it has rebuilt its hot layer from the archive. Resolving a fork needs an owner op, which is not designed yet; reclaim stays paused until then.
- **B15, `pending`.** It is a transient state that only compacted replicas have, while the archive is unreachable. Equivalence is stated after verification. Is that acceptable for spike 3?
- **The one-epoch lag in the walk.** `U₁ = ∅` means the first two compactions free nothing undo-related. This is intended, but the reviewer should check it against the lag argument.
