#!/usr/bin/env bash
# H12 publication controls. Uses the runners' jq and no host or credentials.
set -euo pipefail
cd "$(dirname "$0")/.."
# shellcheck source=container-common.sh
source ./container-common.sh
fail() { echo "$1" >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"

jq -n '("a" * 64) as $sha | {
    scenario:"load", source_sha:"fixture", source_dirty:false, scale:"smoke", exit_code:0,
    os:"macos fixture", toolchain:"fixture", hardware:"fixture", profile:"fixture",
    seed:182, binary_identity:$sha, command:["load"], workload:{people:2},
    inputs_sha256:{host_binary:$sha, driver_binary:$sha, store_db:$sha, setup_record:$sha,
                   import_frames:$sha, owner_binary:$sha, owner_fixture:$sha}
}' > load.json
owner=$(jq -r .inputs_sha256.owner_binary load.json)
jq --arg load "$(shasum -a 256 load.json | cut -d' ' -f1)" '
    .scenario="joint_unlock" | .host_pid=10 | .unlock_pid=11 | .workload.log_n=17 |
    .inputs_sha256.load=$load | .load_ok=true |
    .samples=[{begin_ns:5,end_ns:10,host_rss:9,unlock_rss:4},
              {begin_ns:11,end_ns:17,host_rss:3,unlock_rss:7}] |
    .host_peak=9 | .unlock_peak=7 | .joint_peak=13
' load.json > joint.json
check_joint load.json joint.json "$owner" macos

for change in '.joint_peak=16' '.host_peak=99' '.unlock_peak=22' '.samples=[]' \
    '.samples[1].host_rss=0' '.samples[1].begin_ns=1' '.inputs_sha256.load="x"' \
    '.inputs_sha256.owner_binary="x"' '.load_ok=false' '.workload.log_n=18' \
    '.host_pid=.unlock_pid' '.exit_code=1' 'del(.hardware)' 'del(.command)' \
    'del(.inputs_sha256.driver_binary)'; do
    jq "$change" joint.json > altered.json
    if (check_joint load.json altered.json "$owner" macos) 2>/dev/null; then
        fail "unexpectedly accepted $change"
    fi
    echo "refused $change"
done
