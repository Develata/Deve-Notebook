# B5 Op v1 test vectors (L0, 2026-11-24)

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
