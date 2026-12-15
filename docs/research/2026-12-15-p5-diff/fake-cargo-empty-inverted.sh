#!/usr/bin/env bash
# A fault-injection stand-in for `cargo`, for check-product-features.sh's controls:
# answers the forward tree as Cargo does, and an inverted tree (`-i`) with nothing,
# status 0. The check must refuse (exit 6), never read it as "testkit absent".
for arg in "$@"; do
  [ "$arg" = -i ] && exit 0
done
exec cargo "$@"
