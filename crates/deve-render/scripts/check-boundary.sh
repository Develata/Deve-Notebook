#!/usr/bin/env bash
# ADR 0026: a host that links deve-render gets no engine, no ledger, no store
# and no network library. Prints the tree it judged.
#
#   check-boundary.sh              judge the real dependency tree
#   check-boundary.sh --self-test  show that prepared bad trees are rejected
set -euo pipefail

# Reads `cargo tree --prefix none` on stdin. Fails unless the tree is rooted at
# deve-render, contains the parser (so a truncated tree cannot pass) and holds
# no forbidden package.
judge() {
  awk '
    BEGIN {
      n = split("redb rusqlite sled tokio mio socket2 hyper reqwest ureq curl curl-sys isahc rustls native-tls openssl openssl-sys quinn tungstenite tokio-tungstenite winit softbuffer", list, " ")
      for (i = 1; i <= n; i++) forbidden[list[i]] = 1
    }
    NF == 0 { next }
    !root { root = $1; next }
    $1 == "comrak" { parser = 1 }
    ($1 ~ /^deve-/ && $1 != "deve-render") || ($1 in forbidden) {
      print "forbidden package: " $1 > "/dev/stderr"
      bad = 1
    }
    END {
      if (root != "deve-render") { print "the tree is not rooted at deve-render" > "/dev/stderr"; bad = 1 }
      if (!parser) { print "the tree is incomplete" > "/dev/stderr"; bad = 1 }
      exit bad
    }
  '
}

if [[ "${1:-}" == "--self-test" ]]; then
  good=$'deve-render v0.0.0\ncomrak v1.4.0\nthiserror v2.0.0'
  judge <<<"$good" || { echo "self-test: a good tree was rejected" >&2; exit 1; }
  for bad in "deve-core v0.0.0" "deve-ledger v0.0.0" "deve-model v0.0.0" "redb v5.0.0" "tokio v1.0.0"; do
    if judge <<<"$good"$'\n'"$bad" 2>/dev/null; then
      echo "self-test: a tree with '$bad' was accepted" >&2
      exit 1
    fi
  done
  for bad in "" "deve-render v0.0.0" $'comrak v1.4.0\ncomrak v1.4.0'; do
    if judge <<<"$bad" 2>/dev/null; then
      echo "self-test: an incomplete tree was accepted" >&2
      exit 1
    fi
  done
  echo "self-test: ok"
  exit 0
fi

tree=$(cargo tree --locked -p deve-render --all-features --target all -e normal,build --prefix none --no-dedupe)
tree=$(awk '!seen[$0]++' <<<"$tree")
echo "$tree"
judge <<<"$tree"
