# The undone ops and a tree's undo state by one pass

> Historical record. For current scope and status see [work/2-p5.md](../../work/2-p5.md).

Proofs of Theorems 9 and 12 of the [record](README.md), with its definitions and marks. Status
**plausible_but_unaccepted**. A second model family found the induction of both to hold. It had not seen the present
wording of the costs.

## Theorem 9: the undone ops

For 64 keys at a time keep one word per event. Go through the events backwards. At `v`: if `v` is a primary of a key
in the batch and its word has that key's bit, `v` is undone. If `v` is an effective undo, set the bit of its key. Then
OR the word into each parent's. Before this, find the effective controls by one pass backwards over the target lists.

**Theorem 9 [P, C].** This finds the undone ops in `n + g + s + (n+E)·⌈s/64⌉` units, with no index question and no
cover. A unit is one event, link, target or key, handled in a bounded number of steps on words, the clearing of its
word included. The scratch space is 8 bytes per event for the words and two bits per event.

*Proof.* When `v` is read all its children are done. By induction its word has bit `K` iff some effective undo of `K`
has `v` in its past: such an undo is a child of `v` or lies above one. For a primary of `K` this is the definition of
undone. The first scan reads each event and each listed target once and collects the `s` keys; it runs also when there
is no undo. Each batch reads each event and each link once. ∎

An OR may count a path twice without harm. A sum may not.

*Numbering, charged apart.* The pass wants events, parents and targets as numbers, and for each primary and undo the
number of its key. No store has all of this at hand. The tree names events by ID in ordered maps, so a load would
number them as they come: `n + E + g` map lookups, and 4 bytes for each until the load ends. The text store numbers
events and links each primary to the one before it of the same key (`intent_prev`), so one pass over the events
numbers the keys. For a stored undo the key is read off the newest op of its cover. That is order `n` steps and 4
bytes per event.

## Theorem 12: the state of a tree

**Theorem 12 [P, C].** For a **tree** the events in order of arrival are enough to find every stored cover form and
the number of effective undos on each move: the undo state that a load leaves today. It takes one backward pass per 64
*undos*, no index question for a cover, and order

    (n + E)·⌈U/64⌉ + (n + E + g)·log n

steps on words of 64 bits, placement apart. This is an order. No constant is claimed.

*Proof.* Give each undo of a batch one bit, whatever its key. Go back from the newest of them to the oldest op of
their keys. At `v`, set the bit of `v` if it is in the batch, then OR its word into those of its parents. When `v` is
read, bit `j` says that `v` is `u_j` or in its past, by the induction of Theorem 9: a path towards the past never
comes back into the window. So the ops of the key of `u_j` that carry bit `j` are `C(u_j)`. An op's word, cut down to
the effective undos of its own key, has one bit for each of them that covers the op, so its population count adds to
the op's number. The sizes are the sums of the columns. The first op and the last op of a column are where its bit is
met first and last in the key's order.

*Cost.* A batch clears its words, reads each event and link once and each op of its keys a bounded number of times:
order `n + E`. Carry-save adders take the column sums in at most one step per word read, and leave them in at most two
words on each of order `log n` levels, so reading the sums costs order `log n` for each undo. The second term holds
these reads, the sorting, and the numbering by ordered maps. The stored lists hold at most 8 ops per undo. ∎

[`restore.py`](restore.py) finds the forms and numbers of the tree of `literal.py` on 918 loads [C]. It counts events,
links, targets, words cleared, words read for ops and for column sums, and adders. It does not count sorting, map
lookups or the writing of the lists.

**Against today's questions [C].** `m` moves and `m` undos, questions of today and units of `restore.py`:

| | `m` = 64 | 128 | 256 |
|---|---:|---:|---:|
| Fork, one intent | 4,159 and 1,144 | 16,511 and 3,374 | 65,791 and 10,840 |
| Line, one intent | 64 and 1,144 | 128 and 3,374 | 256 and 10,840 |
| Line, `m` intents | 64 and 1,208 | 128 and 2,801 | 256 and 7,139 |

A question and a unit are not the same work. The table shows the growth: on a line today's way is linear and the pass
is not.
