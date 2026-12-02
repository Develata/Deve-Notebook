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
