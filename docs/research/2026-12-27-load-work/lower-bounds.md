# Lower bounds for a load, under hardness hypotheses

Proofs of Theorems 6 to 8 of the [record](README.md), with its definitions and marks. Status
**plausible_but_unaccepted**. No bound on an algorithm, no recommendation and no question to the owner rests on them:
they say only how far an improvement can go. [`verify.py`](verify.py) runs each reduction on 300 random instances.

*Model.* A word RAM with words of `O(log N)` bits for inputs of size `N`, randomized algorithms allowed. IDs, counters
and body sizes grow with the input. The real format has fixed widths and caps, so these theorems speak about the
method at any scale, not about one binary.

**(OV)** Given sets `A, B` of `N` vectors in `{0,1}^d` with `d = ω(log N)`, no algorithm decides in time
`N^(2−ε)·poly(d)`, for any `ε > 0`, whether some `a ∈ A`, `b ∈ B` have `a·b = 0`. This is Hypothesis 4 for `k = 2` in
[Vassilevska Williams' survey](https://people.csail.mit.edu/virgi/eccentri.pdf). Its Theorem 3.1, due to R. Williams
(2005), derives it from the strong exponential time hypothesis (SETH).

*First steps for both reductions,* in time `O(Nd)`. Drop every coordinate that no `b` has. It is 0 in each product, so
the answer stays. If some `a` is then zero, the answer is yes. Else every `a` meets some `b`.

**Theorem 6 [P, conditional; C].** Under (OV) no algorithm computes the sizes of all covers, or how many undos cover
each op, in `O((n+E)^(2−ε))`, even with two parents per event.

*Proof.* After the first steps: one op of key 0 per `b`; one other op per coordinate `i`, over the `b` with `b_i = 1`;
one `Undo(0)` per `a`, over the coordinates with `a_i = 1`. "Over" a list means: join its ops two by two with fresh
unrelated ops until at most two are left, and take these as parents. No joins are shared, so nothing else gets into a
past. Then `C(u_a)` is the set of `b` with `a·b ≠ 0`. It is not empty, so the history is valid. An orthogonal pair
exists iff some size is below `N`, iff some count is below the size of `A`. A list of length `ℓ` costs fewer than `ℓ`
joins, so `n + E = O(Nd)`, and `(Nd)^(2−ε)` is `N^(2−ε)·poly(d)`. ∎

Borassi ([arXiv 1602.02129](https://arxiv.org/abs/1602.02129)) has a similar theorem for reachability counts in
acyclic graphs, from SETH. Nothing here rests on it. Consequence: **no** representation of covers, shared, persistent
or compressed, can give today's tree state (`Counted.len`, `undone_by`) in near-linear time. Theorem 12 pays that
price with the factor 1/64.

**Theorem 7 [P, conditional; C, M].** Under (OV) no algorithm computes the final text of a history without any undo in
`O((n+E)^(2−ε))`. This holds for any rule that leaves each character between the two its author saw.

*Proof.* After the first steps: a chain of inserts gives `N` characters of padding, each insert within the size of a
body. Each `b` inserts one character before the padding. Each coordinate, over the `b` with `b_i = 1`, inserts one
after it. Each `a`, over its coordinates, inserts one character at position `N`. Here a join of two ops is an insert
at position 0 with both as parents, followed by its deletion, and the delete is the output. Whoever has the delete in
its past has the insert too, so a join changes nobody's visible text. So `a` sees `t` characters of `B`, where `1 ≤ t
≤ N` counts the `b` it meets, then the padding, then the characters of coordinates. If `t < N`, its character lands
between the padding characters `N−t−1` and `N−t` (counted from 0). If `t = N`, it lands after the last character of
`B` it saw and before the padding. Of the characters left at the end only those of `A` go into these gaps. One pass
over the final text, of order `N` characters, reads off all `t`. Events and links are `O(Nd)`. ∎ The Rust kernel gives
the right `t` for 1,986 vectors in 400 such texts [M].

**Theorem 8 [P, conditional; C].** With many keys, no algorithm tells which ops are undone in `O((n+E)^(4/3−ε))`, if
the 3SUM or the APSP hypothesis holds for randomized algorithms.

*Proof.* The source is All-Edges Sparse Triangle: given a graph with `m` edges, tell for each edge whether it lies in
a triangle. By Corollary 3.9 of [Vassilevska Williams and Xu](https://arxiv.org/abs/2007.09318) it has no
`O(m^(4/3−ε))` algorithm under the Exact Triangle hypothesis, which either of the two implies, as they state (from
3SUM first by Pătraşcu, 2010). Their reduction is randomized.

Drop isolated vertices, so there are at most `2m`. For each edge and each of its two directions `(v, x)` make a key of
its own with two primaries, `f` and `f'`. Make ops `c_y` over the `f(x, y)` of the neighbours `x` of `y`, then `b_y`
over the `c` of the neighbours of `y`, then `a_v` over the `b` of the neighbours of `v`, joins as in Theorem 6. An
undo of the key of `(v, x)` has the parents `a_v` and `f'(v, x)`, so it covers something. Its past holds `f(v, x)` iff
there are `y ~ v` and `z ~ y` with `z = x`, that is iff `v, y, x` is a triangle. So `f(v, x)` is undone iff the edge
lies in a triangle. All lists together have length `O(m)`, so `n + E = O(m)`. ∎

Between `4/3` and the bound of Theorem 9 for many keys there is a gap.
