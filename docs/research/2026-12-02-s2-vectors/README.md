# S2 §1 vectors: request digest and local session proof (2026-12-02)

> Historical record. For current scope and status see [work/2-s2.md](../../work/2-s2.md).

- **What.** The request digest of both write forms, and the local session proof, as the draft [2-s2.md](../../work/2-s2.md) §1 defines them.
  - **Signed entries:** E1–E4.
  - **Commands:** C1–C5, using `doc.edit` with the args of S2 §6. Since study 2 (D48), its input is tagged splices or whole content.
  - **The session proof:** S1.
- **How.** [`gen_vectors.py`](gen_vectors.py) encodes from §1 alone. It uses `hashlib` for SHA-256 and `cryptography` 44.0.0 for Ed25519 (RFC 8032, deterministic), and reads no Rust code or output.
  - **Signed entries** use L0's published frames `g1` and `g2` ([`../2026-11-24-b5-vectors/vectors.json`](../2026-11-24-b5-vectors/vectors.json)), read as data. The script recomputes their `OpId`s first.
  - **Running it,** from the repository root:

    ```bash
    uv run --no-project --with cryptography==44.0.0 python docs/research/2026-12-02-s2-vectors/gen_vectors.py --check
    ```

    Without `--check` it writes [`vectors.json`](vectors.json). With it, it compares its output with that file byte for byte.
  - **Exit status.** It exits 0 only if every internal check passes:
    - the two new tags are prefix-free with B5's five;
    - the L0 `OpId`s recompute;
    - the session proof verifies under its own tag and fails under `TAG_OP_SIG`;
    - no two vectors share a digest.
- **Sensitivity.** Each variant changes one thing and gets a different digest:

  | Variant | Change |
  |---|---|
  | E3 | E2's frame order |
  | E4 | E1's signature bytes |
  | C2 | C1's author |
  | C3 | C1's `merge` flag |
  | C4 | C1's text, in another Unicode form of the same character |
  | C5 | C1's input as whole content instead of splices |

- **Evidence class: reproduced by an independent encoder, in part** ([study 2](../2026-12-03-s2-study2.md)).
  - E1–E4, and C1–C4 before the input tag, were reproduced byte for byte by Codex's own encoder.
  - After the tag, C1 and C5 equal Codex's independent results.
  - The new C2–C4 are this script's alone.

  The Rust encoder in `deve-model` must reproduce every vector (P5, P6).
- **Provisional.** C1–C5 use `doc.edit` args that the catalog section has not fixed yet. They are regenerated before sign-off if those args differ.
