# How the findings of the three reviews were closed

> Historical record. For current scope and status see [work/2-p5.md](../../work/2-p5.md).

By the spec's author (Claude), one table for each round. Finding numbers are those of `codex-review-r1.md`, `codex-review-r2.md` and `codex-review-r3.md`; the second and third are also cited as R2-… and R3-….

## First review, closed in r2

Each finding was checked against the code or the signed text at `cb827c11d` first. None is refuted as a whole; two are answered in part (S5, V3 T1).

| Finding | Checked | Closed in r2 |
|---|---|---|
| B1 | True: `engine.rs:346` drops the text and the transaction still commits | C4: Invariant W (reports) beside O, D7 to D9, the row "with a hold", and both histories. A dropped text that must report is loaded at `n₀` and advanced over the committed rows; never from `All`. Controls in T4 |
| B2 | True: `stream.rs:562` calls it for an old position | `Reader::update_text` stays; only the use at `cache.rs:783` goes |
| B3 | True: S1 §9 "committed, admitted logs only", P2d A3 | Two rows in "What it amends", owner point 4, two counts (history, commit). "Needs no new rule" is gone |
| B4 | True: `engine.rs:217-249`, `Views::keep`, P5's four outcomes | Section "After the commit": one order, keep before update, everything built before anything is published, a table of the outcomes. T5 has faults on a living handle |
| B5 | True, history followed through `command.rs` and `settle` | Claim withdrawn, part 5 gone, clone stays, history is a T4 case |
| B6 | True | Claims need a sound store; section "On a damaged store" takes D78's rule of three answers; T6; owner point 7 |
| S1 | True | C4's table is by the end of the whole transaction, with every row the review lists. D4 is about each text, not the first refusal |
| S2 | True, and the main reason for the new variant | Comparison by loads and copies; variant C |
| S3 | True | Table: A keeps the shared object as the union, no load |
| S4 | True on all three points | "`prepare` and `preview`": stale edits by `diff_since`, the slot belongs to the writer's frame, a cold control loads as today |
| S5 | True that `join` merges inserts only, and that r1 argued in a circle | "State" no longer contains reports, so the lemma does not use C5. The review's example of two delete lists cannot occur: C5 step 3 has a proof (characters between two neighbours of one insert have larger numbers, and a control op goes by number). `Delete` and control ops are argued apart. Cuts are forced in the test |
| S6 | True | Rows for the checked entry's contract, H's other clauses, `a3`'s pins and hits, S1 §8 with P5's item 5 (c); "Three positions stay apart" |
| S7 | True | 80 MiB is a new allocation, owner point 5; charge, age and peaks stated; D104's gate repeated |
| V1 | True | A new test, a former version of `one_replica.rs`: the checked entry with the run sink, a judge in every view that shows the op, a text that judges some rows and is fed the others (the product's case), an oracle from `ReferenceText`, zero output and unchanged state after a refusal, frontier compared. 1,000 histories, 92,424 lists, 0 differ. The old numbers are corrected in the text |
| V2 | True | Narrowed to what the counter saw |
| V3 | True | T1 to T6 and the controls. T1's merge rule is still shared by judge and oracle, because the rule is the definition; said so |
| C1, C2, C3 notes | True | `InvalidRevert` at stage 9, the critical prefix, the quantifiers of C2, `min` only in the check |

**The third variant.** Taken (C), with two changes: a text's key never changes (so there is no switch when the first proposal op arrives), and an op on `MAIN` may be judged in any resident text of the document. Reports and D4 get no harder: only a branch's own text reports.

**Found on the way.** `Interest` is filled only by `Engine::subscribe`, which is `testkit`. So in the product no view must report today, and D9 never loads there. P6's marks only may report.

## Second review, closed in r3

Each was checked against the code or the signed text at `cb827c11d`. All are right; none is refuted.

| Finding | Closed in r3 |
|---|---|
| R2-B1, a fallback named `MAIN` | J2 is gone. One table J: the key follows from the request, working texts first, `All` only for a proposal's op, never renamed. D1: one working text for each `(d, key)`. At most two judging loads. The history is in the text and in T2, with a control |
| R2-B2, no `CommitInfo` though ops were admitted | D5 is the store's, from its own admissions, on every write entry. `CommitInfo` decides only the hand-over. Paragraph with the four entries that return none; T2 runs every entry; a control |
| R2-B3, a stop after step 4 | Step 5: one read of the stop before the texts go back and the events go out. It replaces today's two checks after `commit()`. W is limited to commits whose hand-over succeeded. T5 with a barrier on both sides; a control |
| R2-B4, a lost row of `heads` | A text is lent only if its applied frontier equals the exact R heads read in the same snapshot, else `StoreCorrupt`. Reason why they are equal on a sound store, for proposals too. `applied_frontier` leaves `testkit` (possible: it reads a field every build maintains); in the public surface and owner point 8. T6 and a control |
| R2-S1 | D3 covers an abort without an error; the diff defect and the other builder defects are two rows |
| R2-S2 | Outcome table: gap or generation, old position gone, LRU eviction are apart. A text needs no old position, so it no longer causes a reset; that changes `views_delivery_eviction_drops_entries`, owner point 10 |
| R2-S3 | Row for `deve-core` failing to read the tip after a committed rebuild; a rebuild sends no event; it always clears |
| R2-S4 | A step is left out only for lack of room; `StoreCorrupt("stream run")` has the corruption outcome. **P6's design note says the opposite and needs that change** |
| R2-S5 | Counts for each text over the whole attempt, restored trials included; scanned, fed and judged apart; D9 is one cold load; the forced stale load moves to a branch's live tree, not to fixed views |
| R2-S6 | Assumptions above the table; the rows corrected; the summary says what J says; C's cost above today's is named: one load and one copy more for a document that nobody reads, if `MAIN`'s ops come first |
| R2-S7 | Rows for P2d l. 179, 180, 203, 484; P5 l. 189, 245, 584–592, 989; S1 l. 426; `architecture.md` §5; D103 and D109 |
| R2-V1 | `ReferenceText` judges every op, refusals included; the mixed text's refusal sink and state are checked; the text says which fields "state" compares. An outer `LogCorrupt` is left to T1 |
| R2-V2 | `OpId`s descending, random, ascending, a third each; 2,503 control lists would differ by `OpId` order. The review's history is a test of its own. Control: sorting by `OpId` fails both tests |
| R2-V3 | First failing assertion of each control, all comparisons (`controls.log`). `WRONG_VIEW` now judges a proposal's op in `MAIN`'s text and fails with `MissingParent`. T3's case for `min` is `V + Δ < M ≤ U + Δ < L` |
| Notes on C4, C5 | A held document drops one text at most; an error between apply and row is D6; D9 only if the branch shows a row; the base record in "Inserts" |

## Third review, answered in `c13992a8c`

All findings were checked against the code at `cb827c11d` and are right. No new rule, no new variant.

| Finding | State |
|---|---|
| R3-B1 | **Open.** Both histories and two ways out stand in "On a damaged store"; owner point 7, recommended (a): the promise for each changed call site. Added from the code: today gives the same wrong version with only the tree's row lost, or with the text in memory |
| R3-S1 | The forced reset after a rebuild is gone, in the table of ends and in the outcomes |
| R3-S2 | Summary and owner point 1 follow table J; one text only if a document is edited and read on `MAIN` alone; the union's initial state named; `k` counts all proposal branches |
| R3-S3 | A table of every exit that step 5 replaces, signed entry, raise and `finish_write` included; T5 covers both orders for each |
| R3-S4 | The merge speaks of `MAIN`'s heads; tree commits only if visible on the branch |
| R3-V1 | T2: entries on an open handle, a raise at open and budget 0 are three cases |
| R3-V2 | Settled by the test and `Views::new`: only the text is absent there. T4 has both preconditions |
| R3-V3 | "No more reads" holds only where the heads are read in the same snapshot; a stream's kept step is counted apart |

The rule that was written down and left is in `README.md`.
