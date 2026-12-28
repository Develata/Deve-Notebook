# P5-0 vectors: the command form's bytes, and owner item 6 (2026-12-16)

> Historical record. For current scope and status see [work/2-p5.md](../../work/2-p5.md).

- **What.** The request and the digest of every durable command at `method_version` 1, with the ops a command builds where a vector names them. The bytes follow S2 §1.4 and §6, with the args table of [2-p5.md](../../work/2-p5.md), "P5-0: bytes, errata and vectors" (owner item 2, signed D56). The set also holds item 12 (b)'s alias-table fingerprints and, in its own file, owner item 6's vectors ("S1 as signed"; P5 spec, "The hidden-order query").
- **Files.**
  - [`gen_vectors.py`](gen_vectors.py) writes [`vectors.json`](vectors.json).
  - [`item6.py`](item6.py), which `gen_vectors.py` imports, writes [`vectors_item6.json`](vectors_item6.json).
- **How it is written.** Both scripts encode from the spec texts alone, with the standard library only (SHA-256 from `hashlib`). They read no Rust code or output.
  - B5's L0 fixture ops ([`../2026-11-24-b5-vectors/vectors.json`](../2026-11-24-b5-vectors/vectors.json)) and S2's vectors ([`../2026-12-02-s2-vectors/vectors.json`](../2026-12-02-s2-vectors/vectors.json)) are read as data.
  - `item6.py` imports S1's record generator ([`../2026-12-05-s1-record-vectors/gen_record_vectors.py`](../2026-12-05-s1-record-vectors/gen_record_vectors.py)) by path, for the record bytes and fingerprints. S1's 19 storage vectors, X2 included, are untouched.
  - Nothing is signed (see `gH` below).
- **Running it.** Run it from the repository root:

  ```bash
  python3 docs/research/2026-12-15-p5-vectors/gen_vectors.py --check
  ```

  - Without `--check` it writes both JSON files.
  - With `--check` it compares both with its output, byte for byte.
  - It refuses to run under `python -O`, which would strip the imported S1 generator's asserts. Its own checks are explicit (`check()`), which `-O` does not remove.

## The stores

Each command vector names the store it is judged in. Every store's admitted ops are closed under their dependencies, which the script checks. The bound author is S2 §1.2's with D121 (4): of the authors of the host key's admitted, unrevoked grants, the only one that a grant names as anything but an external editor.

| Store | Admitted ops | Host key | Its grants | Bound author |
|---|---|---|---|---|
| `store_S` | `g1`, `gH`, `c0`, `t0`, `m1` | `K` | `gH` | `P` |
| `store_S0` | `g1`, `gU`, `g4`, `c0`, `t0`, `m1` | `D1` | `g1` (authors `E`, an external editor, and `P`), `gU` (author `U1`) | none: `AuthorNotBound` |
| `store_S1` | `g1`, `g4`, `c0`, `t0`, `m1` (the earliest `store_S`) | `D1` | `g1` | `P` |
| `store_C6` | `g1`, `c0`, `t0`, `tX`, `g7` | `D4` | `g7` | `U1` |
| `store_C7` | `g1`, `g4`, `c0`, `t0` | `D2` | `g4` | `P` |

**`gH`, a P5 fixture, not one of B5's.** Its fields:

- a root-signed `Grant`, target Repo, branch `MAIN`, intent 3001, with `parents {g1}` (the governance heads, S2 §6.2) and `auth_deps` empty;
- grantee `K` (seed `0x03`), authors `P (person, "P")`, main 1, proposals any, caps all five, lease 0, enrolment none, label `"host"`.

Its body is encoded with B5 §B.4's grant payload. The same encoder re-encodes B5's `g1`, `g2`, `g4` and `g7` byte for byte from their §F fields. The JSON publishes the body (268 bytes) and the `OpId` (`176cb959…`).

**`gU`, the other P5 fixture** (2026-12-26, D121): a second person for `D1`. It has `gH`'s fields but for the grantee `D1` (seed `0x02`), the author `U1 (person, "U1")`, the label `"second"` and the intent 3002. Its body has 271 bytes, and its `OpId` is `13b954bd…`.

**Signing both is left to the tests.** It needs the root key and an Ed25519 signer, and this script uses the standard library only.

`K` is used elsewhere in B5 §F by `g2` and `gB` (as grantee) and by `k1`, `k2`, `k3`, `k4` and `uA` (as signer), none of which is in a `store_*` here. The script checks this over L0's encoded ops only (`g2`, `k1`, `uA`). The other four are read from §F.

## The vectors

Each command vector carries:

- its typed input;
- its store;
- the expected outcome;
- the full request hex, its length and its digest;
- where it builds ops, each op's body, `OpId`, `parents` and `auth_deps`.

| Name | Method | Store | Expected |
|---|---|---|---|
| T1 | `doc.create` | `store_S` | committed: a `Move New Doc` under `ROOT`, signed by `K` under `gH` |
| T2 | `dir.create` | `store_S` | committed. T1's arguments, intent included, except the method and the name. |
| T3 | `tree.rename` | `store_S` | committed |
| T4 | `tree.move` | `store_S` | `NotADirectoryTarget{dst}`, recorded |
| T5 | `tree.delete` | `store_S` | committed |
| T6 | `tree.move` to `TRASH` | `store_S` | committed; a request distinct from T5 |
| T7 | `tree.restore` | `store_S` | `NotTrashedInBase`, recorded |
| C6 | `doc.edit`: B5's `e1` as a command | `store_C6` | committed; the built op is `e1`, byte for byte |
| C7 | `doc.edit`: replace `b` with U+1F642 | `store_C7` | committed: a `Delete` then an `Insert` at 1, both `parents {t0}`, `auth_deps {g4}` |
| C8 | `doc.edit`: insert U+0000 at the end | `store_C7` | committed; U+0000 in text is legal |
| AC1 | `anchor.create`, empty base | `store_S` | committed: `parents` empty, `auth_deps {gH}`, an empty Frontier. It is no longer `AN3`. |
| AC2 | `anchor.create`, base `{t0}` | `store_S` | committed: `auth_deps = max_L({gH, t0}) = {gH, t0}`, Frontier `{t0}`. The JSON lists `t0` first: name arrays follow raw `OpId` order, as the body does. |
| AC3 | `anchor.create`, base `{t0, m1}` | `store_S` | committed: `auth_deps {gH, t0, m1}`, Frontier `{t0, m1}`, a 353-byte body. The only vector whose command base, `B.base`, holds more than one ID; the payload's Frontier repeats it. Both are in raw `OpId` order (`t0` first); the typed input gives them in the other order, so the sort is exercised. Added 2026-12-16 at the owner's request ("三件事按你的建议办"). |
| UN1 | `undo.intent` | `store_S` | committed: `Undo(P, t0)`, `parents {t0}`, `auth_deps {gH}` |
| RD1 | `redo.ops`, an empty set | `store_S` | `InvalidRevert`, recorded |
| AL1 | `branch.alias.put`, no `expected` | `store_S` | committed, with no ops (`gH` covers `B`) |
| AL2 | `branch.alias.put` with `expected` | `store_S` | `AliasChanged`, recorded |
| AL3 | `branch.alias.remove` | `store_S` | `AliasChanged`, recorded |
| NB1 | `doc.create` by `D1`'s session, whose grants name two persons | `store_S0` | `AuthorNotBound`, unrecorded (row 5) |
| DA1 | `doc.create` by `D1`'s session, whose grant names a person and an external editor | `store_S1` | committed: a `Move New Doc` by `P`, signed by `D1` under `g1` |

- **Each vector is judged alone,** from its store's state: the alias table holds no `draft`, and every request ID is fresh.
- **The tree commands (T1–T7) carry no built op.** Their expected outcomes come from S2 §2.5 alone.
- **Changed since the reviewed version.** Every `store_S` vector now runs under `K`/`P`/`gH`. On the earlier setup each one got `AuthorNotBound`, which NB1 now records. The outcomes above were re-derived against S2 §2 and held, except AC1's op, which is no longer `AN3`. T2's intent is now T1's 2001, so T2's digest changed. Every other request is byte-identical to the reviewed version.
- **Changed by D121 (4), 2026-12-26.** An external editor is not a default author, so `g1` alone binds `P`. NB1 keeps its request, its digest and its answer, and `store_S0` gets `gU`. `store_S1` is `store_S0` as it was, and DA1 commits there. No other vector changed.

**Construction checks**, apart from the session vectors. Each builds an op from a typed input, a signer, an author and a grant, with no session binding:

| Name | Input | Result |
|---|---|---|
| CX1 | `D1`/`P`/`g1`, `anchor.create`, base empty, `AN3`'s intent, `"empty"`, `""` | B5's `AN3`, byte for byte |
| CX2 | `D1`/`P`/`g1`, `doc.edit(c0, base {c0}, [(0, 0, "ab")])`, `t0`'s intent | B5's `t0`, byte for byte. Witness `g1` is covered only by witness `c0`. |
| CX3 | CX1 at base `{t0}` | `auth_deps {t0}`, 254 bytes, `OpId` `969f0929e377f383…`, the review's cross-check |
| CX4 | `D1`/`P`/`g1`, `undo.intent(base {t0}, P, t0's intent)`, `uP`'s intent | B5's `uP`, byte for byte. Both witnesses are covered by the parent. |
| CX5 | `K`/`A`/`g2`, branch `B`, `undo.intent(base {k1}, A, a1)`, `uA`'s intent | B5's `uA`, byte for byte: another target intent, a proposal branch, a grant with a branch list |

**Negative cases** come in four groups. Each carries its owning part.

| Group | Names | What | Owner |
|---|---|---|---|
| Not encodable | N1–N7 | Option tag `02`; a trailing byte; a length past the end; a set out of order; a set with a repeat; `method_version` 2; `doc.edit` text `ED A0 80` (invalid UTF-8). Each carries its expected decoder reason, checked against the decoder's. | P5-1's strict decoder; P6 at the wire. A lone `"\uD800"` in JSON is P6's and is not tested here. |
| Legal bytes, other digest | D1–D4, N6 | Another author; another intent; `Some(MAIN)` against `None`; a combining character kept as given; N6's digest against RD1's | P5-0, P5-1 |
| Argument rejections before settlement | X1–X17 | See the table below. Each is checked against the field validator. | P5-6 (typed arguments), P6 (wire) |
| Settlement rejections | RD1 | an empty `redo.ops` set | P5-6 |

The argument rejections:

| Name | Case |
|---|---|
| X1 | `ReservedNode` on `node`, which comes before `name`'s fault |
| X2 | `TRASH` as a node |
| X3 | a slash in a tree name |
| X4 | `..` as a tree name |
| X5 | a 256-byte tree name |
| X6 | an empty anchor name |
| X7 | a 16,385-byte message |
| X8 | `main` as an alias name (`AliasReserved`) |
| X9 | splice starts decreasing |
| X10 | an empty tree name |
| X11 | `.` as a tree name |
| X12 | U+0000 in a tree name |
| X13 | a 256-byte anchor name |
| X14 | `"é" × 128` as a tree name: 256 bytes but 128 scalars |
| X15 | `[(0, 2, ""), (1, 0, "Y")]`: starts increase but the ranges overlap (`SplicesOutOfOrder`) |
| X16 | `"é" × 128` as an anchor name: 256 bytes but 128 scalars |
| X17 | `"é" × 8193` as an anchor message: 16,386 bytes but 8,193 scalars (`MessageTooLong`) |

### Owner item 6 ([`vectors_item6.json`](vectors_item6.json))

Each case gives:

- the document's full order: each character's op, offset, and visibility in `B` and in `C`;
- the splices;
- the ranges, computed from that order;
- the hidden-order query's calls under the P5 spec's trigger;
- the record, encoded by S1's generator.

| Case | `B` → `C` | Ranges | Query calls | `detail_bytes` | Fingerprint |
|---|---|---|---|---|---|
| I6-1, S1's X2 | `abcde` → `abXde`, `X` between `b` and the hidden `c` | `[2,2)`, `[2,3)` | 1 | 34 | `2930633821454dfe…`, S1's published X2 (whole record and chunks) |
| I6-2, the success pair's `C₀` | `abcde` → `abde` | `[2,3)` | 0 | 21 | `a6c25913ec3b1118…`, the review's cross-check |
| I6-3, the mirror | `abcde` → `abXde`, `X` between the hidden `c` and `d` | `[2,3)`, `[3,3)` | 1 | 34 | `433d01350e28c5f4…`, the review's cross-check |
| I6-4, undo-restored `aX` | one `Insert` `aXb`; `B = ab`, `C = aX` | `[1,1)`, `[1,2)` | 1 (skippable: same `Insert`) | 34 | `aad7f57b6cb60010…` |
| I6-5, two splices, one slot | `abcdef` → `aYXf`, `Y` in gap 3, `X` in gap 4 | `(0,[1,3))`, `(1,[3,5))`, `(1,[4,4))` | 1 | 47 | `14003274cfc5e174…` |
| I6-6, hunks sharing anchors | `abc` → `aXc`, no `--merge`, `[(1,0,"Y"), (1,2,"")]` | `(0,[1,1)` gap), `(1,[1,2))`, `(1,[2,2))` | 1 | 1,108 | `3b4cacc85e1915b8…`. `BaseConflict:GapBroken`; all three hunks anchored on `a` and `c`; `X` intrudes in the first hunk only. |

- **I6-1 to I6-3 keep every record field of S1's X2 but the detail,** as the review did.
- **I6-4 to I6-6 have their own fixture labels,** under S1's fixture rule. I6-5's two `Delete`s are listed in build order, splice 1's first.
- **Calibration.** S1's published refusals 3, X1, X9 and X11 are rebuilt by deriving their splices and hunks from a full order, keeping every other field. Each matches S1's record, chunks and fingerprint.

## What the script checks

It exits 0 only if every check below passes. Each is an explicit check, or a strict-decoder error.

- **S2 §1.10's vectors** are reproduced from their inputs: C1–C5 and E1–E4. C1–C5 also decode back to their header and typed input.
- **B5's grant encoding** re-encodes `g1`, `g2`, `g4` and `g7` from their §F fields. Every L0 `OpId` recomputes from its body.
- **Dependency edges** (`parents`, `auth_deps`) are parsed from the B5 bodies and `gH`'s, with no hand-written edge table. Closures, `covers_L` and `max_L` are computed over them.
- **The stores.** Each is closed under dependencies; its bound author is as tabled; only `gH` among `K`'s ops is in any store. In `store_S`, `gH` is the one signing grant for `MAIN` with `TREE`, `ANCHOR` and `UNDO_OWN`, and for branch `B` (the alias put).
- **Every command vector:**
  - decodes strictly back to its typed input, field by field;
  - passes the field validator;
  - has its author equal to its store's bound author, or expects `AuthorNotBound` where none is bound.
- **Every built op** comes from the same typed input as the request:
  - the base's document heads as `parents`;
  - S2 §2.6's minimal `auth_deps`;
  - for an anchor, owner item 3 (g)'s `max_L({grant} ∪ base)`, empty `parents`, and the Frontier as given.

  An `undo.intent`'s target DAG and payload come from its `target_author` and `target_intent`, through the base's ops of that pair visible on the request's branch (S2 §2.4; `MAIN`'s ops and the branch's own). The check: B5's `k1`, on `B`, is a target on `B` and none on `MAIN`, where the request is `EmptyUndo`.

  Name arrays (`parents`, `auth_deps`) list ops in raw `OpId` order, the body's order.

  Each is checked against hand-stated `parents`, `auth_deps` and body length, and against B5's body (C6, CX1, CX2, CX4, CX5) or the review's figures (CX3).
- **Coverage cases.**
  - A witness covered only by a parent: C7 and UN1.
  - Only by another witness: CX2.
  - Both at once: C6.
  - Every witness covered by the parent: CX4 and CX5.
  - A non-empty anchor base: AC2 and CX3.
- **Negative cases.** Not-encodable cases fail the decoder for their stated reason. Each argument rejection decodes back to its header and typed input. Argument rejections get their stated answer from a validator that implements P5-0's field-bounds table in parameter order and reports the first failing field. Boundary values pass both: a 255-byte tree name, `"é" × 127 + "x"`, a 255-byte anchor name, U+0000 in an anchor name, a 16,384-byte message, `"é" × 127 + "x"` as an anchor name with `"é" × 8192` as its message, and touching or shared-point splices.
- **Sensitivity:** no two encodable vectors share a digest.
- **Owner item 6:**
  - every range set equals the hand-derived one written beside its case;
  - X2 equals S1's published record;
  - `C₀` and the mirror equal the review's `detail_bytes` and fingerprint prefixes;
  - the shared-anchor hunks' anchors, intruders, `missing` and `surviving_C` match the hand derivation;
  - the query-call counts match;
  - the calibration holds.

**Negative controls** (2026-12-16). Each is a one-line mutation of a copy of this directory, with B5's, S2's and S1's directories mirrored beside it under a scratch path. `cmp -s` confirmed each mutation was applied. The 25 code mutations were each run in both `--check` and generate mode; with the two `-O` runs and the two JSON edits, that is 54 runs in all, on the committed generator, and each exited 1, with the check named below. The unmutated copy exited 0.

| Mutation | Caught by |
|---|---|
| `minimal_auth_deps` without parent coverage | C7's built op: `auth_deps {c0, g4}`, 309 bytes |
| `minimal_auth_deps` without witness coverage | CX2's built op: `auth_deps {c0, g1}`, 279 bytes |
| The range rule puts a new character in its slot's left gap | I6-3, the mirror: `[2,2)` for `[3,3)` |
| The query is called on every slot | I6-2: one call, 0 expected |
| An intruder listed in every enclosing hunk | I6-6: `X` not in the first hunk only |
| X5's input made legal (255 bytes), expectation kept | the validator: X5 |
| The validator's tree-name bound 255 → 256 | the validator: X5 |
| N1's decoder reason changed | N1's stated reason |
| The decoder returns an empty anchor name | AC1's field-by-field decode |
| C6's typed base `{tX}` | C6's built op is not `e1` |
| AC1's typed base `{t0}` | AC1's built op: `{gH, t0}`, 286 bytes |
| UN1's typed `target_intent` changed to `tX`'s | `undo.intent`: no target in the base |
| The `Undo` payload's target intent hard-wired to `t0`'s | CX5's built op is not `uA`. Before CX5 was added this mutant survived, since every other undo targets `t0`. |
| The anchor's `auth_deps = {grant}` (no `max_L`) | AC2 |
| `store_S`'s host key back to `D1` | `store_S` binds `P` |
| `gH` names `E` and `P` | `gH`'s body length |
| `gH` names `E` instead of `P` (same length) | `store_S` binds `P` |
| A `Delete`'s position off by one | C6's built op is not `e1` |
| `python3 -O` with that broken op | the `-O` refusal at start |
| The same, with the `-O` guard also disabled (two lines) | C6's built op, through `check()` |
| A changed field in either JSON file | `--check`: that file differs |
| Undo targets without the branch filter (the r2 re-review) | `k1` an undo target on `MAIN` |
| The anchor-name bound counted in scalars | the validator: X16 |
| The anchor-message bound counted in scalars | the validator: X17 |
| The decoder returns empty text for a `whole` input (the r2 re-review) | C5 does not decode back |
| The decoder returns a wrong method for X1's `a/b` only (the r2 re-review) | X1 does not decode back (its header) |
| `gH` without `TREE` (the r2 re-review) | `store_S`: no signing grant |
| `gH` with proposals `none` (the r2 re-review) | `store_S`: no signing grant |

**Containment.** Since AC3, the script checks S2 §2.1's containment for every vector whose answer comes after it (every one with a `B` but NB1): each base head admitted in the vector's store and visible on the request's branch. Visibility is B5 §B.3's, for text and tree ops only; a grant has no branch view, so it is never a base head. A first version of AC3 had the base `{gH, t0}` and was refused by the review for that reason (it would answer `UnknownBase`).

**Controls for AC3** (2026-12-16), run the same way. Each mutation ran in `--check` and in generate mode: 8 runs, each exit 1, with the check below; the unmutated copy exited 0. The first three also ran on the generator before AC3 (`c75f22a6a`): 6 runs, each exit 0, so AC3 is what catches them there. M4 has no counterpart before AC3.

| Mutation | Caught by | Before AC3 |
|---|---|---|
| M1: the generator's decoder returns the first ID of a set, after its order check (`return tuple(ids)[:1]`) | AC3's field `B` does not decode back | survived |
| M2: the anchor payload's Frontier keeps the first base ID (`set32(b["base"][:1])`) | AC3's built op: 321 bytes, not 353 | survived |
| M3: the typed base kept in its given order (`tuple(base)` for `tuple(sorted(base))`) | `set32`: not strictly increasing (AC3) | survived |
| M4: AC3 back to the base `{gH, t0}`, with that version's expected op | containment: a base head not admitted and visible (`UnknownBase`) | — |

**On the Rust side** (`crates/deve-model/src/request/command.rs`, SHA-256 `fdc26e5e…6b04e86` before and after both runs): `cargo test --locked -p deve-model --test command_form` exits 101 for each mutation, and `command_form_p5_catalog_vectors` fails on AC3; `command_form_redo_encodes_nonempty_sets_in_raw_order` fails on both too.

| Mutation | AC3's failure |
|---|---|
| The reader keeps the first ID of a set: `Ok(ids.iter().take(1).copied().map(OpId))` | `AC3: decoded typed input` (`command_form.rs:239`) |
| The writer writes the base's first ID only: `self.set32(base.base.len().min(1), base.base.iter().take(1))` | `AC3: request bytes differ` (`command_form.rs:215`) |

## Evidence class

These are Claude's vectors alone, one implementation. The gate is P5-1's Rust encoder, written by Codex, reproducing every vector byte for byte; P5-6 reads owner item 6's set through its own test (P5 spec, P5-0's boundary). The review's figures (C₀, the mirror, CX3) and the study's sample prefixes are cross-checks only.

## Open points

- **Alias-name bounds.** S2 §6.3 names only `main` (`AliasReserved`). P5-0's field-bounds table says "else `InvalidParams` (`InvalidName`)", but no text states which other alias names are invalid: the empty name, a slash, U+0000, or 256 bytes. They are unspecified, and no vector tests them. The validator checks only `main`.
- **The `aX` case's request kind.** The spec fixes its history and the request, a delete of `B`'s `[0, 2)`, but not whether it is a `--merge` commit or a refusal. I6-4 encodes it as a `--merge` commit (tag `0x0004`). Its ranges are the same either way.
- **I6-6 has three hunks, not two.** The spec's oracle line names this case "a refusal with two hunks sharing anchors". Under S1 as signed, splice 1's run `[1,3)` gives two ranges: `b` hidden (`[1,2)`), and `X` in its inner gap (`[2,2)`). With splice 0's gap, that makes three hunks, all anchored on `a` and `c`. The vector keeps the three.
- **I6-6's third hunk lists `b` in `missing`.** That hunk is a `RunBroken` gap range `[2,2)`, and `b`, one of the gap's two neighbours, is hidden. This rests on the S1 errata row U11, D3, F2 ("for a gap range `[p, p)`, those of the gap's two neighbours in `B` no longer visible") and on S1 §3's bound, "each of its gap ranges … lists at most 2".
  - No calibration exercises it: X1's inner gap has both neighbours visible, and X9's gap range is an insert's.
  - The other reading, no `missing` for an inner-gap range, gives a detail 114 bytes shorter.
- **Readings this generator applies, not stated in one place.**
  - **The base's document heads** are the document's ops in `closure(base)`, on the branch's view, not in another's replay past (`parents` only). This is S2 §2.9's `{e1, tX}` reading.
  - **A replace's `Insert`** sits at the left gap when the vector's `C` equals its base (C7).
  - **I6-6's Frontiers** follow S1's X1 pattern: `C` and `text_heads_C` = `{x, d}`, `tree_heads_C` = the creating move.
