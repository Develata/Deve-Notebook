#!/usr/bin/env bash
# Round-3 fix gates, run in the worktree.
cd /Users/develata/gitclone/Deve-Notebook-p2c || exit 2
echo "HEAD $(git rev-parse HEAD); changed paths: $(git status --porcelain | wc -l)"
git status --porcelain
run() {
  echo "===== $*"
  "$@" > /tmp/claude-501/gate.log 2>&1
  local rc=$?
  grep -E '^test result|FAILED|panicked|^error' /tmp/claude-501/gate.log
  echo "exit $rc"
}
mkdir -p /tmp/claude-501
run cargo fmt --all --check
run cargo clippy --locked --workspace --all-targets -- -D warnings
run cargo clippy --locked -p deve-crdt --all-targets --all-features -- -D warnings
run cargo test --locked --workspace
run cargo test --locked -p deve-crdt --all-features --test trusted_replay
run cargo test --locked -p deve-crdt --all-features --release -- trusted
