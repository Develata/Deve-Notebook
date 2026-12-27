# A cheaper load of a text

Proofs of Theorems 10 and 14 of the [record](README.md), with its definitions and marks. Status
**plausible_but_unaccepted**. This is the text half of policy A. It is not recommended yet and needs a spec of its
own. § numbers and the other theorems are those of the record.

Three changes, each proved apart.

1. **Keep the walker.** Once more events have been replayed than have arrived, rebuild once more from the empty
   version and do not drop the walker until the load ends. Replay was at most `2n` by then and grows by `n` at most,
   so shifts are of order `n²` [P, C]. The fast path for an op on top of everything is off from then on, since it
   would leave the walker behind. I expect no ordinary load to get there [J].
2. **Sweep in place of the cascade.** When a move shifts a control, or a control arrives, find the undone ops of the
   wanted version by §4.1 of the record. Then *show* what is undone now and not there, *shift* the ops, and *hide*
   what is undone there and not now, in this order.
3. **Only when it pays.** Run today's cascades with one meter over the *whole load*. Each event, also one that a
   rebuild replays, first adds to an allowance the price of the sweeps it would take: one if its move shifts a
   control, two if it is a control, each at Theorem 9's bound for the graph so far. A cascade pays one unit per entry
   and per link. When a unit would go over the allowance, stop, drop all counts, and sweep from there on (Theorem 14).

**Theorem 10 [P, C].** With one walker from the empty version and change 2, a text load takes at most `2n·(n + g + s +
(n+E)·⌈s/64⌉)` units, `2n²` flips and `n²/2` shifts. With change 1 in its place all keep their order.

*Proof.* First the order. Let the walker stand at the version `P` and be wanted at `W`, both closed under parents,
with undone sets `U_P ⊆ P` and `U_W ⊆ W`. The walker cannot shift an undone op, retreat a character that a live delete
still hides, or flip an op that is absent. (1) Show `U_P∖U_W`: these are in `P`. The undone ops are now `U_P ∩ U_W ⊆
P∩W`. (2) Retreat `P∖W` from the newest back, advance `W∖P` from the oldest on. None of these is in `P∩W`, so none is
undone. A delete that hides a character `c` has `c` in its past. When `c` retreats, such a delete is not in `W`, else
`c` would be, so it has retreated already. When `c` advances, it is not in `P`, else `c` would be, and it is not back
yet. (3) Hide `U_W∖U_P`: these are in `W`, and present. Now ops and bits are those of `W`. Each shown, hidden or
shifted delete changes the count of its own exact targets, which are present, so the counts are right too.

A primary moves to the version of its parents and then finds its position. A control needs no position, so the walker
goes straight to its past with the control itself, in one sweep. The effect version holds every op that has arrived,
so there only steps (1) and (3) occur. So each event wants at most two versions, at Theorem 9's price and at most `n`
flips each. Before event `i` the walker shifts at most `i` events. Change 1 adds at most `3n` replayed events, each
with one version and at most `n` shifts. ∎

**Theorem 14 [P, C].** Let `A` be the sum of all allowances, at most the bound of Theorem 10 with change 1, and `q`
the price of one sweep of the whole graph. With changes 1 and 3 the cascades and sweeps of a load cost at most `A +
4q`. A load whose cascades stay within the allowance never sweeps.

*Proof.* Take arrivals and replays as one sequence of steps. Up to the stop, in step `i`, the cascades cost at most
what steps `0` to `i` added. From step `i` on each step sweeps at most what it added. Only step `i` is in both sums,
with at most `2q`. *Recovery:* a cascade changes counts first and gives its flips to the sequence only when it is
complete. So at a stop the sequence shows exactly the version `P'` that the completed shifts lead to, and in the
effect version either all events before this one or this one too, while the counts belong to no version. One sweep at
`P'`, and one for the effect version if the event is a control not yet applied there, give the bits that the sequence
shows: at most `2q`. From them the move goes on as in Theorem 10. ∎

A meter for each cascade alone fails: `k` sibling undos of `k` ops, their join, then `k` turns cost `k` entries in
each cascade and order `k³` in all, where sweeps need order `k²` [C, control]. So does reading the bits off the counts
after a stop [C, control]. The suite, with one walker from the start, stops 1,800 loads at random units, also inside a
cascade [C]. At its end a load must also leave counts, stored covers and the `low` of each control. Theorem 12 does
not give them for a text.

Both wrong orders fail on `x`, its undo, and an unrelated root: shifting first retreats the undone `x`, and hiding
before the shift, on the way back, hides an `x` that is absent [C, controls]. The suite checks every op, bit and count
of both versions after every event, on 150 histories with deletes and reverts.

For few keys and `E = O(n)` Theorem 10 is quadratic, which Theorem 7 says is right up to `n^(o(1))`. On the family of
§2.3 the units fall from degree 5 to 2 for `w = 0` and from 6 to 3 for `w = k`. With the product's limit of 64 and
covers of 65 ops, `w = 0`: 478,296, 6,763,824 and 115,031,136 links today at `k` = 8, 16, 32, against 11,234, 28,754
and 81,650 units [C]. A unit there is an event, a link, a key or a target, so the two columns are not the same
operation.
