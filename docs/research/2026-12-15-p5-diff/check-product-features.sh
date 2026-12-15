#!/usr/bin/env bash
# Fails closed unless the product build of `deve` has `deve-core` without `testkit`.
# With arguments, checks that one `cargo tree` selection instead (the negative controls).
set -u
crate=${CRATE:-deve-core}

run() {  # run ARGS...: cargo tree's output; a Cargo failure fails closed
  local out rc=0
  out=$(cargo tree --locked --prefix none "$@") || rc=$?
  [ "$rc" -eq 0 ] || { echo "FAIL: cargo tree $* exited $rc" >&2; exit 1; }
  printf '%s\n' "$out"
}

has() {  # has PATTERN TEXT: 0 found, 1 absent; a grep error fails closed
  local rc=0
  grep -q -- "$1" <<<"$2" || rc=$?
  [ "$rc" -le 1 ] || { echo "FAIL: grep exited $rc" >&2; exit 1; }
  return "$rc"
}

check() {  # check REQUIRE_PRESENT SELECTION...
  local require=$1 deps feats
  shift
  deps=$(run -e normal "$@") || exit 1
  if ! has "^$crate v" "$deps"; then
    [ "$require" = no ] && return 0
    echo "FAIL: $crate missing from $*" >&2
    exit 1
  fi
  # The inverted feature tree lists every feature of the crate that the
  # selection enables, whichever package's feature turned it on.
  feats=$(run -e features -i "$crate" "$@") || exit 1
  if has "^$crate feature \"testkit\"" "$feats"; then
    echo "FAIL: $crate's testkit enabled in $*" >&2
    exit 1
  fi
}

if [ "$#" -gt 0 ]; then
  check no "$@"
else
  check yes -p deve
  check no -p deve --no-default-features
fi
echo "ok"
