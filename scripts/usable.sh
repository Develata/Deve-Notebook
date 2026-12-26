#!/usr/bin/env bash
# "Usable" (Phase 2): a headless notebook on one machine, driven by the CLI alone.
#
# From an empty configuration: create a repository, create and edit a document, end the
# host, and read the edited text back through another host. Everything is made in a
# temporary directory, which is removed at the end with the host and the root key in it.
#
#   DEVE=/path/to/deve scripts/usable.sh     another build than target/debug/deve
#
# Exit code 0 is a pass. Any other is a failure, and the last line on stderr says of what.
set -euo pipefail

deve=${DEVE:-$(dirname "$0")/../target/debug/deve}
[ -x "$deve" ] || { echo "FAIL: no program at $deve: build it, or set DEVE" >&2; exit 1; }

# Short, since a socket's path is limited, and without links, since the CLI refuses some.
base=$(cd "$(mktemp -d /tmp/deve-usable.XXXXXX)" && pwd -P)
export DEVE_STORE=$base/store
# Never the user's own: `~/.deve` comes from the account and not from HOME.
places=(--state-dir "$base/state" --runtime-dir "$base/run")

# The hosts of this store. `ps` is the one way to them that every system has: the CLI
# starts them, and they end by themselves only after a while.
hosts() {
  ps -A -ww -o pid=,args= | awk -v store="$DEVE_STORE" \
    'index($0, " host ") && index($0, store) && !index($0, "awk") { print $1 }'
}

end_hosts() {
  local pid
  for pid in $(hosts); do kill -TERM "$pid" 2>/dev/null || true; done
  for _ in $(seq 200); do
    [ -z "$(hosts)" ] && return
    sleep 0.05
  done
  echo "FAIL: the host does not end" >&2
  return 1
}

cleanup() {
  local code=$?
  end_hosts || code=1
  rm -rf -- "$base"
  exit "$code"
}
trap cleanup EXIT

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

# Create the repository. The root key is new, and nobody keeps it.
mkdir -m 700 "$base/run" "$base/keys"
"$deve" init "${places[@]}" --root "$base/keys/root.age" \
  --passphrase-fd 3 --card-fd 4 3<<<"public-usable-test" 4>"$base/card"
[ -s "$base/card" ] || fail "init gave no recovery card"

# Write.
"$deve" doc create "${places[@]}" --path /diary.md
printf 'first line\n' | "$deve" doc edit "${places[@]}" --path /diary.md --base tip --file -
printf 'first line\nsecond line\n' >"$base/expected"
"$deve" doc edit "${places[@]}" --path /diary.md --base tip --file - <"$base/expected"

# Reopen: another host, which has nothing but the store.
before=$(hosts)
[ -n "$before" ] || fail "no host serves the store"
end_hosts
"$deve" checkout "${places[@]}" --path /diary.md >"$base/read"
after=$(hosts)
[ -n "$after" ] && [ "$after" != "$before" ] || fail "the store was not opened again"
cmp "$base/read" "$base/expected" >&2 || fail "the text that was read is not the one written"

echo "usable: created, edited, reopened and read" >&2
