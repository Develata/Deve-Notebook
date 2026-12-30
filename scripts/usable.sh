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

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

deve=${DEVE:-$(dirname "$0")/../target/debug/deve}
[ -x "$deve" ] || fail "no program at $deve: build it, or set DEVE"

# A command that fails here must end the script: bash 3.2 takes `cd ""` for the current
# directory. Nothing is removed before all of this is known.
made=$(mktemp -d /tmp/deve-usable.XXXXXX) || fail "no temporary directory"
[[ $made =~ ^/tmp/deve-usable\.[A-Za-z0-9]{6}$ ]] && [ -d "$made" ] && [ ! -L "$made" ] \
  || fail "no temporary directory: '$made'"
# The real path, since the CLI refuses some links. It is short, since a socket's path is
# limited.
outer=$(cd -- "$made" && pwd -P) || fail "$made cannot be entered"
# `mkdir` makes it or fails, whatever `mktemp` gave. So this one is the script's own, and the
# only one that is removed with what is in it.
base=$outer/d
mkdir -m 700 -- "$base" || fail "no temporary directory: '$made' is somebody else's"

export DEVE_STORE=$base/store
# Never the user's own: `~/.deve` comes from the account and not from HOME.
places=(--state-dir "$base/state" --runtime-dir "$base/run")

# The processes of this private runtime. `ps` is the one way to them that every system has: the CLI
# starts them, and they end by themselves only after a while. If it fails, so does this.
hosts() {
  ps -A -ww -o pid=,args= | awk -v runtime="$base/run" \
    'index($0, " host ") && index($0, runtime) && !index($0, "awk") { print $1 }'
}

end_hosts() {
  local running pid
  running=$(hosts) || { echo "FAIL: the hosts cannot be listed" >&2; return 1; }
  for pid in $running; do kill -TERM "$pid" 2>/dev/null || true; done
  for _ in $(seq 200); do
    running=$(hosts) || { echo "FAIL: the hosts cannot be listed" >&2; return 1; }
    [ -z "$running" ] && return 0
    sleep 0.05
  done
  echo "FAIL: the host does not end" >&2
  return 1
}

cleanup() {
  local code=$?
  trap - EXIT
  end_hosts || code=1
  rm -rf -- "$base" || code=1
  # Whatever else is in it is not from here, and stays.
  rmdir -- "$outer" || code=1
  exit "$code"
}
trap cleanup EXIT

# The document must be what was written.
reads() {
  "$deve" checkout "${places[@]}" --path /diary.md >"$base/read" || fail "the text cannot be read"
  cmp "$base/read" "$base/expected" >&2 || fail "the text that was read is not the one written"
}

# Create the repository. The root key is new, and nobody keeps it.
mkdir -m 700 "$base/run" "$base/keys"
"$deve" init "${places[@]}" --root "$base/keys/root.age" \
  --passphrase-fd 3 --card-fd 4 3<<<"public-usable-test" 4>"$base/card"
[ -s "$base/card" ] || fail "init gave no recovery card"

# Write, twice.
"$deve" doc create "${places[@]}" --path /diary.md
printf 'first line\n' >"$base/expected"
"$deve" doc edit "${places[@]}" --path /diary.md --base tip --file - <"$base/expected"
reads
printf 'first line\nsecond line\n' >"$base/expected"
"$deve" doc edit "${places[@]}" --path /diary.md --base tip --file - <"$base/expected"

# Reopen: another host, which has nothing but the store.
before=$(hosts) || fail "the hosts cannot be listed"
[ -n "$before" ] || fail "no host serves the store"
end_hosts || exit 1
reads
after=$(hosts) || fail "the hosts cannot be listed"
[ -n "$after" ] && [ "$after" != "$before" ] || fail "the store was not opened again"

echo "usable: created, edited, reopened and read" >&2
