# Deleting old history by three ops of the ledger

> Historical record. For current scope and status see [adr/0028-deleting-old-history.md](../../adr/0028-deleting-old-history.md).

> **Superseded by D167:** a device deletes from itself only ([local-deletion.md](local-deletion.md)). Kept as the record of drafts 2 to 4. Links to the spec mean draft 4, at `6ef4051f8`.

2026-12-29. It checks [the spec's drafts](../../work/5b-cut.md) 2 to 4. Codex modelled draft 2 (`experiments/epoch-model`, `ledger`) until its safety filter ended the run. Claude took over, read the results, wrote draft 3, proved it and searched it (`experiments/cut-search`). A review of draft 3 by Codex was ended by the same filter, after two findings. Gemini (`gemini-helium-high`) then reviewed all of it, [below](#the-review-of-draft-3). It then looked again at the repairs, and found two more. Their repair had no third look.

## Draft 2 does not hold

It had the same three ops. A member that had answered let everything wait that did not cover X, answered one ask at a time, and an ask could *replace* that of a revoked key. Each history is a test of the model, in `tests/in_ledger.rs` if nothing else is said.

| What happens | Test |
|---|---|
| **Taken back, then given again.** A's cut arrives after B's ask replaced A's. An edit that is shown becomes late, and comes back with B's cut, for which the deleted ops are needed again | `replacement_late_old_end_before_and_after_the_new_end` |
| **A new device.** It gets its grant between ask and cut, from somebody who does not tell it of the ask. Its first edit is late | `omitted_grant_is_invisible_even_to_an_honest_asker` |
| **A standstill.** An old edit of a device that was offline waits at the server, which has answered. So does that device's answer, which names the edit. It never reaches the one who asked | `staged_closure_releases_a_waiting_report_but_admitted_only_star_stalls` |
| **The same in remote mode:** the outbox cannot be settled before the answer, and waits for a host that has answered | `remote_settlement_can_itself_wait_on_a_promised_host` |
| **32 bytes per op are too few** for names and heights whose past goes through a deleted op, and for an undo between two cuts. A digest of the text alone does not cover them | `ledger_facts.rs` |

**The common cause:** the waiting stood in the wrong place. If a member made an op before its answer, the answer names it. So the op is in V, and nobody has to hold it back. If it made the op after its answer, it can see to it itself that the op covers X. So the rule belongs to signing. Only a removed key gives no answer, and only its ops have to wait. Then no ask excludes another, and nothing has to be replaced.

## The review of draft 3

Four blockers, all checked and right. Draft 4 closes them.

| Finding | Closed by |
|---|---|
| Only grants for `MAIN` had to answer. A key for proposals writes text of d too, so its edit was taken back | Every grant answers |
| A "no" counted as a cut in the rules for late ops and for the end of other asks | "No" only ends its own ask |
| A cut whose start lies in a deleted one cannot be checked any more. So a wrong one was refused by some and taken by others | The start is computed, and no longer written in the cut. One cut counts, the largest |
| A move or a grant that names an op inside the start was taken by those who had it before the cut, and refused by the others | Such an op is late for everybody |

From the smaller ones: the full reach in rules 1 and 3, so that no list for each earlier cut is needed. The host refuses a grant that does not name the open asks. The rules version stays with each op that is still named. Who removes a device asks anew.

**The second look** found the four closed, and two new blockers:

- Rule 4 asked only an undo to name the cut, and not a redo. A redo after a second cut could be late. The program had it right, the text not.
- Rule 5 let a host take a grant that knew neither an ask that was over nor its cut. The new device could then write on an old copy. Now the grant has to know the cut too, and it leaves the owner's program only to its own host. `by_hand.py` has the history (`after_cut`).

It also named hypotheses that both lemmas used silently. They are in the text now.

## Why draft 4 holds

Members keep the rules of §4. Removed ones may not know yet that they are. A grant comes into the repository through the host of a member that is not removed. In both lemmas the member that shows or takes something is not removed, neither now nor in the past of the ask, and each cut spoken of stands.

**Lemma 1.** *Let c be a cut for the ask a that has all answers and stands, V = L(c) and C its start. Every text op o ∉ V that a member shows covers C. If c ∉ L(o), its full reach does not touch C.*

If the signer of o had taken c, then o covers C, and names c if it is an undo or a redo (rule 4). Now let it not have taken c. Then a was not over for it by c. It was not over by the cut c″ of another ask either: this would leave out c, by the answer that is missing in L(c″), and c stands.

Let g be the grant under which o was signed.

1. **g is needed for a.** Then V holds an answer p by the key of g, with g not revoked in L(p). If o came before p, then p names it, unless o waited at its own signer. It waits there only for an ask b by which g is revoked. That ask was taken, so p names it, and g is revoked in L(p), a contradiction. So o would be in V. Hence o came after p, and rule 1 held for it, with C ⊆ X. The key that asked has p = c, so it had taken c.
2. **g has a in its past.** Rule 1 holds for its key from the first day.
3. **g ∉ V, and g does not have a in its past.** This cannot be. Take the grant g′ of the host that took g from the owner's program (rule 5). If g′ is needed, then the host took g before its answer, and g is in V, or after it. Then g has a in its past, or c, if a was over by then, and with c also a. If g′ has a in its past, so has g. Else go on with the host that took g′. It was created earlier, so this ends, at the latest with the first grant, which is in every past. (That g′ is revoked in L(a) is the open point of §11.)
4. **g is revoked in L(a).** Look at the first member that is not removed and took o. If it had taken c already, rule 3 holds, which is the claim. If it was not bound, its answer names o, or it asked itself and its cut names o, so o ∈ V. If it was bound, it took o because o covers X and does not touch it, or because o is in the past of an op q by somebody who is not removed. The signer of q had taken o before, so this member was not the first. ∎

**Theorem.**

1. *C is safe in all that members show:* inside V by the definition of S, outside by lemma 1.
2. *Nothing shown becomes late,* by 1.
3. *The starts of two valid cuts contain each other.* Both are safe in the same set. If x ∈ C ∖ C′ and y ∈ C′ ∖ C, then x is before y, and y before x.
4. *Equal ops, equal text.* When no ask is open, a judgement uses only the op, its past and the cut that counts, which is a function of the ops. This needs no member that keeps the rules.

**An ask ends** when all who are needed are online, since an answer waits for nothing. After a removal the next ask ends the old one: the answer that is missing there would come from a revoked grant, so it is late if L(c′) does not hold it.

**Why a grant, and not a key.** The search found that a key which was removed and then got a new grant could complete its old ask without naming what it had signed before. This was one failure in about 88,000 histories. So an answer counts only for grants that are not revoked in its past.

**Lemma 2.** *If a member keeps the rules and has taken the cut c, no cut c′ with all answers leaves c out later, unless a program that breaks the rules has passed something on.* Let c′ leave out c by the op e, which is c or in its past: e ∉ L(c′), and its grant is revoked in the past of the ask a′. The member has answered a′, or is bound by it from its first day, since c′ has all answers. If it had taken e before, then e ∈ L(c′). If it took e later, then a′ was over, or e was in the past of an op by somebody who is not removed. That one had taken e, and the same holds for it, at an earlier time. If a′ was over by c′ itself, then e is late by rule 3, and the member did not take it. If a′ was over by the cut c″ of another ask a″, then a grant g that a′ needs is revoked in L(a″) and not answered in L(c″). The answer for g in L(c′) is not in L(c″). It was signed under a grant that is revoked in L(a″): a key with another, good grant has answered a″ too, and what it signs after that knows the removal of g and does not answer for g. So c″ leaves out c′. By the same argument, for a cut that the member took earlier, c″ stands. This holds for every c′ that leaves out c, so c stands.

**Two cuts that leave out each other** have no member in common that has answered both. Its later answer would know both removals, and a cut whose own grant is revoked in its past is invalid.

## The search

`search.py` plays random histories: three to five devices with up to six keys, one device with two of them. Edits on current and on old copies, and undo. Up to four asks at once. Removal, a new grant, new devices. Delivery between any two or through one server, also in part.

After every step it checks for each device that is not removed: nothing shown is taken back, starts only grow and contain each other, no cut stops counting, and the start is safe by the definition itself. Then all go online. Every ask has to end, nothing may wait, equal ops have to give equal answers, and only ops of removed grants may be late.

- **With all rules:** 70,615 histories of draft 4 with 23,627 cuts that delete something. No failure. (Draft 3: 87,946 histories, none.)
- **With one rule off,** each fails:
  - in the search `reach`, `over`, `witness`, `sign-undo`, `names-all` and `duty`,
  - in `by_hand.py` `sign-base`, `duty`, `strict`, `removed` (twice), `revoked-in-ask` and `grant-names` (twice),
  - `same-grant` with seed 5006917 of draft 3's program.

**Not covered:** the facts of §7 (the program keeps all ops and only judges by the start), ops that name one inside the start, several documents, names, the tree and repair with the rows of §7, size limits, a crash between two writes, and members that break the rules.
