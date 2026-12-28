# Why a limit on ops does not bound a load

> Historical record. For current scope and status see [work/2-p5.md](../../work/2-p5.md).

Proof of Theorem 11 of the [record](README.md), with its definitions and marks. Status **plausible_but_unaccepted**. A
second model family found the proof to hold and the conclusion to need two more premises, which are here now and
unread since: one undo that is admitted, and any number of siblings.

*Admitted* is meant as in `5-sync.md`: the op enters the log and the load. Recorded, parked or held is less. The
*ledger past* of an op is everything reached over its parents and `auth_deps`. Take the class of rules that

1. decide each op when all its dependencies are decided, from the ops seen so far and a state fixed beforehand,
   without chance or clock;
2. never change a verdict;
3. admit the same set in every order that delivers dependencies first;
4. are symmetric: swapping the IDs and own intents of two ops that are else equal and have the same dependencies, in
   the whole input, swaps their verdicts and changes no other.

**Theorem 11 [P, C].** For a rule with 1 to 3 the verdict on `x` depends on `x` and its ledger past alone. If it also
has 4, then of any number of ops that differ only in ID and own intent it admits all or none.

*Proof.* One order delivers the ledger past of `x`, then `x`, then the rest. The verdict on `x` is given when only
those are seen, it stays, and by 3 it is the verdict in every order. Let `x, y` be two such ops. They have the same
ledger past, which contains neither. In the order "past, `x`" the rule sees the image under the swap of the order
"past, `y`", so by 4 the verdicts agree. ∎

**Consequence.** Let such a rule admit one undo of `m` admitted ops. Its author can make any number `k` of siblings
that differ from it only in ID and own intent. The rule admits them all, with `km` pairs. So it bounds one op and not
a load.

**Without 3, 4 or the admitted undo the consequence fails.** A rule that refuses every undo has 1 to 4 and bounds the
pairs. A list of 100 IDs fixed beforehand has 1 to 3, not 4, and bounds every load [C, control]. A budget on the
running total has 1, 2 and 4, not 3: it bounds a load and picks the winners by arrival [C, control]. Whether 1 and 2
are needed is not shown. A limit on the stored set, "a target whose graph is over `f` is not loaded", is no rule of
this class, since it may retract.

A limit on who may write bounds the authors, not what one of them forks. A limit on the past of an op is in the class:
it bounds a line, not a fork.

*For a limit on the stored set.* `n`, `E`, `g` and `Σ M_K U_K` are cheap to find, and they never fall when a graph
grows. An `f` without that property can open a closed target again: three roots have `2n − E = 6`, and with their join
5. No cheap way to the exact number `c` of covered pairs is known.
