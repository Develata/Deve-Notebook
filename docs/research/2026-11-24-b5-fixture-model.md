# B5 fixture model (2026-11-23/24)

> Historical record. For current scope and status see [adr/0025-op-v1.md](../adr/0025-op-v1.md).

A throwaway Python model of the Op v1 validation pipeline (`docs/work/1b-b5.md`, §A.7 and Part B). It was used to check the fixture table (§F) before each cross-model review. It lived in the session scratchpad and is not in the repository. **P3 in `deve-ledger` is the binding test** (D34), and this record is evidence for the reviews, not a gate.

## What it modelled

- **Stages 2 and 4–11** of §A.7, and the stage-3 statics listed in §F. The stage 8–11 judge (`model.py`) covers:
  - version monotonicity;
  - parent DAGs;
  - branch visibility;
  - document existence;
  - `Revert` targets, revocations and anchors;
  - the authorization steps of §B.4 with the V3 edge rule;
  - `EmptyUndo`;
  - `UnknownNode`;
  - `NotADirectory`.
- **Deliveries:**
  - the per-copy outcomes: forged copies, second valid signatures, unknown and zero rules versions;
  - the kept first signature;
  - the five outcomes and the re-evaluation fixpoint.
- **Holds** with the kernel's semantics: per document only, with the first illegal total (`has_room`), and limit raising.
- **Upgrades and head exchange** between two replicas, with closure serving restricted to the requester's versions.

## The final run (`model7`)

- **75 fixture ops in 3,000 arrival orders:** sorted, reversed, and random with fixed seeds.
  - Forged copies arrive first at random.
  - A third of the ops are re-sent at random later positions, with the first, a second valid, or a bad signature.
  - Unknown-version and rules-0 ops are mixed in.
- **After every delivery** it compares the replica with an oracle written separately from the replica's state machine. The oracle has its own dependency classification and its own recursion, and shares only the stage 8–11 judge, whose outcomes the table pins. It checks:
  - each stored op is in exactly one state container, with the oracle's state and reason;
  - the kept-signature map;
  - the exact response.

  Responses to stage 2–4 refusals are read from the table. A refused delivery must leave the containers, kept signatures, hold flags, counts and control levels unchanged.
- **Scenarios:**
  - holds in three orders, then a raise;
  - boundaries at `u32::MAX`;
  - held resends;
  - the r3 review's three-level case;
  - head exchange, including the r6 review's case of an op under an unparseable newer head.
- **Result:** all pass.

## Mutation checks (`mutate7.py`)

Each mutation runs in a fresh copy and must make the run fail. All fifteen were caught:

| Mutation | Raised by |
|---|---|
| A stage 7 that holds a root op with a missing dependency | r4 review |
| A second valid signature replacing the kept one | r4 review |
| A stage-3 answer that depends on local history | r5 review |
| A rules-0 delivery that leaves a kept signature | r5 review |
| A default limit one past the kernel's | r5 review |
| A judge that admits an empty undo | r5 review |
| An op both admitted and rejected | r6 review |
| A refused delivery that changes a document count | r6 review |
| `Revert` targets checked in the ledger past | r6 review |
| A peer that serves no closure | r6 review |
| Answering `new:WRONG` | r3 review |
| Keeping holds after a limit raise | r3 review |
| Not re-running held ops on dependency events | r2 review |
| Revocations read from the whole replica | Claude |
| "At most" limit semantics | r4 review |

## History

**Fixture bugs:**

- r1 had three found by hand and five found by its review.
- The model found one in r2's table.

**Gaps in the model itself,** each found by a review and fixed:

- the signature checked before the repository (r2);
- final states only (r2);
- limits never raised (r3);
- an oracle that shared the state machine (r4);
- refusal answers taken from the replica (r5);
- a union of containers, with counts and levels missed (r6).

## Not covered

- Stage 3 beyond the listed statics.
- `OutOfRange`.
- The text kernel's character and parent-link limits; the model counts events only.
- Signature bytes.
- Replay texts (S5-1).

The implementation's vectors, P1–P4 and replay tests cover them.
