> Historical record. For current scope and status see [work/2-p5.md](../work/2-p5.md).

> Record. Review of P5-6 step 4's builder (`e302c282a`, Codex-authored, `gpt-6.3-astra` high) by a fresh Opus subagent with the codex-reviewer charter. PASS, no blocker. S2, S3 and the nits were fixed by Claude in `da6b10765`. S1, the quadratic maxima of a wide base, is left to P5-7: two faster rules were taken back (2-p5.md, step 4, "Tried and taken back"). Local paths are shortened.

## Verdict

**PASS, no blocker.** I found no wrong refusal, wrong `Move`, panic, or tree op rejected after signing. There are three should-fixes: two on cost, one on tests.

**Main evidence:** I wrote my own model of S2 §2.5 from the spec and compared it with the engine.
- It ran 550 random histories and about 33,000 tree commands, with no mismatch.
- Histories include forks, undo, revert, trash, MAIN and one proposal, and text heads that reach tree ops only through `auth_deps`.
- Each answer was compared on code, nodes, positions in B and C, `parents`, `auth_deps` and payload.
- Every tree outcome came up except `ClockUnavailable`, signing refusals and G9.

## Should-fix

**S1. `anchor.create` on a whole repository is quadratic and holds the writer.** Confirmed by probe.
- **Where:** `src/command/anchor.rs:18` calls `base::maxima`, which is `maximal` in `deve-ledger/src/store/command_cut.rs:392`. That function probes each candidate against every maximum found above it.
- **Why it matters here:** the step 3 record (`2-p5.md:774`) notes this bound for contrived edit bases. For an anchor it is the ordinary case: one document per head, at different heights. The task's target rules out quadratic work an ordinary caller can trigger.
- **Measured:** 300, 600 and 2,000 documents cost 45,150, 180,300 and 2,001,000 probes. In release, 2,000 took 1.38 s. At the signed capacity of about 16,380 heads (contract (g)), I extrapolate 1.3 × 10⁸ probes, about 90 s on this Mac.
- **Fix:** when the base is an antichain, no maxima are needed.
  - If some head covers the grant, `auth_deps` is the base.
  - Otherwise it is the grant plus every head the grant does not cover.
  - That is about 2N probes. The store already has a near-linear antichain check (`reach/disk.rs:477`), but `CommandCut` does not expose it, so this needs a small ledger change.
  - A base that is not an antichain can keep the current path.
- If this is deferred, record it as an ordinary case for P5-7, not an adversarial one.

**S2. The `base::covers` check is repeated, and runs on the unreduced base.** Confirmed by probe.
- **Where:** `tree.rs:172` caches only the "not covered" answer. When the base covers C's tree, `stale` stays `None`, so each `before()` call runs the whole check again. A refusal calls it twice.
- **Cost:** tree heads × base members (`base.rs:23`, `base.rs:37`). With 2,000 concurrent tree heads covered only by text heads:

| Command | Probes | Time (release) |
|---|---|---|
| `create`, `NameExists` | 2.0 M | 2.6 s |
| `restore`, `NotTrashedInBase` | 4.0 M | 5.3 s |

- With one tree head, the usual single-host case, it is linear.
- Unlike `doc.edit`, the tree path queries the base as given, including redundant ancestors.
- **Fix:** store the answer once as three states (not asked, same, loaded), and reduce the base once inside `before()`. Keep creations free of any reduction before a refusal.

**S3. Four wrong builders pass the whole `commands` suite.** The code is right in each case. The missing tests are:
- **A stale rename after the node moved, with the new name taken in C's parent.** A mutant that skips the check when B's parent has no holder survives, and would create a duplicate. `rename_changed_before_duplicate` and `every_duplicate_holder` never move the node first. The similar `move` case, where C's changed name clashes in `dst`, is also untested.
- **Rename, move, delete or restore on a proposal branch.** No test exists. Loading B's tree as MAIN's survives, in the step 3 oracle tests too.
- **A proposal's node reached from a MAIN base through `auth_deps`.** Dropping the branch filter in `in_base` survives, in those oracle tests too. My probe shows the code correctly answers `NodeNotInBase`.
- **An anchor on a proposal signed under a MAIN-only grant.** Judging the grant on MAIN survives, in those oracle tests too. That mutant would sign an op that B5 rejects. The tree version of this mutant is caught only by the creation oracle.

## Nits

- "Already achieved" with no usable clock has no test. The mutant that answers success survives.
- For anchors, `UnknownBase` before authorization has no test, and the mutant survives. Authorization before G9 also has none (by reading).
- The alias author check has no test of its own. Ignoring the author survives.
- `move_cycle_before_duplicate` uses a direct child only. The row says "a current descendant", so add a grandchild.
- `delete` reads `self.stale == None` as "same tree", which holds only because `before()` ran first. The three states in S2 make that explicit.
- **Alias names have no length limit.** A 15 MiB name was accepted and stored in a primary table. This matches reading 8, but `2-p5.md:482` lists the question as open for the owner. Settle it before P6 pages the list under its 2 MiB message limit.

## The eight readings

1. **Holds.** It matches S1's "the node", and parameter order is the natural choice.
2. **Holds.** A node with no position in B differs in the compared field.
3. **Holds, and is needed.** Delete then restore is the only tree-command way out for a node under an unplaced ancestor. The delete row does not require "placed".
4. **Holds.** "Gained" is S2's word, and a lost descendant hides nothing.
5. **Holds.** S2 writes "in `TRASH`" for restore and "under `TRASH`" for delete. A node under a trashed directory must wait for that directory, which can always be restored to some destination. "Already achieved" can name a `dst` that is itself trashed, which follows the signed order.
6. **Holds.** `TRASH` is never placed.
7. **Holds.** Contract (g) says "as given". Only a hand-made base triggers it.
8. **Consistent with S2 §6.3,** with the open length question above.

## Checked and found right

- **The `covers` shortcut is sound.** B is contained in C. If B covers every R head of C's visible tree, it holds all of C's visible tree ops. That includes text heads, redundant ancestors and cross-branch paths. `delete` with no `stale` is correct.
- **Refusal order** matches §2.5 and owner item 3 (d). Creation undone, trashed and unplaced ancestors, self as destination, and `ROOT`/`TRASH` as destination are all right.
- **`Move`:** exact visible heads, the other field from C, and minimal `auth_deps`.
- **Aliases:** the compare-and-set, authorization and write share one transaction. The branch order is right, and skipping the second check for equal branches is sound.
- **The shared refactor:** I found no change in `doc.edit`'s answers. Grants are now read after containment and the field checks. `create` now uses the call's body limit, which equals the old limit in the product.
- **No descendants hidden under a document:** B5 refuses a document as a parent.
- **Loops:** descendants take one pass, and no tree is cloned.
- **Tests at `e302c282a`:** library 4, `commands` 155, `diff` 19, `oracle_commands` 18 and `views` 45 pass, with 1 ignored.

## Not checked

- `fmt`, clippy, the full workspace tests and the product build. I rely on the author's log for those.
- The author's 13 negative controls were not repeated. I ran 22 mutants of my own; one that survived (`in_base_any_op_is_node`) changes no behaviour.
- The step 3 oracle runs for four nit-level or rename mutants had not finished. Those tests cover only creations and edits.
- Peak memory, and crash behaviour during an alias write.
- The later oracle commits, as instructed.

I changed nothing in the reviewed worktree. My probes are in `<scratch>/p5/p56d/opus-clone/crates/deve-core/tests/commands/` as `probe_fuzz.rs`, `probe_cost.rs` and `probe_cases.rs`. The mutants are in `<scratch>/p5/p56d/opus_mut.py`, with results in `opus-mut.log` and `opus-mut2.log` in the same directory. That last oracle run is still going in my own copy.

---

The verdict stands: **PASS, no blocker**. The leftover mutant run against the step 3 oracle (`oracle_commands`) has now reached six of the eight mutants I sent it, and nothing changes in the findings.

| Mutant | `commands` suite | Step 3 oracle |
|---|---|---|
| Proposal branch filter dropped in `in_base` | survived | survived |
| B's tree loaded as MAIN's | survived | survived |
| Tree grant judged on MAIN | survived | killed by `create_against_oracle` |
| Anchor grant judged on MAIN | survived | survived |
| "Already achieved" answered without a usable clock | survived | survived |
| Stale rename skips the name check in C's parent | survived | survived |

- **S3 is now fully confirmed.** All four wrong builders it lists pass both the `commands` suite and the step 3 oracle. The stale rename case was the one still open in my report.
- **The clock nit is confirmed the same way.** No test in either target catches it.
- **Two mutants are still running:** the alias author check and the anchor's `UnknownBase` before authorization. Both survived the `commands` suite. The step 3 oracle covers only creations and edits, so I don't expect it to catch either one. Both are nits and can't affect the verdict.

The run works only in my own copy, `<scratch>/p5/p56d/opus-mut`, and restores each file after its mutant.
