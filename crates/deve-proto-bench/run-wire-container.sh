#!/usr/bin/env bash
# Run A of P6 part 9 (ipc_host_tail_latency): the product host in the D40
# container (MEMORY bytes, no swap, CPUs 0,1) on a named ext4 volume, the wire
# driver in a second container on the other CPUs, with the host's PID
# namespace. A fresh clone at the commit, the corpus set up apart.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd -P)
# shellcheck source=container-common.sh
source "$here/container-common.sh"

# The host container's memory, and the line its peak is judged by (R2).
# WIRE_MEMORY and WIRE_PEAK_LINE replace them for one run.
MEMORY=${WIRE_MEMORY:-$default_memory}
PEAK_LINE=${WIRE_PEAK_LINE:-600000000}

usage() {
    cat >&2 <<'USAGE'
Usage: run-wire-container.sh prepare REPO COMMIT TRACES NEW_DIR
       run-wire-container.sh run DIR full|smoke
       run-wire-container.sh remove DIR
  prepare builds the image, checks the eight traces and sets up the corpus. It
  times nothing, so it needs no quiet machine.
  full is the evidence run: 4 people, 8 agents, 120 s and 30 minutes, and needs
  P2D_AC_POWER=yes, P2D_NO_POWER_AUTOMATION=yes and a host built for 12
  connections. smoke sets up its own small corpus, 2 people and 2 agents, and
  is no evidence.
  A run leaves its store in DIR/<run>/work: --from takes that directory.
  WIRE_MEMORY and WIRE_PEAK_LINE replace the container's memory and the peak
  line, in bytes, for that run.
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

# A container of image $image on the volume, to its end.
on_volume() {
    "${docker_cmd[@]}" run "${platform[@]}" --rm --network none \
        --mount "type=volume,src=$name-data,dst=/data" "$@"
}

prepare() {
    [[ $# = 4 ]] || usage
    local repo commit traces dir
    repo=$(cd "$1" && pwd -P)
    commit=$(git -C "$repo" rev-parse --verify "$2^{commit}")
    traces=$(cd "$3" && pwd -P)
    mkdir "$4"
    dir=$(cd "$4" && pwd -P)
    name=wire-$(date +%s)-$$
    mkdir "$dir/build" "$dir/build/traces"
    git clone --quiet --no-local --revision="$commit" "$repo" "$dir/build/src"
    test -z "$(git -C "$dir/build/src" status --porcelain --untracked-files=all)"
    cp "$traces/"*.json "$dir/build/traces/"
    "${docker_cmd[@]}" build "${platform[@]}" --target wire --build-arg "COMMIT=$commit" \
        -t "$name:arm64" -f "$dir/build/src/crates/deve-proto-bench/Dockerfile" \
        "$dir/build" 2>&1 | tee "$dir/build.log"
    "${docker_cmd[@]}" image inspect "$name:arm64" > "$dir/image.json"
    "${docker_cmd[@]}" volume create "$name-data" > "$dir/volume.txt"
    jq -n --arg name "$name" --arg commit "$commit" --arg repo "$repo" \
        '{name:$name, commit:$commit, repo:$repo}' > "$dir/run.json"
    if ! on_volume --name "$name-setup" "$name:arm64" sh -ec '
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

# Ends the run, on its own end and on a signal alike: both containers stop, and
# what was measured leaves them before they go.
served=
driver=
finish() {
    trap '' INT TERM
    stop_sampling
    if [[ -n $driver ]]; then
        "${docker_cmd[@]}" stop -t 5 "$driver" >/dev/null || true
        "${docker_cmd[@]}" logs "$driver" > "$out/driver.log" 2>&1 || true
        "${docker_cmd[@]}" rm "$driver" >/dev/null || true
        driver=
    fi
    [[ -n $served ]] || return 0
    "${docker_cmd[@]}" exec "$served" sh -c "$cgroup_dump" > "$out/cgroup.txt" || true
    "${docker_cmd[@]}" stop -t 60 "$served" >/dev/null || true
    "${docker_cmd[@]}" inspect "$served" > "$host/container-state.json" || true
    "${docker_cmd[@]}" logs "$served" > "$out/host.log" 2>&1 || true
    "${docker_cmd[@]}" rm "$served" >/dev/null || true
    served=
}

fail() {
    echo "$1. The results are in $out" >&2
    exit 1
}

run() {
    [[ $# = 2 ]] || usage
    local dir mode=$2 commit repo image evidence corpus pin code cpus others
    local row=ipc_host_tail_latency
    local sizes=()
    case $mode in
        full)
            [[ ${P2D_AC_POWER:-} = yes && ${P2D_NO_POWER_AUTOMATION:-} = yes ]] || usage
            ;;
        smoke) sizes=(--smoke --people 2 --agents 2) ;;
        *) usage ;;
    esac
    require_bytes WIRE_MEMORY "$MEMORY"
    require_bytes WIRE_PEAK_LINE "$PEAK_LINE"
    dir=$(cd "$1" && pwd -P)
    [[ -f $dir/ready ]] || { echo "$dir: prepare did not finish" >&2; exit 1; }
    name=$(jq -er .name "$dir/run.json")
    commit=$(jq -er .commit "$dir/run.json")
    repo=$(jq -er .repo "$dir/run.json")
    image=$name:arm64
    evidence=$repo/target/acceptance/$commit/p6
    [[ $mode != full ]] || refuse_published "$evidence" "$row"
    # The host takes CPUs 0 and 1: the driver needs others.
    cpus=$("${docker_cmd[@]}" info --format '{{.NCPU}}')
    [[ $cpus -ge 3 ]] || { echo "Docker has $cpus CPUs: the driver needs its own" >&2; exit 1; }
    others=2-$((cpus - 1))
    # Two loads would share the CPUs.
    if [[ -n $("${docker_cmd[@]}" ps -q --filter "name=^(p5|wire)-") ]]; then
        echo "Another run's container is running" >&2
        exit 1
    fi
    id=$mode-$(date +%s)
    out=$dir/$id
    host=$out/host
    mkdir "$out" "$host"
    printf '%s\n' "$MEMORY" > "$host/memory.txt"
    record_host "$host"
    [[ $mode != full ]] || preflight "$image" "$host"

    # A smoke's corpus is small and has no import to set up.
    corpus=/data/corpus
    if [[ $mode = smoke ]]; then
        corpus=/data/$id/corpus
        on_volume "$image" sh -ec '
            mkdir -p "$1"
            spike2 spike2-setup --backend ledger --seed 182 --cold-docs 24 \
                --cold-min-bytes 512 --cold-max-bytes 2048 --max-person-edits 4 \
                --max-blocks 2 --people 2 --agents 2 --hot-traces "" --imports "" \
                --hot-short 2 --hot-min-bytes 2048 --hot-max-bytes 4096 --out-dir "$1" \
                --trace-dir /traces --sha-file /src/crates/deve-proto-bench/traces.sha256
        ' sh "$corpus" > "$out/setup.json" 2> "$out/setup.log"
    fi
    pin=$(on_volume "$image" sh -ec 'mkdir -p "/data/$1"; wire prepare --corpus "$2" --work "/data/$1/work"' \
        sh "$id" "$corpus")

    trap finish EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
    start_sampling "$host"
    date +%s > "$host/run-start.txt"
    served=$("${docker_cmd[@]}" run -d "${platform[@]}" --name "$name-$id-host" --network none \
        --memory="$MEMORY" --memory-swap="$MEMORY" --cpuset-cpus=0,1 \
        --mount "type=volume,src=$name-data,dst=/data" "$image" \
        deve host --store "/data/$id/work/store" --repo "$pin" \
        --device-dir "/data/$id/work/device" --runtime-dir "/data/$id/work/run")
    # The driver waits for the host's socket, reads its binary, its memory and
    # its cgroup through the shared PID namespace, and writes the artifact.
    driver=$("${docker_cmd[@]}" run -d "${platform[@]}" --name "$name-$id-driver" --network none \
        --cpuset-cpus="$others" --pid "container:$served" \
        --mount "type=volume,src=$name-data,dst=/data" "$image" \
        wire load ${sizes[@]+"${sizes[@]}"} --attach 1 --corpus "$corpus" \
        --work "/data/$id/work" --out "/data/$id/$row.json" \
        --memory-limit "$MEMORY" --peak-line "$PEAK_LINE")
    "${docker_cmd[@]}" wait "$driver" > "$host/container-wait.txt" &
    wait $!
    code=$(cat "$host/container-wait.txt")
    record_host_after "$host"
    finish
    trap - EXIT INT TERM
    # The artifact, and the store as the load left it, which runs B and C take
    # with --from. The volume keeps them until both copies match.
    local file sum kept=yes
    mkdir -p "$out/work/store"
    for file in "$row.json" work/store/ledger.redb; do
        if sum=$(on_volume "$image" sh -ec 'sha256sum "$1" | cut -d" " -f1' sh "/data/$id/$file") \
            && on_volume "$image" sh -ec 'cat "$1"' sh "/data/$id/$file" > "$out/$file" \
            && [[ $(shasum -a 256 "$out/$file" | cut -d' ' -f1) = "$sum" ]]; then
            continue
        fi
        rm -f "$out/$file"
        kept=no
    done
    [[ $kept != yes ]] || on_volume "$image" sh -ec 'rm -rf "$1"' sh "/data/$id"
    if [[ $code != 0 ]]; then
        cat "$out/driver.log" >&2
        fail "$id: the driver failed with exit $code"
    fi
    [[ $kept = yes ]] \
        || fail "$id: not all of the run could be copied out; copy /data/$id from the volume before remove"

    check_cgroup "$out/cgroup.txt" "$MEMORY" "$id"
    jq -e --arg commit "$commit" --arg mode "$mode" --arg limit "$MEMORY" '
        .source_sha == $commit and .scale == $mode and .exit_code == 0
        and .container_config.host_cgroup.memory_max == $limit
        and .container_config.host_cgroup.cpuset == "0-1"
    ' "$out/$row.json" >/dev/null || fail "$id: $row.json is not this run's"
    jq -r '"peak line: \(.peak_line_verdict), host peak \(.memory.host_high_water) bytes"' \
        "$out/$row.json"
    if [[ $mode = full ]]; then
        "${docker_cmd[@]}" run "${platform[@]}" --rm \
            --mount "type=bind,src=$host,dst=/host,readonly" "$image" \
            wire host-check --host-evidence /host || fail "$id is no evidence"
        publish "$evidence" "$row" "$out/$row.json" "$host"/* "$out/cgroup.txt" "$out/host.log"
    fi
    echo "$id passed. Its results are in $out"
}

remove() {
    [[ $# = 1 ]] || usage
    local left
    name=$(jq -er .name "$1/run.json")
    [[ $name = wire-* ]]
    left=$("${docker_cmd[@]}" ps -aq --filter "name=^$name-")
    # shellcheck disable=SC2086 # one container ID a word
    [[ -z $left ]] || "${docker_cmd[@]}" rm -f $left
    "${docker_cmd[@]}" volume rm "$name-data"
    "${docker_cmd[@]}" image rm "$name:arm64"
}

name=
case $step in
    prepare) prepare "$@" ;;
    run) run "$@" ;;
    remove) remove "$@" ;;
    *) usage ;;
esac
