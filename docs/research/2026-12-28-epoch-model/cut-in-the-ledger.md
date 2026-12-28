# Deleting old history by three ops of the ledger

2026-12-29. It checks [the spec's drafts](../../work/5b-cut.md) 2 and 3. Codex modelled draft 2 (`experiments/epoch-model`, `ledger`) until its safety filter ended the run. Claude took over, read the results, wrote draft 3, proved it and searched it (`experiments/cut-search`). A review of draft 3 by Codex was ended by the same filter. Until then it had found two gaps, which are closed in the text: S(X, V) did not exist when a larger cut had come before a smaller ask, and lists of intents for each cut depended on the order in which two cuts arrived. **A whole review by the other model family is still owed.**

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

## Why draft 3 holds

Members keep the rules of §4. Removed ones may not know yet that they are. Grants are signed by a member that is not removed.

**Lemma 1.** *Let c be a valid cut for the ask a, and V = L(c). Every text op o ∉ V that a member shows, and that does not know c, covers X and does not reach into X.*

Let g be the grant under which o was signed.

1. **g is needed for a.** Then V holds an answer p by the key of g, with g not revoked in L(p). If o came before p, then p names it, unless o waited at its own signer. It waits there only for an ask b by which g is revoked. That ask was taken, so p names it, and g is revoked in L(p), a contradiction. So o would be in V. Hence o came after p, and rule 1 held for it.
2. **g has a in its past.** Rule 1 holds for its key from the first day.
3. **g ∉ V, and g does not have a in its past.** This cannot be. Take the grant g′ of the member that signed g. If g′ is needed, then g came before that answer and is in V, or after it and has a in its past. If g′ has a in its past, so has g. Else go on with the grant of the member that signed g′. The first grant is in every past.
4. **g is revoked in L(a).** Look at the first member that is not removed and took o. If it was not bound, its answer names o, or it asked itself and its cut names o, so o ∈ V. If it was bound, it took o because o covers X, or because o is in the past of an op q by somebody who is not removed. The signer of q had taken o before, so this member was not the first. ∎

**Theorem.**

1. *C is safe in all that members show:* inside V by the definition of S, outside by lemma 1, since C ⊆ X.
2. *Nothing shown becomes late,* by 1.
3. *The starts of two valid cuts contain each other.* Both are safe in the same set. If x ∈ C ∖ C′ and y ∈ C′ ∖ C, then x is before y, and y before x.
4. *Equal ops, equal text.* When no ask is open, a judgement uses only the op, its past and the cuts.

**An ask ends** when all who are needed are online, since an answer waits for nothing. After a removal the next ask ends the old one: the answer that is missing there would come from a revoked grant, so it is late if L(c′) does not hold it.

**Why a grant, and not a key.** The search found that a key which was removed and then got a new grant could complete its old ask without naming what it had signed before. This was one failure in about 88,000 histories. So an answer counts only for grants that are not revoked in its past.

## The search

`search.py` plays random histories: three to five devices with up to six keys, one device with two of them. Edits on current and on old copies, and undo. Up to four asks at once. Removal, a new grant, new devices. Delivery between any two or through one server, also in part.

After every step it checks for each device that is not removed: nothing shown is taken back, starts only grow and contain each other, no cut stops counting, and the start is safe by the definition itself. Then all go online. Every ask has to end, nothing may wait, equal ops have to give equal answers, and only ops of removed grants may be late.

- **With all rules:** 87,946 histories with 34,699 cuts that delete something. No failure.
- **With one rule off,** each fails:
  - in the search `reach`, `over`, `witness`, `sign-undo`, `names-all` and `duty`,
  - in `by_hand.py` `sign-base`, `duty`, `removed` (twice), `revoked-in-ask` and `grant-names`,
  - `same-grant` with seed 5006917.

**Not covered:** the lists of §7 (the program keeps all ops and only judges by the starts), several documents, names, the tree and repair with the rows of §7, size limits, a crash between two writes, and members that break the rules.
