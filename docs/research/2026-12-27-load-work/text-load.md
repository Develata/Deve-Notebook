# One move of a text's walker without cascades

> Historical record. For current scope and status see [work/2-p5.md](../../work/2-p5.md).

Proof of Theorem 10 of the [record](README.md), with its definitions and marks. Status **plausible_but_unaccepted**. A
second model family read the order of the three steps and found it to hold. The theorem is about one move between two
versions. What it may mean for a whole load is in §7 of the record, and is not proved.

**Theorem 10 [P, C].** Let the walker stand at the version `P` and be wanted at `W`, both closed under parents, with
the undone primaries `U_P ⊆ P` and `U_W ⊆ W`. Do, in this order:

1. *show* the ops of `U_P ∖ U_W`;
2. *shift*: retreat the primaries of `P ∖ W` from the newest back, then advance those of `W ∖ P` from the oldest on;
3. *hide* the ops of `U_W ∖ U_P`.

No step meets a state that the walker refuses, and at the end it stands at `W` with `U_W` undone. The move shifts each
op at most once, flips each at most once, and visits the ranges of each delete at most twice.

*Proof.* The walker cannot shift an undone op, retreat a character that a live delete still hides, or flip an op that
is absent. (1) The ops shown are in `P`, so present. The undone ops are now `U_P ∩ U_W ⊆ P ∩ W`. (2) None of the ops
shifted is in `P ∩ W`, so none is undone. A delete that hides a character `c` has `c` in its past. When `c` retreats,
such a delete is not in `W`, else `c` would be, so it has retreated already. When `c` advances, the delete is not in
`P`, else `c` would be, and it is not back yet. (3) The ops hidden are in `W`, so present. Now ops and bits are those
of `W`. Each shown, hidden or shifted delete changes the count of its own exact targets, which are present, so the
counts are right too. Steps 1 and 3 flip disjoint sets, so an op flips once at most, and a delete that flips and
shifts has its ranges visited twice. ∎

`U_W` comes from one pass of Theorem 9 over the graph below `W`. The effect version holds every op that has arrived, so
there only steps 1 and 3 occur.

Both other orders fail on `x`, its undo, and an unrelated root: shifting first retreats the undone `x`, and hiding
before the shift, on the way back, hides an `x` that is absent [C, controls]. [`moves.py`](moves.py) checks every op,
bit and count of both versions after every event, on 150 histories with deletes and reverts.
