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
# The line run A's host peak is judged by (R2, D104). Evidence is at this line
# and at wire_memory: a run with another figure publishes nothing.
# shellcheck disable=SC2034 # read by the scripts that source this
wire_peak_line=400000000
docker_cmd=(docker --context desktop-linux)
platform=(--platform linux/arm64)

# All linked checkouts publish beside the same ledger. Only the commit
# comes from a run receipt. The runners supply the remaining components.
evidence_dir() {
    local repo=$1 commit=$2 dir part
    shift 2
    [[ $commit =~ ^[0-9a-f]+$ ]] || { echo "Invalid evidence commit" >&2; return 1; }
    dir=$(
        unset GIT_DIR GIT_COMMON_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_OBJECT_DIRECTORY
        git -C "$repo" rev-parse --path-format=absolute --git-common-dir
    ) || return 1
    [[ $dir = /* ]] || { echo "Missing Git common directory" >&2; return 1; }
    for part in deve evidence "$commit" "$@"; do
        dir=$dir/$part
        [[ ! -L $dir ]] || { echo "Redirected evidence directory: $dir" >&2; return 1; }
    done
    printf '%s\n' "$dir"
}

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

# What the kernel enforced. All held containers have the requested memory
# limit, no swap and no OOM kill. Only pass $4 for a bound container. Wire
# rows B-D place individual processes on different CPUs inside one cgroup.
check_cgroup() {
    awk -v limit="$2" -v cpus="${4:-}" '
        /^== / { section = $0; next }
        section == "== memory.max" {
            if ("x" $0 != "x" limit) bad = 1
            memory++
        }
        section == "== memory.swap.max" {
            if ($0 !~ /^0$/) bad = 1
            swap++
        }
        section == "== memory.events" && $1 == "oom_kill" {
            if ($0 != "oom_kill 0") bad = 1
            kills++
        }
        section == "== cpuset.cpus.effective" && cpus != "" {
            if ($0 != cpus && !(cpus == "0-1" && $0 == "0,1")) bad = 1
            placement++
        }
        END {
            exit (bad || memory != 1 || swap != 1 || kills != 1 ||
                  (cpus != "" && placement != 1))
        }
    ' "$1" || fail "$3: check memory ($2), swap, OOM kills and CPU placement in $1"
}

# H12: bind the two records and recompute all three maxima from the same
# pairs. The caller has checked the commit and scale of one of the records.
check_joint() {
    local load=$1 joint=$2 owner_sha=$3 os=$4 load_sha
    load_sha=$(shasum -a 256 "$load" | cut -d' ' -f1)
    jq -es --arg load_sha "$load_sha" --arg owner "$owner_sha" --arg os "$os" '
        def positive: type == "number" and . > 0 and . == floor;
        def digest: type == "string" and test("^[0-9a-f]{64}$");
        length == 2 and (.[0] as $a | .[1] |
            $a.scenario == "load" and $a.exit_code == 0
            and .scenario == "joint_unlock" and .exit_code == 0 and .load_ok == true
            and .source_sha == $a.source_sha and .source_dirty == false and $a.source_dirty == false
            and ([.toolchain,.hardware,.profile] | all(type == "string" and length > 0))
            and [.toolchain,.hardware,.profile] == [$a.toolchain,$a.hardware,$a.profile]
            and .scale == $a.scale and .seed == 182 and .seed == $a.seed
            and .os == $a.os and (.os | startswith($os + " "))
            and (.command | type == "array" and length > 0)
            and .command == $a.command and .binary_identity == $a.binary_identity
            and .binary_identity == .inputs_sha256.host_binary
            and .inputs_sha256 == ($a.inputs_sha256 + {load:$load_sha})
            and .inputs_sha256.owner_binary == $owner
            and (.inputs_sha256 | [.host_binary,.driver_binary,.store_db,.setup_record,
                .import_frames,.owner_binary,.owner_fixture,.load] | all(digest))
            and .workload.log_n == 17 and (.workload | contains($a.workload))
            and .workload.unlock == "before releasing the workload connections"
            and (.workload.people | positive) and (.workload.agents | positive)
            and .connections_before_unlock == (.workload.people + .workload.agents)
            and .connections_after_unlock == .connections_before_unlock
            and (.host_pid | positive) and (.unlock_pid | positive) and .host_pid != .unlock_pid
            and (.samples | type == "array" and length >= 2)
            and all(.samples[]; (.host_rss | positive) and (.unlock_rss | positive)
                and (if $os == "linux" then
                        (.host_hwm | positive) and (.unlock_hwm | positive)
                     else
                        has("host_hwm") and has("unlock_hwm")
                        and .host_hwm == null and .unlock_hwm == null
                     end)
                and (.begin_ns | positive) and (.end_ns | positive) and .begin_ns <= .end_ns)
            and (.samples as $s | all(range(1; $s|length); $s[.-1].end_ns <= $s[.].begin_ns))
            and .host_peak == ([.samples[].host_rss] | max)
            and ($a.memory.host_resident_peak | positive)
            and $a.memory.host_resident_peak >= .host_peak
            and ($a.memory.readings | positive)
            and $a.memory.readings > (.samples | length)
            and ($a.stress.host_resident_before | positive)
            and $a.memory.host_resident_peak >= $a.stress.host_resident_before
            and $a.memory.of_which_during_unlock == (.samples | length)
            and (if $os == "linux" then
                     ($a.memory.host_high_water | positive)
                     and ($a.memory.host_high_water_before_load | positive)
                     and $a.memory.host_high_water >= $a.memory.host_high_water_before_load
                     and $a.memory.host_high_water >= ([.samples[].host_hwm] | max)
                     and ($a.stress.host_high_water_before | positive)
                     and $a.memory.host_high_water >= $a.stress.host_high_water_before
                     and ($a.container_config.peak_line | positive)
                     and $a.peak_line_verdict == (if $a.memory.host_high_water <= $a.container_config.peak_line
                         then "passed" else "missed" end)
                 else
                     ($a.memory | has("host_high_water")) and $a.memory.host_high_water == null
                     and ($a.stress | has("host_high_water_before")) and $a.stress.host_high_water_before == null
                 end)
            and .unlock_peak == ([.samples[].unlock_rss] | max)
            and .joint_peak == ([.samples[] | .host_rss + .unlock_rss] | max))
    ' "$load" "$joint" >/dev/null || fail "$joint is incomplete or disagrees with the load"
}

# Publish the JSON last. The native runner reserves its cases first and
# checks .part and then the final name. Here we take .part first and look
# for its cases. No writer may replace either an old or a late result.
publish() {
    local evidence=$1 name=$2
    refuse_published "$evidence" "$name"
    python3 -B - "$@" <<'PY' || exit 1
import os
import shutil
import sys
from pathlib import Path

folder, name, artifact, *records = sys.argv[1:]
root = Path(folder)
result = root / (name + ".json")
part = root / (name + ".json.part")
cases = root / (name + ".json.cases.jsonl")
beside = root / (name + "-container")


def refuse_existing(path):
    try:
        path.lstat()
    except FileNotFoundError:
        return
    raise FileExistsError(f"{path} already exists")


def check_owner():
    if not os.path.samestat(part.lstat(), os.fstat(stage.fileno())):
        raise OSError(f"{part} changed during publication")


try:
    if any(path.is_symlink() for path in (root, *root.parents)):
        raise OSError(f"redirected evidence path {root}")
    root.mkdir(parents=True, exist_ok=True)
    with part.open("xb") as stage:
        try:
            refuse_existing(cases)
            refuse_existing(result)
            beside.mkdir()
        except OSError:
            # Release only our own still-empty reservation.
            check_owner()
            part.unlink()
            raise
        with open(artifact, "rb") as src:
            shutil.copyfileobj(src, stage)
        stage.flush()
        os.fsync(stage.fileno())
        for record in records:
            with open(record, "rb") as src, (beside / Path(record).name).open("xb") as dst:
                shutil.copyfileobj(src, dst)
        refuse_existing(cases)
        check_owner()
        # A shell ln could treat an existing result as a destination directory.
        os.link(part, result)
        check_owner()
        part.unlink()
except OSError as error:
    sys.exit(f"Cannot publish {result}: {error}. Run files remain beside {artifact}")
PY
    echo "Evidence: $evidence/$name.json, its container in $name-container"
}

# Every full runner calls this before measurement. Diagnostics do not need
# Python. A dangling symlink also occupies a name.
refuse_published() {
    local path
    [[ ! -L $1 ]] || { echo "Redirected evidence directory: $1" >&2; exit 1; }
    for path in "$1/$2.json"{,.part,.cases.jsonl} "$1/$2-container"; do
        if [[ -e $path || -L $path ]]; then
            echo "$path already exists: move it away to measure again" >&2
            exit 1
        fi
    done
    python3 -B -c 'import os, pathlib, shutil' || {
        echo "Full evidence publication requires Python 3" >&2
        exit 1
    }
}

# A container of image $image on the run's volume $name-data, to its end.
on_volume() {
    "${docker_cmd[@]}" run "${platform[@]}" --rm --network none \
        --mount "type=volume,src=$name-data,dst=/data" "$@"
}

# Copies the files after $3 from /data/$2 on the volume into the directory $3,
# through image $1, each compared by its SHA-256. Sets kept=no when one does not
# match, and leaves no partial file.
# shellcheck disable=SC2034 # kept and copied are read by the caller
copy_out() {
    local image=$1 from=$2 to=$3 file sum
    shift 3
    kept=yes
    copied=
    for file in "$@"; do
        mkdir -p "$to/$(dirname "$file")"
        if sum=$(on_volume "$image" sh -ec 'sha256sum "$1" | cut -d" " -f1' sh "/data/$from/$file") \
            && on_volume "$image" sh -ec 'cat "$1"' sh "/data/$from/$file" > "$to/$file" \
            && [[ $(shasum -a 256 "$to/$file" | cut -d' ' -f1) = "$sum" ]]; then
            # The volume's digest of the last file, which its copy was
            # compared with.
            copied=$sum
            continue
        fi
        rm -f "$to/$file"
        kept=no
    done
}

# Whether the container whose `docker inspect` is in $1 has exited, with 0.
ended_cleanly() {
    jq -e '.[0].State | .Status == "exited" and .ExitCode == 0' "$1" >/dev/null
}

# The digest of the store that runs B and C take from run A's directory $1, in
# mode $2. For evidence it is the one among the records that a full run A of
# commit $4 published in repository $3, so that no directory of a smoke, of a
# diagnosis or of another commit can slip in. A smoke takes the file that A
# left beside its store.
left_by_a() {
    local from=$1 mode=$2 run_a sha named
    sha=$(shasum -a 256 "$from/work/store/ledger.redb" | cut -d' ' -f1)
    named=$from/store.sha256
    if [[ $mode = full ]]; then
        run_a=$(evidence_dir "$3" "$4" p6) || return 1
        named=$run_a/ipc_host_tail_latency-container/store.sha256
        [[ ! -L $run_a/ipc_host_tail_latency.json && ! -L ${named%/*} && ! -L $named ]] \
            || fail "redirected run A evidence in $run_a"
        jq -e --arg commit "$4" \
            '.source_sha == $commit and .scale == "full" and .exit_code == 0' \
            "$run_a/ipc_host_tail_latency.json" >/dev/null 2>&1 \
            || fail "no full run A of $4 is published in $run_a"
    fi
    [[ -f $named && $(cat "$named") = "$sha" ]] \
        || fail "$from: the store is not the one that $named names"
    echo "$sha"
}
