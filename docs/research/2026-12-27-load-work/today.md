# What a load costs today: proofs

> Historical record. For current scope and status see [work/2-p5.md](../../work/2-p5.md).

Proofs of Theorems 1, 3, 4, 5 and 13 and of Lemma 2 of the [record](README.md), with its definitions and marks. A
second model family found them to hold, Theorem 4 once the one rebuild without rounds is named, as it is now.

## Upper bounds

**Theorem 1 [P, C].** For `TreeLoad`, in every order of arrival,

    Q ≤ g + Σ_K M_K·U_K + U − s,    V ≤ U·E,
    moves filtered ≤ Σ_K M_K·U_K,   listers read in settle ≤ g.

`V` is a function of the graph alone.

*Proof.* A `Revert` asks once per target. An undo asks at most once about the newest earlier undo of its key, and the
first undo of a key has none. It asks at most once about each earlier move of its key. `settle` runs after all events
are recorded, visits each control once, and reads each lister entry at most once. It recovers each effective undo at
most once. The walk expands an event once, so each pop is a distinct parent link. The stored form, the test "is a
prefix" and the walk depend on the final sorted lists only. ∎

**Lemma 2 [P, C].** In one `propagate` each control contributes at most once. So it reads at most `c + g` entries and
at most `U` stored covers.

*Proof.* The heap gives indices in descending order. Handling `t` pushes only targets of `t`, which are smaller. So
all listers of `t` are handled before `t`, `t` is handled once, and it contributes only if its bit changed. ∎

**Theorem 3 [P, C].** Let `P_i = i(i+1)/2 + i + 2`. A text load makes at most `Σ P_i ≈ n³/6` propagations, about
`n³/6` shifts, and

    L ≤ (c+g)·Σ P_i,     V ≤ E·Σ i·P_i ≈ n⁴E/8.

*Proof.* Event `i` causes at most one rebuild. It replays events `j < i`. The move before `j` shifts each earlier
event at most once, since `diff` takes the symmetric difference, and `j` itself propagates once. That is at most
`Σ_{j<i}(j+1) = i(i+1)/2`. The move to the parents of `e_i` adds at most `i`, and `e_i` at most two, for the effect
and the prepare version. By Lemma 2 each propagation reads at most `i` covers, each at most `E` links. ∎

## Theorem 4: a text with undo

Take `k ≥ 2`, `b ≥ 65`, `w ≥ 0`. Deliver, in this order: an isolated insert `z` of key 0; a chain of `b` inserts of
key 0 starting at `a`; two complete layers of width `w` (if `w > 0`); a chain of `k` other inserts with tip `p`; undos
`u_1 … u_k` of key 0, each with parent `p`; reverts `r_1, …, r_k`, where `r_i` lists `u_i` and `r_(i−1)` and has them
as parents; `k` inserts in turn on the tips of `z` and `r_k`; `k` rounds of an insert joining both tips and an insert
with parent `a`, which are the next two tips. Put `d = w² + 2w − 1`, or 0 for `w = 0`. Then `n = b + 6k + 1 + 2w`,
`E = b + 8k − 2 + d`, `c = bk`.

**Theorem 4 [P].** `V ≥ (b+k+d)·k⁴/2`. For `b = 65` and `w = ⌊k^(α/2)⌋` with `1 ≤ α ≤ 2` the history has `n = Θ(k)`,
`E = Θ(n^α)` and `V = Θ(n⁴E)`: degree 5 in `n` for `α = 1`, degree 6 for `α = 2`. In `σ` the case `w = 0` has degree 5
and `w = k` only 3.

*Proof.* (i) *Each read costs `b+k+d` links.* Every cover is the `b` inserts of the chain. The key's first op is `z`,
so no cover is a prefix and each read walks. From `p` down to `a` it pops one link per chain event, so `b + k`. The
layers add `w + w² + w − 1`.

(ii) *A crossing reads `S = k + k(k+1)/2` covers.* A crossing moves the prepare version from one without controls to
one with all of them. It advances in arrival order. Each `u_i` contributes its cover: `k` reads. Before `r_i` is
advanced, `u_i` and `r_(i−1)` are effective, `u_(i−1)` and `r_(i−2)` are not, and so on in turn, by induction.
Advancing `r_i` turns `u_i` and `r_(i−1)` off. That frees `u_(i−1)` and `r_(i−2)`, which turn on, and so on down. So
all of `u_1 … u_i` change: `i` reads. The way back undoes the same steps.

(iii) *Each round makes at least `k` crossings.* The join is the only tip, so the walker is dropped. The next insert
has parent `a`, whose past lacks `z`. `z` came first, so no non-empty prefix of the arrivals lies in that past, and
the walker is rebuilt from the empty version. The replay meets the `k` inserts that alternate between the branch of
`z`, without controls, and that of `r_k`, with all. Each is a crossing.

Together `k` rounds, `k` crossings, `S ≥ k²/2` reads, `b+k+d` links. ∎

*The exact counts* [P, C]: with `δ = k mod 2` and `B = k(2k+1+δ)`,

    reads R = (k+2+B)·S + 2k²,  V = (b+k+d)·R,  L = b(R+2k) + k²(k+2+B).

Without the rounds one rebuild is left, when the root `a` arrives. It replays `z` and reads no cover. Then
`R = (k+2)·S`, so 20 reads at `k = 2`, and one power is lost. With `b` of order `k`, `L` has degree 5 as well. The
Rust kernels give these numbers [M]. They are integers without a bound; the kernel's counters saturate and came
nowhere near that.

*Range.* The layers need a fan-in of `w`. Bodies stop at 32,768 parents, so for `n → ∞` in the real format `E = O(n)`
and the degree is 5. The degree 6 describes sizes up to `w = 32,768`. A cover needs more than 64 ops to be walked in a
text, more than 8 in a tree.

**The 15.9 s of the study** [P, C for the counts]. The text fork of 12,000 inserts and 12,000 sibling undos has
`V = 0` and `Q = 11,999`. Its cost is `L = (3u−1)m = 431,988,000` and `(2u−1)m = 287,988,000` flips in the prepare
version. No time was attributed to a loop.

## Theorems 5 and 13: a text without undo

**Theorem 5 [P, M].** Drop all controls from the family. The rebuilds alone shift at least `k³` events.

*Proof.* The inserts that hung on `r_k` now hang on `p`, the tip of the chain of `k` inserts. Then as (iii): each
alternation retreats or advances that chain. ∎ Measured on the kernel: 18,281, 141,265, 1,110,945 and 8,812,353 shifts
at 66, 130, 258 and 514 events.

**Theorem 13 [P, C, M].** Let `ρ` be the number of character ranges stored for all deletes. Today a text without
controls visits at most order `n²ρ ≤ n⁴` of them, and a history of order `n` events and links reaches that order.

*Proof.* Each shift of a delete visits each of its ranges (`count_targets`), and one move shifts it once. There are
order `n²` moves, since each event replays at most the ones before it once (Theorem 3), and order `n` ranges per
delete. For the family take an unrelated root, `m` inserts at the front of the line, `m` sibling deletes of all of
them, their join, then `m` turns between the join and the root. A record never spans two ops, so each delete has `m`
ranges and each turn visits `m²` of them: order `m³`. Then `m` rounds as above replay all turns: order `m⁴`. ∎
Counted: 9,648, 143,072 and 2,194,368 visits at `m` = 8, 16, 32. The kernel makes the same number of shifts [M].

## Why small sizes mislead

| Work | Proved degree in `k` | Fitted at small sizes |
|---|---:|---:|
| Text `V`, `w = 0`: `b = 65`, `k` = 12…48; `b = 4`, `k` = 8…32 | 5 | 4.11; 4.54 |
| Text `V`, `w = k`: the same | 6 | 5.51; 5.56 |
| Text `V` without rounds, `b = 65`; `L` with `b = 8k` | 4; 5 | 3.08; 4.82 |
| Tree `V`, `b = 65` / `b = 4`: `w = 0`; `w = k` | 2; 3 | 1.28 / 1.79; 2.68 / 2.81 |
| Without undo: shifts, `k` = 8…32; ranges visited | 3; 4 | 2.92; 3.94 |
| `Q`: siblings' misses; `L`: line, siblings; lister shifts | 2; 2, 2; 3 | 1.96; 2.00, 2.02; 3.05 |

Rows with `b = 4` lower both limits on lists to 3, so that small sizes show the degree. In the product such a cover
costs no link at all. The factor `b + k + d` hides behind the constant `b`. The slope of the exact `V` from `k` to
`2k` is 3.48 at 4, 4.45 at 48, 4.95 at 1000 and 5.00 at 10,000 for `w = 0`, and 4.13, 5.87, 5.99, 6.00 for `w = k`.
The proof carries the exponent. A fit at these sizes alone would give one power too few.
