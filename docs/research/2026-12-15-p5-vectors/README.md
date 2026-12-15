# P5-0 vectors: the command form's bytes (2026-12-16)

- **What.** The request and the digest of every durable command at `method_version` 1. The bytes follow S2 §1.4 and §6, with the args table of [2-p5.md](../../work/2-p5.md), "P5-0: bytes, errata and vectors" (owner item 2, signed D56). The set also holds item 12 (b)'s alias-table fingerprints.
- **How.** [`gen_vectors.py`](gen_vectors.py) encodes from those texts alone. It uses only the standard library: SHA-256 from `hashlib`, and nothing is signed. It reads no Rust code or output. B5's L0 fixture ops ([`../2026-11-24-b5-vectors/vectors.json`](../2026-11-24-b5-vectors/vectors.json)) and S2's vectors ([`../2026-12-02-s2-vectors/vectors.json`](../2026-12-02-s2-vectors/vectors.json)) are read as data. Run it from the repository root:

  ```bash
  python3 docs/research/2026-12-15-p5-vectors/gen_vectors.py --check
  ```

  Without `--check` it writes [`vectors.json`](vectors.json). With it, it compares its output with that file byte for byte.

## The vectors

Each command vector carries:

- its typed input;
- the store it is judged in;
- the expected outcome;
- the full request hex, its length and its digest.

| Name | Method | Expected |
|---|---|---|
| T1 | `doc.create` | committed |
| T2 | `dir.create` | committed |
| T3 | `tree.rename` | committed |
| T4 | `tree.move` | `NotADirectoryTarget{dst}`, recorded |
| T5 | `tree.delete` | committed |
| T6 | `tree.move` to `TRASH` | committed; a request distinct from T5 |
| T7 | `tree.restore` | `NotTrashedInBase`, recorded |
| C6 | `doc.edit`: B5's `e1` as a command | committed; the built op is `e1` |
| C7 | `doc.edit`: replace `b` with U+1F642 | committed |
| AC1 | `anchor.create`: B5's `AN3` as a command | committed; the built op is `AN3` |
| UN1 | `undo.intent` | committed |
| RD1 | `redo.ops`, with an empty set | `InvalidRevert`, recorded |
| AL1 | `branch.alias.put` with no `expected` | committed, with no ops |
| AL2 | `branch.alias.put` with `expected` | `AliasChanged`, recorded |
| AL3 | `branch.alias.remove` | `AliasChanged`, recorded |

**Negative cases** come in three of the spec's four groups. The fourth group, settlement rejections, is RD1 above.

| Group | Names | What |
|---|---|---|
| Not encodable | N1–N6 | an option tag `02`; a trailing byte; a length past the end; a set out of order; a set with a repeat; `method_version` 2. Each fails the generator's strict decoder for its own reason. |
| Legal bytes, other digest | D1–D4, N6 | another author; another intent; `Some(MAIN)` against `None`; a combining character kept as given; N6's digest against RD1's. |
| Argument rejections before settlement | X1–X9 | `ReservedNode` on `node` before `name`'s fault; `TRASH` as a node; a slash; `..`; 256 bytes; an empty anchor name; a 16,385-byte message; `main` as an alias name; splices out of order. |

The expected outcomes are what P5-6's tests check, each in the store the vector names.

## What the script checks

It exits 0 only if every check below passes:

- **S2 §1.10's vectors** are reproduced from their inputs: C1–C5 and E1–E4.
- **C6** builds its op from the command, using S2 §2.6's minimal `auth_deps` over B5 §F's dependency edges. The op is `e1`'s body byte for byte, with `OpId` `95f490db…`.
- **AC1** builds `AN3` the same way. It uses owner item 3 (g)'s anchor construction: empty `parents`, and `auth_deps = {g1}`.
- **Decoding:** every command vector decodes strictly, and every negative case in the first group fails.
- **Sensitivity:** no two encodable vectors share a digest.
- **Boundary values decode:** a 255-byte tree name, a 16,384-byte message, and U+0000 in an anchor name.

**Negative controls** (2026-12-16). Each was a one-line mutation of a scratch copy, which then exited 1:

- C6's `Delete{0, 1}`, its `parents` `{tX}`, or the `c0` edge dropped from the past;
- C1's text changed;
- AC1's name changed;
- the decoder accepting a repeat, trailing bytes, or option tag `02`;
- a changed JSON field.

## Evidence class

These are Claude's vectors alone. The gate is P5-1's Rust encoder, written by Codex, which reproduces every vector byte for byte. The study's sample prefixes are a cross-check only.

Owner item 6 adds no vectors here: it was decided as "S1 as signed", and S1's storage vectors stay as they are.
