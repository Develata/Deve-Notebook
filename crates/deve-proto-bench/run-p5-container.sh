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
MEMORY=${P5_MEMORY:-$default_memory}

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
  remove drops the image, the volume and any container left. The results in DIR
  stay.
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

# Ends the run, on its own end and on a signal alike: the container stops, and
# what it measured leaves it before it goes. A detached container would go on
# beside the next run.
cid=
finish() {
    trap '' INT TERM
    stop_sampling
    [[ -n $cid ]] || return 0
    "${docker_cmd[@]}" stop -t 5 "$cid" >/dev/null || true
    "${docker_cmd[@]}" inspect "$cid" > "$host/container-state.json" || true
    "${docker_cmd[@]}" logs "$cid" > "$out/log.txt" 2>&1 || true
    "${docker_cmd[@]}" cp "$cid:/data/results/$id/." "$out/" || true
    "${docker_cmd[@]}" rm "$cid" >/dev/null || true
    cid=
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
    evidence=$repo/target/acceptance/$commit/p5
    [[ $mode != full ]] || refuse_published "$evidence" "$scenario"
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
    # P2d's single writer without other load: what a commit costs on this disk
    # today. The imports are mostly commits, so no time compares without it.
    if [[ $mode != smoke ]]; then
        "${docker_cmd[@]}" run "${platform[@]}" --rm --name "$name-$id-saturation" \
            --memory="$MEMORY" --memory-swap="$MEMORY" --cpuset-cpus=0,1 \
            --mount "type=volume,src=$name-data,dst=/data" --entrypoint sh "$image" -ec '
                spike2 spike2-saturate --setup-dir /data/corpus --work-dir "/data/$1"
                rm -rf "/data/$1"
            ' sh "$id-saturation" > "$out/saturation.json" 2> "$out/saturation.log"
    fi
    trap finish EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
    start_sampling "$host"

    # The scenario copies the corpus and runs on the copy: TMPDIR keeps it on
    # the volume, off the container's overlay. The launcher and the copy's page
    # cache share the run's cgroup, so its own counters are kept beside VmHWM.
    date +%s > "$host/run-start.txt"
    cid=$("${docker_cmd[@]}" run -d "${platform[@]}" --name "$name-$id" \
        --memory="$MEMORY" --memory-swap="$MEMORY" --cpuset-cpus=0,1 \
        --mount "type=volume,src=$name-data,dst=/data" -e "CGROUP_DUMP=$cgroup_dump" \
        --entrypoint sh "$image" -c '
            id=$1
            shift
            mkdir -p "/data/results/$id" "/data/tmp/$id"
            test "$(findmnt -n -o FSTYPE --target "/data/tmp/$id")" = ext4 || exit 90
            status=0
            TMPDIR=/data/tmp/$id p5 "$@" --out "/data/results/$id/$1.json" || status=$?
            sh -c "$CGROUP_DUMP" > "/data/results/$id/cgroup.txt"
            rm -rf "/data/tmp/$id"
            exit "$status"
        ' sh "$id" "${args[@]}")
    # In the background, so that a signal is taken at once.
    "${docker_cmd[@]}" wait "$cid" > "$host/container-wait.txt" &
    wait $!
    code=$(cat "$host/container-wait.txt")
    record_host_after "$host"
    finish
    trap - EXIT INT TERM
    if [[ $code != 0 ]]; then
        cat "$out/log.txt" >&2
        fail "$id failed with exit $code"
    fi

    check_cgroup "$out/cgroup.txt" "$MEMORY" "$id"
    jq -e --arg commit "$commit" --arg mode "$mode" --arg scenario "$scenario" '
        .source_sha == $commit and .scale == $mode and .scenario == $scenario
        and .exit_code == 0 and .vmhwm.source == "VmHWM" and .vmhwm.bytes > 0
        and (.source.working_tree_diff_sha256 == null)
    ' "$out/$scenario.json" >/dev/null || fail "$id: $scenario.json is not this run's"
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
    local name left
    name=$(jq -er .name "$1/run.json")
    [[ $name = p5-* ]]
    left=$("${docker_cmd[@]}" ps -aq --filter "name=^$name-")
    # shellcheck disable=SC2086 # one container ID a word
    [[ -z $left ]] || "${docker_cmd[@]}" rm -f $left
    "${docker_cmd[@]}" volume rm "$name-data"
    "${docker_cmd[@]}" image rm "$name:arm64"
}

case $step in
    prepare) prepare "$@" ;;
    run) run "$@" ;;
    remove) remove "$@" ;;
    *) usage ;;
esac
