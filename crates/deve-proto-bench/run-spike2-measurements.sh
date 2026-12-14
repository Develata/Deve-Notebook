#!/usr/bin/env bash
# Run the independent measurements against a completed worker's named volume.
set -euo pipefail

if [[ $# != 6 && $# != 7 ]]; then
    echo "Usage: run-spike2-measurements.sh NAME IMAGE VOLUME WORKER_RECEIPT REPORT NEW_EVIDENCE_DIR [ROW]" >&2
    exit 2
fi
name=$1
image=$2
volume=$3
receipt=$4
report=$5
evidence=$6
rows=(m1 m5-cold m6 m7 k6)
if [[ $# = 7 ]]; then
    case $7 in m1|m5-cold|m6|m7|k6) rows=("$7") ;; *) exit 2 ;; esac
fi
[[ $name = p2d3-diag-* || $name = p2d3-official-* ]]
docker_cmd=(docker --context desktop-linux)
mount=(--mount "type=volume,src=$volume,dst=/data")
"${docker_cmd[@]}" volume inspect "$volume" >/dev/null
mkdir "$evidence"
raw=$(jq -er '.raw | select(startswith("/data/evidence/"))' "$receipt")
replica_budget=$(jq -er '.params.replica_budget' "$receipt")
jq -e '.worker_exit.code == 0 and .worker_exit.signal == null' "$receipt" >/dev/null
run_id=$(jq -er '.run_id | strings | select(length > 0)' "$receipt")
validity=$(jq -er '
    select(.complete == true)
    | .production.validity | select(. == "valid" or . == "diagnostic_checks_passed" or . == "invalid")
' "$report")
if ! jq -e --arg id "$run_id" --arg raw "$raw" \
        '.run.run_id == $id and .run.raw == $raw' "$report" >/dev/null; then
    echo "Run identity mismatch: report run_id/raw differs from the worker receipt ($report, $receipt)." >&2
    exit 4
fi
"${docker_cmd[@]}" image inspect "$image" > "$evidence/image.json"
shasum -a 256 "$receipt" > "$evidence/worker-receipt.sha256"
shasum -a 256 "$report" > "$evidence/report.sha256"
printf '%s\n' "$validity" > "$evidence/run-validity.txt"
status=0
for row in "${rows[@]}"; do
    step=(p2d-"$row" --work-dir "/data/$name-$row" --run-validity "$validity")
    case $row in
        m1|m5-cold|m7|k6) step+=(--store-dir /data) ;;
    esac
    if [[ $row = m7 ]]; then
        # Regenerate the setup as in the original preparation, outside the
        # capped replay. Setup builds and checks the entire import corpus.
        seed=$name-m7-setup
        seed_args=(run --rm --platform linux/arm64 --name "$seed" "${mount[@]}" "$image"
            spike2-setup --backend ledger --out-dir "/data/$seed" --trace-dir /traces
            --sha-file /src/crates/deve-proto-bench/traces.sha256)
        printf '%q ' "${docker_cmd[@]}" "${seed_args[@]}" > "$evidence/m7-setup.command"
        printf '\n' >> "$evidence/m7-setup.command"
        uptime > "$evidence/m7-setup.uptime"
        setup_status=0
        "${docker_cmd[@]}" "${seed_args[@]}" > "$evidence/m7-setup.json" 2> "$evidence/m7-setup.log" || setup_status=$?
        printf '%s\n' "$setup_status" > "$evidence/m7-setup.exit"
        if [[ $setup_status != 0 ]]; then
            status=1
            continue
        fi
        step+=(--raw "$raw" --replica-budget "$replica_budget" --setup-dir "/data/$seed")
    fi
    container=$name-$row
    uptime > "$evidence/$row.uptime"
    cidfile=$evidence/$row.cid
    args=(run --platform linux/arm64 --name "$container" --cidfile "$cidfile"
        --memory=768000000 --memory-swap=768000000 --cpuset-cpus=0,1
        "${mount[@]}" "$image" "${step[@]}")
    printf '%q ' "${docker_cmd[@]}" "${args[@]}" > "$evidence/$row.command"
    printf '\n' >> "$evidence/$row.command"
    step_status=0
    "${docker_cmd[@]}" "${args[@]}" > "$evidence/$row.json" 2> "$evidence/$row.log" || step_status=$?
    if [[ $step_status = 0 ]] && ! jq -e --arg validity "$validity" '
        .run_validity == $validity and (.machine.source.commit | type == "string")
        and ($validity != "invalid" or (.result.label == "diagnostic_of_invalid_run"
            and all(.result | .. | objects | to_entries[] | select(.key | endswith("label"));
                .value == "diagnostic_of_invalid_run")))
    ' "$evidence/$row.json" >/dev/null; then
        mv "$evidence/$row.json" "$evidence/$row.unvalidated-output"
        echo "Post-run output omitted its source or run validity" >> "$evidence/$row.log"
        step_status=1
    fi
    printf '%s\n' "$step_status" > "$evidence/$row.exit"
    if [[ -s $cidfile ]]; then
        cid=$(cat "$cidfile")
        "${docker_cmd[@]}" inspect "$cid" > "$evidence/$row.container.json"
        if [[ $row = m7 ]]; then
            "${docker_cmd[@]}" cp "$cid:/data/$name-$row/successful-writes.jsonl" "$evidence/m7-writes.jsonl" \
                2>> "$evidence/m7.log" || status=1
        fi
        "${docker_cmd[@]}" rm "$cid" >/dev/null
    else
        status=1
    fi
    if [[ $step_status != 0 ]]; then status=1; fi
    printf 'Post-run measurement %s: exit %s (worker report: %s)\n' "$row" "$step_status" "$validity"
done
exit "$status"
