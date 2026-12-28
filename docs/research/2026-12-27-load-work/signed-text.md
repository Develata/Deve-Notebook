# What the first question would change in signed text

> Historical record. For current scope and status see [work/2-p5.md](../../work/2-p5.md).

Belongs to Q1 of the [record](README.md), §5.3. Nothing here is decided and nothing is changed. Line numbers are those
of the baseline `1852f6e3d`.

**What Q1 recommends,** its option (b). No such list exists for option (c). While a tree loads it finds covers as
today, until the questions about them, and the links followed to read stored covers again, have cost as much as the
pass of Theorem 12 would for the log so far. From then on the undos that still need a cover get it from the pass, at
the end of the load. A load that never gets there is exactly the signed one. A live op, a judgment, a `Revert`'s
targets and every text keep the index.

## Would change

"That load" is a tree's load that has passed its allowance.

| Text | Says today | Would say |
|---|---|---|
| [`2.md`](../../work/2.md) 293 | re-validation counts "every op an exact past walk visits" | the pass is materialization and has its own counter |
| `2.md` 297 | a pass may find a stored cover "again" (D114) | in that load also for the first time |
| [`2-s1.md`](../../work/2-s1.md) 446 (S1 §9) | "Membership never walks a past; it uses the index." | an **erratum**: except that pass. `2-p2c.md` 314 demands this row if the index is not the only way |
| [`2-p2c.md`](../../work/2-p2c.md) 12, 67 | a cover is learnt "without walking a past"; "no past is ever walked in the entry" | except by that pass |
| `2-p2c.md` 97 | the cover is placed by `past`; an empty one fails where the `ControlOp` is built | in that load the pass places it, and an empty one fails at the end, with the undo's name |
| `2-p2c.md` 103, 105 ("Membership", and D114's amendment) | covers and targets by the index | targets always, covers until the allowance is used up |
| `2-p2c.md` 109 ("One code path") | entry and `apply` share their materialization; two copies are "not acceptable" | an exception: that load finds a cover in a second way. A differential test keeps both equal |
| `2-p2c.md` 116 | `past_walk_steps` counts "any exact past walk" | the pass is not in it |
| `2-p2c.md` 117 | `past_questions` counts the questions | unchanged as a count, but no longer one for each candidate |
| `2-p2c.md` 118 | an `Undo` "never needs a reconstruction for its own new cover" | it may in that load; counted apart from `stored_cover_steps` |
| `2-p2c.md` 130 ("The switch"), 165, 166 (steps 5, 6), 168 | a probe for each candidate, a walk for each long cover, no exact past walk that validates | in that load the pass in place of both |
| `2-p2c.md` 186 (group B) | questions equal every tree candidate and target | up to the allowance; then one for each op (below) and the targets |
| `2-p2c.md` 205, 206, 216–225 (group E) | one case for each point of use of a wrong answer; a missing `reach_R_op` row for a cover candidate ends in `StoreCorrupt` | the same cases, and one of each for that load |
| `2-p2c.md` 232 | a control that finds covers by a walk must fail | it must still fail for a load under its allowance |
| `2-p2c.md` 280 (stop rule) | "never a walk" | except that pass |
| `2-p2c.md` 285, 289 (signed item 1), 290 (item 2) | the index, "S1 needs no erratum"; the list "is built anyway, from `past`" | the owner's new decision stands beside them |
| `2-p2c.md` 314 | no errata under item 1; otherwise a row for S1 §9 and the plan's A3 | both rows are written |
| [`2-p2d.md`](../../work/2-p2d.md) 168, 216 (I3) | a candidate whose `ops` record is missing or not admitted ends in `StoreCorrupt("replay candidate")`; tested on a document | kept, as below; a case on a tree in that load is added |
| [`2-p5.md`](../../work/2-p5.md) 1490 | view loads record D114's visits apart | and the pass's |
| Public docs, `crates/deve-crdt/src/tree/moveop.rs` 1041–1043 and 1064–1067 (on this branch 1064–1066 and 1090–1093) | `TreeLoad::apply_admitted` has "the preconditions, the answers and the questions to `past`" of `MoveTree::apply_admitted`; `finish` names a move, or an undo whose cover does not hold | past the allowance the answer about an empty or wrong cover comes from `finish`, and fewer questions are asked. No signature changes |

A new entry in the decision log would carry the decision itself. D114 (2) and D121 (3) stay as they are.

## Read, and not touched

- `2-p2c.md` 80 and 85, the text table: texts keep the index.
- `2-p2c.md` 53–59 (a failed precondition), 101 (a target outside the past): no wrong answer enters a cover that the
  pass finds, and targets are asked about as today.
- `2-p2c.md` 151 and `2-p2b.md` 27, 176 (walks are 0): still 0, since the pass is not counted there.
- `2-p2c.md` 9 and `2-p2d.md` 8: quotations of `2.md`. They follow it.
- `2-p2c.md` 307 (the limit on `ops` records): I3 has replaced it.
- `2-p2c.md` 404, 405, 441, 442, 478, 562, 615 and `2-p2d.md` 471, 504, 506: records of work done.
- `2-p2d.md` 94, 144, 167, 198–200, 313: crash points, judgments and warm appends. No load.

*How the list was made:* a search of `docs/work`, `docs/adr`, `docs/architecture.md`, `docs/roadmap.md` and
`docs/acceptance` for "past walk", "never walk", "stored cover", "cover candidate", "past_questions", "by the index",
"replay candidate", "TreeLoad", and "cover" beside "undo", "index", "walk", "replay" or "past"; then the lines around
each hit, and the passages that the second review named.

`main` (read at `b2c36e66b`) lacks the wording of D114 in `2.md` 297 and `2-p2c.md` 105, 118 and 166. There the older
sentences of 2026-12-07 would change.

## What that load would no longer notice

All from reading the code, not run.

| Damage | Today | In that load |
|---|---|---|
| The `ops` record of a covered move is missing, parked, held or rejected | `StoreCorrupt("replay candidate")`, from the strict probe | **kept.** Each move and undo of an intent that an undo names is looked up once, at most one lookup for each op |
| Its `reach_R_op` row is missing | `StoreCorrupt("reach_R_op")` | **kept,** by the same lookup: it reads the `ops` record, then that row (`reach/disk.rs`, `target`) |
| A row deeper in the index (`reach_R_node`, `reach_R_chain`) is missing, and only a question about a cover would meet it | `StoreCorrupt` | **given up,** except where that one lookup meets it |
| A false "yes" about a concurrent move with the same or a higher Lamport number | `StoreCorrupt("tree replay")`, from the Lamport guard | **given up.** The cover is right, since no answer enters it. The bad row stays unnoticed until a live op asks about it |
| A false "yes" about a move with a lower number, or a false "no" | in general nothing: a wrong tree loads (D121, 3) | the cover is right, and nothing is noticed |

The lookup needs no new public name. After the allowance is used up, the first undo that has an op of its intent not
yet asked about can still ask, once for each such op, through the `ReplayPast` it is given. The answer is not used for
the cover. So a load asks at most one question for each op after the switch, and the strict probe and the row's own
error stay. Comparing that answer with the pass would also catch a false answer to the questions still asked, not all.
