**Verdict: PASS / no blocker.** Round 1's three blockers are resolved in substance (forbidding `Decline` on control ops, repairing rule 3, tightening the format section), and the revised recommendation (`C1r` format plus client check/report) is supported. Every remaining issue can be settled in the spec without changing the design, so none is a `BLOCKER` under this review's bar.

---

### 1. Findings

#### `SHOULD_FIX` 1 — Format section still leaves six spec predicates open
Two independent implementations reading [README.md](docs/research/2026-12-22-adoption-model/README.md#L19-L53) could still diverge on:
1. **`Delete` target indexing order** (`README.md:30`): [1b-undo.md](docs/work/1b-undo.md#L107) defines `targets(d)` as a *set*, while [judge.rs](experiments/adoption-model/src/judge.rs#L774) indexes it in visible order at `parents(d)` rather than `(OpId, offset)` order.
2. **`AdoptionReceipt.frontier` emptiness** (`README.md:27` footnote `*`): left open between the suggested non-empty rule and the model.
3. **`AdoptionReceipt.reviewed` validity** (`README.md:27`, `:32`): the table checks only `in ledger_past`, while the bullet describes visible `MAIN` heads and admits the model does not check them. Reject/accept rules for non-heads, `Repo` ops, or proposal ops are unstated.
4. **`ADOPT` rule 2 move predicate** (`README.md:50`): "moved there" does not specify whether any past move of that node on `source` counts (including undone/declined/skipped moves, as in [judge.rs](experiments/adoption-model/src/judge.rs#L643-L647)) or only effective/placing moves.
5. **`auth_deps` receipt witness cardinality** (`README.md:36`): when multiple receipts adopt a proposal parent, whether *any one* or *all* are required, and whether a receipt already reachable via another parent must still be listed directly.
6. **`Decline` across D30's horizon** (`README.md:27`, `:98`): `Valid iff` does not state whether declining a frozen op (`op ∈ H(d)`) is `InvalidDecline` (cf. V1's all-frozen `Revert`) or a valid no-op (as `:98` implies), nor how effectiveness uses `(d, target_op)`. Also state `OpId` comparison order (B5 §A.1) and error codes/stages.

**Smallest repair:** list these exact predicates in the format spec (and add a one-line pointer in `README.md` that the study leaves them to the spec).

#### `SHOULD_FIX` 2 — `closing::unapproved` can be silently cleared by an unrelated `ADOPT` op
- **Evidence:** [closing.rs](experiments/adoption-model/src/closing.rs#L89-L96), [findings.rs](experiments/adoption-model/src/findings.rs#L192), [README.md](docs/research/2026-12-22-adoption-model/README.md#L122-L126).
- **History:** `A` writes `12` and deletes `1` (`gone`); `Q` adopts both (`ab2`). `D` (no `ADOPT`) creates the fork `w = Undo(12)`, `u = Undo(gone)` after `w`, `v = Revert([w])` concurrent with `u`. At `{u, v}`, `MAIN` shows `ab12` and `unapproved` flags `'1'`. Then `P` (with `ADOPT`) signs an **unrelated receipt `R2`** (e.g., for another proposal or document) whose `past(R2)` includes `{u, v}`. Because `approving` checks only `needs(z).covers(Caps::ADOPT)` and `shows(past⁺(R2), '1')` is true even though `shows(past(R2), '1')` was already true, `unapproved` returns `[]` — silently erasing the report.
- **Also missing from `README.md`:** the exact predicate omits (a) `needs(z)` vs `held(signer)`, (b) "not declined" on the proposal `Delete`, (c) `past⁺(z)` vs new-at-`z`, (d) whether `z` must target `'1'`'s doc/branch, and (e) that `findings.rs:192` checks only `h.all()`, not intermediate versions.
- **Smallest repair:** in the report spec, require `¬shows(past(z), c)` (or restrict `z` to ops releasing/keeping `c`'s doc/branch), and state the exact predicate.

#### `SHOULD_FIX` 3 — Minor understatements in `1(a)` and owner questions 1 and 4
- **`Revert` replacing `Decline` on control ops** ([review.rs](experiments/adoption-model/src/review.rs#L93), [control_refusals.rs](experiments/adoption-model/tests/control_refusals.rs#L180-L182)): besides *merge in full* leaving the `Revert` alone, a co-author `A₂`'s redo of `A`'s withdrawal is also classified as `Status::Declined([A₂])` (and could feed disputes), since both stem from `Revert` lacking a refusal bit.
- **Question 4** ([README.md](docs/research/2026-12-22-adoption-model/README.md#L121-L126)): (a) per [DESIGN.md](experiments/adoption-model/DESIGN.md#L155), the adopter is marked *joint* approver when no releasing op kept the piece; (b) "the first ops that showed it" slightly obscures that the cached witness set must include minimal join ops where two concurrent ops made `c` visible; (c) note `48,020` / `828` are end-of-history counts under `unapproved`'s current predicate.
- **Question 1** (`README.md:111-113`): *approval wins* requires changing `C1r`'s rule that an effective `Decline` always hides the piece, not just a dispute flag. Tree places (`73,670` + `13,312` + `432`) and D30 horizon remain embedded rather than standalone owner questions.

#### `NICE_TO_HAVE` 1 — Second fork variant against rule 3
With `TEXT + UNDO_OWN` (e.g. `E` plus `D`), `m = Delete(1)` with `parents = {insert(12)}` (omitting `gone`), `u = Undo(gone)` after `m`, and `v = Undo(m)` concurrent with `u` bypasses rule 3 without undoing the insert. Same two-op fork mechanism, already covered by `unapproved`.

#### `NEEDS_VERIFICATION` — Unsaved counts
[README.md](docs/research/2026-12-22-adoption-model/README.md#L44), [:86](docs/research/2026-12-22-adoption-model/README.md#L86) and [DESIGN.md](experiments/adoption-model/DESIGN.md#L334) cite **`396` and `432`** (sum `828`), **`243,000`**, **`24,000`**, and **`1,901`**, which are not written to `experiments/adoption-model/results/` (`control_refusals.rs` is `#[ignore]` and prints to stdout). `DESIGN.md:311` also cites `7,927,117` for the earlier `19639152d` run vs `7,926,603` in `own-C1ru.md:5`.

---

### 2. Checked and found correct
- **1(a) V1–V4 soundness:** Using v1 `Revert` on the proposal satisfies V1–V4 (`reach` is recursive at [judge.rs](experiments/adoption-model/src/judge.rs#L365-L368), fixing r1's Blocker 1). On `MAIN`, `ADOPT` rule 1 and receipt `edge` computation align with V3.
- **1(b) Repaired rule 3:** [closing.rs](experiments/adoption-model/src/closing.rs#L69-L78) no longer blocks a normal user from undoing their own `Delete` of visible `MAIN` text `c`: `shows(past(m), c)` is true and `m ∈ past(Undo(m))`. Only a crafted `Delete` whose `parents` omit `gone` is refused.
- **2 Impossibility proof:** Holds strictly under its stated hypotheses: `w = Undo(ins)` on `V₀`, `u = Undo(del)` on `V₀ ∪ {w}`, and `v = Revert([w])` on `V₀ ∪ {w}` all share the admitted single-op pasts, yet `{w, u, v}` shows `ab12`. (A rule banning `Revert([w])` whenever a proposal `Delete` targets `w`'s text would block it only by refusing single-intent redo of `w`.)
- **3 Verified numbers:** `48,020` ([release-C1r.md:12](experiments/adoption-model/results/release-C1r.md#L12)), `828` ([release-C1ru.md:14](experiments/adoption-model/results/release-C1ru.md#L14)), `13,312` ([own-C1ru.md:75](experiments/adoption-model/results/own-C1ru.md#L75)), `256` ([own-C1ru.md:32](experiments/adoption-model/results/own-C1ru.md#L32)), `1,313 = 28 + 590 + 315 + 380` and `112 = 5,062,803 − 5,062,691` ([detector-clause.md](experiments/adoption-model/results/detector-clause.md)), `69` mutants ([mutants.py](experiments/adoption-model/mutants.py)), and all six default-tier totals (`96,055`; `86,449`; `86,449`; `100,048`; `2,972,737`, ~34.4× `C1r`; `91,345`).
- **4 Questions 2, 3, 5:** accurate and match the model and `scenarios.md`.

### 3. Not covered
No `cargo`, `git`, or script execution was permitted; tests, `#[ignore]` suites, `mutants.py`, git diffs beyond the supplied bundles, and `results/*.md` reproducibility were not re-run.

