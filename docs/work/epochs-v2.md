# Rules v2: epochs, compaction and the undo horizon

> **Superseded for the first release** by [ADR 0028](../adr/0028-deleting-old-history.md) and [5b-cut.md](5b-cut.md) (D162, D164, D166, D167). Kept as the record of the older design.

- **Phase:** roadmap Phase 5b.
- **Step 1, 2026-12-28:** [bounded protocol study](../research/2026-12-28-epoch-model/README.md)
  and [executable results](../../experiments/epoch-model/RESULTS.md) ready for independent review.
  C2 is a recommendation. Owner choices, the spec and both spike 3 runs remain open.
- **Before step 2 (D162, owner, 2026-12-29):** reclaiming is in the first release, as a command that a person gives: delete what a document's history holds before version x.
  Agents get the same command, a reminder comes past a large limit, and a setting that is off by default reclaims half.
  [The proposal to leave it out](../research/2026-12-28-epoch-model/without-epochs.md) was not taken, and C1 and C2 are not built as written.
  [Manual cut study](../research/2026-12-28-epoch-model/manual-cut.md) now compares a fence with selective promises. Replay coverage alone misses crossing undo. IDs alone lose validation facts.
  Claude reviewed it without a blocker. The [draft of the spec](5b-cut.md) takes the place of the goal and the method below, which predate D162.
  Its model, its review, the owner's choices and both spike 3 runs remain open.
- **Decision:** D31 (owner, 2026-11-22). Op v1 freezes without the epoch protocol. Rules v2 introduces it and is a gate before the first release.
- **Docs it updates:**
  - this file;
  - the B4 specs it supersedes;
  - ADR 0019 and ADR 0024 where they describe rules v2;
  - roadmap Phase 5b.

## Goal

Rules v2 adds:

- barriers;
- owner-signed epoch manifests at named anchors;
- archive receipts;
- the main-line and late-op rule;
- the undo horizon;
- hot-layer reclaim.

Compaction must be equivalent (report §4.4 step 7; ADR 0019) on every rules v1 and v2 history whose signed originals are kept.

## Method

The compaction spec went through four cross-model rounds (r1, r2, design tables, deferral assessment), and each round found new classes of blocker. Prose followed by review does not converge here, so the order is:

1. **A protocol model first.** It covers writers, the sealer, the archive, barriers, candidates, manifests, receipts, late and unverified ops, crashes and restarts. Check it on small configurations: 2–3 writers, two consecutive seals, crashes at every step. Use a model checker, or exhaustive state exploration in a Rust test harness; the choice is part of this item. Invariants to check:
   - the reclaim gate;
   - equivalence of `Obs`;
   - no shows-then-hides for write members;
   - liveness of sealing when everyone is online and quiet.
2. **Then the spec,** written from the checked model, with the design tables (op kind × cut; op kind × backward reference) as its core.
3. **Then cross-model review, owner sign-off and spike 3:** first on a prototype, then on real sync (Phase 5b).

## Inputs

- **Specs:**
  - [1b-compaction.md](1b-compaction.md) (r2);
  - [1b-compaction-tables.md](1b-compaction-tables.md), whose walk has a known error at step 12.
- **Reviews:**
  - `docs/research/2026-11-22-compaction-spec-r1-codex-review.md`;
  - `docs/research/2026-11-22-compaction-spec-r2-codex-review.md`;
  - `docs/research/2026-11-22-compaction-tables-codex-review.md`;
  - `docs/research/2026-11-22-epoch-deferral-codex-review.md`.
- **The undo spec** ([1b-undo.md](1b-undo.md)): the horizon clauses, fixtures E16 and E17, and the retention list of §8.
- **ADR 0024:** the barrier, lower-bound, lease-expiry and rejoin parts of decision 4, and the r4 review's blockers 1–3.
- **The stolen-key bound** (ADR 0024 r5, decision 4; r4 review blocker 5). State precisely what a seal bounds:
  - revoking one grant leaves the key's other grants valid;
  - effects already inside a seal stay;
  - late originals can still arrive;
  - partitions bound progress, not time.

## Constraints on Phases 2–4 (so that v1 histories stay compactable)

The deferral assessment found that v1 ops need no epoch fields, provided the following hold. Phase 2–4 work items cite this list.

1. **Every signed original is kept**, addressable by `OpId`, with its exact body bytes and the kept signature (D34; `1b-b5.md` §A.4). Under rules v1 nothing is reclaimed (D31). Reclaiming a closure as a unit needs the originals grouped in segments (ADR 0019's hot layer and cold archive). **Amended by D86 (owner, 2026-12-21):** store schema 1 keeps them flat, in `dag_log` (`2-s1.md`), and Phases 2–4 add nothing for this. Phase 5b brings store schema 2 and an offline migration to it. The migration reads the kept frames, which are primary data, so it changes no signed byte.
2. **Per-DAG structure.**
   - Indexes keep each document's text DAG, the tree DAG and the authorization chain apart.
   - Validity uses `ledger_past` (all dependencies), and replay uses `replay_past` (own-DAG parents).
3. **Validation is layered:**
   - envelope and signature;
   - duplicate;
   - missing dependency, which parks the op;
   - validity from the op's own past;
   - a later classification step, the hook for v2 main-line eligibility.

   Delivery outcomes are distinct: `applied`, `parked`, `duplicate`, `rejected`, plus `held` and the copy-scoped `copy-refused` (D34; `1b-b5.md` §A.7). Rules v2 adds `late` and `pending`.
4. **Version-monotonic dependencies.** These are implemented and tested from rules v1 on, with unknown-version handling (architecture §4, D31).
5. **Sync** pages by closure. The protocol leaves room for barrier rounds and for transporting manifests and receipts.
6. **The undo implementation** keeps, from v1 on:
   - the per-(control op, primary op) effectiveness relation;
   - each control op's author and capability level;
   - exact delete targets (undo spec §3.3, §8).

   With an empty horizon these are already what v2 retention needs.
7. **Anchors' views and adoption content** stay reconstructible from originals: text, tree and names at each anchor's frontier, and the source ops an `AdoptionReceipt` reuses.
8. **Remote clients** (ADR 0024) keep a persistent control-metadata slot beside the outbox, for v2's barrier lower bound.
9. **Grants and revocations** name specific grants, and leases are grant fields (D30). Rules v2 derives write membership from them.

## Acceptance

- Spike 3, as in the roadmap's Phase 1b text, now moved here:
  - three writers, one holding unsent edits on an old anchor and one missing a parent;
  - crashes before and after seal, persist, segment delete and root switch;
  - full and compacted ledgers run the same follow-up ops and give equal text, tree, attribution, anchors and undo results.
- It must also cover the counterexamples of the four reviews. Each one becomes a fixture or a model-checker property.
- Phase 5b reruns it on real sync.
- The protocol model, the spec and the implementation each pass cross-model review, and the owner signs off before rules v2 is fixed.
