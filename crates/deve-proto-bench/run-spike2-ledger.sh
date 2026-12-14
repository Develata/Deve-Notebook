#!/usr/bin/env bash
set -euo pipefail

usage() {
    cat >&2 <<'USAGE'
Usage: run-spike2-ledger.sh ROLE REPO COMMIT TRACES NEW_EVIDENCE_DIR [--candidate] [--full]
  ROLE is official or diagnostic. REPO is a local clone and COMMIT is resolved there.
  TRACES is the directory with the eight digest-pinned JSON files.
  official requires P2D_AC_POWER=yes and P2D_NO_POWER_AUTOMATION=yes.
  Diagnostic defaults to 60 s warm-up and 3 min. --full uses B6's 120 s
  warm-up and 30 min. --candidate snapshots local source edits over the
  verified clean clone. Both flags are for diagnostics.
  P2D_REPLICA_BUDGET overrides the judging charge budget for a diagnostic.
USAGE
    exit 2
}

[[ $# -ge 5 && $# -le 7 ]] || usage
role=$1
repo=$(cd "$2" && pwd -P)
commit=$(git -C "$repo" rev-parse --verify "$3^{commit}")
traces=$(cd "$4" && pwd -P)
evidence=$5
shift 5
candidate=
full=
[[ $role = official || $role = diagnostic ]] || usage
for flag in "$@"; do
    [[ $role = diagnostic ]] || usage
    case $flag in
        --candidate) [[ -z $candidate ]] || usage; candidate=yes ;;
        --full) [[ -z $full ]] || usage; full=yes ;;
        *) usage ;;
    esac
done
if [[ $role = official ]]; then
    [[ ${P2D_AC_POWER:-} = yes && ${P2D_NO_POWER_AUTOMATION:-} = yes ]] || usage
    [[ -z ${P2D_REPLICA_BUDGET:-} ]] || usage
fi
if [[ -n $candidate ]]; then
    [[ $(git -C "$repo" rev-parse HEAD) = "$commit" ]] || usage
fi
command -v jq >/dev/null
docker_cmd=(docker --context desktop-linux)
"${docker_cmd[@]}" info --format '{{.ServerVersion}}' >/dev/null

mkdir "$evidence"
evidence=$(cd "$evidence" && pwd -P)
mkdir "$evidence/host" "$evidence/build"
host=$evidence/host
build=$evidence/build
if [[ $role = diagnostic ]]; then
    name=p2d3-diag-$(date +%s)-$$
else
    name=p2d3-official-$(date +%s)-$$
fi
volume=$name-data
run=$name-worker
reporter=$name-report
image=$name:arm64
docker_platform=(--platform linux/arm64)
db_mount=(--mount "type=volume,src=$volume,dst=/data")
host_mount=(--mount "type=bind,src=$host,dst=/host,readonly")
image_stage=official
if [[ -n $candidate ]]; then image_stage=diagnostic; fi

git clone --quiet --no-local --revision="$commit" "$repo" "$build/src"
test -z "$(git -C "$build/src" status --porcelain --untracked-files=all)"
mkdir "$build/traces"
cp "$traces/"*.json "$build/traces/"
if [[ -n $candidate ]]; then
    git -C "$repo" diff --binary "$commit" -- crates/deve-proto-bench crates/deve-ledger/src/store crates/deve-ledger/tests/hot > "$build/candidate.patch"
    git -C "$repo" ls-files --others --exclude-standard -- crates/deve-proto-bench crates/deve-ledger/src/store crates/deve-ledger/tests/hot > "$build/candidate.files"
    tar -C "$repo" -cf "$build/candidate.tar" -T "$build/candidate.files"
    dockerfile=$repo/crates/deve-proto-bench/Dockerfile
else
    dockerfile=$build/src/crates/deve-proto-bench/Dockerfile
fi
"${docker_cmd[@]}" build "${docker_platform[@]}" --target "$image_stage" \
    --build-arg "COMMIT=$commit" -t "$image" -f "$dockerfile" "$build" 2>&1 | tee "$evidence/build.log"
"${docker_cmd[@]}" image inspect "$image" > "$evidence/image.json"
if [[ -n $candidate ]]; then
    "${docker_cmd[@]}" run "${docker_platform[@]}" --name "$name-build-id" --rm \
        --entrypoint cat "$image" /diagnostic-build.sha256 > "$evidence/diagnostic-build.sha256"
fi

if "${docker_cmd[@]}" volume inspect "$volume" >/dev/null 2>&1; then
    echo "Volume already exists: $volume" >&2
    exit 1
fi
"${docker_cmd[@]}" volume create "$volume" > "$evidence/volume.txt"
if ! "${docker_cmd[@]}" run "${docker_platform[@]}" --name "$name-setup" --rm "${db_mount[@]}" \
    --entrypoint sh "$image" -ec '
        test "$(findmnt -n -o FSTYPE --target /data)" = ext4
        mkdir /data/evidence
        exec /src/target/release/deve-proto-bench spike2-setup --backend ledger \
            --out-dir /data --trace-dir /traces --sha-file /src/crates/deve-proto-bench/traces.sha256
    ' > "$evidence/setup.json" 2> "$evidence/setup.log"; then
    cat "$evidence/setup.log" >&2
    jq -n --arg role "$role" --rawfile log "$evidence/setup.log" \
        '{role:$role, complete:false, failure:"setup process failed", setup_log:$log}' > "$evidence/setup-failure.json"
    exit 1
fi

saturation_args=(spike2-saturate --setup-dir /data --work-dir /data/saturation)
if [[ -n ${P2D_REPLICA_BUDGET:-} ]]; then saturation_args+=(--replica-budget "$P2D_REPLICA_BUDGET"); fi
uptime > "$evidence/saturation.uptime"
"${docker_cmd[@]}" run "${docker_platform[@]}" --name "$name-saturation" --rm \
    --memory=768000000 --memory-swap=768000000 --cpuset-cpus=0,1 "${db_mount[@]}" \
    "$image" "${saturation_args[@]}" \
    > "$evidence/saturation.json" 2> "$evidence/saturation.log"
echo "Single-writer saturation: $evidence/saturation.json"

uptime > "$host/uptime-before.txt"
uname -a > "$host/uname.txt"
sysctl machdep.cpu.brand_string hw.memsize > "$host/hardware.txt"
pmset -g custom > "$host/pmset-custom-before.txt"
pmset -g batt > "$host/pmset-batt-before.txt"
docker context inspect desktop-linux > "$host/docker-context.json"
"${docker_cmd[@]}" version > "$host/docker-version.txt"
"${docker_cmd[@]}" info --format '{{json .}}' > "$host/docker-info.json"
if [[ $role = official ]]; then
    "${docker_cmd[@]}" run "${docker_platform[@]}" --name "$name-preflight" --rm \
        "${host_mount[@]}" "$image" spike2-run --mode host-preflight --host-evidence /host
    printf '%s\n' 'on-ac-power-throughout: yes' 'no-power-mode-automation: yes' > "$host/operator-confirmation.txt"
fi
take() {
    printf '%s %s\n' "$(date +%s)" "$(pmset -g | awk '/lowpowermode/ { print $2 }')"
}
take >> "$host/pmset-window.txt"
if [[ $role = official ]]; then
    tail -n 1 "$host/pmset-window.txt" | grep -q ' 0$'
fi
(while :; do sleep 10; take; done) >> "$host/pmset-window.txt" &
sampler=$!
stop_sampler() {
    kill "$sampler" 2>/dev/null || true
    wait "$sampler" 2>/dev/null || true
}
trap stop_sampler EXIT
run_args=(--build-receipt /build-receipt.json)
if [[ $role = diagnostic && -z $full ]]; then run_args+=(--warmup-secs 60 --minutes 3); fi
if [[ -n ${P2D_REPLICA_BUDGET:-} ]]; then run_args+=(--replica-budget "$P2D_REPLICA_BUDGET"); fi
date +%s > "$host/run-start.txt"
"${docker_cmd[@]}" run -d "${docker_platform[@]}" --name "$run" --cidfile "$host/cid" \
    --memory=768000000 --memory-swap=768000000 --cpuset-cpus=0,1 "${db_mount[@]}" \
    "$image" spike2-run --backend ledger --role "$role" --out-dir /data \
    --out /data/evidence/spike2.json "${run_args[@]}" > "$host/container-start.txt"
cid=$(cat "$host/cid")
"${docker_cmd[@]}" wait "$cid" > "$host/container-wait.txt"
date +%s > "$host/run-end.txt"
"${docker_cmd[@]}" inspect "$cid" > "$host/container-state.tmp"
jq -e --arg cid "$cid" --argjson code "$(cat "$host/container-wait.txt")" '
    .[0] | .Id == $cid and .State.Status == "exited"
    and .State.ExitCode == $code and (.State.OOMKilled | type == "boolean")
' "$host/container-state.tmp" >/dev/null
mv "$host/container-state.tmp" "$host/container-state.json"
"${docker_cmd[@]}" logs "$cid" > "$host/container-logs.txt" 2>&1
"${docker_cmd[@]}" rm "$cid" >/dev/null
pmset -g custom > "$host/pmset-custom-after.txt"
pmset -g batt > "$host/pmset-batt-after.txt"
take >> "$host/pmset-window.txt"
stop_sampler
trap - EXIT

receipt=$(awk '/^\[run\] run / { print $NF; exit }' "$host/container-logs.txt")
receipt=${receipt:-/data/evidence/missing.receipt.json}
status=0
"${docker_cmd[@]}" run "${docker_platform[@]}" --name "$reporter" "${db_mount[@]}" "${host_mount[@]}" \
    "$image" spike2-report --role "$role" --receipt "$receipt" --out /data/evidence/spike2.json \
    --container-state /host/container-state.json --cid /host/cid --host-evidence /host \
    > "$evidence/report.log" 2>&1 || status=$?
printf '%s\n' "$status" > "$evidence/report.exit"
"${docker_cmd[@]}" cp "$reporter:/data/evidence" "$evidence/results"
"${docker_cmd[@]}" cp "$reporter:/data/ledger-setup.json" "$evidence/ledger-setup.json"
"${docker_cmd[@]}" rm "$reporter" >/dev/null
cat "$evidence/report.log"
measure_status=skipped
local_receipt=$evidence/results/$(basename "$receipt")
report_path=$evidence/results/spike2.json
validity=$(jq -er '
    .production.validity | select(. == "valid" or . == "diagnostic_checks_passed" or . == "invalid")
' "$report_path" 2>/dev/null) || validity=unavailable
if [[ $(cat "$host/container-wait.txt") = 0 && -f $local_receipt ]] \
        && [[ $validity != unavailable ]] \
        && jq -e '.complete == true' "$report_path" >/dev/null; then
    procedure=$build/src/crates/deve-proto-bench/run-spike2-measurements.sh
    if [[ -n $candidate ]]; then procedure=$repo/crates/deve-proto-bench/run-spike2-measurements.sh; fi
    measure_status=0
    "$procedure" "$name" "$image" "$volume" "$local_receipt" "$report_path" \
        "$evidence/results/measurements" || measure_status=$?
fi
echo "Artifacts: $evidence/results (worker report: $validity, reporter exit: $status, post-run: $measure_status, named volume: $volume)"
if [[ $measure_status = 4 ]]; then
    echo "The $role report and worker receipt have different run identities. See $report_path and $local_receipt." >&2
    exit 1
fi
if [[ $status != 0 || $validity = invalid || $validity = unavailable ]]; then
    echo "The $role run failed or was invalid. See $report_path." >&2
    exit 1
fi
if [[ $measure_status != 0 ]]; then
    echo "The $role run passed its checks. Post-run measurements did not all complete." >&2
    exit 3
fi
