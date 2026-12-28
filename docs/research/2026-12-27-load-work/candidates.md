# Other ways to find or keep covers

> Historical record. For current scope and status see [work/2-p5.md](../../work/2-p5.md).

Belongs to §4 of the [record](README.md), with its definitions and marks. All of this is about covers alone. None of
it says anything about the ranges of deletes in a text, and none bounds a load.

| Candidate | Bound | Broken by | Memory | The index, and one that errs |
|---|---|---|---|---|
| One pass backwards | Theorems 9, 12 | many keys or undos: factors `s/64`, `U/64` | 8 bytes per event | needs Q1; the index answers only for targets of `Revert`s |
| Share by (key, same parents) | one selection per group | distinct parents: three chains, all groups single | one map | skipped questions; a wrong representative spreads to its siblings |
| Persistent union, disjoint parts, else fall back | `O(n+E)` nodes per key | a diamond: two paths to one op | nodes | needs Q1 |
| Bit set per event | `(n+E)·⌈M_K/64⌉` per key | one key of `n` ops: quadratic | `n·M_K/8` bytes | needs Q1 |
| Compressed cover: runs of its key's list | `Σ` runs over the undos | two chains that arrive in turn: `M_K/2` runs each | the runs | needs Q1 to build without questions; the stored length still finds a wrong run |
| Undos that differ by little: edits from one parent or base | the edits | parity blocks: order `n²` edits, whatever the bases (below) | the edits, or each chain of them | needs Q1; an error spreads along the chain |
| Compressed cover: rank on `h` chains | `O(h(n+E))` | an antichain, many keys | `O(n)` per chain | needs Q1 |

## Lower bounds for a named class only

- **Writing out every cover** costs `c` steps, up to `n²/4` on a line [P]. This says nothing about algorithms that do
  not write them out.
- **Covers stored as edits of single IDs**, each cover from any one other set, auxiliary sets allowed, cost order `n²`
  [P, C]. *Proof.* Let `m ≥ 4` be a power of two. Take `m` chains of `m` ops of one key. For each non-zero bit vector
  `y` join the chains `x` with `x·y` odd, by a binary tree of unrelated ops. Do this twice. An undo on each pair of
  joins gives `(m−1)²` covers with `n` and `E` of order `m²`. Two different masks differ on half the chains, so two
  covers differ in at least `m²/2` ops. A connected set of edits, walked twice, passes all `(m−1)²` covers, so it has
  order `m⁴` edits. ∎ A shared *union* is outside the class: it is linear on this family.
- **Asking only the index:** no superlinear bound is claimed. Repeating every old question is needed only if each
  one's failure must reach the caller. D119 asks for a right answer or an error, not for that.
