# S1 request-record vectors (2026-12-05)

> Historical record. For current scope and status see [work/2-s1.md](../../work/2-s1.md).

Byte vectors for S1 §3's request records: the `requests` value and every `request_chunks` key and value, with the receipt fingerprint. S1 §3 makes such vectors a condition of the freeze: "with independently reproduced byte vectors, before any store that is not a test store is written".

- **The first version** was encoded from S1 and S2's text alone, and listed fourteen places, U1–U14, where that text did not fix the bytes.
- **The second version** applied the decisions on those places, from the record-layout errata (draft of 2026-12-05). It raised seven questions about those decisions, D1–D7.
- **The third version** applied D1–D7's answers and raised F1–F3.
- **All of these decisions** are listed in "Decisions applied" below.
- **This, the fourth version,** follows S1's and S2's errata rows added after D52 in the working tree, from Codex's narrow re-review of P2a r2:
  - the size bound restated in S1 §3, in place;
  - a missing character counted in every hunk that lists it;
  - a slide hunk's `missing` taken over its failing range;
  - every document's ID equal to its creating move's `OpId`;
  - `TAG_DELIVERY`;
  - and, last, a slide splice's `surviving_C` taken over its failing range, like its `missing`.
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
  - the seven domain tags of B5 and S2, plus `TAG_RECEIPT` and `TAG_DELIVERY`, are NUL-terminated and prefix-free;
  - each decision the encoder can check is asserted:
    - runs are merged (U11, D3). The reverse is checked too: two mergeable `missing` entries are refused, and two with different anchors are accepted;
    - ranges are ordered and repeats removed (D4);
    - an `AmbiguousSlide` range follows D4's formula;
    - no stored code is a prefixed or state-only form (D2);
    - every `BaseConflict` detail is within S1 §3's bound, as now fixed in place. Both forms of the bound are checked, the per-element sum and the total formula, together with the per-splice facts the total rests on.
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
- **For the second version:**
  - the errata draft;
  - the `deve-ledger` lines named under "Evidence class".
- **For the third round:**
  - S1's "Errata after D52" section and the size bound in §3, as changed in the working tree;
  - S2's changed lines: §1.4's tags, §1.6, §2.2's slide rule, §5.1's prefix fingerprint, and its errata rows.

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
  - X6, the revocations;
  - X9, the hunks.
- **Each document's ID is its creating move's `OpId`** (B5 G3), wherever the record names that move:
  - records 3, X1 and X3 use `m0` for the document they call `d0`;
  - X8 uses `m2`; X9 `m5`; X10 `m6`; X11 `m7`.

  Record 1's `d1` and X5's documents are opaque `DocId`s, whose creating moves appear in no record.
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
| 3. rejected `BaseConflict:GapBroken`, variant 1: S1's pure-insert vector (below) | 113 (72) | s2 p0: 437 | **436**, as S1 states | `bc48ccf92eb2ad7054fc18f925147837c4e2b2b2bbfcf7308865bbd33a8233be` |
| 4. rejected `SigningRefused:Revoked`; near-candidates `g_rev` (term 0, revoked by `r_rev`) and `g_exp` (term 1796428000) | 113 (72) | s2 p0: 132 | 131 | `d64b47a728b2f33853c8f7047dfae3ee18d443bbe4e25318003f2be1ed668913` |
| 5. `waiting` claim, frames `[p2, p1, p2]`, so `op_count` 2 | 52 | s3 p0: 65 | — | none: a claim has no fingerprint field |
| 6. rejected signed entry `[f0, f1]`, `Unauthorized:Revoked`, `failing (1, f1)`, tag `0x0000`, **no `received`** | 140 (107) | none | 0 | `ee36d3e3e94e27698739f22ac8f0c8898a29bc4475e0f160f85c11c318d71ec3` |
| 7. committed signed entry of 1,025 frames, tag `0x0000` | 94 (53) | s1 p0: 33,793, s1 p1: 34 | 0 | `759fc72f5a95e3e4f748599bec5605606786ebba836a597a96292c1f0f0973c5` |

- **Case 3's inputs.**
  - `B = ab`, from one op `t0`, at offsets 0 and 1, with an insert at 1.
  - `C = aXYb`, where `X` is from `x1` and `Y` from `y1`, and `y1`'s parents are `{x1}`.
  - The document is `m0`, its creating move's `OpId`. The Frontiers are `B = {t0}`, `C = {y1}`, `text_heads_C = {y1}` and `tree_heads_C = {m0}`.
  - One splice entry, `(0, surviving_C = [])`.
  - One hunk: `(0, GapBroken, [1,1), [1,1), char(t0,0), char(t0,1), intruding_C [(1, 3, [(x1,0,1), (y1,0,1)])], missing [], starts [])`.
- **Case 6** also gives its two `rejected_seen` rows: key `creating key ‖ OpId`, value `0x01 ‖ request ID` (U10).
- **Case 7.** Its section-1 keys end `…01 0000000000000000` and `…01 0000000000000001`. The fingerprint is over 33,900 bytes: 22 for the tag, 53 for R, and 1,025 × 33 for section 1.

**Extras, kept apart:**

| Record | `requests` value (R) | `request_chunks` values | Detail | Fingerprint |
|---|---|---|---|---|
| X1. S2 §2.7's internal break, `B = a🙂bc`, delete `[1,3)`, `C = Qa🙂Xbc`: `surviving_C` `[2,3)` and `[4,5)`, a `RunBroken` hunk `[2,2)`, `intruding_C` `[3,4)` | 113 (72) | s2 p0: 573 | 572 | `a73b3d00f4e925fb028f3c3e92fe5b1a92c8376d393475f8154c64adac796546` |
| X2. S1's `--merge` vector: overlaps `[2,2)` then `[2,3)`, both `RunBroken`. The input gives `[2,3)` twice, and D4 removes the repeat. | 94 (53) | s1 p0: 34, s2 p0: 35 | 34 | `2930633821454dfeecacd256f70e543d494a87aedfdd50be6b61c1b84a43baab` |
| X3. `BaseConflict:MovedToTrash`, variant 2 | 116 (75) | s2 p0: 258 | 257 | `67577dfe0298badc60dd207517cc54346aa69e5b5734113e9cba47431f0220d4` |
| X4. `NodeNotPlaced:node`, tag `0x0012`: two nodes, one with an absent `position_C` | 109 (68) | s2 p0: 188 | 187 | `2c6daf50b479e10787aa34e9042a722f8dc8566a4fe0e49e3b56b8d0ac554d25` |
| X5. an undo across 1,999 documents and the tree: two pages in each section | 94 (53) | s1 p0: 33,793, s1 p1: 32,209, s2 p0: 65,537, s2 p1: 2,473 | 68,008 | `bcf1d165464a51b8ddd38d267a8d8622f59169863a237909676f57699c097ac5` |
| X6. tag `0x0013` with two revocations of one grant, sorted (U7) | 113 (72) | s2 p0: 115 | 114 | `e2db1674bec8058fff1a04a19aaaccabe79ecb32dbb8a5e3f972fb9e9c908ed0` |
| X7. a `doc.edit` replace built `[Delete d_op, Insert i_op]`; `i_op` holds, so `CapacityExceeded`, `failing (1, i_op)` (U4b, D7) | 144 (103) | none | 0 | `adaf5fa574c91ef7539b41f8c3ce61a0fb46d37b52ea5b8bbce50ad3d29c3237` |
| X8. S2 §2.2's slide vector, `B = a₁a₂`, draft `a`, `C = a₁Xa₂`: one `AmbiguousSlide` hunk with failing range `[0,2)`, candidate starts `{0,1}`, deleted length 1 (D4). `surviving_C` covers the failing range: `a₁` and `a₂`. | 118 (77) | s2 p0: 445 | 444 | `a0932adc731db0feb13673e41b144d1a3d30f85325af7578becdddcabcd30cd0` |
| X9. **S1's size-bound vector:** `B = LabR`, `a` deleted concurrently, `C = LbR`; the request deletes `[1,2)`, then inserts `X` at `[2,2)`. Two hunks both list `a`. | 113 (72) | s2 p0: 700 | **699**, as S1's errata row states | `11db449e26d5e6e63f3be537feecfd8a9a203cdfd16085e765b8c56a9e050f41` |
| X10. finding 6's slide case: `B = a₁a₂`, draft `a`, `C = a₁`. The hunk's `missing` is `[a₂]`, taken over its failing range `[0,2)`. | 118 (77) | s2 p0: 411 | 410 | `70d41fe5b9a248401f89650780fd4ed4ae2402e757898440e8bce1342d20b5e2` |
| X11. finding 6's merge case: `B = LabcR`, the request deletes `[1,3)`, `C = LcR`. One `RunBroken` hunk, whose two missing targets merge into one run `(tr,1,2)` (D3). | 113 (72) | s2 p0: 455 | 454 | `6d2945dfe960241a0658d851e762b76f2ffe8c1109c19c4e73c1c65e24ff6a57` |

- **X8's inputs.**
  - `B = a₁a₂`, from one op `ta`; `X` is from `xa`.
  - The document is `m2`. The Frontiers are `B = {ta}`, `C = {xa}`, `text_heads_C = {xa}` and `tree_heads_C = {m2}`.
  - The splice's own range is `[0,1)`, the leftmost slide (F1, now decided).
  - Both anchors are sentinels: start and end.
  - `intruding_C` is `X` at `[1,2)`.
  - **The splice's `surviving_C`** covers the failing range `[0,2)`: `a₁` at `[0,1)` and `a₂` at `[2,3)`. These are two segments, one run each, since `X` lies between them in `C`.
- **X9's inputs,** as S1's errata row gives them.
  - `B = LabR`, from `t0l` at offsets 0 to 3. `d1l` deletes `a`.
  - The document is `m5`. The Frontiers are `B = {t0l}`, `C = {d1l}`, `text_heads_C = {d1l}` and `tree_heads_C = {m5}`.
  - The code is `BaseConflict:RunBroken`, the first hunk's reason. Both splices' `surviving_C` are empty.
  - Hunk 1: `(0, RunBroken, [1,2), [1,2), char(t0l,0), char(t0l,2), [], [((t0l,1,1), L, b)], [])`.
  - Hunk 2: `(1, GapBroken, [2,2), [2,2), L, b, [], [((t0l,1,1), L, b)], [])`. The input gives it first, and the encoder sorts it second.
  - **The size:** 192 + 17 + 2 × 12 + 2 × 119 + 2 × 114 = 699 bytes, with four one-ID Frontiers. The per-element bound is met exactly.
- **X10's inputs.**
  - `B = a₁a₂`, from `tc`. `dc` deletes `a₂`, so `C = a₁`.
  - The document is `m6`. The Frontiers are `{tc}`, `{dc}`, `{dc}` and `{m6}`.
  - One hunk: `(0, AmbiguousSlide, [0,1), [0,2), start, end, [], [((tc,1,1), char(tc,0), end)], [0, 1])`.
  - `surviving_C`, over the failing range, is `a₁` at `[0,1)`. `a₂` is in `missing`, so each slide character is listed once, as surviving or as missing.
- **X11's inputs.**
  - `B = LabcR`, from `tr` at offsets 0 to 4. `dr` deletes `a` and `b`.
  - The document is `m7`. The Frontiers are `{tr}`, `{dr}`, `{dr}` and `{m7}`.
  - One hunk: `(0, RunBroken, [1,3), [1,3), char(tr,0), char(tr,3), [], [((tr,1,2), L, c)], [])`.
  - `surviving_C` is empty.

**Against the earlier versions:**

- **From the first to the second**, the U1–U3 decisions changed every fingerprint. Record 1's ops became both `new`, in the order tree then document, so its section-1 bytes changed too. Records 1b and X7 are new, and the alternative fingerprints are gone from `vectors.json`.
- **From the second to the third**, D1–D7 changed no byte of any earlier record. X8 is new. X2's input now repeats one overlap, and its encoded bytes are unchanged.
- **From the third to this one:**
  - Records 3, X1, X3 and X8 now give the document as its creating move's `OpId`. Only that 32-byte field changed, so their lengths are the same, and their fingerprints are new.
  - **X1 and X3 were not named in the request.** They name the same document `d0` as record 3, and X1 also lists `m0`, "the creating Move of `d0`", as a tree head beside `doc = d0`. That is the defect G3 forbids, so they follow record 3.
  - X9, X10 and X11 are new.
  - No other byte changed.
- **The last change of this version:**
  - X8's `surviving_C` now covers its failing range, so it gains `a₂` at `[2,3)`. Its detail grows by one 56-byte segment, from 388 to 444 bytes, and its fingerprint is new.
  - X10's `surviving_C` already listed the slide range's only survivor, `a₁`, so it is unchanged.
  - No other record has a slide.

**The stored code strings,** exactly as the vectors use them (D2):

| Code | Kind | Records |
|---|---|---|
| `Unauthorized:Revoked` | B5, `Unauthorized::name()` | 6 |
| `CapacityExceeded` | B5, the hold's name | X7 |
| `BaseConflict:GapBroken` | S2, `Name:Sub` | 3 |
| `BaseConflict:RunBroken` | S2, `Name:Sub` | X1, X9, X11 |
| `BaseConflict:AmbiguousSlide` | S2, `Name:Sub` | X8, X10 |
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
| U11, D3, F2 | **Runs are merged** only when they are adjacent in the listed order, from the same op, with contiguous offsets. In `missing`, also only when nothing of `B` lies between them, which shows as equal anchors.<br><br>**A hunk's `missing` lists:**<br>• for a run range, its targets no longer visible in `C`;<br>• for a gap range `[p, p)`, those of the gap's two neighbours in `B` no longer visible;<br>• for an `AmbiguousSlide` hunk, the characters of its failing range, field 4, no longer visible.<br><br>So one missing character can be listed by several hunks.<br><br>**A slide splice's `surviving_C`** covers the same failing range: every character of it still visible in `C`. Each slide character is then listed once, as surviving or as missing. | Asserted for every segment and every `missing` list, both ways.<br>• X11 merges two missing targets into one run.<br>• X9 lists `a` in a run hunk and a gap hunk.<br>• X10 lists `a₂` as missing, and X8 lists it as surviving: it is outside the splice's own range, but inside the slide's failing range.<br>• Asserted per slide splice: no character is both surviving and missing, and the two together are at most `L_s`. |
| U12 | **`detail_bytes`** is the detail's own length. | Every record. |
| U13, D1 | **Every flag is B5's answer for that frame,** for a command as for a signed entry (S1 §2, S2 §1.5): D1 drops "a command's ops are always `new`". A multi-DAG control request lists the tree's control op first, then one per document, in `DocId` order. | Record 1 is a command with both ops `new`, a valid case, in the order tree then document. Record 1b, a signed entry, carries the new-and-duplicate pair: a signed entry with tag `0x0003` would contradict S1 §3's tag table. X5's op order is stated the same way. |
| U14, D4, F1 | **Ranges**, in tag `0x0004` and in a splice's hunks, are ordered by `(splice_index, lo, hi, reason)`, and identical tuples are removed.<br><br>**An `AmbiguousSlide` hunk:**<br>• its failing range is `[min start, max start + len)` over its candidate starts, where `len` is the splice's deleted length, 0 for an insert;<br>• its own range, field 3, is the leftmost placement. | Both sort with the reason in the key, and X2 shows a repeat removed. For hunks, a repeated tuple must be identical in every field, which is asserted. X8 and X10 are `AmbiguousSlide` hunks, with own range `[0,1)` and failing range `[0,2)` checked against the formula. |
| C1–C4 | **S2 changes:**<br>• §1.5 matches U1;<br>• §2.7 lists `surviving_C` once per splice;<br>• the wire `op_count` is 0 for a rejected receipt;<br>• §1.5 row 9 includes the claim's op list. | Nothing in the store's bytes, apart from C1, which is U1. |
| S-a and the bound | **S1 §3's bound, as fixed in place.** Beyond the doc and Frontiers, a detail is at most:<br>• the constant: 17 for variant 1, 33 for variant 2;<br>• 12 per failing splice and 119 per hunk;<br>• 114 per entry of a hunk's `missing`, counted in every hunk that lists it;<br>• 56 per surviving target and per intruding character;<br>• 4 per candidate start.<br><br>**In total,** that is at most `17 + 12k + 119(2T + 2k) + 114(3T + 2k + Λ) + 56(T + I) + 4(Λ + k)`, using the per-splice facts: at most `2t_s + 2` hunks, run ranges listing each target once, at most `t_s + 1` gap ranges listing at most 2 each, and a slide listing at most `L_s` with at most `L_s + 1` starts. | All asserted for every variant-1 record: the actual size is at most the per-element bound, which is at most the total. The per-splice facts are asserted too.<br><br>Actual size, then per-element bound, then total:<br>• 3: 436, 452, 803<br>• X1: 572, 572, 2,083<br>• X3: 257, 257, 257 (variant 2)<br>• X8: 444, 516, 1,619<br>• X9: 699, 699, 1,809<br>• X10: 410, 518, 1,563<br>• X11: 454, 454, 1,963<br><br>The per-element bound is exact wherever runs are single characters: X1, X3, X9 and X11. |
| S-b | **S1 §3's layout rule** follows U10. | As U10. |
| D5 | **`ReceiptChanged` means the content changed.** A re-judgment with identical content keeps its fingerprint, and its pages are the same bytes. S2 §1.5's sentence, and the P5 test in S2 §1.11, take that qualifier. | Spec text only. |
| D6 | **Every non-empty value, primary or derived, starts with `0x01`.** A unit-valued index table has an empty value. | No derived table is encoded here. Every value encoded here starts with `0x01`. |

## Further ambiguities

F1–F3 of the third version are decided in S1's errata:
- **F1:** field 3 is the leftmost placement.
- **F2:** `missing` per range kind; a slide hunk uses its failing range.
- **F3:** section 1's order is the build order, and `failing` names the op.

These remain, each minor, and none changes a byte here:

**G1. "Entry" against "character" in the bound: decided, per entry.**

- **The decision.** S1 §3's per-element line counts 114 bytes per entry of a hunk's `missing`, and the encoder does the same.
- **Why it is exact.** X11's two merged targets cost 114, not 228.
- **The total formula still counts listed characters,** in `114(3T + 2k + Λ)`. That stays a valid bound, since an entry covers at least one character.
- **What is left.** Only the wording of the per-element line's explanation, "one missing character can be listed by several hunks", still reads per character.

**G2. S1 §3's bound text does not mention surviving slide characters.**

- **What changed.** A slide splice's `surviving_C` now covers its slide range, so it can list characters that are not targets. X8 lists two surviving characters for one target.
- **What the bound text still says:** "56 per surviving target", "surviving targets are listed once per splice", and `56(T + I)` in the total.
- **The total still holds.** Each slide character is listed once, as surviving for 56 bytes or as missing for 114. The term `114·Λ` therefore covers both, and the encoder's checks agree.
- **The fix.** The text should say "56 per surviving character", and give that reason for the total.

**G3. The document field when the creating move is not in the record.**

- Under B5 G3, a document's ID is always its creating move's `OpId`.
- Records 1 and X5 give opaque `DocId`s, whose moves appear in no record. That is consistent, but it shows nothing.
- Only records 3, X1, X3 and X8–X11, which also list the move as a tree head, show the equality.

## Status

**Verified, by running the script:**

- every vector in this directory;
- the self-checks and `--check`;
- every decision U1–U14, D1–D7 and F1–F3 is applied in the vectors. Those the encoder asserts are:
  - U1–U3, the fingerprint recomputed from the stored bytes;
  - U7 and the other sort orders;
  - U11 with D3, both ways;
  - D2 and D4;
  - S1 §3's bound, in both forms, with its per-splice facts;
- the 699-byte length of S1's size-bound vector, X9, with four one-element Frontiers;
- the details of X8, X9, X10, X11 and record 3, decoded field by field, with their fingerprints recomputed from the hex;
- the per-element sizes S1 states;
- the 436-byte length of S1's pure-insert detail, which confirms the rest only modulo 32;
- the page splits;
- the header lengths;
- case 7's fingerprint, recomputed by hand from its rule.

**Inferred:**

- the per-range content of `missing` in X9–X11, read from S1's errata rows;
- that the fixtures are plausible states;
- the 424 bytes of r4's layout, by arithmetic only.

**Unverified:**

- agreement with any other encoder, `gen_vectors.py`, `detail_enc.py` or a Rust one;
- that the fixture states could occur in a real store;
- the `deve-ledger` strings beyond the lines read.
