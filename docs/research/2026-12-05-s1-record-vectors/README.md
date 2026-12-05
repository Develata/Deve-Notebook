# S1 request-record vectors (2026-12-05)

Byte vectors for S1 §3's request records: the `requests` value and every `request_chunks` key and value, with the receipt fingerprint. S1 §3 makes such vectors a condition of the freeze: "with independently reproduced byte vectors, before any store that is not a test store is written".

- **The first version** was encoded from S1 and S2's text alone, and listed fourteen places, U1–U14, where that text did not fix the bytes.
- **This version** applies the decisions on those places, from the record-layout errata (draft of 2026-12-05). The second version raised seven questions about those decisions, D1–D7. Their answers are applied here too.
- **Both sets** are listed in "Decisions applied" below.
- **The ambiguities still open** are in "Further ambiguities".

## Evidence class

**One independent encoder. Not yet reproduced by anyone.**

- **Who wrote it.** A Claude (Opus) subagent, the same model family that wrote most of S1 and S2. So this is not cross-model evidence.
- **What it was written from.** The text, then the errata's decisions.
- **What was not opened:**
  - `docs/research/2026-12-02-s2-vectors/gen_vectors.py`;
  - `docs/research/2026-12-03-s1-s2-joint-review/rereview/detail_enc.py`;
  - any review record's byte dumps.

  From `crates/`, only the `Display` code of `deve-ledger`'s outcome names was read, to check decision U6: `src/reject.rs` lines 1–95 and the display test in `src/error.rs`.
- **Internal checks:**
  - a reader decodes every `requests` value with no trailing bytes. Further readers decode the details of tags `0x0010`, `0x0012` and `0x0013`, but compare only one field of each with the input;
  - the fingerprint recomputes from the stored value and the pages. It was recomputed a second time by hand for case 7, from its rule;
  - page counts follow `op_count` and `detail_bytes`, every page but the last is full, and the pages reassemble to the op list and the detail;
  - header lengths are 94 and 86 bytes for `committed` (with and without `received`), and 52 and 44 for `waiting`;
  - the seven domain tags of B5 and S2, plus `TAG_RECEIPT`, are NUL-terminated and prefix-free;
  - each decision the encoder can check is asserted:
    - runs are merged (U11, D3);
    - ranges are ordered and repeats removed (D4);
    - an `AmbiguousSlide` range follows D4's formula;
    - no stored code is a prefixed or state-only form (D2);
    - every `BaseConflict` detail is within the bound with S-a's constant.
- **Checks against sizes S1 states.**
  - **The per-element sizes, which no fixture choice can move:** 12, 119, 56, 114 and 4 bytes, asserted in `check_stated_element_sizes`. This is the strongest check here.
  - **S1's pure-insert detail is 436 bytes.** Weaker than it looks: the fixture has four Frontier IDs, chosen so that the total fits, so it confirms the other bytes only modulo 32.
  - **424 bytes "in r4's layout"** is arithmetic on the layout change, not an encoding of r4's layout.
- **What it lacks.** A comparison with another encoder: the two scripts above, or the Rust one P2 writes.

## Running it

```bash
python3 docs/research/2026-12-05-s1-record-vectors/gen_record_vectors.py          # writes vectors.json, prints every record
python3 docs/research/2026-12-05-s1-record-vectors/gen_record_vectors.py --check  # regenerates and compares with vectors.json
```

Python 3, standard library only. It is deterministic: no clock, no randomness.

## What was read

- **Asked for:**
  - `docs/work/2-s1.md` §3 and the errata after D52, which touch only §6;
  - `docs/work/2-s2.md` §1.4–§1.6, §2.7 and §8;
  - `docs/work/1b-b5.md` §A.1.
- **Also read, for context:**
  - S1 §1–§2, §4, the start of §5, §11–§12 and the r2–r5 change tables. §6–§10 were not read;
  - S2 §1.1–§1.3, §1.7, §1.9–§1.12, §2.1–§2.6, §2.8–§2.9 and the r2–r5 change tables. Of §1.8, only its heading;
  - B5 §A.2–§A.7 and §B.4's grant body;
  - a grep of ADR 0025 for how names are spelled.
- **For this version:**
  - the errata draft;
  - the `deve-ledger` lines named under "Evidence class".

## Inputs

- **Fixture bytes are opaque:** `SHA-256(UTF-8("fixture:" + label))`, cut to the field's width.
  - They are not digests of real requests, valid Ed25519 keys, or real `OpId`s.
  - Every label and its hex is in `vectors.json` under `fixtures`, and the script prints them.
- **One creating key** serves every record: `fixture:creating key (host key H)`, `bac2044f…b2f1fe`.
- **`received`** is `1796428800000 + n`, that is 2026-12-05T00:00:00Z in milliseconds plus a per-record offset. Case 6 has none. Under U2, `received` no longer enters the fingerprint.
- **Structured inputs.** Each record's inputs are in `vectors.json` under `inputs`, with bytes as hex: digest, form, state, ops with flags, the detail as fields, and `received`. Another encoder can be fed exactly these.
- **Input order differs from encoded order wherever the encoding sorts or removes duplicates:**
  - case 1, tag `0x0003`'s DAGs;
  - case 4, tag `0x0013`'s candidates;
  - case 5, the claim's frames `[p2, p1, p2]`;
  - X1, a two-ID Frontier;
  - X2, the overlaps;
  - X4, the tree nodes;
  - X6, the revocations.
- **Cases 7 and X5 are given by a rule, without hex:**
  - Case 7: op `i`, for `0 ≤ i < 1,024`, is `SHA-256("fixture:case7/op/%04d" % i)`, flagged `new`. Frame 1,024 repeats op 0 and is flagged `duplicate`.
  - X5: op `i`, for `0 ≤ i < 2,000`, is `SHA-256("fixture:caseX5/op/%04d" % i)`, all `new`. By U13, op 0 stands for the tree's control op, and op `1 + j` for that of the `j`-th document in `DocId` order. Document `i`, for `0 ≤ i < 1,999`, is `SHA-256("fixture:caseX5/doc/%04d" % i)`, and its `changed` flag is set when `i` is even. The tree's `changed` is set.

## The records and their results

- **Lengths** are in bytes. A chunk is written `s<section> p<page>: <value length>`, the length including the page's version byte.
- **"R"** is the part of the `requests` value the fingerprint hashes (U2).
- **Every fingerprint** is `SHA-256(TAG_RECEIPT ‖ R ‖ S1 ‖ S2)`.

**The records asked for.** Record 1 is split in two, 1 and 1b, as explained under U13 and D1.

| Record | `requests` value (R) | `request_chunks` values | Detail | Fingerprint |
|---|---|---|---|---|
| 1. committed command, an undo across the tree and document `d1`: ops `[u_tree new, u_doc new]`, tree first; tag `0x0003`, tree changed and `d1` unchanged | 94 (53) | s1 p0: 67, s2 p0: 77 | 76 | `ba2ebac97d98b1d685708239a6ce860b80cec9757768998ba5a5b7062812e741` |
| 1b. committed signed entry `[e_new, e_old]`, `e_old` already stored: `[new, duplicate]`; tag `0x0000` | 94 (53) | s1 p0: 67 | 0 | `6d79272a237f3929f7f2d2989290c9bb9bab3706ebc0efe106364c99e7ff7383` |
| 2. committed `doc.create`, tag `0x0002`, where `node` is the section-1 op | 94 (53) | s1 p0: 34, s2 p0: 33 | 32 | `deb1552753ae1ce42375ea2e7984eb8ee5542917157644e71456ff966331941e` |
| 3. rejected `BaseConflict:GapBroken`, variant 1: S1's pure-insert vector (below) | 113 (72) | s2 p0: 437 | **436**, as S1 states | `e60340fa04097347ca443429252c9df06408f64d24b140ff1f24342f76a75978` |
| 4. rejected `SigningRefused:Revoked`; near-candidates `g_rev` (term 0, revoked by `r_rev`) and `g_exp` (term 1796428000) | 113 (72) | s2 p0: 132 | 131 | `d64b47a728b2f33853c8f7047dfae3ee18d443bbe4e25318003f2be1ed668913` |
| 5. `waiting` claim, frames `[p2, p1, p2]`, so `op_count` 2 | 52 | s3 p0: 65 | — | none: a claim has no fingerprint field |
| 6. rejected signed entry `[f0, f1]`, `Unauthorized:Revoked`, `failing (1, f1)`, tag `0x0000`, **no `received`** | 140 (107) | none | 0 | `ee36d3e3e94e27698739f22ac8f0c8898a29bc4475e0f160f85c11c318d71ec3` |
| 7. committed signed entry of 1,025 frames, tag `0x0000` | 94 (53) | s1 p0: 33,793, s1 p1: 34 | 0 | `759fc72f5a95e3e4f748599bec5605606786ebba836a597a96292c1f0f0973c5` |

- **Case 3's inputs.**
  - `B = ab`, from one op `t0`, at offsets 0 and 1, with an insert at 1.
  - `C = aXYb`, where `X` is from `x1` and `Y` from `y1`, and `y1`'s parents are `{x1}`.
  - The Frontiers are `B = {t0}`, `C = {y1}`, `text_heads_C = {y1}` and `tree_heads_C = {m0}`.
  - One splice entry, `(0, surviving_C = [])`.
  - One hunk: `(0, GapBroken, [1,1), [1,1), char(t0,0), char(t0,1), intruding_C [(1, 3, [(x1,0,1), (y1,0,1)])], missing [], starts [])`.
- **Case 6** also gives its two `rejected_seen` rows: key `creating key ‖ OpId`, value `0x01 ‖ request ID` (U10).
- **Case 7.** Its section-1 keys end `…01 0000000000000000` and `…01 0000000000000001`. The fingerprint is over 33,900 bytes: 22 for the tag, 53 for R, and 1,025 × 33 for section 1.

**Extras, kept apart:**

| Record | `requests` value (R) | `request_chunks` values | Detail | Fingerprint |
|---|---|---|---|---|
| X1. S2 §2.7's internal break, `B = a🙂bc`, delete `[1,3)`, `C = Qa🙂Xbc`: `surviving_C` `[2,3)` and `[4,5)`, a `RunBroken` hunk `[2,2)`, `intruding_C` `[3,4)` | 113 (72) | s2 p0: 573 | 572 | `7e5043b45df81fb534bd737354ccfa995826f04e0467bc17c96d2b34de3b7cfc` |
| X2. S1's `--merge` vector: overlaps `[2,2)` then `[2,3)`, both `RunBroken`. The input gives `[2,3)` twice, and D4 removes the repeat. | 94 (53) | s1 p0: 34, s2 p0: 35 | 34 | `2930633821454dfeecacd256f70e543d494a87aedfdd50be6b61c1b84a43baab` |
| X3. `BaseConflict:MovedToTrash`, variant 2 | 116 (75) | s2 p0: 258 | 257 | `145e36059de9a531b2fc137cf4003448a6ace2bc3d3903d13c44d4531d76a852` |
| X4. `NodeNotPlaced:node`, tag `0x0012`: two nodes, one with an absent `position_C` | 109 (68) | s2 p0: 188 | 187 | `2c6daf50b479e10787aa34e9042a722f8dc8566a4fe0e49e3b56b8d0ac554d25` |
| X5. an undo across 1,999 documents and the tree: two pages in each section | 94 (53) | s1 p0: 33,793, s1 p1: 32,209, s2 p0: 65,537, s2 p1: 2,473 | 68,008 | `bcf1d165464a51b8ddd38d267a8d8622f59169863a237909676f57699c097ac5` |
| X6. tag `0x0013` with two revocations of one grant, sorted (U7) | 113 (72) | s2 p0: 115 | 114 | `e2db1674bec8058fff1a04a19aaaccabe79ecb32dbb8a5e3f972fb9e9c908ed0` |
| X7. a `doc.edit` replace built `[Delete d_op, Insert i_op]`; `i_op` holds, so `CapacityExceeded`, `failing (1, i_op)` (U4b, D7) | 144 (103) | none | 0 | `adaf5fa574c91ef7539b41f8c3ce61a0fb46d37b52ea5b8bbce50ad3d29c3237` |
| X8. S2 §2.2's slide vector, `B = a₁a₂`, draft `a`, `C = a₁Xa₂`: one `AmbiguousSlide` hunk with failing range `[0,2)`, candidate starts `{0,1}`, deleted length 1 (D4) | 118 (77) | s2 p0: 389 | 388 | `bf774890287ea9fb343b8a8884fdcfafa01ee2e32f5bbda6d22932899794b154` |

- **X8's inputs.**
  - `B = a₁a₂`, from one op `ta`; `X` is from `xa`.
  - The Frontiers are `B = {ta}`, `C = {xa}`, `text_heads_C = {xa}` and `tree_heads_C = {m2}`.
  - The splice's own range is `[0,1)`, the leftmost slide (see F1).
  - Both anchors are sentinels: start and end.
  - `intruding_C` is `X` at `[1,2)`. The splice's `surviving_C` is `a₁` at `[0,1)`.

**Against the earlier versions:**

- **From the first to the second**, the U1–U3 decisions changed every fingerprint. Record 1's ops became both `new`, in the order tree then document, so its section-1 bytes changed too. Records 1b and X7 are new, and the alternative fingerprints are gone from `vectors.json`.
- **From the second to this one**, D1–D7 changed no byte of any earlier record. X8 is the only new record. X2's input now repeats one overlap, and its encoded bytes are unchanged.

**The stored code strings,** exactly as the vectors use them (D2):

| Code | Kind | Records |
|---|---|---|
| `Unauthorized:Revoked` | B5, `Unauthorized::name()` | 6 |
| `CapacityExceeded` | B5, the hold's name | X7 |
| `BaseConflict:GapBroken` | S2, `Name:Sub` | 3 |
| `BaseConflict:RunBroken` | S2, `Name:Sub` | X1 |
| `BaseConflict:AmbiguousSlide` | S2, `Name:Sub` | X8 |
| `BaseConflict:MovedToTrash` | S2, `Name:Sub` | X3 |
| `SigningRefused:Revoked` | S2, `Name:Sub` | 4, X6 |
| `NodeNotPlaced:node` | S2, `Name:Sub` | X4 |

## Decisions applied

| # | Decision | How the vectors apply it |
|---|---|---|
| U1–U3 | **The fingerprint** is `SHA-256(TAG_RECEIPT ‖ R ‖ S1 ‖ S2)`, where:<br>• `TAG_RECEIPT = "deve-notebook.receipt\0"`;<br>• `R` is the `requests` value without its `fingerprint` and `received` fields;<br>• `S1` and `S2` are the page payloads of sections 1 and 2, in page order, without page version bytes. | Those are the value's last two fields, so `R` is the value up to the fingerprint: 53 bytes for a committed record, and for a rejected one `35 + (4 + the code's bytes) + (1, 6 or 38 for failing) + 10`. A `waiting` claim has no fingerprint. |
| U4 | **A command refused before signing:** `failing` is absent. | Cases 3 and 4; X1, X3, X4 and X6. |
| U4b, D7 | **A command whose built op fails B5:** `failing` is `{index, op}`. `index` is the op's position in the order the host built the request's ops, from 0. | X7: `(1, i_op)`. A replace builds its `Delete`, then its `Insert`. |
| U5 | **Every index is zero-based,** in input order. | Case 6's `failing` index 1, and every `splice_index` 0. |
| U6, D2 | **A stored code** for a B5 outcome is its inner name:<br>• `Rejection::name()`;<br>• `Unauthorized::name()`;<br>• the hold's name;<br>• `Error`'s own display, such as `Malformed{undo-target}` or `BadSignature`.<br><br>It is never `held`, nor a form prefixed `new:`, `duplicate:`, `rejected:` or `copy-refused:`. S2's own codes use `Name:Sub`. | The table of stored code strings above. The prefixed and state-only forms are refused by an assertion. |
| U7 | **Tag `0x0013`'s `revocations`** are sorted by raw `OpId` bytes. | X6. |
| U8 | **`expires_at`** is the grant's `lease_term` in Unix seconds, absent for a zero term. | Case 4. |
| U9 | **Every integer in a key or a value** is big-endian. | Every key and value. |
| U10 | **Every primary value starts with `0x01`,** `rejected_seen` included. | Case 6's `rejected_seen` rows: `0x01 ‖ request ID`. |
| U11, D3 | **Runs are merged** only when they are adjacent in the listed order, from the same op, with contiguous offsets. In `missing`, also only when nothing of `B` lies between them, which shows as equal anchors. | Asserted for every segment and every `missing` list. No fixture has a mergeable pair. |
| U12 | **`detail_bytes`** is the detail's own length. | Every record. |
| U13, D1 | **Every flag is B5's answer for that frame,** for a command as for a signed entry (S1 §2, S2 §1.5): D1 drops "a command's ops are always `new`". A multi-DAG control request lists the tree's control op first, then one per document, in `DocId` order. | Record 1 is a command with both ops `new`, a valid case, in the order tree then document. Record 1b, a signed entry, carries the new-and-duplicate pair: a signed entry with tag `0x0003` would contradict S1 §3's tag table. X5's op order is stated the same way. |
| U14, D4 | **Ranges**, in tag `0x0004` and in a splice's hunks, are ordered by `(splice_index, lo, hi, reason)`, and identical tuples are removed. **An `AmbiguousSlide` hunk's failing range** is `[min start, max start + len)` over its candidate starts, where `len` is the splice's deleted length, 0 for an insert. | Both sort with the reason in the key. X2 shows a repeat removed. For hunks, a repeated tuple must be identical in every field, which is asserted. X8 is an `AmbiguousSlide` hunk, and its range is checked against the formula. |
| C1–C4 | **S2 changes:**<br>• §1.5 matches U1;<br>• §2.7 lists `surviving_C` once per splice;<br>• the wire `op_count` is 0 for a rejected receipt;<br>• §1.5 row 9 includes the claim's op list. | Nothing in the store's bytes, apart from C1, which is U1. |
| S-a | **S1's linear bound** gains a constant, 17 bytes for variant 1 and 33 for variant 2. | Asserted. The actual sizes against the bound with the constant:<br>• case 3: 436 against 452;<br>• X1: 572 against 572;<br>• X3: 257 against 257.<br><br>The constant is exact: X1 and X3 meet it. |
| S-b | **S1 §3's layout rule** follows U10. | As U10. |
| D5 | **`ReceiptChanged` means the content changed.** A re-judgment with identical content keeps its fingerprint, and its pages are the same bytes. S2 §1.5's sentence, and the P5 test in S2 §1.11, take that qualifier. | Spec text only. |
| D6 | **Every non-empty value, primary or derived, starts with `0x01`.** A unit-valued index table has an empty value. | No derived table is encoded here. Every value encoded here starts with `0x01`. |

## Further ambiguities

D1–D7 answered the questions of the second version. These three remained open after them, and are now **decided** (S1 errata after D52, 2026-12-05):

- **F1:** field 3 is the leftmost placement of the slide, S2 §2.2's canonical slide. X8 already encodes it.
- **F2:** `missing` lists, for a run range, every target of the run no longer visible in `C`, and for a gap range `[p,p)`, the gap's two neighbours in `B` that are no longer visible. So a hunk's `missing` is always the targets of one contiguous range of `B`, and D3 is exact.
- **F3:** section 1's order is the host's build order. A rejected command's `failing.index` counts in that order over the discarded trial ops, and `op` identifies the failing op.

The questions as first raised:

**F1. An `AmbiguousSlide` hunk's own range in `B`, field 3 of `Hunk`.**

- **What is fixed.** D4 fixes the failing range, field 4, from the candidate starts.
- **What is not.** Field 3, "the splice's own range in `B`", is left open. It is the placement the diff produced under its pinned algorithm (S2 §2.2), which need not be the leftmost slide, unless the splice is taken at its leftmost slide before the refusal.
- **What X8 does.** It uses the leftmost slide, `[0,1)`. That is its only byte on this point.

**F2. Which characters a hunk's `missing` lists.**

- **The run case.** For a `RunBroken` range it is presumably the range's targets that are no longer visible.
- **The gap case.** For a gap range `[p,p)` whose neighbour was deleted, the range is empty. Whether the deleted neighbour belongs in that hunk's `missing` is unstated. S2 §2.7 says only "located by their nearest surviving old neighbours or the sentinels".
- **Why it matters for D3.** D3's test, equal anchors, equals "nothing of `B` lies between them" only when a hunk's `missing` holds every missing character of `B` between its first and last entries. That holds when the list is a contiguous range's targets.

**F3. D7's order is not a stored list.**

- `failing.index` counts in the host's build order. A rejected command's trial ops are discarded (S2 §1.5), and its record has no section 1.
- So the index points into a list that nothing stores, and only `op` identifies the failing op.
- For a committed command, section 1 is "in request order". D7 implies that this is the build order too, and the two should be stated as one order.

## Status

**Verified, by running the script:**

- every vector in this directory;
- the self-checks and `--check`;
- every decision U1–U14 and D1–D7 is applied in the vectors. Those the encoder asserts are U1–U3 (the fingerprint recomputed from the stored bytes), U7 and the other sort orders, U11 with D3, D2, D4 and S-a;
- X8's detail, decoded field by field, and its fingerprint recomputed from the hex;
- the per-element sizes S1 states;
- the 436-byte length of S1's pure-insert detail, which confirms the rest only modulo 32;
- the page splits;
- the header lengths;
- case 7's fingerprint, recomputed by hand from its rule.

**Inferred:**

- F1's choice in X8, the leftmost slide, and the test for D3 by equal anchors (F2);
- that the fixtures are plausible states;
- the 424 bytes of r4's layout, by arithmetic only.

**Unverified:**

- agreement with any other encoder, `gen_vectors.py`, `detail_enc.py` or a Rust one;
- that the fixture states could occur in a real store;
- the `deve-ledger` strings beyond the lines read.
