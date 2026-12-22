#!/usr/bin/env bash
# The engine's spike 2 scenarios (nv1, keystroke) in P2d's container: a fresh
# clone at the commit, a named ext4 volume, setup in a process of its own, then
# the run under 768,000,000 bytes, no swap and CPUs 0,1.
set -euo pipefail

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
  remove drops the image and the volume. The results in DIR stay.
USAGE
    exit 2
}

[[ $# -ge 2 ]] || usage
step=$1
shift
command -v jq >/dev/null
docker_cmd=(docker --context desktop-linux)
platform=(--platform linux/arm64)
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

run() {
    [[ $# = 3 ]] || usage
    local dir scenario=$2 mode=$3 name commit repo out host image cid code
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
    dir=$(cd "$1" && pwd -P)
    [[ -f $dir/ready ]] || { echo "$dir: prepare did not finish" >&2; exit 1; }
    name=$(jq -er .name "$dir/run.json")
    commit=$(jq -er .commit "$dir/run.json")
    repo=$(jq -er .repo "$dir/run.json")
    image=$name:arm64
    local id
    id=$scenario-$mode-$(date +%s)
    out=$dir/$id
    host=$out/host
    mkdir "$out" "$host"

    # The host's side of P2d's evidence, under the same file names.
    uptime > "$host/uptime-before.txt"
    uname -a > "$host/uname.txt"
    sysctl machdep.cpu.brand_string hw.memsize > "$host/hardware.txt"
    pmset -g custom > "$host/pmset-custom-before.txt"
    pmset -g batt > "$host/pmset-batt-before.txt"
    docker context inspect desktop-linux > "$host/docker-context.json"
    "${docker_cmd[@]}" version > "$host/docker-version.txt"
    "${docker_cmd[@]}" info --format '{{json .}}' > "$host/docker-info.json"
    if [[ $mode = full ]]; then
        "${docker_cmd[@]}" run "${platform[@]}" --rm --entrypoint spike2 \
            --mount "type=bind,src=$host,dst=/host,readonly" "$image" \
            spike2-run --mode host-preflight --host-evidence /host
        printf '%s\n' 'on-ac-power-throughout: yes' 'no-power-mode-automation: yes' \
            > "$host/operator-confirmation.txt"
    fi
    take() {
        printf '%s %s\n' "$(date +%s)" "$(pmset -g | awk '/lowpowermode/ { print $2 }')"
    }
    take > "$host/pmset-window.txt"
    (while :; do sleep 10; take; done) >> "$host/pmset-window.txt" &
    sampler=$!
    trap 'kill "$sampler" 2>/dev/null || true' EXIT

    # The scenario copies the corpus and runs on the copy: TMPDIR keeps it on
    # the volume, off the container's overlay. The launcher and the copy's page
    # cache share the run's cgroup, so its own counters are kept beside VmHWM.
    date +%s > "$host/run-start.txt"
    cid=$("${docker_cmd[@]}" run -d "${platform[@]}" --name "$name-$id" \
        --memory=768000000 --memory-swap=768000000 --cpuset-cpus=0,1 \
        --mount "type=volume,src=$name-data,dst=/data" --entrypoint sh "$image" -c '
            id=$1
            shift
            mkdir -p "/data/results/$id" "/data/tmp/$id"
            test "$(findmnt -n -o FSTYPE --target "/data/tmp/$id")" = ext4 || exit 90
            status=0
            TMPDIR=/data/tmp/$id p5 "$@" --out "/data/results/$id/$1.json" || status=$?
            for f in memory.max memory.swap.max memory.peak memory.events memory.stat cpuset.cpus.effective; do
                echo "== $f"
                cat "/sys/fs/cgroup/$f"
            done > "/data/results/$id/cgroup.txt"
            rm -rf "/data/tmp/$id"
            exit "$status"
        ' sh "$id" "${args[@]}")
    code=$("${docker_cmd[@]}" wait "$cid")
    date +%s > "$host/run-end.txt"
    take >> "$host/pmset-window.txt"
    kill "$sampler" 2>/dev/null || true
    trap - EXIT
    pmset -g custom > "$host/pmset-custom-after.txt"
    pmset -g batt > "$host/pmset-batt-after.txt"
    "${docker_cmd[@]}" inspect "$cid" > "$host/container-state.json"
    "${docker_cmd[@]}" logs "$cid" > "$out/log.txt" 2>&1
    # Out of the container first: a failed run keeps what it measured.
    "${docker_cmd[@]}" cp "$cid:/data/results/$id/." "$out/"
    "${docker_cmd[@]}" rm "$cid" >/dev/null
    if [[ $code != 0 ]]; then
        cat "$out/log.txt" >&2
        echo "$id failed with exit $code. Its results are in $out" >&2
        exit 1
    fi

    jq -e '.[0].State | .Status == "exited" and .OOMKilled == false' \
        "$host/container-state.json" >/dev/null
    grep -qx 'oom_kill 0' "$out/cgroup.txt"
    jq -e --arg commit "$commit" --arg mode "$mode" --arg scenario "$scenario" '
        .source_sha == $commit and .scale == $mode and .scenario == $scenario
        and .exit_code == 0 and .vmhwm.source == "VmHWM" and .vmhwm.bytes > 0
        and (.source.working_tree_diff_sha256 == null)
    ' "$out/$scenario.json" >/dev/null
    if [[ $mode = full ]]; then
        # Low Power Mode off in every sample, or the times are not evidence.
        if grep -qv ' 0$' "$host/pmset-window.txt"; then
            echo "Low Power Mode was on or unknown during the run: $host/pmset-window.txt" >&2
            exit 1
        fi
        local evidence=$repo/target/acceptance/$commit/p5
        mkdir -p "$evidence"
        if [[ -e $evidence/$scenario.json ]]; then
            echo "Kept in $out: $evidence/$scenario.json already exists" >&2
            exit 1
        fi
        cp "$out/$scenario.json" "$evidence/$scenario.json"
        echo "Evidence: $evidence/$scenario.json"
    fi
    echo "$id passed. Its results are in $out"
}

remove() {
    [[ $# = 1 ]] || usage
    local name
    name=$(jq -er .name "$1/run.json")
    [[ $name = p5-* ]]
    "${docker_cmd[@]}" volume rm "$name-data"
    "${docker_cmd[@]}" image rm "$name:arm64"
}

case $step in
    prepare) prepare "$@" ;;
    run) run "$@" ;;
    remove) remove "$@" ;;
    *) usage ;;
esac
