#!/bin/zsh
# P2c-0 acceptance commands, each with its exit code.
cd /Users/develata/gitclone/Deve-Notebook-p2c || exit 2
echo "HEAD $(git rev-parse HEAD); status: $(git status --porcelain | wc -l | tr -d ' ') changed paths"
run() {
  echo "\n===== $* ====="
  "$@" 2>&1 | grep -E "^(test result|error|warning: unused|    Finished|running|failures:|    trusted|test trusted)|FAILED|panicked" | grep -v "^test trusted.* ok$"
  echo "exit ${pipestatus[1]}"
}
run cargo fmt --all --check
run cargo clippy --locked --workspace --all-targets -- -D warnings
run cargo test --locked --workspace
run cargo test --locked -p deve-ledger -- --include-ignored
run cargo build --locked -p deve-model --target wasm32-unknown-unknown
run cargo clippy --locked -p deve-ledger --all-targets --features store -- -D warnings
run cargo check --locked -p deve-ledger --lib --no-default-features --features store
run cargo test --locked -p deve-ledger --features store,testkit -- --include-ignored
echo "\n===== cargo tree: no testkit feature of deve-ledger or deve-crdt in the store build ====="
set -o pipefail
cargo tree --locked -p deve-ledger --no-default-features --features store -e normal,build,features -i deve-ledger -i deve-crdt --prefix none | awk '/feature "testkit"/ { found = 1 } END { exit found }'
echo "exit $?"
echo "\n===== cargo tree: no redb in the default build ====="
cargo tree --locked -p deve-ledger -e normal,build --prefix none | awk '$1 == "redb" { found = 1 } END { exit found }'
echo "exit $?"
set +o pipefail
run cargo test --locked -p deve-crdt --all-features -- --include-ignored
run cargo test --locked --release -p deve-crdt --all-features trusted
echo "\n===== cargo test --locked --release -p deve-crdt --all-features trusted -- --list ====="
cargo test --locked --release -p deve-crdt --all-features trusted -- --list 2>/dev/null | grep -E ": test$|tests,"
echo "exit ${pipestatus[1]}"
echo "\n===== release per-name results ====="
cargo test --locked --release -p deve-crdt --all-features trusted 2>&1 | grep -E "^test [^ ]*trusted[^ ]* \.\.\. |^test result"
echo "exit ${pipestatus[1]}"
run cargo clippy --locked -p deve-crdt --all-targets --all-features -- -D warnings
run cargo build --locked -p deve-crdt --target wasm32-unknown-unknown
run cargo build --locked -p deve-model --target wasm32-unknown-unknown
echo "\n===== profile overflow-checks: overrides in the environment and in cargo config ====="
env | grep -E "^CARGO_PROFILE|^RUSTFLAGS|^CARGO_BUILD_RUSTFLAGS" || echo "no CARGO_PROFILE_*, RUSTFLAGS or CARGO_BUILD_RUSTFLAGS in the environment"
ls .cargo/config.toml .cargo/config ~/.cargo/config.toml ~/.cargo/config 2>/dev/null || echo "no cargo config file in the repo or in ~/.cargo"
echo "\n===== profile overflow-checks: the manifest ====="
grep -nA6 "^\[profile" Cargo.toml || echo "no [profile] section in Cargo.toml: release uses the default overflow-checks = false"
echo "\n===== watchdog negative control alone, P2C_WATCHDOG_CONTROL=1, outer limit 60 s ====="
start=$(date +%s)
P2C_WATCHDOG_CONTROL=1 perl -e 'alarm 60; exec @ARGV' cargo test --locked -p deve-crdt --all-features --test trusted_replay trusted::trusted_watchdog_negative_control -- --exact 2>&1 | grep -E "^test |test result|did not finish|finished in"
echo "exit ${pipestatus[1]} (101: libtest failure; 142: the outer alarm); wall $(( $(date +%s) - start )) s"
echo "\n===== watchdog should_panic test alone ====="
perl -e 'alarm 60; exec @ARGV' cargo test --locked -p deve-crdt --all-features --test trusted_replay trusted::trusted_watchdog_control_never_finishes -- --exact 2>&1 | grep -E "^test |test result"
echo "exit ${pipestatus[1]}"
