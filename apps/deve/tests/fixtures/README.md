# P4 §A fixtures

- `rfc8410-v1.pem` and `rfc8410-v2.pem` are both private-key examples from
  [RFC 8410 §10.3](https://www.rfc-editor.org/rfc/rfc8410.html#section-10.3).
- `bip39-english-256.tsv` contains the entropy and word fields of all eight
  English 256-bit entries from
  [Trezor's vectors.json](https://github.com/trezor/python-mnemonic/blob/b57a5ad77a981e743f4167ab2f7927a55c1e82a8/vectors.json)
  at commit `b57a5ad77a981e743f4167ab2f7927a55c1e82a8`.
- `root-payload-v1.bin` is the draft v1 L0 R1 payload, with version encoded
  as a big-endian integer. Its repository ID comes from the L0 vector.
  SHA-256 `ef626b6f9428e00e4d6fbcc041540b735b92558103e0d92ec3623b488a7056fe`.
- `go-logn18.age` seals the R1 payload. `go-logn18.passphrase` contains
  the public test passphrase followed by a newline.

The Go fixture was made from the workspace root with Go age v1.3.2 and
`age-plugin-batchpass` on PATH.

```sh
PATH=/opt/homebrew/bin:$PATH AGE_PASSPHRASE_FD=3 AGE_PASSPHRASE_WORK_FACTOR=18 \
  /opt/homebrew/bin/age -e -j batchpass \
  -o apps/deve/tests/fixtures/go-logn18.age \
  apps/deve/tests/fixtures/root-payload-v1.bin \
  3< apps/deve/tests/fixtures/go-logn18.passphrase
```

## P4b store fixture

`pre-p2b.bin` is an empty schema-v1 store without the reachability tables.
It uses the public L0 R1 root (seed `[1; 32]`, nonce `[0; 16]`),
`Options::default()` with entropy filled with byte `9`, and no usable clock.
To regenerate it, close the store after `Store::create`. Open `ledger.redb`
with redb 5.0.0 and use the same deletion as P2b's recovery test. In one
transaction, delete the `&[u8] → &[u8]` tables `reach_L_op`, `reach_R_op`,
`reach_L_node`, `reach_R_node`, `reach_L_chain`, `reach_R_chain` and
`reach_L_revoke`. Commit and close redb before copying the file.

SHA-256 `936265fe318149859835d6eb7e3e1119b65bd7e8ce52ba1b12fd0e30883ffb20`.
