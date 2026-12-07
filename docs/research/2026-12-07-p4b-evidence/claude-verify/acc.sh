#!/bin/bash
cd /Users/develata/gitclone/Deve-Notebook-p4b
O=/private/tmp/claude-501/s/772134967137/scratchpad/p4b/verify
run() { local n=$1; shift; local t0=$(date +%s); "$@" > $O/acc-$n.log 2>&1; local rc=$?; echo "step $n exit $rc $(( $(date +%s)-t0 ))s" >> $O/summary.txt; }
: > $O/summary.txt
run 1 cargo fmt --all --check
run 2 cargo clippy --locked --workspace --all-targets -- -D warnings
run 3 cargo test --locked --workspace
run 4 cargo test --locked -p deve-ledger -- --include-ignored
run 5 cargo test --locked -p deve-ledger --features store,testkit -- --include-ignored
run 6 cargo test --locked -p deve -- --include-ignored
run 7 cargo build --locked -p deve-model --target wasm32-unknown-unknown
run 8 cargo build --locked -p deve --no-default-features
run 9 bash -o pipefail -c 'cargo tree --locked -p deve --no-default-features -e normal,build --prefix none | awk '"'"'$1 == "age" || $1 == "bip39" { found = 1 } END { exit found }'"'"''
run 10 bash -o pipefail -c 'cargo tree --locked -p deve-ledger --no-default-features --features store -e normal,build,features -i deve-ledger -i deve-crdt --prefix none | awk '"'"'/feature "testkit"/ { found = 1 } END { exit found }'"'"''
echo done >> $O/summary.txt
