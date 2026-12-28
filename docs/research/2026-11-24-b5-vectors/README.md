# B5 Op v1 test vectors (L0, 2026-11-24)

> Historical record. For current scope and status see [adr/0025-op-v1.md](../../adr/0025-op-v1.md).

- **What.** Bytes, `OpId`s, Ed25519 signatures, `RepoId`s and the G-1 enrolment digest for Op v1. They are encoded independently of any Rust code, from the signed-off spec ([1b-b5.md](../../work/1b-b5.md) r9, D35).
- **Why first.** ADR 0024 and D35 require the canonical G-1 request and grant to be published before a grant encoder exists. This commit precedes the `deve-ledger` crate.
- **How.** [`gen_vectors.py`](gen_vectors.py) parses the §F fixture table and G-1's fixed inputs from the spec Markdown, and encodes by §A.1–§A.6, §B.4 and §B.5. It uses `hashlib` for SHA-256 and `cryptography` 44.0.0 for Ed25519 (RFC 8032, deterministic). It does not use the throwaway fixture model or any Rust code. Run it from the repository root:

  ```bash
  git show f9eb295cc:docs/work/1b-b5.md > /tmp/spec-d35.md
  uv run --no-project --with cryptography==44.0.0 python docs/research/2026-11-24-b5-vectors/gen_vectors.py --spec /tmp/spec-d35.md --check
  ```

  - **Exit status.** It exits 0 only if every cross-check below agrees.
  - **`--check` against the spec as signed off (D35, `f9eb295cc`).** It compares the output with the published [`vectors.json`](vectors.json) byte for byte instead of writing it.
  - **Against the current spec.** The 18 ops are the same. The published intent table gains `AN6` = 75, under §F's rule for rows appended after the freeze (D36).
  - **Intent numbering, as in §F.** The script numbers intents by that rule: the Intent column of the 75 frozen rows, then the `Undo` target names not in it (`x` = 73, `fresh` = 74), then appended rows. It publishes only the Intent-column names.
- **Coverage.** 18 ops, which are every payload kind of rules 1 with their dependency closures:

  | Kind | Ops |
  |---|---|
  | `Insert` | `t0`, `tX`, `k1` |
  | `Delete` | `e1` |
  | `Move`, creating | `c0` (Doc), `m1` (Doc) |
  | `Move`, existing | `m2` |
  | `Undo` | `uP`, `uA` |
  | `Revert` | `v1` |
  | `Anchor` | `AN3` (empty frontier) |
  | `Grant` | `g1`–`g4`, `g7` |
  | `Revocation` | `r1` (Revoked), `r3` (LeaseExpired) |

  The file also holds G-1's request, its digest and signature, the two `RepoId`s, the six public keys, and the intent numbering.
- **Cross-checks against the reviewers' independent computations** (GPT-6.2, recorded in the r5–r9 reviews). All agree in full:

  | Value | Reviewer's value | Agrees |
  |---|---|---|
  | G-1 request length | 141 bytes | yes |
  | G-1 digest | `8d736e5c2b8427d0c2ea88baeca5aaaf32cbeb3e4999b1071a9724824a38199d` | yes |
  | `g4` body length | 269 bytes | yes |
  | `g4` `OpId` | `aa826e2d083ace13c620ff6cafbed8d524a0e3980d54c42068b57e21b0880f03` | yes |
  | 1 MiB `t0` body length | 1,048,576 bytes | yes |
  | 1 MiB `t0` `OpId` | `b7e5fee17dfd83aaeac8ae670a40498e0fb25abf0c68eb090e856e7ff33820ad` | yes |

  The reviewers' encoders and this script are independent implementations of the same text. Their agreement on these values is cross-model evidence that the layout, the domain tags and the intent numbering are read the same way.
- **Use.** L2's codec must reproduce every entry byte for byte. The L4 reviewer recomputes the file independently.

## B7 vectors: the encodings L0 does not cover (2026-12-01)

- **What.** L0's 18 ops have no creating `Move` of a `Dir`, no `Undo` or `Revert` on `Tree`, no `Anchor` with a non-empty frontier, and no `Insert` outside ASCII. [`gen_vectors_b7.py`](gen_vectors_b7.py) encodes 12 ops that cover them into [`vectors_b7.json`](vectors_b7.json). L0's `gen_vectors.py` and `vectors.json` are unchanged.
- **How.** It is a second encoder, written for B7 from the spec ([1b-b5.md](../../work/1b-b5.md) r9, D35, erratum D36), §A.1–§A.6, §B.3 and §F. It imports nothing from `gen_vectors.py` and reads no Rust code or output. Its inputs are an explicit table in the script, not parsed from the spec, so a later spec edit does not change its output. Run it from the repository root:

  ```bash
  uv run --no-project --with cryptography==44.0.0 python docs/research/2026-11-24-b5-vectors/gen_vectors_b7.py --check
  ```

  Without `--check` it writes `vectors_b7.json`; with it, it compares its output with that file byte for byte. It exits 0 only if every cross-check below agrees.
- **Inputs.** Keys, actors, branches and `R1` are §F's "Setup". An intent number `n` is `IntentId::from_u64(n)`. Signer/author/grant are `D1/P/g1` and the branch is `MAIN` unless stated.

  | Op | Source | Case | Target | Payload | Intent | Parents | `auth_deps` |
  |---|---|---|---|---|---|---|---|
  | `m3` | §F | `Move` New `Dir` | Tree | New Dir under `ROOT`, name "d" | 34 | {`m2`} | — |
  | `m4` | §F | dependency of `tu` | Tree | Existing `m1` under `m3`, "a.md" | 35 (`p10`) | {`m3`} | — |
  | `m5` | §F | dependency of `tu` | Tree | Existing `c0` under `m3`, "notes.md" | 35 (`p10`) | {`m4`} | — |
  | `tu` | §F | `Undo` on `Tree` | Tree | Undo (P, 35) | 36 | {`m5`} | — |
  | `AN2` | §F | one-element frontier | Repo, branch `B` | Anchor "n2", "", {`k1`} | 47 | — | {`k1`} |
  | `AN4` | §F | two-element frontier | Repo | Anchor "n4", "", {`t0`, `tX`} | 49 | — | {`tX`} |
  | `b7rv` | B7 | `Revert` on `Tree` | Tree | Revert {`tu`} | 7001 | {`tu`} | — |
  | `b7d` | B7 | `Move` New `Dir`, non-root parent, non-ASCII name | Tree | New Dir under `m3`, name "été" (U+00E9 t U+00E9, 5 bytes) | 7002 | {`b7rv`} | — |
  | `b7u1` | B7 | `Insert` outside ASCII and the BMP | Doc(`c0`) | Insert{2, U+00E9 U+20AC U+1D11E `z`} (10 bytes, 4 scalars) | 7003 | {`t0`} | — |
  | `b7u2` | B7 | companion: a delete inside the multi-byte text | Doc(`c0`) | Delete{3, 1}, the U+20AC (position 3 in scalars and in UTF-16 units) | 7004 | {`b7u1`} | — |
  | `b7u3` | B7 | companion: a delete after the character outside the BMP | Doc(`c0`) | Delete{4, 1} of `ab` U+00E9 U+1D11E `z`: the `z`, scalar 4 but UTF-16 unit 5 | 7006 | {`b7u2`} | — |
  | `b7an` | B7 | two-element frontier, admitted, non-ASCII message | Repo | Anchor "b7", message `fronti` U+00E8 `re` U+0020 U+1D11E (15 bytes, 11 scalars), {`m1`, `tX`} | 7005 | — | {`m1`, `tX`} |

  The file's `cases` name, per gap, its **instances** (ops of the uncovered encoding) and its **companions** (ops that exercise it without being one: `m4` and `m5`, the moves `tu` covers; `b7u2` and `b7u3`, the deletes whose positions count `b7u1`'s scalars).

  The §F rows keep their §F intent numbers. The hand-built `b7*` ops number from 7001 (7001–7006), outside the fixture table's numbering and the Rust tests' other hand-built ranges. Their dependencies `g1`, `g2`, `c0`, `t0`, `tX`, `k1`, `m1` and `m2` are L0 ops.
- **Expected outcomes,** derived from the spec: every op passes stages 1–4 and 6. On a ledger pinned to `R1`, delivered with its closure, `AN4` is `InvalidAnchor:NotAntichain` (§F) and every other op is admitted. `b7rv` is authorized because `edge(P, tu) = level(tu) = UNDO_OWN` (undo spec V3), and `g1` carries every capability.
- **Cross-checks,** all agreeing when the file was generated:
  - the eight L0 dependencies, re-encoded by this script, equal `vectors.json` byte for byte (body, `OpId`, signature). The two scripts are separate encoders of the same text;
  - every §F intent number used equals L0's published number, and the six keys and `R1` equal L0's;
  - every signature verifies under `TAG_OP_SIG` and not over the bare body;
  - byte checks of the traps in §A.6: `m3` and `b7d` end in `03 00 01` (Move, New, Dir) followed by their parent and name; `tu` and `b7rv` have target tag `01` with no `DocId`; `b7u1`'s `str` length is 10; `b7u3`'s position 4 is the `z` as a scalar and UTF-16 unit 5; `b7an`'s message is 15 bytes.
- **Use.** `crates/deve-ledger/tests/vectors_b7.rs` builds the same ops with `deve_ledger::encode`, from the frozen fixture rows and its own transcription of the `b7*` inputs, and must reproduce every body, `OpId` and signature byte for byte. It also decodes the file's bytes, runs stages 1–4 and 6, and delivers each op to a ledger.
