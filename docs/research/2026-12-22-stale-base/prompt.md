# Design study: the cost of a command on an older version of a document

> Historical record. For current scope and status see [work/2-p5.md](../../work/2-p5.md).

You are an independent design reviewer. Read the repository (read-only) and answer the questions below. Do not edit, build or test anything in it. You may search the web for prior art; put nothing about this repository into a query beyond general terms. Form your own view from the code and the signed texts. The options are in no order of preference and none is endorsed.

## Repository

`~/gitclone/Deve-Notebook`, branch `main` at `8cc457279`. The product in one line: a self-hosted Markdown notebook in which people and AI agents edit the same documents at the same time, in one Rust process on a 768 MB server, with one writer. Read first:

- `AGENTS.md`, `docs/architecture.md`, `docs/roadmap.md`;
- `docs/work/2-s1.md` §8 ("A version at a stale base", hot and cold replicas) and §9 (the A3 counters, the trusted replay entry);
- `docs/work/2-s2.md` §2 (the stale-base rule), and its bullets "The cost of a stale base (NV1)" and "A stale base across branches";
- `docs/work/2-p5.md`: P5-5, P5-6 (the edit path), P5-7 (`nv1`, D78, `charge`), and D68, D78, D86, D90 in `docs/research/2026-11-18-decision-log.md`;
- `crates/deve-core/src/command/edit/`, `command/{tree,document,base}.rs`, `cache.rs`, `engine.rs`, `events.rs`;
- `crates/deve-ledger/src/store/{view_replica,command_cut,engine,replay,reader}.rs`, `store/reach/`;
- `crates/deve-crdt/src/text/egwalker.rs` and `egwalker/{walker,doc,store,control}.rs`, module docs included; `docs/work/1a-semantics.md`; ADR 0025.

## The finding

A command names its base version `B`. When `B` does not cover the document's current heads, `edit` calls `cut.text_view(doc, B, branch)`, which replays the document's whole log (`view_replica::load`) inside the write transaction. Reported figures, not yet on real traces and not split by phase, for one stale one-character insert into a synthetic linear document, release build on a Mac:

| Events | Time |
|---|---|
| 10,000 | 0.11 s |
| 40,000 | 0.5 s |
| 163,000 | 1.06 to 1.25 s on a fairly quiet machine, 2.9 to 4.0 s on a busy one |

An earlier container run of the project gave cold loads of the judging replica of such documents at p95 1.03 s and a maximum of 1.28 s. A model of the project's 32-minute load (four people, eight agents, eight hot documents, two of them with 160,700 and 166,296 events) gives about 6,500 stale commands at no replay cost, and says that at 1 s each the queue never recovers in time: the 32 minutes of load need about 2.5 hours. The keystroke goal is a p95 of 16 ms.

Keep two harms apart throughout: **the stale command's own latency**, and **the time for which it holds the only writer** against everyone else.

## Questions

**Q1. What is being paid for, and when.** From the code, name every place where a command or a read replays a target's whole log: a stale base; a current base with no live replica; the tree; anything else on the command path, the judging side included. For each: who meets it in normal use, how often, and whether its cost follows the history, the document's size, or what changed since `B`. Note which bases a client really sends: its last synced version, or its own previous command, whose closure need not be any past state of the live replica.

**Q2. An exact view at `B` without a full replay.** Candidates:

- reading the kernel's state at an event's parents (the walker's prepare version), or otherwise deriving the view at `B` from the resident replica;
- undoing the recent visible edits of the live replica;
- a small set of recent versions kept in memory and moved forward;
- a persisted, derived checkpoint of a replica from which a shorter replay starts;
- a faster replay with the same shape;
- anything better, including not needing the whole view: say exactly what `edit` needs from `B` for splices and for whole texts.

For each serious candidate: is it exact in every case (concurrent histories, undo and redo, branches other than `MAIN`, an op in `closure(B)` that is not visible on the branch, the base check, a cleared internal state, characters deleted since `B`), its time and memory as formulas in the history `n`, the document's size and the number of ops in the cut that `closure(B)` lacks, what it changes in the public surface of `deve-crdt` and `deve-ledger`, and which signed text it amends.

**Q3. Building `B`'s view outside the writer.** `B` is immutable, so its view could be built in a read transaction before the command takes the writer. Say what this changes in `Engine`'s threading and in the host's queue, how the command then proves that the view is the right one, what it costs in memory, and whether it helps the client that sent the command.

**Q4. The recommended combination,** as the smallest design that meets the goal, with one owner for each piece of state. What would be the first increment, what should be left out until a figure asks for it, and what the fallback is. Which measured figures would change your answer: name them before they are taken.

**Q5. How it would be shown to be right.** The oracle, the property or differential tests with their generators, the negative controls, the read counts to pin, and the memory to count.

**Q6. The tree.** `Trees::before` and the refusal in `command/document.rs` replay the tree's log at a stale base. Is that the same problem at 10,000 and at 1,000,000 nodes, and does your answer to Q4 cover it?

**Q7. The measurement.** The load `nv1` is compared with an earlier run that had no stale-base replay at all. If the engine is not changed first, does the full load still answer NV1's question? If it is changed first, what is the least that must be measured now to choose the fix?

## Constraints

- Changing an invariant, the op format, stored bytes, the crate direction, or the public surface of `deve-crdt` needs the owner. Say so where it applies; do not avoid a better design because of it, but say what it costs.
- 768 MB for the whole process. The host starts with an optional view budget of 0 for fixed versions, and the measured load gives the judging replicas and the views 184 MiB each.
- Each module is the only authority over its own state; others copy it or ask. No cached state may answer differently from the store.
- Correctness before speed. Simple and cohesive before clever.

## Report

In Chinese, with English technical terms where useful. For each question: your recommendation first, then the reasons with `file:line` evidence, the strongest argument against it, and what would change your mind. Separate what you verified in the code, what you infer, and what you take from outside (with links). Mark each point as settled by a signed text, a choice within the implementation, or the owner's. Be concrete and brief.
