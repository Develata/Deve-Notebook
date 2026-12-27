#!/usr/bin/env bash
# The engine's spike 2 scenarios (nv1, keystroke) in P2d's container: a fresh
# clone at the commit, a named ext4 volume, setup in a process of its own, then
# the run under MEMORY bytes, no swap and CPUs 0,1.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd -P)
# shellcheck source=container-common.sh
source "$here/container-common.sh"

# The container's memory in bytes, with no swap beside it. P5_MEMORY replaces it
# for one run. Each run writes the value it started with to host/memory.txt, and
# the checks after it compare with that.
MEMORY=${P5_MEMORY:-768000000}

usage() {
    cat >&2 <<'USAGE'
Usage: run-p5-container.sh prepare REPO COMMIT TRACES NEW_DIR
       run-p5-container.sh run DIR SCENARIO full|rehearsal|smoke
       run-p5-container.sh remove DIR
  prepare builds the image, checks the eight traces and sets up the corpus. It
  times nothing, so it needs no quiet machine.
  run takes nv1 or keystroke. full is the evidence run and needs
  P2D_AC_POWER=yes and P2D_NO_POWER_AUTOMATION=yes. rehearsal is the same
  corpus under P2d's diagnostic load, 60 s and 3 minutes. smoke sets up its
  own small corpus. Only full may become evidence.
  P5_MEMORY replaces the container's memory, in bytes, for that run.
  remove drops the image, the volume and verified stopped containers whose
  results were copied. Recover other containers first. The results in DIR stay.
USAGE
    exit 2
}

[[ $# -ge 2 ]] || usage
step=$1
shift
command -v jq >/dev/null
"${docker_cmd[@]}" info --format '{{.ServerVersion}}' >/dev/null

prepare() {
    [[ $# = 4 ]] || usage
    local repo commit traces dir name
    repo=$(cd "$1" && pwd -P)
    commit=$(git -C "$repo" rev-parse --verify "$2^{commit}")
    traces=$(cd "$3" && pwd -P)
    mkdir "$4"
    dir=$(cd "$4" && pwd -P)
    name=p5-$(date +%s)-$$
    mkdir "$dir/build" "$dir/build/traces"
    git clone --quiet --no-local --revision="$commit" "$repo" "$dir/build/src"
    test -z "$(git -C "$dir/build/src" status --porcelain --untracked-files=all)"
    cp "$traces/"*.json "$dir/build/traces/"
    # The Dockerfile checks the commit and the traces against traces.sha256.
    "${docker_cmd[@]}" build "${platform[@]}" --target p5 --build-arg "COMMIT=$commit" \
        -t "$name:arm64" -f "$dir/build/src/crates/deve-proto-bench/Dockerfile" \
        "$dir/build" 2>&1 | tee "$dir/build.log"
    "${docker_cmd[@]}" image inspect "$name:arm64" > "$dir/image.json"
    "${docker_cmd[@]}" volume create "$name-data" > "$dir/volume.txt"
    # Known from here on, so that remove finds both after a failed setup.
    jq -n --arg name "$name" --arg commit "$commit" --arg repo "$repo" \
        '{name:$name, commit:$commit, repo:$repo}' > "$dir/run.json"
    if ! "${docker_cmd[@]}" run "${platform[@]}" --name "$name-setup" --rm \
        --mount "type=volume,src=$name-data,dst=/data" --entrypoint sh "$name:arm64" -ec '
            test "$(findmnt -n -o FSTYPE --target /data)" = ext4
            mkdir /data/corpus
            exec spike2 spike2-setup --backend ledger --seed 182 --out-dir /data/corpus \
                --trace-dir /traces --sha-file /src/crates/deve-proto-bench/traces.sha256
        ' > "$dir/setup.json" 2> "$dir/setup.log"; then
        cat "$dir/setup.log" >&2
        exit 1
    fi
    touch "$dir/ready"
    rm -rf "$dir/build"
    echo "Ready: $dir (image $name:arm64, volume $name-data, commit $commit)"
}

# Create stopped, with a receipt in this run's private directory. A signal
# can arrive before the shell has assigned cid. Only adopt a full ID with
# this launch's label, never a name that could belong to another launch.
phase=
cid=
launched=no
waiter=
defer_signal=no
interrupted=0

identify() {
    local candidate actual
    candidate=$(cat "$control/$phase.cid") || return 1
    [[ $candidate =~ ^[0-9a-f]{64}$ ]] || return 1
    actual=$("${docker_cmd[@]}" inspect --format '{{.Id}} {{index .Config.Labels "deve.p5"}}' \
        "$candidate") || return 1
    [[ $actual = "$candidate ${control##*/}-$phase" ]] || return 1
    cid=$candidate
}

# Both the saturation writer and the measured process use the same limits.
# Keep the wait in the background so a signal can interrupt the shell's wait.
run_container() {
    local container=$2 receipt=$3
    phase=$1
    shift 3
    "${docker_cmd[@]}" create "${platform[@]}" --cidfile "$control/$phase.cid" \
        --label "deve.p5=${control##*/}-$phase" --name "$container" \
        --memory="$MEMORY" --memory-swap="$MEMORY" --cpuset-cpus=0,1 \
        --mount "type=volume,src=$name-data,dst=/data" "$@" > "$control/$phase.created"
    identify || fail "Cannot verify ownership of $container"
    launched=yes
    "${docker_cmd[@]}" start "$cid" >/dev/null
    defer_signal=yes
    "${docker_cmd[@]}" wait "$cid" > "$receipt" &
    waiter=$!
    resume_signals
    wait "$waiter"
    waiter=
    code=$(cat "$receipt")
}

# The P5 image emits these two reports. Bind both to the clean build and
# prepared corpus. Smoke makes its own corpus. The load records its actual
# command, including this run's unique output path, and one spike2 child.
check_report() {
    local report=$1 frames=
    [[ -f $report && ! -L $report ]] || return 1
    if [[ $mode != smoke ]]; then
        # Production setup returns the digest of ledger-setup.frames.
        frames=$(jq -ers 'if length == 1 then .[0].content_digest else false end' "$dir/setup.json") || return 1
    fi
    jq -es --arg commit "$commit" --arg phase "$phase" --arg mode "$mode" \
        --arg scenario "$scenario" --arg frames "$frames" --args '
        def count: type == "number" and isfinite and . >= 0 and . == floor;
        def positive: count and . > 0;
        def digest: type == "string" and test("^[0-9a-f]{64}$");
        def saturation:
            .schema == "deve-proto-bench/spike2-saturation/v1"
            and .platform == ["linux", "aarch64"] and .setup_frames_sha256 == $frames
            and (.prepared_request_ids_and_digests_sha256 | digest)
            and .seconds == 20 and (.prepared | positive)
            and (.transactions | positive) and .transactions < .prepared
            and (.backend_data_sync_calls | positive)
            and (.elapsed_ns_including_final_transaction | positive)
            and .transaction_latency.count == .transactions
            and .transactions_per_second.count == .seconds
            and .fsyncs_per_second.count == .seconds
            and ([.transactions_per_second,.fsyncs_per_second]
                | all([.p50,.p95,.p99,.max,.sum] | all(count)))
            and (.transaction_latency | [.p50_ns,.p95_ns,.p99_ns,.max_ns,.sum_ns] | all(count));
        def load:
            .source_sha == $commit and .machine.source == .source
            and .seed == 182 and .scale == $mode and .scenario == $scenario
            and (.binary_identity | digest) and .exit_code == 0
            and (.command[0] | split("/") | last == "p5")
            and .command[1:] == $ARGS.positional
            and .child_exit_codes == {spike2:0}
            and (.cases | type == "array" and length == 1)
            and .cases[0].case == "spike2" and .cases[0].findings == []
            and (.latency | type == "object" and length > 0) and .latency == .cases[0].latency
            and .vmhwm.source == "VmHWM" and (.vmhwm.bytes | positive)
            and .vmhwm.bytes == .cases[0].VmHWM
            # The outer record also includes the P2d comparison artifact.
            and (. as $record | all("ledger-setup.frames", "imports.frames",
                "ledger-setup.json", "ledger.redb";
                ($record.inputs_sha256[.] | digest)
                and $record.inputs_sha256[.] == $record.cases[0].inputs_sha256[.]))
            and ($mode == "smoke" or .inputs_sha256["ledger-setup.frames"] == $frames);
        length == 1 and (.[0] |
            .source == {commit:$commit, working_tree_diff_sha256:null}
            and .profile == "release" and ($mode == "smoke" or ($frames | digest))
            and (if $phase == "saturation" then saturation else load end))
    ' -- "${args[@]}" --out "/data/results/$id/$scenario.json" < "$report" >/dev/null
}

# A missing record is an incomplete export. A complete dump that shows the
# wrong limits is an environment failure, checked after collection as before.
check_load_export() {
    local result=$1/$scenario.json dump=$1/cgroup.txt
    [[ ! -e $result.cases.jsonl && ! -L $result.cases.jsonl &&
       ! -e $result.part && ! -L $result.part && -f $dump && ! -L $dump ]] || return 1
    jq -es --arg cid "$cid" 'length == 1 and
        (.[0] | type == "array" and length == 1 and .[0].Id == $cid)' \
        "$host/container-state.json" >/dev/null || return 1
    awk '
        /^== / { section = $2; next }
        section == "memory.max" && /^(max|[0-9]+)$/ { memory++ }
        section == "memory.swap.max" && /^(max|[0-9]+)$/ { swap++ }
        section == "memory.events" && /^oom_kill [0-9]+$/ { kills++ }
        section == "cpuset.cpus.effective" && /^[0-9,-]+$/ { cpus++ }
        END { exit (memory != 1 || swap != 1 || kills != 1 || cpus != 1) }
    ' "$dump" || return 1
    check_report "$result"
}

# Called once, either on the ordinary path or from EXIT. A failed export
# leaves the stopped container and its volume available for recovery.
collect() {
    local copied=yes code=${1:-} results=$control/results file
    [[ -n $phase ]] || return 0
    if [[ -z $cid ]] && ! identify; then
        echo "No verified $phase container to collect. See $control" >&2
        return 1
    fi
    if [[ $launched = no ]]; then
        # Interrupted create, with a verified receipt. Nothing ran.
        "${docker_cmd[@]}" rm "$cid" >/dev/null
        return
    fi
    if ! "${docker_cmd[@]}" stop -t 5 "$cid" >/dev/null; then
        echo "Could not stop $cid. Check it before another run" >&2
        return 1
    fi
    if [[ -n $waiter ]]; then wait "$waiter" || true; fi
    if [[ $phase = saturation ]]; then
        "${docker_cmd[@]}" logs "$cid" > "$out/saturation.json" 2> "$out/saturation.log" || copied=no
        if [[ $copied = yes && $code = 0 ]]; then
            check_report "$out/saturation.json" || copied=no
        fi
    else
        "${docker_cmd[@]}" inspect "$cid" > "$host/container-state.json" || copied=no
        "${docker_cmd[@]}" logs "$cid" > "$out/log.txt" 2>&1 || copied=no
        # Check what this copy actually returned, never a file already in
        # the run directory. Keep partial files and failed case journals too.
        mkdir "$results" || return 1
        "${docker_cmd[@]}" cp "$cid:/data/results/$id/." "$results/" || copied=no
        if [[ $copied = yes && $code = 0 ]]; then
            check_load_export "$results" || copied=no
        fi
        for file in "$results"/*; do
            [[ -e $file || -L $file ]] || continue
            # BSD and GNU mv -n can succeed without moving the file.
            if [[ ! -f $file || -L $file ]] || ! mv -n "$file" "$out/" || [[ -e $file ]]; then
                copied=no
            fi
        done
    fi
    if [[ $copied != yes ]]; then
        echo "Incomplete export to $out. Recover $phase from $cid before remove" >&2
        return 1
    fi
    printf '%s\n' "$cid" > "$control/$phase.copied" || return 1
    "${docker_cmd[@]}" rm "$cid" >/dev/null
}

cancel() {
    interrupted=$1
    if [[ $defer_signal = no ]]; then exit "$interrupted"; fi
}

resume_signals() {
    defer_signal=no
    [[ $interrupted = 0 ]] || exit "$interrupted"
}

# A signal during collection still cancels publication. Do not start a
# second collection on top of the one already copying this run's files.
finish() {
    local status=0
    defer_signal=yes
    stop_sampling
    collect "$code" || status=1
    phase=
    cid=
    launched=no
    waiter=
    resume_signals
    [[ $status = 0 ]] || fail "Failed to collect $id"
}

fail() {
    echo "$1. The results are in $out" >&2
    exit 1
}

run() {
    [[ $# = 3 ]] || usage
    local dir scenario=$2 mode=$3 name commit repo image code evidence
    [[ $scenario = nv1 || $scenario = keystroke ]] || usage
    local args=("$scenario" --seed 182)
    case $mode in
        full)
            [[ ${P2D_AC_POWER:-} = yes && ${P2D_NO_POWER_AUTOMATION:-} = yes ]] || usage
            args+=(--corpus /data/corpus)
            ;;
        rehearsal) args+=(--corpus /data/corpus --rehearse) ;;
        smoke) args+=(--smoke) ;;
        *) usage ;;
    esac
    require_bytes P5_MEMORY "$MEMORY"
    dir=$(cd "$1" && pwd -P)
    [[ -f $dir/ready ]] || { echo "$dir: prepare did not finish" >&2; exit 1; }
    name=$(jq -er .name "$dir/run.json")
    commit=$(jq -er .commit "$dir/run.json")
    repo=$(jq -er .repo "$dir/run.json")
    image=$name:arm64
    if [[ $mode = full ]]; then
        evidence=$(evidence_dir "$repo" "$commit" p5)
        refuse_published "$evidence" "$scenario"
    fi
    # Two loads would share the two CPUs.
    if [[ -n $("${docker_cmd[@]}" ps -q --filter "name=^(p5|wire)-") ]]; then
        echo "Another run's container is running" >&2
        exit 1
    fi
    id=$scenario-$mode-$(date +%s)
    out=$dir/$id
    host=$out/host
    mkdir "$out" "$host"
    printf '%s\n' "$MEMORY" > "$host/memory.txt"

    record_host "$host"
    [[ $mode != full ]] || preflight "$image" "$host"
    control=$(mktemp -d "$out/containers.XXXXXXXX")
    trap 'trap "" INT TERM HUP; stop_sampling; collect || true' EXIT
    trap 'cancel 130' INT
    trap 'cancel 143' TERM
    trap 'cancel 129' HUP
    # P2d's single writer without other load: what a commit costs on this disk
    # today. The imports are mostly commits, so no time compares without it.
    if [[ $mode != smoke ]]; then
        run_container saturation "$name-$id-saturation" "$control/saturation.wait" \
            --entrypoint sh "$image" -ec '
                spike2 spike2-saturate --setup-dir /data/corpus --work-dir "/data/$1"
                rm -rf "/data/$1"
            ' sh "$id-saturation"
        finish
        [[ $code = 0 ]] || fail "$id saturation failed with exit $code"
    fi
    # Let start_sampling record its child PID before an exit can interrupt it.
    defer_signal=yes
    start_sampling "$host"
    resume_signals

    # The scenario copies the corpus and runs on the copy: TMPDIR keeps it on
    # the volume, off the container's overlay. The launcher and the copy's page
    # cache share the run's cgroup, so its own counters are kept beside VmHWM.
    date +%s > "$host/run-start.txt"
    run_container load "$name-$id" "$host/container-wait.txt" \
        -e "CGROUP_DUMP=$cgroup_dump" --entrypoint sh "$image" -c '
            id=$1
            shift
            mkdir -p "/data/results/$id" "/data/tmp/$id"
            test "$(findmnt -n -o FSTYPE --target "/data/tmp/$id")" = ext4 || exit 90
            status=0
            TMPDIR=/data/tmp/$id p5 "$@" --out "/data/results/$id/$1.json" || status=$?
            sh -c "$CGROUP_DUMP" > "/data/results/$id/cgroup.txt"
            rm -rf "/data/tmp/$id"
            exit "$status"
        ' sh "$id" "${args[@]}"
    record_host_after "$host"
    finish
    trap - EXIT INT TERM HUP
    if [[ $code != 0 ]]; then
        cat "$out/log.txt" >&2
        fail "$id failed with exit $code"
    fi

    check_cgroup "$out/cgroup.txt" "$MEMORY" "$id" 0-1
    if [[ $mode = full ]]; then
        # P2d's own checks: no gap in the samples, both power profiles off, the
        # container's limits.
        "${docker_cmd[@]}" run "${platform[@]}" --rm \
            --mount "type=bind,src=$host,dst=/host,readonly" "$image" \
            host-check --host-evidence /host || fail "$id is no evidence"
        publish "$evidence" "$scenario" "$out/$scenario.json" \
            "$host"/* "$out/cgroup.txt" "$out/saturation.json"
    fi
    echo "$id passed. Its results are in $out"
}

remove() {
    [[ $# = 1 ]] || usage
    local name left candidate marker
    name=$(jq -er .name "$1/run.json")
    [[ $name = p5-* ]]
    left=$("${docker_cmd[@]}" ps -aq --no-trunc --filter "volume=$name-data")
    while IFS= read -r candidate; do
        [[ -n $candidate ]] || continue
        cid=
        for marker in "$1"/*/containers.*/{load,saturation}.copied; do
            [[ -f $marker && $(cat "$marker") = "$candidate" ]] || continue
            control=${marker%/*}
            phase=${marker##*/}
            phase=${phase%.copied}
            identify && break
        done
        if [[ $candidate != "$cid" ]]; then
            echo "Check ownership and recover results from $candidate before remove" >&2
            exit 1
        fi
        "${docker_cmd[@]}" rm "$cid"
    done <<< "$left"
    "${docker_cmd[@]}" volume rm "$name-data"
    "${docker_cmd[@]}" image rm "$name:arm64"
}

case $step in
    prepare) prepare "$@" ;;
    run) run "$@" ;;
    remove) remove "$@" ;;
    *) usage ;;
esac
