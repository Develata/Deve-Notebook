# shellcheck shell=bash
# What run-p5-container.sh, run-wire-container.sh and run-wire-rows.sh share:
# P2d's records of the host around a measured process, its power samples, the
# check that a container's limit held, and the publishing of evidence. Sourced,
# not run: the caller defines `fail MESSAGE`, and an image it names holds P2d's
# bench as `spike2`.

# The host container's memory of runs A to D in bytes (D104), with no swap
# beside it. P5's runner keeps its own: nv1 is measured at 768,000,000.
# shellcheck disable=SC2034 # read by the scripts that source this
wire_memory=512000000
docker_cmd=(docker --context desktop-linux)
platform=(--platform linux/arm64)

require_bytes() {
    [[ $2 =~ ^[1-9][0-9]*$ ]] || {
        echo "$1 is not a number of bytes: $2" >&2
        exit 2
    }
}

# A sample of the power mode: the time and pmset's lowpowermode.
take() {
    printf '%s %s\n' "$(date +%s)" "$(pmset -g | awk '/lowpowermode/ { print $2 }')"
}

# The host's side of P2d's evidence, under the same file names, into $1.
record_machine() {
    uptime > "$1/uptime-before.txt"
    uname -a > "$1/uname.txt"
    sysctl machdep.cpu.brand_string hw.memsize > "$1/hardware.txt"
    pmset -g custom > "$1/pmset-custom-before.txt"
    pmset -g batt > "$1/pmset-batt-before.txt"
}

# The same, and Docker's, for a run in a container.
record_host() {
    record_machine "$1"
    docker context inspect desktop-linux > "$1/docker-context.json"
    "${docker_cmd[@]}" version > "$1/docker-version.txt"
    "${docker_cmd[@]}" info --format '{{json .}}' > "$1/docker-info.json"
}

# Low Power Mode has to be off, and the caller's operator has confirmed AC power
# and no power automation, into $1.
confirm_power() {
    [[ $(take) = *' 0' ]] || fail "Low Power Mode is on or unknown"
    printf '%s\n' 'on-ac-power-throughout: yes' 'no-power-mode-automation: yes' \
        > "$1/operator-confirmation.txt"
}

# Before an evidence run: P2d's host preflight through image $1, on the records
# in $2.
preflight() {
    "${docker_cmd[@]}" run "${platform[@]}" --rm --entrypoint spike2 \
        --mount "type=bind,src=$2,dst=/host,readonly" "$1" \
        spike2-run --mode host-preflight --host-evidence /host
    confirm_power "$2"
}

# The corpus of a smoke of the wire driver: small, and with no import to set up.
# The caller adds where it goes and where the traces are.
# shellcheck disable=SC2034 # read by the scripts that source this
smoke_corpus=(spike2-setup --backend ledger --seed 182 --cold-docs 24
    --cold-min-bytes 512 --cold-max-bytes 2048 --max-person-edits 4
    --max-blocks 2 --people 2 --agents 2 --hot-traces "" --imports ""
    --hot-short 2 --hot-min-bytes 2048 --hot-max-bytes 4096)

# Samples the power mode every 10 s into $1/pmset-window.txt until
# stop_sampling.
sampler=
start_sampling() {
    take > "$1/pmset-window.txt"
    (while :; do sleep 10; take; done) >> "$1/pmset-window.txt" &
    sampler=$!
}

stop_sampling() {
    if [[ -n $sampler ]]; then
        kill "$sampler" 2>/dev/null || true
        sampler=
    fi
}

record_host_after() {
    date +%s > "$1/run-end.txt"
    take >> "$1/pmset-window.txt"
    pmset -g custom > "$1/pmset-custom-after.txt"
    pmset -g batt > "$1/pmset-batt-after.txt"
}

# Run inside a container by `sh -c`: its cgroup's limits and counters, each
# file under a "== name" line.
# shellcheck disable=SC2034,SC2016 # read, and expanded, by the runners' containers
cgroup_dump='for f in memory.max memory.swap.max memory.peak memory.events memory.stat cpuset.cpus.effective; do
    echo "== $f"
    cat "/sys/fs/cgroup/$f"
done'

# What the kernel enforced, beside what Docker was asked for: the dump $1 has
# the limit $2 and no OOM kill. $3 names the run.
check_cgroup() {
    [[ $(sed -n '/^== memory.max$/{n;p;}' "$1") = "$2" ]] \
        || fail "$3: the cgroup's limit is not $2"
    grep -qx 'oom_kill 0' "$1" || fail "$3: an OOM kill, or no cgroup counters"
}

# Publishes the artifact $3 as $1/$2.json, and the files after it as that run's
# container in $1/$2-container.
publish() {
    local evidence=$1 name=$2 artifact=$3
    shift 3
    mkdir -p "$evidence"
    mkdir "$evidence/$name-container"
    cp "$@" "$evidence/$name-container/"
    cp "$artifact" "$evidence/$name.json"
    echo "Evidence: $evidence/$name.json, its container in $name-container"
}

# A run that exists is not measured again over its evidence.
refuse_published() {
    if [[ -e $1/$2.json || -e $1/$2-container ]]; then
        echo "$1 already has $2: move it away to measure again" >&2
        exit 1
    fi
}

# A container of image $image on the run's volume $name-data, to its end.
on_volume() {
    "${docker_cmd[@]}" run "${platform[@]}" --rm --network none \
        --mount "type=volume,src=$name-data,dst=/data" "$@"
}

# Copies the files after $3 from /data/$2 on the volume into the directory $3,
# through image $1, each compared by its SHA-256. Sets kept=no when one does not
# match, and leaves no partial file.
# shellcheck disable=SC2034 # kept is read by the caller
copy_out() {
    local image=$1 from=$2 to=$3 file sum
    shift 3
    kept=yes
    for file in "$@"; do
        mkdir -p "$to/$(dirname "$file")"
        if sum=$(on_volume "$image" sh -ec 'sha256sum "$1" | cut -d" " -f1' sh "/data/$from/$file") \
            && on_volume "$image" sh -ec 'cat "$1"' sh "/data/$from/$file" > "$to/$file" \
            && [[ $(shasum -a 256 "$to/$file" | cut -d' ' -f1) = "$sum" ]]; then
            continue
        fi
        rm -f "$to/$file"
        kept=no
    done
}
