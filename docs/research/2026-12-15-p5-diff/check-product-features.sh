#!/usr/bin/env bash
# Fails closed unless the product build of `deve` has `deve-core` without `testkit`.
# With arguments, checks that one `cargo tree` selection instead (the negative controls).
#
# Exit codes, so that each negative control can assert its own failure:
#   0 ok; 2 cargo failed; 3 the crate is missing from a product selection;
#   4 the crate's testkit is enabled; 5 grep failed.
#
# Edges are `normal,build,features`: `-e features` alone also follows dev-dependencies,
# which a `cargo build -p deve` never compiles, and would report their features.
set -u
crate=${CRATE:-deve-core}
edges=normal,build

run() {  # run ARGS...: cargo tree's output; a Cargo failure fails closed
  local out rc=0
  out=$(cargo tree --locked --prefix none "$@") || rc=$?
  [ "$rc" -eq 0 ] || { echo "FAIL(2): cargo tree $* exited $rc" >&2; exit 2; }
  printf '%s\n' "$out"
}

has() {  # has PATTERN TEXT: 0 found, 1 absent; a grep error fails closed
  local rc=0
  grep -q -- "$1" <<<"$2" || rc=$?
  [ "$rc" -le 1 ] || { echo "FAIL(5): grep exited $rc" >&2; exit 5; }
  return "$rc"
}

check() {  # check REQUIRE_PRESENT SELECTION...
  local require=$1 deps feats
  shift
  deps=$(run -e "$edges" "$@") || exit $?
  if ! has "^$crate v" "$deps"; then
    [ "$require" = no ] && return 0
    echo "FAIL(3): $crate missing from $*" >&2
    exit 3
  fi
  # The inverted feature tree lists every feature of the crate that the
  # selection enables, whichever package's feature turned it on.
  feats=$(run -e "$edges,features" -i "$crate" "$@") || exit $?
  if has "^$crate feature \"testkit\"" "$feats"; then
    echo "FAIL(4): $crate's testkit enabled in $*" >&2
    exit 4
  fi
}

if [ "$#" -gt 0 ]; then
  check no "$@"
else
  check yes -p deve
  check no -p deve --no-default-features
  check yes -p deve --all-features
fi
echo "ok"
