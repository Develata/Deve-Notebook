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
    seed:182, binary_identity:$sha, command:["load"], workload:{people:2,agents:2},
    memory:{host_resident_peak:9,host_high_water:null,readings:3,of_which_during_unlock:2},
    stress:{host_resident_before:8,host_high_water_before:null},
    container_config:{peak_line:null},peak_line_verdict:"not judged",
    inputs_sha256:{host_binary:$sha, driver_binary:$sha, store_db:$sha, setup_record:$sha,
                   import_frames:$sha, owner_binary:$sha, owner_fixture:$sha}
}' > load.json
owner=$(jq -r .inputs_sha256.owner_binary load.json)
jq --arg load "$(shasum -a 256 load.json | cut -d' ' -f1)" '
    .scenario="joint_unlock" | .host_pid=10 | .unlock_pid=11 | .workload.log_n=17 |
    .connections_before_unlock=4 | .connections_after_unlock=4 |
    .workload.unlock="before releasing the workload connections" |
    .inputs_sha256.load=$load | .load_ok=true |
    .samples=[{begin_ns:5,end_ns:10,host_rss:9,unlock_rss:4},
              {begin_ns:11,end_ns:17,host_rss:3,unlock_rss:7}] |
    (.samples[] |= (.host_hwm=null | .unlock_hwm=null)) |
    .host_peak=9 | .unlock_peak=7 | .joint_peak=13
' load.json > joint.json
check_joint load.json joint.json "$owner" macos

for change in '.joint_peak=16' '.host_peak=99' '.unlock_peak=22' '.samples=[]' \
    '.samples[1].host_rss=0' '.samples[1].begin_ns=1' '.inputs_sha256.load="x"' \
    '.inputs_sha256.owner_binary="x"' '.load_ok=false' '.workload.log_n=18' \
    '.host_pid=.unlock_pid' '.exit_code=1' 'del(.hardware)' 'del(.command)' \
    'del(.inputs_sha256.driver_binary)' '.connections_after_unlock=0' '.connections_before_unlock=3' \
    '.workload.unlock="after"' '.source_sha="other"' '.scale="full"' '.samples[0].end_ns=4' \
    '.samples[0].host_hwm=10' 'del(.samples[1].unlock_hwm)'; do
    jq "$change" joint.json > altered.json
    if (check_joint load.json altered.json "$owner" macos) 2>/dev/null; then
        fail "unexpectedly accepted $change"
    fi
    echo "refused $change"
done

jq '.os="linux fixture" | .memory.host_high_water=12 | .memory.host_high_water_before_load=11 | .stress.host_high_water_before=12 |
    .container_config.peak_line=12 | .peak_line_verdict="passed"' load.json > linux-load.json
jq --arg sha "$(shasum -a 256 linux-load.json | cut -d' ' -f1)" '
    .os="linux fixture" | .inputs_sha256.load=$sha |
    (.samples[] |= (.host_hwm=12 | .unlock_hwm=10))
' joint.json > linux.json
check_joint linux-load.json linux.json "$owner" linux
# Missing the line is an observation. Stress itself stays outside the line.
# The counters are approximate: a high water below an observed RSS, or below
# an earlier reading, is recorded and refuses nothing.
for change in '.memory.host_high_water=13 | .stress.host_high_water_before=13 | .peak_line_verdict="missed"' \
    '.stress.host_high_water_after=99' '.memory.host_resident_peak=13' \
    '.stress.host_high_water_before=11'; do
    jq "$change" linux-load.json > observed.json
    jq --arg digest "$(shasum -a 256 observed.json | cut -d' ' -f1)" \
        '.inputs_sha256.load=$digest' linux.json > observed-joint.json
    check_joint observed.json observed-joint.json "$owner" linux
done
for change in 'del(.samples[1].host_hwm)' '.samples[0].unlock_hwm=null' '.samples[0].host_hwm=0'; do
    jq "$change" linux.json > altered.json
    if (check_joint linux-load.json altered.json "$owner" linux) 2>/dev/null; then
        fail "unexpectedly accepted $change"
    fi
    echo "refused $change"
done

# Rebind the digest too. A recomputed but internally inconsistent report must
# fail on its counts and peaks, independently of the hash of the load.
reject_load() {
    local os=$1 load=$2 joint=$3 change=$4
    jq "$change" "$load" > altered-load.json
    jq --arg digest "$(shasum -a 256 altered-load.json | cut -d' ' -f1)" \
        '.inputs_sha256.load=$digest' "$joint" > rebound.json
    if (check_joint altered-load.json rebound.json "$owner" "$os") 2>/dev/null; then
        fail "unexpectedly accepted $change on $os"
    fi
    echo "refused $change on $os"
}
for change in '.memory.host_resident_peak=8' '.memory.readings=1' '.memory.readings=2.1' \
    '.memory.of_which_during_unlock=3' 'del(.memory)' '.memory.host_resident_peak="9"'; do
    reject_load macos load.json joint.json "$change"
    reject_load linux linux-load.json linux.json "$change"
done
reject_load macos load.json joint.json '.memory.host_high_water=12'
reject_load linux linux-load.json linux.json '.memory.host_high_water=11'

# The unlock fits, but the end check pushed the kernel high water over
# the line before stress started. Rebinding the digest must not hide that.
reject_load linux linux-load.json linux.json '.stress.host_high_water_before=13'
reject_load linux linux-load.json linux.json '.memory.host_high_water=13 | .stress.host_high_water_before=13'
reject_load linux linux-load.json linux.json '.peak_line_verdict="missed"'
reject_load linux linux-load.json linux.json 'del(.stress.host_high_water_before)'
reject_load linux linux-load.json linux.json '.stress.host_high_water_before=null'
reject_load linux linux-load.json linux.json '.stress.host_high_water_before=0'
reject_load linux linux-load.json linux.json '.memory.host_high_water=0'
# The first reading is in the maximum too.
reject_load linux linux-load.json linux.json '.memory.host_high_water_before_load=13'
reject_load linux linux-load.json linux.json 'del(.memory.host_high_water_before_load)'
reject_load linux linux-load.json linux.json '.container_config.peak_line="12"'
reject_load linux linux-load.json linux.json '.container_config.peak_line=null | .peak_line_verdict="not judged"'
reject_load macos load.json joint.json '.stress.host_high_water_before=12'
for change in '.stress.host_resident_before=10' 'del(.stress.host_resident_before)' '.memory.readings=2'; do
    reject_load linux linux-load.json linux.json "$change"
    reject_load macos load.json joint.json "$change"
done

# B and C take run A's store. Evidence takes its digest from the records that a
# full A of the same commit published, never from the directory it is given.
git init --quiet --template= source
git -C source worktree add --quiet --orphan -b test ../repo
for platform in linux macos; do
    [[ $(evidence_dir repo c1 p6 "$platform") = "$(pwd -P)/source/.git/deve/evidence/c1/p6/$platform" ]] \
        || fail "wrong $platform evidence root"
done
if evidence_dir repo ../escape p6 >/dev/null 2>&1; then fail "unchecked commit"; fi
record=source/.git/deve/evidence/c1/p6/ipc_host_tail_latency.json
named=${record%.json}-container/store.sha256
mkdir -p a/work/store "${named%/*}"
echo store > a/work/store/ledger.redb
sha=$(shasum -a 256 a/work/store/ledger.redb | cut -d' ' -f1)
echo "$sha" > a/store.sha256
published() {
    jq -n --arg commit "$1" --arg scale "$2" --argjson code "$3" \
        '{source_sha:$commit, scale:$scale, exit_code:$code}' > "$record"
}
refuse_from() {
    if (left_by_a a "$2" repo "$3") >/dev/null 2>&1; then
        fail "unexpectedly took the store: $1"
    fi
    echo "refused $1"
}
[[ $(left_by_a a smoke repo c1) = "$sha" ]] || fail "a smoke does not take its own store"
refuse_from "nothing published" full c1
legacy=repo/target/acceptance/c1/p6
mkdir -p "$legacy/ipc_host_tail_latency-container"
jq -n '{source_sha:"c1",scale:"full",exit_code:0}' > "$legacy/ipc_host_tail_latency.json"
echo "$sha" > "$legacy/ipc_host_tail_latency-container/store.sha256"
refuse_from "only old evidence" full c1
echo "$sha" > "$named"
for no in 'c1 smoke 0' 'c1 full 1' 'c2 full 0'; do
    # shellcheck disable=SC2086 # three arguments
    published $no
    refuse_from "a published record of $no" full c1
done
published c1 full 0
mv "$named" "$named.saved"
ln -s "$PWD/$legacy/ipc_host_tail_latency-container/store.sha256" "$named"
refuse_from "a redirected store digest" full c1
mv "$named.saved" "$named"
mv "${named%/*}" "$PWD/records"
ln -s "$PWD/records" "${named%/*}"
refuse_from "a redirected container directory" full c1
mv "${named%/*}" "$PWD/redirect"
mv "$PWD/records" "${named%/*}"
mv "$record" "$record.saved"
ln -s "$PWD/$legacy/ipc_host_tail_latency.json" "$record"
refuse_from "a redirected run A record" full c1
mv "$record.saved" "$record"
[[ $(left_by_a a full repo c1) = "$sha" ]] || fail "a published run A is not taken"
# A smoke's directory given to a full run: its own file agrees with its store,
# and the published run A names another.
echo other > "$named"
refuse_from "a smoke's store" full c1
echo "$sha" > "$named"
echo changed > a/work/store/ledger.redb
refuse_from "a changed store" full c1
refuse_from "a changed store in a smoke" smoke c1

for state in '"exited",ExitCode:137' '"running",ExitCode:0'; do
    jq -n "[{State:{Status:$state}}]" > state.json
    ! ended_cleanly state.json || fail "a host that is $state ended cleanly"
done
: > state.json
! ended_cleanly state.json || fail "no record of the host ended cleanly"
jq -n '[{State:{Status:"exited",ExitCode:0}}]' > state.json
ended_cleanly state.json || fail "an exit with 0 is not taken"
echo "the host's end is confirmed"
