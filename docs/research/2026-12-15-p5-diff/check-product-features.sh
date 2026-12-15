#!/usr/bin/env bash
# Fails closed unless the product build of `deve` has `deve-core` without `testkit`.
# With arguments, checks that one `cargo tree` selection instead (the negative controls).
#
# Exit codes, so that each negative control can assert its own failure:
#   0 ok; 2 cargo failed; 3 the crate is missing from a product selection;
#   4 the crate's testkit is enabled; 6 cargo gave no well-formed tree.
#
# Edges are `normal,build,features`: `-e features` alone also follows dev-dependencies,
# which a `cargo build -p deve` never compiles, and would report their features.
#
# Matching uses only Bash's own `[[ ]]` on captured text: no here-string, pipe or
# external `grep`, whose own failure (a redirect that cannot be made) would read as
# "no match". A command substitution that cannot make its pipe yields empty text with
# status 0, so every tree must also be non-empty and start with its root's line.
# `CARGO` may name another program, for the fault-injection controls.
set -u
crate=${CRATE:-deve-core}
edges=normal,build
nl=$'\n'

run() {  # run ARGS...: cargo tree's output; a Cargo failure fails closed
  local out rc=0
  out=$("${CARGO:-cargo}" tree --locked --prefix none "$@") || rc=$?
  [ "$rc" -eq 0 ] || { echo "FAIL(2): cargo tree $* exited $rc" >&2; exit 2; }
  printf '%s' "$out"
}

line() {  # line TEXT PREFIX: does some line of TEXT start with PREFIX?
  [[ "$nl$1" == *"$nl$2"* ]]
}

check() {  # check SELECTION...
  local deps feats
  deps=$(run -e "$edges" "$@") || exit $?
  # The first line is the first selected package's own `name vX.Y.Z (...)`.
  [[ "$deps" == [a-z]*" v"[0-9]* ]] || { echo "FAIL(6): no tree for $*" >&2; exit 6; }
  if ! line "$deps" "$crate v"; then
    [ "$mode" = control ] && return 0
    echo "FAIL(3): $crate missing from $*" >&2
    exit 3
  fi
  # The inverted feature tree lists every feature of the crate that the
  # selection enables, whichever package's feature turned it on.
  feats=$(run -e "$edges,features" -i "$crate" "$@") || exit $?
  [[ "$feats" == "$crate v"* ]] || { echo "FAIL(6): no inverted tree for $*" >&2; exit 6; }
  if line "$feats" "$crate feature \"testkit\""; then
    echo "FAIL(4): $crate's testkit enabled in $*" >&2
    exit 4
  fi
}

if [ "$#" -gt 0 ]; then
  mode=control
  check "$@"
else
  mode=product
  check -p deve
  check -p deve --no-default-features
  check -p deve --all-features
fi
echo "ok"
