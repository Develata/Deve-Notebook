#!/usr/bin/env bash
# Also check the desktop and its shared libraries in the default run.
# The deve product selection checks that the tests type-check without
# owner. Cargo check shares the target directory and links no test suite.
# Fails closed unless the product build of `deve` has `deve-local`, `deve-core`, `deve-model` and
# `deve-protocol` without `testkit`, and `deve` itself without its own `testkit`
# (the test seams of `host::Env`). `deve`'s `--all-features` selection is not
# checked for `deve`: that selection enables it by definition.
# Set CRATE to check just that crate; an empty CRATE is the same as none.
# With arguments, checks that one `cargo tree` selection instead (the negative controls).
#
# Exit codes, so that each negative control can assert its own failure:
#   0 ok; 2 cargo failed; 3 the crate is missing from a product selection;
#   4 testkit, desktop trace or shell probe enabled; 6 no well-formed tree.
#
# On success, stdout carries exactly one JSON object and nothing else, the
# acceptance evidence (P5-6): {"selections": [[ARG...], ...], "dependency_trees":
# [TEXT, ...]}, one entry per selection checked, in order. Each TEXT is the
# selection's dependency tree (`-e normal,build`) followed, when the crate is
# in it, by a line `--- inverted features ---` and the crate's inverted
# feature tree. Diagnostics go to stderr; a failure prints nothing on stdout.
# The object is valid JSON when Cargo's output is valid UTF-8 with no NUL, as
# Cargo's own is: the escaping below handles control characters, not invalid
# bytes, and a Bash variable cannot hold a NUL.
#
# Edges are `normal,build,features`: `-e features` alone also follows dev-dependencies,
# which a `cargo build -p deve` never compiles, and would report their features.
#
# Matching uses only Bash's own `[[ ]]` on captured text: no here-string, pipe or
# external `grep`, whose own failure (a redirect that cannot be made) would read as
# "no match". A command substitution that cannot make its pipe yields empty text with
# status 0, so every tree must also be non-empty and start with its root's whole
# line. Each tree is printed with `--format` so that its root line ends in `|END`:
# `{p}|END` forward, `{p}|{f}|END` inverted, where `{f}` is the comma-separated
# list of the crate's enabled features. A tree cut inside its root line therefore
# fails 6; one cut later is not detected, but cannot hide `testkit`, which is
# refused from the inverted root line itself. A root line is a
# package name, ` v`, a version `X.Y.Z` with an optional non-empty pre-release
# and build part, and an optional ` (source)`; the forward root must be the
# selection's `-p` package when the arguments start with `-p`, and the inverted
# root the checked crate.
# The JSON is escaped by Bash's own expansions, with no external program.
# `CARGO` may name another program, for the fault-injection controls.
set -u
crate=${CRATE:-deve-core}
edges=normal,build
version='v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?( \([^|]*\))?'
nl=$'\n'
selections=()
trees=()

run() {  # run ARGS...: cargo tree's output; a Cargo failure fails closed
  local out rc=0
  out=$("${CARGO:-cargo}" tree --locked --prefix none "$@") || rc=$?
  [ "$rc" -eq 0 ] || { echo "FAIL(2): cargo tree $* exited $rc" >&2; exit 2; }
  printf '%s' "$out"
}

line() {  # line TEXT PREFIX: does some line of TEXT start with PREFIX?
  [[ "$nl$1" == *"$nl$2"* ]]
}

json_string() {  # json_string TEXT: TEXT as a JSON string literal, in $REPLY
  local s=$1 i c hex
  s=${s//\\/\\\\}
  s=${s//\"/\\\"}
  s=${s//$'\n'/\\n}
  s=${s//$'\t'/\\t}
  s=${s//$'\r'/\\r}
  for ((i = 1; i < 32; i++)); do
    printf -v hex '%02x' "$i"
    printf -v c "\\x$hex"
    [[ "$s" == *"$c"* ]] && s=${s//"$c"/\\u00$hex}
  done
  REPLY="\"$s\""
}

record() {  # record TREE SELECTION...: keep one selection's evidence
  local tree=$1 arg args=""
  shift
  for arg in "$@"; do
    json_string "$arg"
    args+="${args:+,}$REPLY"
  done
  selections+=("[$args]")
  json_string "$tree"
  trees+=("$REPLY")
}

check() {  # check SELECTION...
  local deps feats root enabled package='[a-z][a-z0-9_-]*'
  [ "${1-}" = -p ] && [ "$#" -ge 2 ] && package=$2
  deps=$(run -e "$edges" --format '{p}|END' "$@") || exit $?
  # The first line is the first selected package's own `name vX.Y.Z (...)|END`.
  [[ "${deps%%"$nl"*}" =~ ^$package\ $version\|END$ ]] || { echo "FAIL(6): no tree for $*" >&2; exit 6; }
  if ! line "$deps" "$crate v"; then
    if [ "$mode" = control ]; then
      record "$deps" "$@"
      return 0
    fi
    echo "FAIL(3): $crate missing from $*" >&2
    exit 3
  fi
  # The inverted feature tree lists every feature of the crate that the
  # selection enables, whichever package's feature turned it on.
  feats=$(run -e "$edges,features" -i "$crate" --format '{p}|{f}|END' "$@") || exit $?
  root=${feats%%"$nl"*}
  [[ "$root" =~ ^"$crate"\ $version\|([a-z0-9_-]+(,[a-z0-9_-]+)*)?\|END$ ]] || { echo "FAIL(6): no inverted tree for $*" >&2; exit 6; }
  enabled=${root%|END}
  enabled=${enabled##*|}
  if [[ "$crate" == deve-desktop && ",$enabled," == *,trace,* ]]; then
    echo "FAIL(4): desktop trace enabled in $*" >&2
    exit 4
  fi
  if [[ "$crate" == deve-shell && ",$enabled," == *,probe,* ]]; then
    echo "FAIL(4): shell probe enabled in $*" >&2
    exit 4
  fi
  if [[ ",$enabled," == *,testkit,* ]] || line "$feats" "$crate feature \"testkit\""; then
    echo "FAIL(4): $crate's testkit enabled in $*" >&2
    exit 4
  fi
  record "$deps$nl--- inverted features ---$nl$feats" "$@"
}

if [ "$#" -gt 0 ]; then
  mode=control
  if [ -z "${CRATE:-}" ] && [ "${1:-}" = -p ] && [ "${2:-}" = deve-desktop ]; then
    crate=deve-desktop
    check "$@"
    crate=deve-shell
  fi
  check "$@"
else
  mode=product
  crates=("$crate")
  if [ -z "${CRATE:-}" ]; then crates+=(deve-local deve-model deve-protocol deve); fi
  for crate in "${crates[@]}"; do
    check -p deve
    check -p deve --no-default-features
    # `--all-features` turns `deve`'s own `testkit` on.
    [ "$crate" = deve ] || check -p deve --all-features
  done
  if [ -z "${CRATE:-}" ] || [ "${CRATE:-}" = deve ]; then
    # Keep check output off the product evidence stream.
    "${CARGO:-cargo}" check --locked -p deve --tests --no-default-features >&2 || {
      printf '%s\n' 'FAIL(2): deve tests without owner did not compile' >&2
      exit 2
    }
  fi
  if [ -z "${CRATE:-}" ]; then
    for crate in deve-desktop deve-shell deve-local deve-model deve-protocol; do
      check -p deve-desktop
    done
  fi
fi

joined_selections=""
joined_trees=""
for i in "${!selections[@]}"; do
  joined_selections+="${joined_selections:+,}${selections[$i]}"
  joined_trees+="${joined_trees:+,}${trees[$i]}"
done
printf '{"selections":[%s],"dependency_trees":[%s]}\n' "$joined_selections" "$joined_trees"
