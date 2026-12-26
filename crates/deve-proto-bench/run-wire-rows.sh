#!/usr/bin/env bash
# Runs B, C and D of P6 part 9: ipc_writer_latency, ipc_host_ready_measurement,
# and ipc_buffer_idle_measurement with ipc_buffer_latency_measurement. In each,
# the driver starts the product host itself.
# linux: in one container on the image and volume run-wire-container.sh
# prepared, so with run A's binary: the container's memory limited as run A's
# host is, the host on CPUs 0,1 and the driver on the others.
# macos: natively, from a fresh clone at the commit. Also runs the load
# for the macOS half of H12. Linux does H12 in run-wire-container.sh.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd -P)
# shellcheck source=container-common.sh
source "$here/container-common.sh"

# The container's memory, the driver's included. WIRE_MEMORY replaces it for one
# run.
MEMORY=${WIRE_MEMORY:-$wire_memory}

usage() {
    cat >&2 <<'USAGE'
Usage: run-wire-rows.sh linux DIR writer|ready|idle full|smoke [FROM]
       run-wire-rows.sh prepare-macos REPO COMMIT TRACES NEW_DIR
       run-wire-rows.sh macos DIR writer|ready|idle|joint full|smoke [FROM]
  linux takes the DIR of `run-wire-container.sh prepare`, which also removes it.
  FROM is a run directory of run A, whose store the run starts from. full needs
  it for writer and ready (on macOS too: the same file), takes only the store
  that a published full A of the same commit names, and needs
  P2D_AC_POWER=yes and P2D_NO_POWER_AUTOMATION=yes. smoke sets up its own small
  corpus and is no evidence.
USAGE
    exit 2
}

fail() {
    echo "$1. The results are in ${out:-nowhere}" >&2
    exit 1
}

# The row's artifacts, and the driver's arguments that do not name a place.
files=()
args=()
choose() {
    case $1 in
        writer) files=(ipc_writer_latency) ;;
        ready) files=(ipc_host_ready_measurement) ;;
        idle) files=(ipc_buffer_idle_measurement ipc_buffer_latency_measurement) ;;
        *) usage ;;
    esac
    args=("$1")
    case $2 in
        full)
            [[ ${P2D_AC_POWER:-} = yes && ${P2D_NO_POWER_AUTOMATION:-} = yes ]] || usage
            [[ $1 = idle || -n $3 ]] || usage
            ;;
        smoke)
            case $1 in
                writer) args+=(--smoke --runs 2) ;;
                ready) args+=(--smoke --samples 1) ;;
                idle) args+=(--smoke --settle-ms 100 --transfer-secs 1) ;;
            esac
            ;;
        *) usage ;;
    esac
}

# The artifact $1 is this run's and passed: commit $2, scale $3, the host
# binary $4, and, if not empty, the store $5 it started from.
check_row() {
    jq -e --arg commit "$2" --arg mode "$3" --arg host "$4" --arg store "$5" '
        .source_sha == $commit and .source_dirty == false and .scale == $mode
        and .exit_code == 0 and .binary_identity == $host
        and ($store == "" or .inputs_sha256.store_db == $store)
    ' "$1" >/dev/null || fail "$1 is not this run's, or did not pass"
}

prepare_macos() {
    [[ $# = 4 ]] || usage
    local repo commit traces dir
    repo=$(cd "$1" && pwd -P)
    commit=$(git -C "$repo" rev-parse --verify "$2^{commit}")
    traces=$(cd "$3" && pwd -P)
    mkdir "$4"
    dir=$(cd "$4" && pwd -P)
    mkdir "$dir/bin" "$dir/corpus"
    # The clone stays: each run reads its commit and its cleanliness there.
    git clone --quiet --no-local --revision="$commit" "$repo" "$dir/src"
    (
        cd "$dir/src"
        export DEVE_BUILD_COMMIT=$commit CARGO_TARGET_DIR=$dir/cargo CARGO_INCREMENTAL=0
        cargo build --locked --release -p deve-proto-bench --features metrics
        cp "$dir/cargo/release/deve-proto-bench" "$dir/bin/spike2"
        cargo build --locked --release -p deve-proto-bench --features wire --bin wire
        cp "$dir/cargo/release/wire" "$dir/bin/wire"
        cargo build --locked --release -p deve
        cp "$dir/cargo/release/deve" "$dir/bin/deve"
        cargo build --locked --release -p deve --features owner --example key_evidence
        cp "$dir/cargo/release/examples/key_evidence" "$dir/bin/key_evidence"
    ) 2>&1 | tee "$dir/build.log"
    "$dir/bin/spike2" spike2-setup --backend ledger --seed 182 --out-dir "$dir/corpus" \
        --trace-dir "$traces" --sha-file "$dir/src/crates/deve-proto-bench/traces.sha256" \
        > "$dir/setup.json" 2> "$dir/setup.log" || { cat "$dir/setup.log" >&2; exit 1; }
    test -z "$(git -C "$dir/src" status --porcelain --untracked-files=all)"
    rm -rf "$dir/cargo/release"
    (cd "$dir/bin" && shasum -a 256 spike2 wire deve key_evidence) > "$dir/bin.sha256"
    jq -n --arg commit "$commit" --arg repo "$repo" --arg traces "$traces" \
        '{commit:$commit, repo:$repo, traces:$traces}' > "$dir/run.json"
    echo "Ready: $dir (commit $commit)"
}

macos() {
    [[ $# = 3 || $# = 4 ]] || usage
    local dir row=$2 mode=$3 from=${4:-} commit repo evidence corpus code work name
    local host_sha store_sha=''
    if [[ $row = joint ]]; then
        [[ -z $from && $(uname -s) = Darwin ]] || usage
        files=(ipc_joint_unlock_measurement)
        args=(load)
        case $mode in
            full) [[ ${P2D_AC_POWER:-} = yes && ${P2D_NO_POWER_AUTOMATION:-} = yes ]] || usage ;;
            smoke) args+=(--smoke --people 2 --agents 2) ;;
            *) usage ;;
        esac
    else
        choose "$row" "$mode" "$from"
    fi
    dir=$(cd "$1" && pwd -P)
    [[ -f $dir/run.json ]] || { echo "$dir: prepare did not finish" >&2; exit 1; }
    commit=$(jq -er .commit "$dir/run.json")
    repo=$(jq -er .repo "$dir/run.json")
    (cd "$dir/bin" && shasum -a 256 -c ../bin.sha256 >/dev/null) \
        || { echo "$dir: the binaries are not the ones prepared" >&2; exit 1; }
    host_sha=$(shasum -a 256 "$dir/bin/deve" | cut -d' ' -f1)
    if [[ $mode = full ]]; then
        evidence=$(evidence_dir "$repo" "$commit" p6 macos)
        for name in "${files[@]}"; do refuse_published "$evidence" "$name"; done
    fi
    if [[ -n $from ]]; then
        from=$(cd "$from" && pwd -P)
        store_sha=$(left_by_a "$from" "$mode" "$repo" "$commit")
        args+=(--from "$from/work")
    fi
    out=$dir/$row-$mode-$(date +%s)
    local host=$out/host
    mkdir "$out" "$host"
    record_machine "$host"
    printf '%s\n' 'deve default (owner)' > "$host/host-features.txt"
    [[ $mode != full ]] || confirm_power "$host"
    corpus=$dir/corpus
    if [[ $mode = smoke ]]; then
        corpus=$out/corpus
        "$dir/bin/spike2" "${smoke_corpus[@]}" --out-dir "$corpus" \
            --trace-dir "$(jq -er .traces "$dir/run.json")" \
            --sha-file "$dir/src/crates/deve-proto-bench/traces.sha256" \
            > "$out/setup.json" 2> "$out/setup.log"
    fi
    if [[ $row = joint ]]; then
        args+=(--key-evidence "$dir/bin/key_evidence" --joint-out "$out/${files[0]}.json" --out "$out/load.json")
    else
        args+=(--out "$out/${files[0]}.json")
    fi
    [[ $row != idle ]] || args+=(--latency-out "$out/${files[1]}.json")
    # The host's socket needs a short path.
    work=$(mktemp -d /tmp/dwr.XXXXXX)
    # shellcheck disable=SC2064 # this run's directory, as it is now
    trap "stop_sampling; rm -rf '$work'" EXIT
    start_sampling "$host"
    date +%s > "$host/run-start.txt"
    code=0
    (cd "$dir/src" && "$dir/bin/wire" "${args[@]}" --corpus "$corpus" --work "$work/w" \
        --host "$dir/bin/deve") > "$out/driver.log" 2>&1 || code=$?
    record_host_after "$host"
    stop_sampling
    [[ ! -f $work/w/host.log ]] || cp "$work/w/host.log" "$out/host.log"
    rm -rf "$work"
    trap - EXIT
    if [[ $code != 0 ]]; then
        cat "$out/driver.log" >&2
        fail "$row: the driver failed with exit $code"
    fi
    for name in "${files[@]}"; do
        check_row "$out/$name.json" "$commit" "$mode" "$host_sha" "$store_sha"
    done
    local beside=("$host"/* "$out/driver.log")
    if [[ $row = joint ]]; then
        check_joint "$out/load.json" "$out/${files[0]}.json" \
            "$(shasum -a 256 "$dir/bin/key_evidence" | cut -d' ' -f1)" macos
        beside+=("$out/load.json")
    fi
    if [[ $mode = full ]]; then
        "$dir/bin/wire" host-check --host-evidence "$host" --held native \
            || fail "$row is no evidence"
        for name in "${files[@]}"; do
            publish "$evidence" "$name" "$out/$name.json" "${beside[@]}"
        done
    fi
    echo "$row passed. Its results are in $out"
}

# The run's container: stopped and removed on the script's end too, its log
# kept.
served=
finish() {
    trap '' INT TERM
    stop_sampling
    [[ -n $served ]] || return 0
    "${docker_cmd[@]}" stop -t 60 "$served" >/dev/null || true
    "${docker_cmd[@]}" inspect "$served" > "$host/container-state.json" || true
    "${docker_cmd[@]}" logs "$served" > "$out/driver.log" 2>&1 || true
    "${docker_cmd[@]}" rm "$served" >/dev/null || true
    served=
}

linux() {
    [[ $# = 3 || $# = 4 ]] || usage
    local dir row=$2 mode=$3 from=${4:-} commit repo image evidence corpus code cpus others id
    local host_sha store_sha='' name_of
    choose "$row" "$mode" "$from"
    command -v jq >/dev/null
    "${docker_cmd[@]}" info --format '{{.ServerVersion}}' >/dev/null
    require_bytes WIRE_MEMORY "$MEMORY"
    dir=$(cd "$1" && pwd -P)
    [[ -f $dir/ready ]] || { echo "$dir: prepare did not finish" >&2; exit 1; }
    name=$(jq -er .name "$dir/run.json")
    commit=$(jq -er .commit "$dir/run.json")
    repo=$(jq -er .repo "$dir/run.json")
    image=$name:arm64
    # Another limit than D104's is a diagnosis: it publishes nothing.
    local publishable=no
    [[ $mode != full || $MEMORY != "$wire_memory" ]] || publishable=yes
    if [[ $publishable = yes ]]; then
        evidence=$(evidence_dir "$repo" "$commit" p6 linux)
        for name_of in "${files[@]}"; do refuse_published "$evidence" "$name_of"; done
    fi
    # The host takes CPUs 0 and 1: the driver needs others.
    cpus=$("${docker_cmd[@]}" info --format '{{.NCPU}}')
    [[ $cpus -ge 3 ]] || { echo "Docker has $cpus CPUs: the driver needs its own" >&2; exit 1; }
    others=2-$((cpus - 1))
    if [[ -n $("${docker_cmd[@]}" ps -q --filter "name=^(p5|wire)-") ]]; then
        echo "Another run's container is running" >&2
        exit 1
    fi
    id=$row-$mode-$(date +%s)
    out=$dir/$id
    host=$out/host
    mkdir "$out" "$host"
    printf '%s\n' "$MEMORY" > "$host/memory.txt"
    record_host "$host"
    printf '%s\n' 'deve --no-default-features' > "$host/host-features.txt"
    [[ $mode != full ]] || preflight "$image" "$host"
    host_sha=$(on_volume "$image" sh -ec 'sha256sum /usr/local/bin/deve | cut -d" " -f1')
    on_volume "$image" mkdir "/data/$id"

    corpus=/data/corpus
    if [[ $mode = smoke ]]; then
        corpus=/data/$id/corpus
        on_volume "$image" sh -ec 'mkdir "$1"; corpus=$1; shift
            exec spike2 "$@" --out-dir "$corpus" --trace-dir /traces \
                --sha-file /src/crates/deve-proto-bench/traces.sha256
        ' sh "$corpus" "${smoke_corpus[@]}" > "$out/setup.json" 2> "$out/setup.log"
    fi
    # Run A's store, onto the volume: the copy has to have its digest.
    if [[ -n $from ]]; then
        store_sha=$(left_by_a "$from" "$mode" "$repo" "$commit")
        [[ $(on_volume -i "$image" sh -ec '
                mkdir -p "$1/store"
                cat > "$1/store/ledger.redb"
                sha256sum "$1/store/ledger.redb" | cut -d" " -f1
            ' sh "/data/$id/from" < "$from/work/store/ledger.redb") = "$store_sha" ]] \
            || fail "$id: the store did not reach the volume whole"
        args+=(--from "/data/$id/from")
    fi
    args+=(--out "/data/$id/${files[0]}.json")
    [[ $row != idle ]] || args+=(--latency-out "/data/$id/${files[1]}.json")

    trap finish EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
    start_sampling "$host"
    date +%s > "$host/run-start.txt"
    # The cgroup's counters are read at the end, from inside: a container that
    # has ended has none to read.
    # shellcheck disable=SC2016 # expanded by the container's shell
    served=$("${docker_cmd[@]}" run -d "${platform[@]}" --name "$name-$id" --network none \
        --memory="$MEMORY" --memory-swap="$MEMORY" \
        --mount "type=volume,src=$name-data,dst=/data" -e "DUMP=$cgroup_dump" "$image" \
        sh -c 'dir=$1; shift; "$@"; code=$?; sh -c "$DUMP" > "$dir/cgroup.txt"; exit $code' \
        sh "/data/$id" taskset -c "$others" wire "${args[@]}" --corpus "$corpus" \
        --work "/data/$id/work" --host /usr/local/bin/deve --host-cpus 0,1)
    "${docker_cmd[@]}" wait "$served" > "$host/container-wait.txt" &
    wait $!
    code=$(cat "$host/container-wait.txt")
    record_host_after "$host"
    finish
    trap - EXIT INT TERM

    local taken=(cgroup.txt) kept
    for name_of in "${files[@]}"; do taken+=("$name_of.json"); done
    # A failed run may have written neither.
    [[ $code != 0 || $row = ready ]] || taken+=(work/host.log)
    copy_out "$image" "$id" "$out" "${taken[@]}"
    [[ $kept != yes ]] || on_volume "$image" sh -ec 'rm -rf "$1"' sh "/data/$id"
    if [[ $code != 0 ]]; then
        cat "$out/driver.log" >&2
        fail "$id: the driver failed with exit $code"
    fi
    [[ $kept = yes ]] \
        || fail "$id: not all of the run could be copied out; copy /data/$id from the volume before remove"

    check_cgroup "$out/cgroup.txt" "$MEMORY" "$id"
    for name_of in "${files[@]}"; do
        check_row "$out/$name_of.json" "$commit" "$mode" "$host_sha" "$store_sha"
        jq -e '.placement.host_cpus == "0-1"' "$out/$name_of.json" >/dev/null \
            || fail "$id: the host was not held to CPUs 0 and 1"
    done
    if [[ $mode = full ]]; then
        "${docker_cmd[@]}" run "${platform[@]}" --rm \
            --mount "type=bind,src=$host,dst=/host,readonly" "$image" \
            wire host-check --host-evidence /host --held memory || fail "$id is no evidence"
        for name_of in "${files[@]}"; do
            if [[ $publishable = yes ]]; then
                publish "$evidence" "$name_of" "$out/$name_of.json" "$host"/* "$out/cgroup.txt" "$out/driver.log"
            else
                echo "$id is a diagnosis, at $MEMORY bytes: $name_of is not published"
            fi
        done
    fi
    echo "$id passed. Its results are in $out"
}

name=
out=
[[ $# -ge 1 ]] || usage
step=$1
shift
case $step in
    linux) linux "$@" ;;
    prepare-macos) prepare_macos "$@" ;;
    macos) macos "$@" ;;
    *) usage ;;
esac
