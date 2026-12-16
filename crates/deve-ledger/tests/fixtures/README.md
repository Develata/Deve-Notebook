# Pre-P5 schema 1 fixture

`pre-p5-store.redb.fixture` is the unmodified `ledger.redb` produced by
`08c3557d9550cda8eeb1a2fb02866eb8edfdccde`, using the baseline's
`rust-toolchain.toml` and locked redb 5.0.0. It contains the R1 genesis
grant `g1`, the document-creating move `c0` and the text insert `t0`,
delivered in that order with no clock. The generator closes the store
before the file is copied. Schema is 1 and none of the three P5 tables
exists. The fixture is 131,072 bytes.

From the repository root, run the following. The baseline export goes to
a new temporary directory on each invocation.

```bash
set -euo pipefail
fixture_files="$PWD/crates/deve-ledger/tests/fixtures"
baseline=$(cd "$(mktemp -d)" && pwd -P)
git archive 08c3557d9 | tar -x -C "$baseline"
cp "$fixture_files/make_pre_p5_store.rs" "$baseline/crates/deve-ledger/tests/"
cd "$baseline"
P5_FIXTURE_OUTPUT="$baseline/pre-p5-store" \
  cargo test --locked -p deve-ledger --features store,testkit --test make_pre_p5_store
cp "$baseline/pre-p5-store/ledger.redb" "$fixture_files/pre-p5-store.redb.fixture"
shasum -a 256 "$fixture_files/pre-p5-store.redb.fixture"
```

SHA-256 of the checked-in fixture
`0a03a26669350408fa3075c00425ff66545221a11e2680b0f39f3767ccf12eca`.
