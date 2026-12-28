# Review of the adoption candidate

> Historical record. For current scope and status see [work/adoption.md](../../work/adoption.md).

A fresh Opus subagent, the same model family as the author (D92), reviewed the first draft of finding 2. Its report follows, verbatim except the last paragraph, which named scratch files. Its scripts are in [adoption-model/](adoption-model/).

In a second, narrow round it passed the corrected text with no blocker. It also corrected its own last bullet on P6 part 7: only a design that reuses proposal ops on `MAIN` breaks N1's proof, not every design. Item 4's row, receipt size, the undo horizon and the permission row were derived, not run.

**Verdict: 2 BLOCKERs.** Both have small repairs, and the candidate is still worth modelling. I share the author's model family, so this is not a cross-model review.

**How I checked.** Results marked *run* come from a scratch Python model of text ordering, undo, branch views and receipts. It reproduces r2's six strings and undo fixtures E2, E3, E8, E10, E13, E14 and E18. Other results are derived from the specs. I assumed:
- A receipt makes `closure(F)`, filtered to the source branch, visible on `MAIN`.
- Several receipts union.
- The bring-back `Revert` is signed on `MAIN`.

## BLOCKER

**B1. Naming whole ops cannot decline part of one edit** (bullets 1 and 3; row 3 is incomplete).
- **Evidence:** S2 §2.2 builds one `Insert` per inserted splice, and one `Delete` plus one `Insert` per replace. Two adjacent paragraphs sent in one `doc.edit` splice are one op.
- **Spike 4 step 2 fails** (*run*): the base is `ab` and the agent inserts `1122` as one op. Declining it gives `ab`; `ab22` is unreachable.
- **Falling back to the reviewer's own `Delete`** gives `ab22`, but bullet 3 is then false. `Revert` of a `Delete` is `InvalidRevert`.
- **Partial deletion** (*run*): `PPQQ` is replaced by `ppqq` in one splice, and only the second rewrite is wanted.
  - The result is `PqqP`, because S2 places a replacement inside the deleted run.
  - Undoing the agent then leaves `PP`, not `PPQQ`, because the reviewer had to delete `QQ` personally. This is r1's "undoing the agent leaves its effect" again.
- **The suite would miss this:** the recorded spike 4 walk (r2's) uses two ops, and `adoption.md` does not fix the op count.
- **Repair:**
  - Let the decline name character ranges of an op, or have the host split proposal edits at paragraph boundaries. Ranges alone do not fix `PqqP`.
  - Add one-`Insert`, one-`Delete` and one-replace histories to the minimum suite.

**B2. "Closes the proposal" and row 4's "No second merge exists" are false as written.** The effect on r2's `EmptyUndo` case is right.
- **Evidence:** validity reads only an op's own past, and no v1 op can depend on a receipt (`adoption.md`). Closing therefore cannot stop an offline writer. Row 8 itself keeps two concurrent decisions.
- **Late op** (*run*): the agent signs `x3` on B concurrently with receipt R. `MAIN` stays `ab22` and `x3` is stranded. An agent's own `Undo` on B is stranded the same way, so `MAIN` keeps text its author withdrew.
- **Duplicate content** (*run*): the agent rewrites `x3` on B2 because B is closed. Q, who has not seen R, adopts `x3`. `MAIN` reads `ab223333`. This is r1 blocker 6, moved.
- **Same class, no concurrency needed** (*run*): a declined paragraph is re-proposed on B2, then the decline is reverted. The text appears twice.
- **Repair:** drop closing as a protocol claim. Allow a later receipt with a larger frontier on the same branch (*run*: `ab2233`), and never let it cancel declines.

## Table, row by row

| Row | Verdict |
|---|---|
| 3 | Right on r2's history (*run*: `aXb`, original `b`). Incomplete, see B1. |
| 4 | Effect right, reason false, see B2. |
| 5 | Removed for r2's prefix (*run*). A peer that adopts before seeing the decline falls under row 8. |
| 9 | Right at adoption. **Also remains for a late `Revert`:** a history exists where the person's concurrent `n→R` is overridden and `n` lands in `Q` (*run*). |
| 10 | Right for r2's chain. The bound moves to one head per touched document (G9, about 32,000). |
| 8 | Remains. *Run*: P keeps X, Q keeps Y, and the merge has neither. If Q approves everything, P's decline still hides Y. |
| 11 | Remains, possibly worse (S6). |
| 13 | Remains, and grows (S1). |
| Paragraph start | Correct (*run*: `ab3112`). |

## SHOULD_FIX

**S1. Permissions grow, and `ADOPT` can be bypassed.**
- By analogy with V3, declining an agent's op needs `UNDO_ANY` on the proposal; r2's `Delete` needed only `TEXT`. Under r2's receipt rule, adopting that decline needs `UNDO_ANY` on `MAIN` too.
- A `Revert` of the decline then puts agent text on `MAIN` with an undo level only. This undercuts finding 5, which wants approval behind a separate key.
- **Repair:** require `ADOPT` for a `Revert` that re-exposes declined proposal content.

**S2. The approver display is undefined for a restored part.** The declined op is inside the receipt's closure, so "approver = receipt author" credits the person who declined it. **Repair:** for a restored part, show the author of the effective `Revert`.

**S3. An adoption cannot be undone as one action.** `Undo(P, receipt intent)` is `EmptyUndo` (*run*), because the receipt is not a primary op. The real undo is one `Undo` per author, intent and DAG, plus `Revert`s for adopted control ops. **Repair:** specify that command, or state the limit.

**S4. The adopted set and its base are not defined.**
- `closure(F)` can contain another proposal's ops through `auth_deps` (S1 §8), so it needs a branch filter.
- Control ops in the closure may target `MAIN` content and would be adopted silently.
- The receipt pins no reviewed `MAIN` heads. *Run*: the reviewer sees `dog`, a concurrent `MAIN` edit makes `cart`, and the result is `dogr`. An ordinary `doc.edit` would be refused as `RunBroken`.
- **Repair:** state the filter, list the adopted control ops to the reviewer, and record the `MAIN` heads reviewed.

**S5. Declines need dependency rules.**
- **Text:** declining a paragraph leaves later text typed inside it (*run*: `abZ22`).
- **Tree:** declining a new directory but keeping its document leaves the document under an unplaced parent. Keeping it needs a new move by the reviewer, and the node then survives undoing the agent (*run*).
- **Repair:** the command computes the dependent set and shows it.

**S6. NEEDS_VERIFICATION: closing may release the reclaim hold.** Architecture §6 and `1b-compaction.md` R4 keep what an open proposal references. Closing at the receipt appears to drop that hold, so a decline could freeze earlier than under r2.

## Spike 4, step by step

| Step | Two ops | One op |
|---|---|---|
| Decline, then receipt | `ab22` | impossible as worded |
| Person edits | `ab23` | – |
| `Revert` the decline | `ab1123` | – |
| Another device undoes the agent | `ab3` | – |

- **Two ops:** the final state is reached. Content appears once, the person's `3` stays, and ops keep their authors. The approver needs S2's rule.
- **Grants:** the approver needs `ADOPT` and `UNDO_ANY`, and the second device needs `UNDO_ANY` on `MAIN`.
- **NICE_TO_HAVE:** the signed gate may not need to change. "Merge in full" can mean reverting the live declines, if any, plus a later receipt, if anything is new.

## Is starting now independent?

**Yes, if the model stands alone. The sentence needs rewording (SHOULD_FIX).**
- The four P5-7 and P6 part 6 branches do not touch `deve-crdt` or `deve-model`. However, D93's approved kernel change will edit `deve-crdt`.
- The exact-op form does not fit the closed `TextOp` and `TreeOp` enums, so building it into `ReferenceText` means editing both crates.
- A new workspace member changes `Cargo.toml` and `Cargo.lock`. `tools/acceptance/src/inputs.rs` makes these inputs of package-bound rows, so recorded passes could not be reused (read, not run).
- **Repair:** use a standalone manifest outside the workspace, as `tools/acceptance` does, checked against `ReferenceText` on v1 histories.
- **Tell P6 part 7:** N1's proof relies on "a parent path cannot leave a branch and return", and `views.rs` makes visibility depend on the op alone. Any adoption design breaks both.

## Not covered

- Exhaustive arrival orders, and the real Rust kernel.
- Epoch interaction beyond S6.
- Byte encoding of the new form, and performance.
- Tree cases beyond the two run; E6-style cycles were not run.

# Second round

Verbatim.

**PASS / no blocker.** Both blockers, S3 and S5 are represented correctly. The copied scripts differ from mine only in the `sys.path` line, and they gave the same output when I reran them.

## SHOULD_FIX

1. **B1's repair is understated.** The list offers a character range as an alternative to host splitting. That works for a pure insert. For a replace, a range alone still gives `PqqP`, because S2 puts the new text inside the deleted run. Say so.
2. **Not everything in the table was modelled.**
   - Receipt size, the undo horizon and permission to adopt a control op are derived. So is the item 4 row: I never ran a proposal with no declines.
   - Item 9 used a small tree replay, which the coverage sentence omits.
   - Mark the derived rows.
3. **Three items are missing from the "must also say" list:**
   - who is shown as approver of a restored part (S2), which spike 4 needs;
   - the source-branch filter, and showing the reviewer adopted control ops that act on `MAIN` text (S4);
   - when the proposal stops holding its elements against reclaim (S6, NEEDS_VERIFICATION).
4. **"Any adoption design breaks it" is too broad, and the error is mine.** It holds for designs that reuse proposal ops, this candidate included. A design that only writes new `MAIN` ops would not break it. My report needs the same correction.

## NICE_TO_HAVE

- **Spike 4 row:** say that step 4 was run as a `Revert` of the decline, not the gate's "merge in full".
- **Minimum suite:** add the one-`Insert`, one-`Delete` and one-replace histories.
- **Receipt size:** write "at least one head per touched document".
- **Finding 1's adoption row:** add the new decline form, which also needs the new version. The adoption-related rows are otherwise correct.
- **Independence:** correct as written. `adoption.md` still says the model is built on `ReferenceText`, which cannot express the new decline without editing `deve-crdt` and `deve-model`.
