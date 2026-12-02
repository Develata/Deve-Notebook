# S2 §1 vectors: request digest and local session proof (2026-12-02)

- **What.** The request digest of both write forms, and the local session proof, as the draft [2-s2.md](../../work/2-s2.md) §1 defines them.
  - **Signed entries:** E1–E4.
  - **Commands:** C1–C4, using `doc.edit` with provisional args.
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

- **Evidence class: single implementation.** The vectors show how §1 reads to one encoder. The Rust encoder in `deve-model` must reproduce them byte for byte (P5, P6), and the joint cross-model review of S1 and S2 may recompute them.
- **Provisional.** C1–C4 use `doc.edit` args that the catalog section has not fixed yet. They are regenerated before sign-off if those args differ.
