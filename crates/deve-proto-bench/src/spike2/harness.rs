//! B6.3: `spike2-run`, the launcher (`docs/work/1b-b6.md`, "The run",
//! "Gates", "Correctness checks", "Host and procedure"), and its artifact.
//!
//! # Launcher, worker and report (B6 review 6, second delta review 2)
//!
//! `spike2-run` is the launcher. It refuses an existing `--out`, draws a run
//! ID, probes the output directory, and for `--role official` runs the
//! preflight, all before it opens the database ([`receipt`]). It then
//! checks the inputs (below), reads the cgroup at launch (path, limits,
//! `memory.events`), reserves the receipt, and starts the same binary as a
//! child, `spike2-run ... --worker --raw <dir>/<run-id>.raw.jsonl --run-id
//! ID`, in the same cgroup: the worker ([`super::worker`]) is the measured
//! process, and the first to write to the database (its run-started
//! marker). Every file the run derives is named from the run ID alone,
//! `<run-id>.<ext>` in the directory of `--out` ([`receipt::DERIVED_EXTS`];
//! B6 third check 1), and the probe uses names as long as the longest.
//!
//! 1. Before the worker starts, the launcher writes the whole receipt with
//!    the worker's fields as placeholders (`phase: reserved`), plus 64 KiB
//!    of padding, to `<run-id>.receipt.tmp`, and syncs it and its directory:
//!    the final receipt has its space even if the worker fills the disk.
//! 2. The launcher reads the worker's cgroup from `/proc/<pid>/cgroup` as
//!    soon as it has started.
//! 3. The worker writes its raw results, prints `ready` (its stdout and
//!    stdin handles now set up), reads its own memory, appends its seal
//!    (run ID, cgroup path, window), prints `sealed`, and then only blocks
//!    on stdin until EOF and exits. The launcher reads the worker's `VmHWM`
//!    and `VmRSS` from `/proc/<pid>/status` (the exit reading) and its
//!    cgroup again while it blocks, reads `/proc/<pid>/status` once more
//!    just before it closes stdin (`exit_reading_before_close`; B6 fourth
//!    check 6), then closes stdin. The memory gate takes the highest of
//!    the seal and both readings. Why nothing after `sealed` can raise the
//!    peak is argued in [`super::worker`], "The seal"; no `wait4` peak is
//!    read (it needs libc or `unsafe`).
//! 4. As soon as `wait` returns, the launcher reads the cgroup's final
//!    values and writes the final receipt ([`receipt::RunReceipt`]: the run
//!    ID, role, exit status and signal, the cgroup at launch and at the end,
//!    its reads of the worker's memory and cgroup, the host, the build and
//!    the build receipt check, the inputs; `phase: final`) over the
//!    reserved file, syncs it, renames it to `<run-id>.receipt.json`, syncs
//!    the directory, prints the receipt's path on stdout, and exits. It
//!    parses nothing of the worker's output.
//! 5. The report, `spike2-report --receipt <receipt>` (or `spike2-run --mode
//!    report`), runs in another process outside the measured cgroup. It
//!    parses the raw file, streamed and tolerantly (a missing, truncated or
//!    undecodable file still gives a failure artifact from the receipt),
//!    checks the worker's identity against the launcher's (run ID, window,
//!    database, cgroup path, generators), builds the percentiles, writes the
//!    artifact to a new temporary file, links it to `--out` (by default the
//!    launcher's), which must not exist, and syncs the directory. With
//!    `--container-state` (the measured container's `docker inspect`) and
//!    `--host-evidence DIR` it records both, and checks the container's
//!    exit code and OOM flag against the receipt. If the receipt is missing
//!    or only reserved, it writes an infrastructure-failure artifact from
//!    the container state and the reserved receipt, never a verdict.
//!
//! **Exit codes.** The launcher exits 0 when the worker exited 0 and the
//! receipt is written; it cannot know more. The report exits 0 when the run
//! completed and every correctness check passed; otherwise non-zero, after
//! writing the artifact. The verdicts live in the artifact.
//!
//! # Roles (B6 second delta review 4)
//!
//! `--role diagnostic` (the default) never gives an official verdict:
//! hostdare-e and the Mac run it. `--role official` refuses to start,
//! before the database is opened, unless the architecture is `aarch64`,
//! `cpuset.cpus.effective` holds exactly 2 CPUs, `memory.max` is 768000000
//! and `memory.swap.max` 0, the build receipt (`--build-receipt PATH`) is
//! valid for the running binary, and the output directory exists and takes
//! a new file and a hard link ([`receipt::official_preflight`],
//! [`receipt::probe_out_dir`]; the probe runs for every role).
//!
//! # Procedure (D40: a Debian 13 container on the Mac)
//!
//! Each official run is one fresh container, its own cgroup namespace
//! (`/proc/self/cgroup` reads `0::/`, `/sys/fs/cgroup` is the container's
//! cgroup), holding the launcher and the worker, on a fresh named volume
//! (ext4). Setup and the report run in separate containers without limits
//! on the same volume. Every docker command names the Docker Desktop
//! context and the platform. The measured container is kept after it exits
//! (no `--rm`); its ID is written on the host (`--cidfile`); its state is
//! read from outside, checked, and saved before the container is removed,
//! and it is removed only then. With `RUN=<run name>`,
//! `IMAGE=deve-spike2:<commit>`, `VOL=spike2-$RUN` and
//! `EV=<host evidence directory>/$RUN` (the commands are written for zsh
//! or bash; `jq` is on the host):
//!
//! 1. **Build** from a fresh `git clone` at the commit (a clone, not a
//!    `git worktree`: a worktree's `.git` points at a host path the image
//!    does not have). The `RUN` step refuses a tree with any change or
//!    untracked file before it builds, and the build receipt checks again
//!    after. The image keeps the checkout with its `.git`, and needs
//!    rustup, git and coreutils (`sha256sum`) on Debian 13; the base image
//!    below is one such (its tag is not verified here; `rust-toolchain.toml`
//!    pins 1.97.0, which rustup installs):
//!
//!    ```text
//!    git clone <repo> spike2-src && cd spike2-src && git checkout <commit>
//!    docker --context desktop-linux build --platform linux/arm64 -t "$IMAGE" -f - . <<'EOF'
//!    FROM rust:1.97.0-trixie
//!    WORKDIR /src
//!    COPY . .
//!    RUN git rev-parse HEAD >/dev/null \
//!     && test -z "$(git status --porcelain --untracked-files=all)" \
//!     && DEVE_BUILD_COMMIT="$(git rev-parse HEAD)" cargo build --locked --release -p deve-proto-bench \
//!     && target/release/deve-proto-bench spike2-build-receipt --repo /src --out /build-receipt.json
//!    EOF
//!    ```
//!
//!    The receipt is `/build-receipt.json` in the image, for the binary
//!    `/src/target/release/deve-proto-bench`, which every step below runs.
//!
//! 2. **Setup**, unlimited, with the traces mounted read-only from
//!    `<traces>`, a host directory holding the fetched traces (the crate
//!    README's fetch step; a fresh clone has none, and Docker would mount
//!    a missing directory as an empty one). It also creates the evidence
//!    directory on the volume:
//!
//!    ```text
//!    docker --context desktop-linux volume create "$VOL"
//!    docker --context desktop-linux run --platform linux/arm64 --rm -v "$VOL":/data -v <traces>:/traces:ro "$IMAGE" \
//!      sh -c 'mkdir -p /data/evidence && /src/target/release/deve-proto-bench spike2-setup --out-dir /data --trace-dir /traces --sha-file /src/crates/deve-proto-bench/traces.sha256'
//!    ```
//!
//! 3. **Host evidence and preflight**, before the setup is consumed. Low
//!    Power Mode is read per power profile (`pmset -g custom`: an official
//!    verdict needs `lowpowermode 0` for both "Battery Power" and "AC
//!    Power", before and after the run, so a switch of power source in the
//!    window cannot turn it on); the power source is recorded
//!    (`pmset -g batt`). The host preflight then checks this evidence
//!    ([`receipt::cmd_host_preflight`]: both profiles off, the
//!    `desktop-linux` context with a local socket endpoint, a `Server:
//!    Docker Desktop` section) and exits non-zero if anything fails; do
//!    not start the run then:
//!
//!    ```text
//!    mkdir -p "$EV/host" "$EV/volume" "$EV/report"
//!    pmset -g custom > "$EV/host/pmset-custom-before.txt"
//!    pmset -g batt > "$EV/host/pmset-batt-before.txt"
//!    docker context inspect desktop-linux > "$EV/host/docker-context.json"
//!    docker --context desktop-linux version > "$EV/host/docker-version.txt"
//!    docker --context desktop-linux run --platform linux/arm64 --rm -v "$EV/host":/host:ro "$IMAGE" \
//!      /src/target/release/deve-proto-bench spike2-run --mode host-preflight --host-evidence /host
//!    ```
//!
//! 4. **Run**, official, in the limited container (`--memory-swap` equal to
//!    `--memory` gives `memory.swap.max` 0), kept after it exits.
//!
//!    **Operating condition.** During an official run the Mac stays on AC
//!    power, and no automation that changes the power mode is active
//!    (Shortcuts automations, third-party power utilities). The operator
//!    confirms both before starting, and the procedure records it in
//!    `operator-confirmation.txt` (the two lines below, exactly); the
//!    report requires it for an official verdict.
//!
//!    **The power window.** `take` appends one sample, `<unix seconds>
//!    <lowpowermode>`, from plain `pmset -g` (the mode in effect). A first
//!    sample is taken synchronously, and the run does not start (the setup
//!    is not consumed) unless it ends in ` 0`. A background loop then
//!    samples every 10 s; a last sample is taken synchronously after the
//!    evidence chain, and only then is the loop stopped. The run's bounds
//!    are the host's clock: `run-start.txt` immediately before the
//!    measured `docker run`, `run-end.txt` immediately after `docker wait`
//!    returns. An official verdict needs every sample exactly `0`, the
//!    first at or before `run-start.txt`, the last at or after
//!    `run-end.txt`, and no gap over 15 s (a 10 s sleep plus the query)
//!    ([`receipt::HostEvidence::window_reasons`]); this sees an automation
//!    that turns Low Power Mode on and off again inside the window. The
//!    receipt's own times (the VM's clock) are recorded beside the host
//!    bounds, for information only.
//!
//!    **Exit evidence.** The launcher prints the run ID and the receipt's
//!    path (`/data/evidence/<run-id>.receipt.json`) on its output. Then, on
//!    the host: `docker wait` blocks until the container has exited; its
//!    state is read into a temporary file and checked (it parses; its full
//!    `Id` is the cidfile's; `State.Status` is `exited`; `State.ExitCode`
//!    and `State.OOMKilled` have their types); only then is it moved to
//!    `container-state.json`, its output saved, and the container removed.
//!    If any step fails, the chain stops and the container stays, to be
//!    inspected again. The power profiles are then read again:
//!
//!    ```text
//!    printf '%s\n' 'on-ac-power-throughout: yes' 'no-power-mode-automation: yes' \
//!      > "$EV/host/operator-confirmation.txt"
//!    take() { printf '%s %s\n' "$(date +%s)" "$(pmset -g | awk '/lowpowermode/{print $2}')"; }
//!    take >> "$EV/host/pmset-window.txt"
//!    tail -n 1 "$EV/host/pmset-window.txt" | grep -q ' 0$' \
//!      || echo 'STOP: Low Power Mode is not 0; do not run the lines below' >&2
//!    ( while :; do sleep 10; take; done ) >> "$EV/host/pmset-window.txt" & PMSET_PID=$!
//!    date +%s > "$EV/host/run-start.txt"
//!    docker --context desktop-linux run --platform linux/arm64 --cidfile "$EV/host/cid" \
//!      --memory=768000000 --memory-swap=768000000 --cpuset-cpus=0,1 -v "$VOL":/data "$IMAGE" \
//!      /src/target/release/deve-proto-bench spike2-run --role official --build-receipt /build-receipt.json \
//!      --out-dir /data --out /data/evidence/$RUN.json
//!    CID="$(cat "$EV/host/cid")"
//!    docker --context desktop-linux wait "$CID" > "$EV/host/container-wait.txt" \
//!      && date +%s > "$EV/host/run-end.txt" \
//!      && docker --context desktop-linux inspect "$CID" > "$EV/host/container-state.tmp" \
//!      && jq -e --arg cid "$CID" '.[0] | .Id == $cid and .State.Status == "exited"
//!           and (.State.ExitCode | type == "number") and (.State.OOMKilled | type == "boolean")' \
//!           "$EV/host/container-state.tmp" \
//!      && mv "$EV/host/container-state.tmp" "$EV/host/container-state.json" \
//!      && docker --context desktop-linux logs "$CID" > "$EV/host/container-logs.txt" 2>&1 \
//!      && docker --context desktop-linux rm "$CID"
//!    take >> "$EV/host/pmset-window.txt"
//!    kill "$PMSET_PID"; wait "$PMSET_PID" 2>/dev/null
//!    pmset -g custom > "$EV/host/pmset-custom-after.txt"
//!    pmset -g batt > "$EV/host/pmset-batt-after.txt"
//!    ```
//!
//!    If the check prints `STOP`, the setup has not been consumed: stop
//!    there and run none of the lines below it.
//!
//! 5. **Report**, unlimited, on the same volume, with the host evidence
//!    mounted read-only. The report checks the container's state against
//!    the cidfile (full ID, `exited`) and the receipt (its ID against the
//!    launcher's hostname, its exit code, its OOM flag), and records any
//!    evidence it cannot read or that does not hold as an error in the
//!    artifact:
//!
//!    ```text
//!    docker --context desktop-linux run --platform linux/arm64 --rm -v "$VOL":/data -v "$EV/host":/host:ro "$IMAGE" \
//!      /src/target/release/deve-proto-bench spike2-report --receipt /data/evidence/<run-id>.receipt.json \
//!      --container-state /host/container-state.json --cid /host/cid --host-evidence /host
//!    ```
//!
//!    If the receipt is missing (the launcher's output names the path it
//!    announced), add `--out /data/evidence/$RUN.json`: the report then
//!    writes an infrastructure-failure artifact from the reserved receipt
//!    and the container's state. If the volume is full, write the artifact
//!    to a host directory instead, with `-v "$EV/report":/report` and
//!    `--out /report/$RUN.json`.
//!
//! 6. **Copy the evidence out** (the artifact, the receipt, the raw file):
//!
//!    ```text
//!    docker --context desktop-linux run --platform linux/arm64 --rm -v "$VOL":/data -v "$EV/volume":/out "$IMAGE" cp -a /data/evidence/. /out/
//!    ```
//!
//! A non-gating Linux run elsewhere (hostdare-e) uses `--role diagnostic`,
//! for example in a systemd scope (`systemd-run --user --scope
//! --unit=<unique> -p MemoryMax=768000000 -p MemorySwapMax=0 …`), with the
//! same run and report steps. Eligibility reads only the cgroup's files; a
//! fresh cgroup makes the `oom_kill` delta between launch and the end
//! attributable ([`oom_attribution`]).
//!
//! # Eligibility (B6 review, blockers 2–4)
//!
//! A gate shows `pass` or `fail` only on an *official* run; on any other it
//! shows its measured value as `not_evaluated`, with the reasons. A run is
//! official only if all of these hold:
//!
//! - the receipt's role is `official`, and the official preflight found
//!   nothing (a diagnostic run records what it would have refused);
//! - Linux; the cgroup has `memory.max` 768000000 and `memory.swap.max` 0,
//!   both at launch and at the end; the worker's cgroup path at its start
//!   and at its seal, as it reports and as the launcher reads it from
//!   outside, is the launcher's; no OOM kill of another process and no kill
//!   of unknown cause ([`oom_attribution`]);
//! - the database file's own mount ([`mount_fs`]: the file canonicalized,
//!   its device matched in `/proc/self/mountinfo`) is one of
//!   [`DB_FILESYSTEMS`] (ext4, xfs, btrfs, f2fs; a Docker named volume is
//!   ext4);
//! - a release build with a valid build receipt ([`receipt::BuildReceipt`]:
//!   made in a clean checkout at the commit compiled in as
//!   `DEVE_BUILD_COMMIT`, for a binary whose SHA-256 is the running one's).
//!   The run itself needs no checkout and no git. The hostname,
//!   `/etc/machine-id` (a container may lack one), whether the run is in a
//!   container, the binary's SHA-256, `cpuset.cpus.effective` and the online
//!   CPUs are recorded; systemd is not required;
//! - the plan's parameters, with the fixed chunk size of 1024 frames, and
//!   the plan's 4 people and 8 agents (constants, never manifest values);
//! - the verified inputs ([`input_checks`], run by the launcher before the
//!   worker starts, so they stay out of the measured peak): every trace's
//!   SHA-256, as setup hashed the very bytes it parsed, equals the pin
//!   compiled into this binary (`traces.sha256`); the seven trace oracles,
//!   each once, bound to its document or section; the frame file's SHA-256,
//!   recomputed, equals setup's, and the worker opens the same file
//!   (`(device, inode)`, checked at each open); the setup manifest matches
//!   the plan: 10,000 distinct cold documents, all within 2–50 KiB; the hot
//!   documents S1, C2 and six short ones with their initial sizes and op
//!   counts; the five import sections with their frame counts;
//! - no import was blocked: imports keep their absolute arrival times, and
//!   one whose previous import completed after its scheduled arrival makes
//!   the run ineligible ([`import_schedule_check`]: every scheduled import
//!   against its successor's scheduled arrival; a missing completion
//!   record makes eligibility unknown; no grace). A streamer that
//!   wakes late on its own is recorded, not gating; an import that drains
//!   past the end of the window is reported separately.
//! - the load is complete: the keystrokes the launcher plans independently
//!   ([`planned_keystrokes`]) are the ones the generators registered and
//!   the ones that completed, per person and by identity, and no generator
//!   stopped early. A known incomplete load is an eligibility reason (B6
//!   fifth check 1), so a breach with it stays a diagnostic, and also a
//!   correctness failure.
//! - the raw results were read: without them, whether an import was
//!   blocked and whether the load was complete are unknown, so the run is
//!   ineligible and neither gate gives `pass` or `fail`; a breach and the
//!   OOM evidence are kept as diagnostics (B6 third check 3);
//! - the container's state (`docker inspect` after `docker wait`,
//!   `--container-state`) is the run's exited container: its status is
//!   `exited`, its full ID is the cidfile's (`--cid`) and starts with the
//!   hostname the launcher recorded, and its exit code and OOM flag agree
//!   with the receipt; an official run needs it and the cidfile. Evidence
//!   given to the report but unreadable or invalid is an error recorded in
//!   the artifact, and makes the run ineligible;
//! - for an official run, the host evidence shows `lowpowermode 0` for
//!   both power profiles ("Battery Power", "AC Power") in both `pmset -g
//!   custom` readings, before the setup is consumed and after the run
//!   (`pmset-custom-before.txt`, `pmset-custom-after.txt`; D40), no other
//!   reading on or unknown, and no change; the window sampler's
//!   `pmset-window.txt` shows the effective mode `0` in every sample,
//!   from at or before the host's `run-start.txt` to at or after its
//!   `run-end.txt` (both required), with no gap over 15 s (a missing file
//!   or bound, a `1`, a gap, a late start, an early stop or an unparseable
//!   line is a reason; the samples are kept in the artifact); the
//!   operator's `operator-confirmation.txt` confirms AC power throughout
//!   and no power-mode automation;
//!   and the host preflight's
//!   Docker checks hold (the `desktop-linux` context on a local socket, a
//!   Docker Desktop server);
//! - the receipt's timing is this binary's ([`TIMING`], D41); the report
//!   refuses any other.
//!
//! # Verdicts
//!
//! - **Keystroke:** `not_evaluated` unless the run is official, complete,
//!   every correctness check passed, and every keystroke scheduled in the
//!   window completed (by identity, [`super::writer`]); then `pass` iff
//!   p95 ≤ 16 ms. A keystroke ends when its commit has returned and its
//!   changes, reported by the kernel, have been applied to its document's
//!   viewer text (D41; [`super::viewer`]); each hot document's viewer text
//!   must equal its `visible()` at load and after the window (a
//!   correctness check).
//! - **Memory:** a missing reading is never a pass. A measured breach in
//!   any reading (the sealed `VmHWM` or the launcher's read of it after the
//!   seal over 600,000,000 bytes, `oom_kill` above 0, swap used) is `fail`
//!   on an official run; on any other run it is reported in
//!   `diagnostic_breaches`, and the verdict stays `not_evaluated` with its
//!   reasons. Otherwise `pass` needs an official, complete, correct run,
//!   both the sealed `VmHWM` and the launcher's read after the seal, both
//!   within the threshold (B6 second delta review 6), an `oom_kill` delta of
//!   0 read from `memory.events` at launch and at the end, and evidence that
//!   the whole run used no swap (`memory.swap.peak` 0, or else
//!   `memory.swap.max` 0 at launch and at the end). Only a worker killed by
//!   SIGKILL while `oom_kill` rose is a worker OOM kill, and its victim is
//!   recorded as presumed, never confirmed ([`oom_attribution`]).
//!
//! # Peaks
//!
//! The whole-run allocator peak is `alloc_count::run_peak_bytes`, which the
//! allocator updates on every allocation and no window resets. Each
//! import's own merge peak, the allocator's window peak since that import's
//! start (`Shared::reset_window_peak`), is reported under `imports`.

use super::corpus::{IMPORT_TRACES, SetupMeta, SetupParams, read_meta};
use super::load::StreamRec;
use super::load::{GenReport, PersonEv, PersonSchedule, person_plan};
use super::receipt::{self, Role, RunReceipt};
use super::sample::{self, Final};
use super::store::{self, META};
use super::worker::{ColdRec, Growth, RawRun, Seal};
use super::writer::{self, BatchRec, ImportRec, KeyRec};
use crate::args::Args;
use crate::host::{BuildInfo, build_info, host_info, now_utc};
use crate::run::sha_for;
use crate::stats::{Percentiles, percentiles};
use anyhow::{Context, Result, bail};
use redb::{ReadableDatabase, ReadableTable};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The artifact's schema.
pub const SCHEMA: &str = "deve-proto-bench/b6-spike2/v2";

/// The keystroke interval this binary measures (B6 fourth check 5): it
/// ends at the viewer-text update (D41), not at a full `visible()` (D39).
/// Receipts and artifacts carry it, and the report refuses a receipt with
/// any other.
pub const TIMING: &str = "d41-viewer-rope";

/// The plan's statement of what a PASS certifies, verbatim
/// (`docs/work/1b-b6.md`, "Scope").
pub const CERTIFIES: &str = "Under the load below, Op v1 frames that are:\n\n- signed and validated by the path in (a);\n- stored in redb with `Durability::Immediate`;\n- served from hot replicas in memory, with cold documents replayed from redb;\n\nfit the two gates. A PASS certifies neither `deve_ledger::Ledger` at scale nor the Phase 2 host.";

/// The keystroke gate, as fixed by the plan, with its end as D41 replaced
/// it (`docs/work/1b-b6.md`, "Gates" and "B6.7"; every other part is
/// unchanged).
pub const KEYSTROKE_GATE: &str = "Keystroke materialization, p95 ≤ 16 ms. The set: every person keystroke, a one-character Insert or Delete, in the measurement window. Agent blocks, control ops and imports are reported as separate groups. Start: the keystroke's scheduled time in the open-loop schedule. A late generator therefore counts against the host. End (D41, which replaces D39's \"its document's `visible()` has been produced\"). Both must hold: the transaction holding the op has committed with `Durability::Immediate`; the op's visible changes, reported by the kernel, have been applied to that document's viewer text. Inside the interval: encode and sign, queueing, stages 1–12, the kernel apply, the fsync and the materialization.";

/// The memory gate, as fixed by the plan.
pub const MEMORY_GATE: &str = "Whole-process peak ≤ 600 MB. The cgroup: a systemd scope with `MemoryMax=768000000` (768 MB, decimal) and `MemorySwapMax=0`. Pass: the measured process's `VmHWM` is at most 600,000,000 bytes; `memory.events` shows `oom_kill 0`; no swap is used.";

/// The keystroke gate's threshold.
pub const KEYSTROKE_P95_NS: u64 = 16_000_000;
/// The memory gate's threshold.
pub const PEAK_BYTES: u64 = 600_000_000;
/// The cgroup the plan fixes.
pub const CGROUP_MAX: u64 = 768_000_000;
/// The import chunk size of an official run.
pub const CHUNK_FRAMES: usize = 1024;
/// The largest chunk any run accepts, so a chunk never holds a section.
pub const MAX_CHUNK_FRAMES: usize = 65_536;
/// The trace pins, compiled in: an official run's traces must match them
/// whatever `--sha-file` setup was given.
pub const TRACE_PINS: &str = include_str!("../../traces.sha256");
/// The run's parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunParams {
    /// Warm-up, seconds.
    pub warmup_secs: f64,
    /// Measurement window, minutes.
    pub minutes: f64,
    /// Interval between cold opens, ms.
    pub cold_open_ms: u64,
    /// The reader's LRU capacity.
    pub lru: usize,
    /// Frames per import chunk.
    pub chunk_frames: usize,
    /// Each import's start, seconds into the window.
    pub import_at_s: Vec<f64>,
    /// People in the run.
    pub people: usize,
    /// Agents in the run.
    pub agents: usize,
    /// The share of bursts undone (the plan: 0.02).
    pub undo_p: f64,
    /// The share of undos redone (the plan: 0.25).
    pub redo_p: f64,
    /// Keystrokes per burst, smallest and largest (the plan: 20 and 200).
    pub burst_keys: (u64, u64),
    /// The period of the long-branch pattern, s (the plan: 60).
    pub long_branch_every_s: f64,
    /// Estimated bytes for production's judging cache. Zero disables it.
    #[serde(default)]
    pub replica_budget: u64,
}

/// The default import times: at `k / (n + 1)` of the window for import
/// `k = 1..n`, which is minutes 5, 10, 15, 20 and 25 of 30 for the plan's
/// five imports (interpretation, reported: the plan's minutes are read as
/// minutes of the measurement window, and scale with a shorter one).
pub fn default_import_at(window_s: f64, n: usize) -> Vec<f64> {
    (1..=n)
        .map(|k| window_s * k as f64 / (n + 1) as f64)
        .collect()
}

/// Gate verdicts.
#[derive(Clone, Debug, Serialize)]
pub struct Gate {
    /// The fixed definition.
    pub definition: &'static str,
    /// The threshold.
    pub threshold: u64,
    /// The measured value (ns or bytes), if any, on any run.
    pub measured: Option<u64>,
    /// `pass`, `fail`, `observed` or `not_evaluated`.
    pub verdict: &'static str,
    /// Why the verdict is `not_evaluated` or `fail`.
    pub reasons: Vec<String>,
    /// Breaches measured on a run that is not official: diagnostics, not
    /// verdicts (module docs, "Verdicts").
    pub diagnostic_breaches: Vec<String>,
}

/// Whether the run is official, and why not (module docs, "Eligibility").
#[derive(Clone, Debug, Serialize)]
pub struct Eligibility {
    /// Every condition holds.
    pub eligible: bool,
    /// The conditions that do not.
    pub reasons: Vec<String>,
}

/// What the two verdicts depend on.
#[derive(Clone, Debug, Default)]
pub struct GateInputs {
    /// Why the run is not official (empty if it is).
    pub ineligible: Vec<String>,
    /// The run completed.
    pub complete: bool,
    /// Its failure, if any.
    pub failure: Option<String>,
    /// Every correctness check passed.
    pub correctness_passed: bool,
    /// The p95 of the window's keystrokes.
    pub keystroke_p95_ns: Option<u64>,
    /// What makes the load incomplete (empty if nothing): keystrokes
    /// missing, extra, doubled or misattributed against the independent
    /// plan, a generator that stopped early. Both gates (B6 delta review 7).
    pub load_incomplete: Vec<String>,
    /// The worker's sealed `VmHWM`, bytes.
    pub vm_hwm_bytes: Option<u64>,
    /// The worker's `VmHWM` as the launcher read it from
    /// `/proc/<pid>/status` after the seal (B6 second delta review 6): a
    /// pass needs it.
    pub parent_vm_hwm_bytes: Option<u64>,
    /// `memory.events` `oom_kill`, read by the launcher after the worker.
    pub oom_kill: Option<u64>,
    /// The most swap the whole run used, if there is evidence for the whole
    /// run; `None` when there is none.
    pub swap_used: Option<u64>,
}

/// The two gates' verdicts (module docs, "Verdicts").
pub fn gate_verdicts(g: &GateInputs) -> (Gate, Gate) {
    let mut common = g.ineligible.clone();
    if !g.complete {
        common.push(format!("the run did not complete: {:?}", g.failure));
    }
    if !g.correctness_passed {
        common.push("a correctness check failed".to_string());
    }
    common.extend(g.load_incomplete.iter().cloned());
    let mut kr = common.clone();
    if g.keystroke_p95_ns.is_none() {
        kr.push("no keystroke in the window".to_string());
    }
    let kv = if !kr.is_empty() {
        "not_evaluated"
    } else if g.keystroke_p95_ns.is_some_and(|p| p <= KEYSTROKE_P95_NS) {
        "pass"
    } else {
        kr.push(format!(
            "p95 {:?} ns > {KEYSTROKE_P95_NS}",
            g.keystroke_p95_ns
        ));
        "fail"
    };
    let keystroke = Gate {
        definition: KEYSTROKE_GATE,
        threshold: KEYSTROKE_P95_NS,
        measured: g.keystroke_p95_ns,
        verdict: kv,
        reasons: kr,
        diagnostic_breaches: Vec::new(),
    };

    // Unknown stays unknown: each missing reading is a reason.
    let mut mr = common;
    if g.vm_hwm_bytes.is_none() {
        mr.push("no sealed VmHWM from the worker".to_string());
    }
    if g.parent_vm_hwm_bytes.is_none() {
        mr.push("no VmHWM read by the launcher after the worker's seal".to_string());
    }
    if g.oom_kill.is_none() {
        mr.push("memory.events oom_kill was not read".to_string());
    }
    if g.swap_used.is_none() {
        mr.push("no evidence that the whole run used no swap".to_string());
    }
    // A breach in any reading counts, whatever else is missing.
    let mut breach = Vec::new();
    for (who, h) in [
        ("sealed", g.vm_hwm_bytes),
        ("launcher-read", g.parent_vm_hwm_bytes),
    ] {
        if let Some(h) = h
            && h > PEAK_BYTES
        {
            breach.push(format!("{who} VmHWM {h} > {PEAK_BYTES}"));
        }
    }
    if let Some(k) = g.oom_kill
        && k > 0
    {
        breach.push(format!("oom_kill {k}"));
    }
    if let Some(s) = g.swap_used
        && s > 0
    {
        breach.push(format!("swap used: {s} bytes"));
    }
    // A known incomplete load is never official either (B6 fifth check 1;
    // the report also lists it among the eligibility reasons).
    let official = g.ineligible.is_empty() && g.load_incomplete.is_empty();
    let (mv, reasons, diagnostic) = if !breach.is_empty() && official {
        ("fail", breach, Vec::new())
    } else if !mr.is_empty() || !breach.is_empty() {
        ("not_evaluated", mr, breach)
    } else {
        ("pass", Vec::new(), Vec::new())
    };
    let memory = Gate {
        definition: MEMORY_GATE,
        threshold: PEAK_BYTES,
        measured: [g.vm_hwm_bytes, g.parent_vm_hwm_bytes]
            .into_iter()
            .flatten()
            .max(),
        verdict: mv,
        reasons,
        diagnostic_breaches: diagnostic,
    };
    (keystroke, memory)
}

/// One import, joined from the streamer, the bulk verifier and the writer.
#[derive(Clone, Debug, Serialize)]
pub struct ImportOut {
    /// The trace.
    pub name: String,
    /// Its scheduled arrival, s from the run's start.
    pub scheduled_s: Option<f64>,
    /// When its first frame was enqueued, s from the run's start.
    pub first_enqueued_s: Option<f64>,
    /// When the writer completed it, s from the run's start (stamped by the
    /// writer).
    pub completed_s: Option<f64>,
    /// When the streamer received the completion, s (a diagnostic).
    pub received_s: Option<f64>,
    /// The previous import completed after this one's scheduled arrival:
    /// the arrival was blocked, and the run is ineligible.
    pub blocked: bool,
    /// How late the streamer started it when not blocked, s (its own
    /// wake-up; recorded, not gating).
    pub wake_late_s: Option<f64>,
    /// How long it ran past the end of the window, s, to the writer's
    /// completion stamp (draining; not lateness).
    pub drained_past_window_s: Option<f64>,
    /// The writer admitted every frame of its section.
    pub admitted_matches_frames: bool,
    /// The streamer's view.
    pub stream: Option<StreamRec>,
    /// Verification time in the bulk verifier, ns.
    pub verify_ns: Option<u64>,
    /// Copies refused by the bulk verifier.
    pub refused: u64,
    /// The writer's view.
    pub writer: Option<ImportRec>,
    /// Peak heap added over the live heap before it: `peak − live_before`.
    pub merge_peak_added_bytes: Option<i64>,
    /// Keystrokes scheduled during it, from its start to the writer's
    /// completion stamp (window only).
    pub keystrokes: Option<Percentiles>,
    /// The setup's endContent rule and result for this trace.
    pub end_content_rule: String,
    /// Whether endContent matched at setup.
    pub end_content_matched: bool,
}

/// The correctness results.
#[derive(Clone, Debug, Serialize)]
pub struct Correctness {
    /// Every check passed.
    pub passed: bool,
    /// The validator's counters (rejections by code, parked, walks).
    pub validator: serde_json::Value,
    /// Ops not admitted on first judgement, duplicates.
    pub anomalies: Vec<writer::Anomaly>,
    /// Copies refused by a verifier.
    pub refused: Vec<String>,
    /// Ops still parked at the end.
    pub parked_at_end: usize,
    /// Each hot document replayed cold from redb equals the host's replica.
    pub round_trip: Option<Vec<(String, bool)>>,
    /// At hot load, each hot document's viewer text (rope) equals its
    /// `visible()` (B6.7, D41).
    pub viewer_at_load: Vec<(String, bool)>,
    /// At the end of the run, after the window, the same.
    pub viewer_at_end: Vec<(String, bool)>,
    /// Each import's text equals the setup oracle's in-memory replay.
    pub import_oracle: Vec<(String, bool)>,
    /// endContent results that are required or expected and failed.
    pub end_content_failures: Vec<String>,
    /// Exact past walks in the run (the load's ops never need one).
    pub past_walks: Option<u64>,
}

/// The run artifact.
#[derive(Clone, Debug, Serialize)]
pub struct Artifact {
    /// [`SCHEMA`].
    pub schema: &'static str,
    /// [`TIMING`].
    pub timing: &'static str,
    /// The keystroke interval's definition ([`KEYSTROKE_GATE`]).
    pub timing_definition: &'static str,
    /// UTC date and Unix seconds.
    pub generated_utc_date: String,
    /// Unix seconds.
    pub generated_unix: u64,
    /// The machine the launcher ran on ([`host_block`], read before the
    /// worker started and carried in the receipt).
    pub host: serde_json::Value,
    /// The launcher's build.
    pub build: BuildInfo,
    /// The run's role, from the receipt (`diagnostic` is never official).
    pub role: Role,
    /// The run as the launcher's receipt records it: its ID, paths, inputs,
    /// the build receipt check and the official preflight.
    pub run: serde_json::Value,
    /// The measured container's state from outside (`--container-state`).
    pub container_state: Option<receipt::ContainerState>,
    /// What the operator recorded on the host (`--host-evidence`).
    pub host_evidence: Option<receipt::HostEvidence>,
    /// Evidence given to the report that could not be read or is invalid
    /// (each also an eligibility reason).
    pub evidence_errors: Vec<String>,
    /// The container's full ID from the cidfile (`--cid`).
    pub container_cid: Option<String>,
    /// The report process.
    pub report: serde_json::Value,
    /// Whether the run is official (module docs, "Eligibility").
    pub eligibility: Eligibility,
    /// How the worker ended, and its seal.
    pub worker: serde_json::Value,
    /// Whether the run completed.
    pub complete: bool,
    /// Why not.
    pub failure: Option<String>,
    /// The run parameters.
    pub params: RunParams,
    /// The setup parameters.
    pub setup: SetupParams,
    /// Whether every parameter is the plan's (one of the eligibility
    /// conditions).
    pub plan_defaults: bool,
    /// What a PASS certifies.
    pub certifies: &'static str,
    /// The gates.
    pub gates: BTreeMap<&'static str, Gate>,
    /// Every group's percentiles (ns); `null` for an empty group.
    pub groups: BTreeMap<String, Option<Percentiles>>,
    /// Breakdowns (ns).
    pub breakdowns: BTreeMap<String, Option<Percentiles>>,
    /// Sums of the interactive transactions in the window: apply, commit,
    /// materialize, and the commit's share.
    pub fsync_share: serde_json::Value,
    /// Keystrokes scheduled in the window, completed, and not completed.
    pub keystroke_counts: serde_json::Value,
    /// Memory: samples, the end state, the allocator's peak.
    pub memory: serde_json::Value,
    /// Cold loads, each with its size and op count.
    pub cold_loads: Vec<ColdRec>,
    /// Growth per hot document.
    pub hot_growth: Vec<Growth>,
    /// Imports.
    pub imports: Vec<ImportOut>,
    /// Correctness.
    pub correctness: Correctness,
    /// Generators.
    pub generators: Vec<GenReport>,
    /// Batches by kind: count, ops.
    pub batch_counts: serde_json::Value,
    /// Materializations per class, queue high-water marks, the cuts.
    pub host_internals: serde_json::Value,
    /// P2d-3a evidence and result, present for the production backend.
    #[serde(skip_serializing_if = "serde_json::Value::is_null")]
    pub production: serde_json::Value,
}

fn ns_list<T>(v: &[T], f: impl Fn(&T) -> u64) -> Vec<u64> {
    v.iter().map(f).collect()
}

/// The run's paths, from `--out-dir`, `--db`, `--frames` and `--out`.
#[derive(Clone, Debug)]
pub struct Paths {
    /// The setup database.
    pub db: PathBuf,
    /// The import frame file.
    pub frames: PathBuf,
    /// The artifact.
    pub out: PathBuf,
}

impl Paths {
    /// The paths of `args`.
    pub fn of(args: &Args) -> Self {
        let out_dir = PathBuf::from(args.get("out-dir").unwrap_or("target/spike2"));
        let name = if args.get("backend") == Some("ledger") {
            "ledger.redb"
        } else {
            "spike2.redb"
        };
        Self {
            db: args
                .get("db")
                .map_or_else(|| out_dir.join(name), PathBuf::from),
            frames: args
                .get("frames")
                .map_or_else(|| out_dir.join("imports.frames"), PathBuf::from),
            out: args
                .get("out")
                .map_or_else(|| out_dir.join("spike2-run.json"), PathBuf::from),
        }
    }
}

impl RunParams {
    /// The parameters of `args` for a setup with `n_imports` imports:
    /// `--warmup-secs`, `--minutes`, `--import-at`, `--cold-open-ms`,
    /// `--lru`, `--chunk-frames`, `--undo-p`, `--redo-p`, `--burst-min`,
    /// `--burst-max`, `--long-branch-every-s`. Each defaults to the plan's
    /// value.
    pub fn from_args(args: &Args, n_imports: usize) -> Result<Self> {
        let warmup_secs: f64 = args.num("warmup-secs", 120.0)?;
        let minutes: f64 = args.num("minutes", 30.0)?;
        anyhow::ensure!(
            warmup_secs.is_finite() && warmup_secs >= 0.0 && minutes.is_finite() && minutes > 0.0,
            "warm-up and measurement window must be finite, with a positive window"
        );
        let import_at_s = match args.get("import-at") {
            Some(s) => s
                .split(',')
                .filter(|x| !x.is_empty())
                .map(|x| x.parse::<f64>().context("bad --import-at"))
                .collect::<Result<Vec<_>>>()?,
            None => default_import_at(minutes * 60.0, n_imports),
        };
        if import_at_s.len() != n_imports {
            bail!(
                "--import-at lists {} times for {n_imports} imports",
                import_at_s.len()
            );
        }
        let chunk_frames: usize = args.num("chunk-frames", CHUNK_FRAMES)?;
        if chunk_frames == 0 || chunk_frames > MAX_CHUNK_FRAMES {
            bail!("--chunk-frames must be in 1..={MAX_CHUNK_FRAMES}");
        }
        Ok(Self {
            warmup_secs,
            minutes,
            cold_open_ms: args.num("cold-open-ms", 1000)?,
            lru: args.num("lru", 16)?,
            chunk_frames,
            import_at_s,
            people: 0,
            agents: 0,
            undo_p: args.num("undo-p", 0.02)?,
            redo_p: args.num("redo-p", 0.25)?,
            burst_keys: (args.num("burst-min", 20)?, args.num("burst-max", 200)?),
            long_branch_every_s: args.num("long-branch-every-s", 60.0)?,
            replica_budget: args.num(
                "replica-budget",
                if super::production_requested(args)? {
                    super::LEDGER_RUN_REPLICA_BUDGET
                } else {
                    0
                },
            )?,
        })
    }

    /// The plan's run parameters for a setup with `n_imports` imports.
    pub fn plan(n_imports: usize) -> Self {
        let d = SetupParams::default();
        Self {
            warmup_secs: 120.0,
            minutes: 30.0,
            cold_open_ms: 1000,
            lru: 16,
            chunk_frames: CHUNK_FRAMES,
            import_at_s: default_import_at(30.0 * 60.0, n_imports),
            people: d.people,
            agents: d.agents,
            undo_p: 0.02,
            redo_p: 0.25,
            burst_keys: (20, 200),
            long_branch_every_s: 60.0,
            replica_budget: 0,
        }
    }
}

fn plan_parameters(params: &RunParams, imports: usize, production: bool) -> bool {
    let mut plan = RunParams::plan(imports);
    if production {
        plan.replica_budget = super::LEDGER_RUN_REPLICA_BUDGET;
    }
    *params == plan
}

/// The plan's hot documents: label, ops and characters for a trace (from
/// the pinned trace: its events and its `endContent` length).
const HOT_TRACE_SHAPE: [(&str, u64, u64); 2] = [
    ("trace:S1", 166_296, 314_556),
    ("trace:C2", 160_700, 528_700),
];
/// The plan's import sections: the creating move plus the trace's events.
const IMPORT_FRAMES: [(&str, u64); 5] = [
    ("S2", 67_621),
    ("S3", 84_636),
    ("C1", 146_076),
    ("A1", 53_623),
    ("automerge-paper", 259_779),
];

/// The inputs of an official run, checked against D39's (module docs,
/// "Eligibility"); returns what differs. Reads only the setup record and
/// the cold-document list.
pub fn input_checks(
    meta: &SetupMeta,
    cold_ids: &[[u8; 32]],
    frames_sha256: Option<&str>,
) -> Vec<String> {
    let mut bad = Vec::new();
    let cold_ids_len = cold_ids.len();
    // Each of the seven traces once, bound to its document or section.
    let hot_traces: Vec<&str> = meta.hot_oracles.iter().map(|o| o.trace.as_str()).collect();
    if hot_traces != ["S1", "C2"] {
        bad.push(format!(
            "hot trace oracles {hot_traces:?}, the plan's are [\"S1\", \"C2\"]"
        ));
    }
    for i in &meta.imports {
        if i.oracle.trace != i.name {
            bad.push(format!(
                "import section {} carries the oracle of {}",
                i.name, i.oracle.trace
            ));
        }
    }
    let mut all: Vec<&str> = hot_traces.clone();
    all.extend(meta.imports.iter().map(|i| i.oracle.trace.as_str()));
    let distinct: std::collections::BTreeSet<&str> = all.iter().copied().collect();
    if all.len() != 7 || distinct.len() != 7 {
        bad.push(format!(
            "{} trace oracles ({} distinct), the plan's are 7",
            all.len(),
            distinct.len()
        ));
    }
    // The frame file the launcher hashed is the one setup wrote.
    match frames_sha256 {
        Some(h) if h == meta.frames_sha256 => {}
        Some(h) => bad.push(format!(
            "the frame file's SHA-256 is {h}, setup recorded {}",
            meta.frames_sha256
        )),
        None => bad.push("the frame file was not hashed".to_string()),
    }
    let unique: std::collections::BTreeSet<&[u8; 32]> = cold_ids.iter().collect();
    if unique.len() != cold_ids_len {
        bad.push(format!(
            "{} cold IDs, {} distinct",
            cold_ids_len,
            unique.len()
        ));
    }
    // Traces: the bytes setup read, against the compiled pins.
    for o in meta
        .hot_oracles
        .iter()
        .chain(meta.imports.iter().map(|i| &i.oracle))
    {
        match sha_for(TRACE_PINS, &format!("{}.json", o.trace)) {
            Some(pin) if pin.eq_ignore_ascii_case(&o.sha256) => {}
            Some(pin) => bad.push(format!(
                "trace {}: setup read SHA-256 {}, the pin is {pin}",
                o.trace, o.sha256
            )),
            None => bad.push(format!("trace {}: no compiled pin", o.trace)),
        }
    }
    // Hot documents.
    let d = SetupParams::default();
    let labels: Vec<&str> = meta.hot.iter().map(|h| h.label.as_str()).collect();
    let mut want: Vec<String> = HOT_TRACE_SHAPE.iter().map(|x| x.0.to_string()).collect();
    want.extend((0..d.hot_short).map(|k| format!("short-{k}")));
    if labels != want.iter().map(String::as_str).collect::<Vec<_>>() {
        bad.push(format!("hot documents {labels:?}, the plan's are {want:?}"));
    }
    for h in &meta.hot {
        if let Some(&(_, ops, chars)) = HOT_TRACE_SHAPE.iter().find(|x| x.0 == h.label) {
            if h.ops != ops || h.chars != chars {
                bad.push(format!(
                    "{}: {} ops and {} characters, the plan's trace has {ops} and {chars}",
                    h.label, h.ops, h.chars
                ));
            }
        } else {
            let (lo, hi) = (d.hot_min_bytes as u64, d.hot_max_bytes as u64);
            let max_ops = (d.max_blocks + d.max_person_edits) as u64;
            if h.bytes < lo || h.bytes > hi || h.ops == 0 || h.ops > max_ops {
                bad.push(format!(
                    "{}: {} bytes and {} ops, the plan's short documents hold {lo}–{hi} bytes in 1–{max_ops} ops",
                    h.label, h.bytes, h.ops
                ));
            }
        }
    }
    // Import sections.
    let names: Vec<&str> = meta.imports.iter().map(|i| i.name.as_str()).collect();
    if names != IMPORT_TRACES {
        bad.push(format!(
            "imports {names:?}, the plan's are {IMPORT_TRACES:?}"
        ));
    }
    for i in &meta.imports {
        match IMPORT_FRAMES.iter().find(|x| x.0 == i.name) {
            Some(&(_, frames)) if frames == i.frames => {}
            Some(&(_, frames)) => bad.push(format!(
                "import {}: {} frames, the plan's has {frames}",
                i.name, i.frames
            )),
            None => {}
        }
    }
    // Cold documents.
    if meta.cold_docs != d.cold_docs as u64 || cold_ids_len != d.cold_docs {
        bad.push(format!(
            "{} cold documents ({cold_ids_len} listed), the plan's are {}",
            meta.cold_docs, d.cold_docs
        ));
    }
    let s = &meta.cold_sizes;
    if s.count != d.cold_docs as u64
        || s.outside != 0
        || s.lo != d.cold_min_bytes as u64
        || s.hi != d.cold_max_bytes as u64
    {
        bad.push(format!(
            "cold sizes: {} documents, {} outside {}–{} bytes",
            s.count, s.outside, s.lo, s.hi
        ));
    }
    bad
}

/// The filesystems an official run's database may be on: local disk
/// filesystems with a real `fsync` (B6 delta review 3). tmpfs, ramfs and
/// overlay (volatile or not) are not among them.
pub const DB_FILESYSTEMS: [&str; 4] = ["ext4", "xfs", "btrfs", "f2fs"];

/// The mount holding a file, from `/proc/self/mountinfo`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbMount {
    /// The canonical path of the file (symlinks resolved).
    pub path: String,
    /// The file's device, `major:minor`.
    pub device: String,
    /// The mount point.
    pub mount_point: String,
    /// The filesystem type.
    pub fstype: String,
    /// The superblock options (`overlay`'s `volatile` would be here).
    pub super_options: String,
}

/// The mount holding the database file itself (Linux): the file is
/// canonicalized (symlinks resolved), its device (`st_dev`) is matched
/// against mountinfo's `major:minor`, and among those mounts the longest
/// mount point that is a prefix of the path is taken, the last listed on a
/// tie (stacked mounts list the top one last). `None` off Linux or if
/// anything cannot be read.
pub fn mount_fs(db: &Path) -> Option<DbMount> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let path = db.canonicalize().ok()?;
    let dev = super::frames::file_id(&std::fs::metadata(&path).ok()?)?.0;
    // Linux's `dev_t` encoding (glibc `gnu_dev_major` / `gnu_dev_minor`).
    let major = ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff);
    let minor = (dev & 0xff) | ((dev >> 12) & !0xff);
    let text = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
    mount_for(&text, &path, &format!("{major}:{minor}"))
}

/// [`mount_fs`] over the text of a `mountinfo` file, for the file at the
/// canonical `path` on device `device` (`major:minor`). Mount points escape
/// space, tab, newline and backslash as three octal digits.
pub fn mount_for(mountinfo: &str, path: &Path, device: &str) -> Option<DbMount> {
    let unescape = |s: &str| {
        let mut out = String::new();
        let mut it = s.chars().peekable();
        while let Some(c) = it.next() {
            if c == '\\' {
                let code: String = it.by_ref().take(3).collect();
                if let Ok(n) = u8::from_str_radix(&code, 8) {
                    out.push(char::from(n));
                    continue;
                }
                out.push(c);
                out.push_str(&code);
            } else {
                out.push(c);
            }
        }
        out
    };
    let mut best: Option<(usize, DbMount)> = None;
    for line in mountinfo.lines() {
        let Some((pre, post)) = line.split_once(" - ") else {
            continue;
        };
        let fields: Vec<&str> = pre.split(' ').collect();
        let post: Vec<&str> = post.split(' ').collect();
        let (Some(&dev), Some(&point), Some(&fstype)) =
            (fields.get(2), fields.get(4), post.first())
        else {
            continue;
        };
        if dev != device {
            continue;
        }
        let point = unescape(point);
        let p = Path::new(&point);
        if !path.starts_with(p) {
            continue;
        }
        let depth = p.components().count();
        if best.as_ref().is_none_or(|b| depth >= b.0) {
            best = Some((
                depth,
                DbMount {
                    path: path.display().to_string(),
                    device: device.to_string(),
                    mount_point: point.clone(),
                    fstype: fstype.to_string(),
                    super_options: post.get(2).copied().unwrap_or_default().to_string(),
                },
            ));
        }
    }
    best.map(|b| b.1)
}

/// How the worker ended.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct WorkerExit {
    /// Its exit code, if it exited.
    pub code: Option<i32>,
    /// The signal that ended it, if one did (Unix).
    pub signal: Option<i32>,
}

/// What the report knows of the run: the launcher's receipt, and what it
/// read of the worker's raw results.
#[derive(Clone, Debug)]
pub struct LaunchFacts {
    /// The launcher's receipt: everything read in the measured cgroup.
    pub receipt: RunReceipt,
    /// The receipt's path.
    pub receipt_path: String,
    /// The raw results' path read.
    pub raw_path: String,
    /// Whether the worker's raw results could be read.
    pub raw_written: bool,
    /// The worker's seal.
    pub seal: Option<Seal>,
    /// Why the raw results or the seal could not be read, if they could not.
    pub raw_errors: Vec<String>,
    /// Where the worker's record of itself differs from the launcher's.
    pub identity_failures: Vec<String>,
    /// The measured container's state from outside (`--container-state`).
    pub container_state: Option<receipt::ContainerState>,
    /// The host evidence (`--host-evidence`).
    pub host_evidence: Option<receipt::HostEvidence>,
    /// Evidence given to the report that could not be read or is invalid.
    pub evidence_errors: Vec<String>,
    /// The container's full ID from the cidfile (`--cid`).
    pub cid: Option<String>,
}

/// The cgroup at launch (B6 delta review 2).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LaunchCgroup {
    /// The launcher's cgroup path (`/proc/self/cgroup`).
    pub path: Option<String>,
    /// The cgroup's files at launch (its `vm_*` fields are the launcher's).
    pub at_launch: Final,
}

/// The worker's memory read from outside after its seal.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct ExitReading {
    /// `VmHWM`, bytes.
    pub vm_hwm_bytes: Option<u64>,
    /// `VmRSS`, bytes.
    pub vm_rss_bytes: Option<u64>,
}

/// The `oom_kill` counter of `memory.events` between launch and the end,
/// attributed (B6 delta review 2, second delta review 8).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OomReading {
    /// End minus launch; `None` if either was not read or the counter went
    /// backwards.
    pub delta: Option<u64>,
    /// The worker was OOM-killed: it died of SIGKILL and the counter rose.
    pub worker_oom_killed: bool,
    /// Who the victim was, and how that is known. The harness reads no
    /// kernel log, so it never confirms the victim: with a cgroup dedicated
    /// to the run (the launcher and the worker), the worker is *presumed*.
    pub victim: Option<String>,
    /// Why this makes the run ineligible, if it does.
    pub ineligible: Option<String>,
}

/// What [`OomReading::victim`] says of a worker OOM kill.
pub const OOM_VICTIM_PRESUMED: &str = "the worker, presumed: the cgroup is dedicated to the run (the launcher and the worker), and no kernel log is read to confirm it";

/// How an OOM kill in the cgroup is attributed, from the worker's exit and
/// the `oom_kill` delta between launch and the end:
///
/// | The worker | `oom_kill` delta | Reading |
/// |---|---|---|
/// | killed by SIGKILL | > 0 | the worker was OOM-killed (presumed): a breach |
/// | killed by another signal | > 0 | unknown: ineligible |
/// | killed by a signal | 0 | unknown cause: ineligible |
/// | exited normally | > 0 | another process was OOM-killed: ineligible |
/// | exited normally | 0 | no OOM kill |
/// | anything | unread, or the counter went backwards | unknown: ineligible |
pub fn oom_attribution(
    exit: &WorkerExit,
    at_launch: Option<u64>,
    at_end: Option<u64>,
) -> OomReading {
    const SIGKILL: i32 = 9;
    let delta = match (at_launch, at_end) {
        (Some(a), Some(b)) if b >= a => Ok(b - a),
        (Some(a), Some(b)) => Err(format!(
            "memory.events oom_kill went backwards ({a} at launch, {b} at the end): unknown"
        )),
        _ => Err(
            "memory.events oom_kill was not read at launch and at the end: the OOM victim is unknown"
                .to_string(),
        ),
    };
    let mut r = OomReading::default();
    match (exit.signal, delta) {
        (_, Err(why)) => r.ineligible = Some(why),
        (Some(SIGKILL), Ok(d)) if d > 0 => {
            r.delta = Some(d);
            r.worker_oom_killed = true;
            r.victim = Some(OOM_VICTIM_PRESUMED.to_string());
        }
        (Some(s), Ok(d)) if d > 0 => {
            r.delta = Some(d);
            r.ineligible = Some(format!(
                "the worker was killed by signal {s} (not SIGKILL) while oom_kill rose by {d}: unknown"
            ));
        }
        (Some(s), Ok(d)) => {
            r.delta = Some(d);
            r.ineligible = Some(format!(
                "the worker was killed by signal {s} with no OOM kill recorded: unknown cause"
            ));
        }
        (None, Ok(d)) if d > 0 => {
            r.delta = Some(d);
            r.victim = Some("another process in the cgroup".to_string());
            r.ineligible = Some(format!(
                "another process in the cgroup was OOM-killed (oom_kill +{d}) while the worker exited normally"
            ));
        }
        (None, Ok(d)) => r.delta = Some(d),
    }
    r
}

impl LaunchFacts {
    /// The worker exited 0 and wrote its raw results and its seal.
    pub fn worker_ok(&self) -> bool {
        self.receipt.worker_exit.code == Some(0) && self.raw_written && self.seal.is_some()
    }

    /// Why the worker did not end as it should, if it did not.
    pub fn worker_failure(&self) -> Option<String> {
        if self.worker_ok() {
            return None;
        }
        Some(match self.receipt.worker_exit.signal {
            Some(s) => format!("the worker was killed by signal {s} (an OOM kill is suspected)"),
            None => format!(
                "the worker exited with {:?}; raw results {}, seal {}",
                self.receipt.worker_exit.code,
                if self.raw_written {
                    "written"
                } else {
                    "missing"
                },
                if self.seal.is_some() {
                    "written"
                } else {
                    "missing"
                }
            ),
        })
    }

    /// The worker's record for the artifact.
    pub fn worker_record(&self) -> serde_json::Value {
        let r = &self.receipt;
        serde_json::json!({
            "run_id": r.run_id,
            "pid": r.worker_pid,
            "exit": r.worker_exit,
            "handshake": r.handshake,
            "cgroup_at_spawn": r.worker_cgroup_at_spawn,
            "cgroup_at_seal": r.worker_cgroup_at_seal,
            "raw_path": self.raw_path,
            "raw_written": self.raw_written,
            "raw_errors": self.raw_errors,
            "identity_failures": self.identity_failures,
            "seal": self.seal,
            "exit_reading": r.exit_reading,
            "launch_cgroup": r.launch_cgroup,
        })
    }
}

/// The keystrokes the people's schedules put in the window, as
/// `(client, seq)`, computed by the launcher from [`person_plan`] alone (B6
/// delta review 7): the seed, the window and the schedule parameters, never
/// the generators' own records. `seq` counts a person's ops (keystrokes,
/// undos, redos) from 1, as the generator numbers them.
pub fn planned_keystrokes(meta: &SetupMeta, params: &RunParams) -> BTreeSet<(u16, u32)> {
    let warm = std::time::Duration::from_secs_f64(params.warmup_secs);
    let end = warm + std::time::Duration::from_secs_f64(params.minutes * 60.0);
    let sched = PersonSchedule {
        n_hot: meta.hot.len(),
        end,
        burst_keys: params.burst_keys,
        undo_p: params.undo_p,
        redo_p: params.redo_p,
    };
    let mut out = BTreeSet::new();
    for i in 0..meta.people.len() {
        let mut seq = 0u32;
        for (t, ev) in person_plan(meta.params.seed, i, &sched) {
            match ev {
                PersonEv::Key { .. } => {
                    seq += 1;
                    if t >= warm && t < end {
                        out.insert((i as u16, seq));
                    }
                }
                PersonEv::Undo { .. } | PersonEv::Redo { .. } => seq += 1,
                PersonEv::Sync | PersonEv::Burst { .. } => {}
            }
        }
    }
    out
}

/// The planned keystrokes against what the generators registered and what
/// completed: what differs, per person and as sets.
pub fn plan_against(
    planned: &BTreeSet<(u16, u32)>,
    generators: &[GenReport],
    completed: &[&KeyRec],
) -> Vec<String> {
    let mut bad = Vec::new();
    let registered: BTreeSet<(u16, u32)> = generators
        .iter()
        .flat_map(|g| g.window_keys.iter().map(move |&(s, _)| (g.client, s)))
        .collect();
    let done: BTreeSet<(u16, u32)> = completed.iter().map(|k| (k.client, k.seq)).collect();
    for (name, set) in [("registered", &registered), ("completed", &done)] {
        let missing = planned.difference(set).count();
        let extra = set.difference(planned).count();
        if missing + extra > 0 {
            bad.push(format!(
                "{missing} planned keystrokes not {name}, {extra} {name} but not planned"
            ));
        }
    }
    let people: BTreeSet<u16> = planned.iter().map(|k| k.0).collect();
    for c in people {
        let p = planned.iter().filter(|k| k.0 == c).count();
        let d = completed.iter().filter(|k| k.client == c).count();
        if p != d {
            bad.push(format!("person {c}: {p} keystrokes planned, {d} completed"));
        }
    }
    bad
}

/// The keystroke identity check: the keystrokes scheduled in the window
/// (from the generators) against those completed in it (admitted and
/// materialized, from the writer), compared as sets of `(client, seq)` and
/// per hot document. Returns the counts and what is wrong: a missing, an
/// extra, a doubled or a misattributed keystroke, or one admitted without
/// its materialization.
pub fn keystroke_identity(
    generators: &[GenReport],
    completed: &[&KeyRec],
    unmaterialized: &[(u16, u32)],
    hot_labels: &[String],
) -> (serde_json::Value, Vec<String>) {
    let mut scheduled: BTreeMap<(u16, u32), u16> = BTreeMap::new();
    let mut dup_scheduled = 0u64;
    for g in generators {
        for &(seq, hot) in &g.window_keys {
            if scheduled.insert((g.client, seq), hot).is_some() {
                dup_scheduled += 1;
            }
        }
    }
    let mut done: BTreeMap<(u16, u32), (u64, u16)> = BTreeMap::new();
    for k in completed {
        let e = done.entry((k.client, k.seq)).or_insert((0, k.hot));
        e.0 += 1;
    }
    let missing: Vec<&(u16, u32)> = scheduled.keys().filter(|k| !done.contains_key(k)).collect();
    let extra = done.keys().filter(|k| !scheduled.contains_key(k)).count();
    let doubled = done.values().filter(|v| v.0 > 1).count();
    let misattributed = done
        .iter()
        .filter(|(k, v)| scheduled.get(k).is_some_and(|&h| h != v.1))
        .count();
    let mut per_doc = serde_json::Map::new();
    for (i, label) in hot_labels.iter().enumerate() {
        let s = scheduled.values().filter(|&&d| usize::from(d) == i).count();
        let c = done.values().filter(|v| usize::from(v.1) == i).count();
        per_doc.insert(
            label.clone(),
            serde_json::json!({"scheduled": s, "completed": c}),
        );
    }
    let mut wrong = Vec::new();
    if !missing.is_empty() {
        wrong.push(format!(
            "{} keystrokes scheduled in the window did not complete (first: {:?})",
            missing.len(),
            missing.iter().take(5).collect::<Vec<_>>()
        ));
    }
    if extra > 0 {
        wrong.push(format!(
            "{extra} completed keystrokes were not scheduled in the window"
        ));
    }
    if doubled > 0 || dup_scheduled > 0 {
        wrong.push(format!(
            "{doubled} keystrokes completed more than once, {dup_scheduled} scheduled more than once"
        ));
    }
    if misattributed > 0 {
        wrong.push(format!(
            "{misattributed} keystrokes completed on another document"
        ));
    }
    if !unmaterialized.is_empty() {
        wrong.push(format!(
            "{} keystrokes admitted without their document's materialization",
            unmaterialized.len()
        ));
    }
    let counts = serde_json::json!({
        "scheduled_in_window": scheduled.len(),
        "completed_in_window": completed.len(),
        "not_completed_in_window": missing.len(),
        "extra": extra,
        "doubled": doubled,
        "misattributed": misattributed,
        "admitted_unmaterialized": unmaterialized.len(),
        "by_document": per_doc,
    });
    (counts, wrong)
}

/// The host block: [`host_info`], with `low_power_mode` from `pmset -g` on
/// macOS (`null` if unknown or off macOS). Low Power Mode slows a Mac run;
/// its numbers stay indicative either way.
pub fn host_block() -> serde_json::Value {
    let mut v = serde_json::to_value(host_info()).unwrap_or_default();
    let lpm = if cfg!(target_os = "macos") {
        std::process::Command::new("pmset")
            .arg("-g")
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|t| {
                t.lines().find_map(|l| {
                    let mut it = l.split_whitespace();
                    (it.next() == Some("lowpowermode"))
                        .then(|| it.next().map(|x| x == "1"))
                        .flatten()
                })
            })
    } else {
        None
    };
    let read = |p: &str| {
        std::fs::read_to_string(p)
            .ok()
            .map(|s| s.trim().to_string())
    };
    let binary_sha256 = std::env::current_exe()
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| super::corpus::sha256_bytes(&b).ok());
    let cgroup = sample::cgroup_dir();
    if let Some(m) = v.as_object_mut() {
        m.insert("low_power_mode".into(), serde_json::json!(lpm));
        // Identity (B6 delta review 4; D40): recorded, not gating. A
        // container may lack a machine ID.
        m.insert(
            "machine_id".into(),
            serde_json::json!(read("/etc/machine-id")),
        );
        m.insert(
            "in_container".into(),
            serde_json::json!({
                "dockerenv": Path::new("/.dockerenv").exists(),
                "proc_1_cgroup": read("/proc/1/cgroup"),
            }),
        );
        m.insert("binary_sha256".into(), serde_json::json!(binary_sha256));
        m.insert(
            "cpuset_cpus_effective".into(),
            serde_json::json!(
                cgroup
                    .as_ref()
                    .and_then(|d| read(&d.join("cpuset.cpus.effective").display().to_string()))
            ),
        );
        m.insert(
            "cpus_online".into(),
            serde_json::json!(read("/sys/devices/system/cpu/online")),
        );
        m.insert(
            "available_parallelism".into(),
            serde_json::json!(std::thread::available_parallelism().map(|n| n.get()).ok()),
        );
    }
    v
}

/// Failed qualification checks for the declared role (module docs, "Eligibility").
fn qualification_failures(
    params: &RunParams,
    meta: &SetupMeta,
    launch: &LaunchFacts,
    stream: &[StreamRec],
    window: (u64, u64),
    load_incomplete: &[String],
) -> Vec<String> {
    let rc = &launch.receipt;
    let mut r = Vec::new();
    // The role comes from the receipt alone (B6 second delta review 4).
    let production = rc.request_plan.is_some();
    // What the official preflight found (an official run with any of these
    // never started; a diagnostic run records them).
    r.extend(rc.official_preflight.iter().cloned());
    if !rc.linux {
        r.push("not Linux".to_string());
    }
    // The cgroup, at launch and at the end (it must not change).
    for (when, fin) in [
        ("at launch", &rc.launch_cgroup.at_launch),
        ("at the end", &rc.cgroup_end),
    ] {
        match &fin.cgroup {
            None => r.push(format!("no cgroup v2 for the process {when}")),
            Some(_) => {
                if fin.memory_max != Some(CGROUP_MAX) {
                    r.push(format!(
                        "memory.max is {:?} {when}, not {CGROUP_MAX}",
                        fin.memory_max
                    ));
                }
                if fin.memory_swap_max != Some(0) {
                    r.push(format!(
                        "memory.swap.max is {:?} {when}, not 0",
                        fin.memory_swap_max
                    ));
                }
            }
        }
    }
    r.extend(
        oom_attribution(
            &rc.worker_exit,
            rc.launch_cgroup.at_launch.oom_kill,
            rc.cgroup_end.oom_kill,
        )
        .ineligible,
    );
    r.extend(launch.identity_failures.iter().cloned());
    match &rc.db_mount {
        None => r.push("the database file's mount is unknown".to_string()),
        Some(m) if !DB_FILESYSTEMS.contains(&m.fstype.as_str()) => r.push(format!(
            "the database is on {} ({}), not one of {DB_FILESYSTEMS:?}",
            m.fstype, m.mount_point
        )),
        Some(_) => {}
    }
    // The binary (B6 second delta review 5): a valid build receipt, made in
    // a clean checkout at the commit compiled in, for this very binary. The
    // run needs no checkout and no git.
    match &rc.build_check {
        None => r.push("no build receipt was checked (--build-receipt PATH)".to_string()),
        Some(b) => {
            r.extend(b.failures.iter().cloned());
            if rc.role == Role::Official && b.receipt.as_ref().is_some_and(|r| !r.clean) {
                r.push("a diagnostic source overlay cannot qualify for an official run".into());
            }
        }
    }
    // The load the worker actually ran: the plan's constants, never values
    // read back from the manifest.
    let d = SetupParams::default();
    if (params.people, params.agents) != (d.people, d.agents) {
        r.push(format!(
            "{} people and {} agents, the plan's are {} and {}",
            params.people, params.agents, d.people, d.agents
        ));
    }
    if rc.build.profile != "release" {
        r.push(format!("a {} build, not release", rc.build.profile));
    }
    if meta.params != SetupParams::default() {
        r.push("setup parameters differ from the plan's".to_string());
    }
    if !plan_parameters(params, meta.imports.len(), rc.request_plan.is_some()) {
        r.push("run parameters differ from the plan's (warm-up 120 s, 30 min, imports at minutes 5–25, cold open 1/s, LRU 16, chunk 1024, bursts of 20–200, undo 2 %, redo 25 %, long branch every 60 s)".to_string());
    }
    r.extend(rc.input_failures.iter().cloned());
    // Without the raw results, whether an import was blocked (and whether
    // the load was complete) is unknown, not "none" (B6 third check 3).
    if !launch.raw_written {
        r.push("the raw results are missing or unreadable: whether an import was blocked, and whether the load was complete, is unknown".to_string());
    }
    // Evidence given but unreadable or invalid (B6 fourth check 2).
    r.extend(
        launch
            .evidence_errors
            .iter()
            .map(|e| format!("evidence error: {e}")),
    );
    // The container from outside (B6 third check 2, fourth check 2, fifth
    // check 2): bound to the run, exited, its exit and OOM flag agreeing
    // with the receipt; an official verdict needs it and the cidfile.
    match &launch.container_state {
        Some(c) => r.extend(c.disagreements(rc)),
        None if rc.role == Role::Official || production => r.push(
            "no valid container state (--container-state): the container's exit is not evidenced from outside".to_string(),
        ),
        None => {}
    }
    if (rc.role == Role::Official || production) && launch.cid.is_none() {
        r.push(
            "no cidfile (--cid): the container state is not tied to the run's container"
                .to_string(),
        );
    }
    // The host's Low Power Mode (D40), from the host evidence: an official
    // verdict needs it off before and after the run (B6 third check 6,
    // fourth check 4).
    if rc.role == Role::Official || production {
        match &launch.host_evidence {
            Some(h) => {
                r.extend(h.power_failures());
                r.extend(h.preflight_failures());
                // The effective mode through the whole run, on the host's
                // clock (fix checks of `d828dbcd8` and `3a172bbaf`); the
                // receipt's times (the VM's clock) are recorded beside it
                // in the artifact, not compared.
                r.extend(h.window_reasons());
                // The operating condition, confirmed by the operator.
                if rc.role == Role::Official {
                    r.extend(h.confirmation_failures());
                }
            }
            None => r.push("the host's Low Power Mode is unknown: no --host-evidence".to_string()),
        }
    }
    if launch.raw_written {
        let check = import_schedule_check(&import_arrivals_ns(params, window.0), window.1, stream);
        for k in check.blocked {
            r.push(format!(
                "import {k} was blocked: the previous import completed after its scheduled arrival"
            ));
        }
        r.extend(check.unknown);
    }
    // A known incomplete load (a generator that stopped early, a keystroke
    // missing against the plan) is a reason too (B6 fifth check 1). Without
    // the raw results it is unknown, a reason above, not a list of misses.
    if launch.raw_written {
        r.extend(
            load_incomplete
                .iter()
                .map(|x| format!("the load is incomplete: {x}")),
        );
    }
    let mut seen = BTreeSet::new();
    r.retain(|x| seen.insert(x.clone()));
    r
}

/// Each import's scheduled arrival, ns from the run's start: the window's
/// start plus its offset, as the streamer schedules it.
pub fn import_arrivals_ns(params: &RunParams, warm_end_ns: u64) -> Vec<u64> {
    params
        .import_at_s
        .iter()
        .map(|&s| warm_end_ns + std::time::Duration::from_secs_f64(s.max(0.0)).as_nanos() as u64)
        .collect()
}

/// The import schedule against the streamer's records (B6 delta review 8,
/// fourth check 1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportCheck {
    /// Imports whose scheduled arrival was blocked.
    pub blocked: Vec<usize>,
    /// Why the schedule's eligibility is unknown, if it is.
    pub unknown: Vec<String>,
}

/// Checks every scheduled import `k` that has a successor, from the
/// schedule (`arrivals_ns`, ns from the run's start), never from adjacent
/// records alone: `k + 1` was blocked if `k`'s completion stamp
/// (`completed_ns`, the writer's) is after `k + 1`'s scheduled arrival.
/// Imports are released one at a time, so a blocked arrival did not
/// happen when the plan says; there is no grace. If `k` has no completion
/// record while `k + 1` was scheduled inside the window (before `end_ns`),
/// whether `k + 1` was blocked is unknown, and so is the run's
/// eligibility. A record whose scheduled arrival is not the plan's (by
/// more than 1 µs) also makes it unknown. A streamer that wakes late on its
/// own is not blocked; an import that drains past the window is a
/// separate field.
pub fn import_schedule_check(
    arrivals_ns: &[u64],
    end_ns: u64,
    stream: &[StreamRec],
) -> ImportCheck {
    let mut c = ImportCheck::default();
    for s in stream {
        match arrivals_ns.get(s.k) {
            Some(&a) if a.abs_diff(s.scheduled_ns) <= 1_000 => {}
            planned => c.unknown.push(format!(
                "import {}'s record says scheduled at {} ns, the plan's arrival is {planned:?}",
                s.k, s.scheduled_ns
            )),
        }
    }
    for k in 0..arrivals_ns.len().saturating_sub(1) {
        let next = arrivals_ns[k + 1];
        match stream.iter().find(|s| s.k == k) {
            Some(s) if s.completed_ns > next => c.blocked.push(k + 1),
            Some(_) => {}
            None if next < end_ns => c.unknown.push(format!(
                "import {k} has no completion record while import {} was scheduled in the window: whether it was blocked is unknown",
                k + 1
            )),
            None => {}
        }
    }
    c
}

/// The most swap the whole run used, if there is evidence for the whole
/// run (B6 delta review 2): `memory.swap.peak` where the kernel has it;
/// else 0 if `memory.swap.max` was 0 both at launch and at the end, so no
/// swap was possible; else `None`.
pub fn swap_evidence(at_launch: &Final, at_end: &Final) -> Option<u64> {
    if let Some(p) = at_end.memory_swap_peak {
        return Some(p);
    }
    (at_launch.memory_swap_max == Some(0) && at_end.memory_swap_max == Some(0)).then_some(0)
}

/// `deve-proto-bench spike2-run [--role diagnostic|official]
/// [--build-receipt PATH] [--out-dir DIR] [--db PATH] [--frames PATH]
/// [--out PATH] [run parameters]`: the launcher (module docs). With
/// `--worker --raw PATH`, the worker ([`super::worker::main`]); with
/// `--mode report` or `--mode build-receipt`, [`receipt::cmd_report`] or
/// [`receipt::cmd_build_receipt`].
pub fn cmd(args: &[String]) -> Result<()> {
    let parsed = Args::parse(args, &["worker"])?;
    if parsed.switch("worker") {
        return super::worker::main(&parsed);
    }
    match parsed.get("mode") {
        None | Some("run") => {}
        Some("report") => return receipt::cmd_report(&parsed),
        Some("build-receipt") => return receipt::cmd_build_receipt(&parsed),
        Some("host-preflight") => return receipt::cmd_host_preflight(&parsed),
        Some(m) => {
            bail!("--mode {m}: it is `run`, `report`, `build-receipt` or `host-preflight`")
        }
    }
    let role = Role::of(&parsed)?;
    let production = super::production_requested(&parsed)?;
    let paths = Paths::of(&parsed);
    if paths.out.exists() {
        bail!(
            "{} exists: every run publishes a new artifact",
            paths.out.display()
        );
    }
    let launched_unix = now_utc().0;
    // A run ID: the launcher's start time and process ID.
    let run_id = {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        format!("{nanos:x}-{}", std::process::id())
    };
    // Before anything is opened (B6 second delta review 1, 4): the output
    // directory for every role; for an official run, the preflight.
    receipt::probe_out_dir(&paths.out, &run_id)?;
    let build_check = parsed.get("build-receipt").map(|p| {
        receipt::check_build_for_run(Path::new(p), production && role == Role::Diagnostic)
    });
    let cgroup_dir = sample::cgroup_dir();
    let cpuset = cgroup_dir.as_ref().and_then(|d| {
        std::fs::read_to_string(d.join("cpuset.cpus.effective"))
            .ok()
            .map(|s| s.trim().to_string())
    });
    let official_preflight = receipt::official_preflight(
        std::env::consts::ARCH,
        cpuset.as_deref(),
        &sample::final_sample(&cgroup_dir),
        build_check.as_ref(),
    );
    if role == Role::Official && !official_preflight.is_empty() {
        bail!(
            "an official run cannot start; nothing was used:\n- {}",
            official_preflight.join("\n- ")
        );
    }
    // Inputs, checked here, before the worker and outside its peak.
    let frames_file: Option<(u64, u64)>;
    let frames_sha256: Option<String>;
    let (meta, cold, setup_audit) = match production {
        #[cfg(feature = "metrics")]
        true => {
            let setup = super::production::read_setup(&paths.db)?;
            let directory = super::production::directory(&paths.db)?;
            anyhow::ensure!(
                !directory.join("ledger-run-started").exists(),
                "production database was used by a run"
            );
            super::production::check_inputs(&paths.db, &setup)?;
            (setup.meta, setup.cold, Some(setup.audit))
        }
        _ => {
            let db = store::open(&paths.db)?;
            if super::worker::was_started(&db)? {
                bail!(
                    "{} was already used by a run: run spike2-setup again, or use a fresh copy",
                    paths.db.display()
                );
            }
            let meta = read_meta(&db)?;
            let txn = db.begin_read()?;
            let m = txn.open_table(META)?;
            let cold = m.get("cold-docs")?.map_or_else(Vec::new, |b| {
                b.value()
                    .chunks_exact(32)
                    .map(|c| c.try_into().expect("32 bytes"))
                    .collect()
            });
            (meta, cold, None)
        }
    };
    let input_failures = {
        // The frame file: its identity, its digest, and its identity again
        // (the file hashed is the one the worker will be told to open).
        let id_before = super::frames::file_id(&std::fs::metadata(&paths.frames)?);
        let digest = super::corpus::sha256_file(&paths.frames).ok();
        let id_after = super::frames::file_id(&std::fs::metadata(&paths.frames)?);
        frames_file = id_before.filter(|_| id_before == id_after);
        frames_sha256 = digest;
        input_checks(&meta, &cold, frames_sha256.as_deref())
    };
    let mut params = RunParams::from_args(&parsed, meta.imports.len())?;
    anyhow::ensure!(
        !production
            || role != Role::Official
            || params.replica_budget == super::LEDGER_RUN_REPLICA_BUDGET,
        "the official ledger run requires replica_budget={}",
        super::LEDGER_RUN_REPLICA_BUDGET
    );
    params.people = meta.people.len();
    params.agents = meta.agents.len();
    #[cfg(feature = "metrics")]
    let mut setup_audit = setup_audit;
    #[cfg(feature = "metrics")]
    if let Some(audit) = &mut setup_audit {
        audit["run_budgets"] = serde_json::json!({
            "text_budget_bytes": super::production::TEXT_BUDGET,
            "replica_budget_bytes": params.replica_budget,
            "redb_cache_bytes": deve_ledger::store::Store::METRICS_REDB_CACHE_BYTES,
            "clone_budget_bytes": 0,
        });
    }
    #[cfg(feature = "metrics")]
    if production {
        anyhow::ensure!(
            input_failures.is_empty(),
            "production input checks failed: {}",
            input_failures.join("; ")
        );
        anyhow::ensure!(
            frames_file.is_some(),
            "production frame file identity changed"
        );
    }
    #[cfg(feature = "metrics")]
    let request_plan = production
        .then(|| super::production::plan_digest(&meta, &params))
        .transpose()?;
    #[cfg(not(feature = "metrics"))]
    let request_plan = None;
    // Names derived from the run ID alone (B6 third check 1).
    let raw_path = receipt::derived(&paths.out, &run_id, "raw.jsonl");
    let receipt_path = receipt::derived(&paths.out, &run_id, "receipt.json");
    let receipt_tmp = receipt::derived(&paths.out, &run_id, "receipt.tmp");
    eprintln!(
        "[run] run {run_id} ({role:?}): raw results {}, receipt {}",
        raw_path.display(),
        receipt_path.display()
    );
    let db_canonical = paths.db.canonicalize()?.display().to_string();
    // The cgroup at launch: its path, limits and OOM counter, just before
    // the worker starts.
    let launch_cgroup = LaunchCgroup {
        path: sample::cgroup_path(),
        at_launch: sample::final_sample(&sample::cgroup_dir()),
    };
    let mut rc = RunReceipt {
        schema: receipt::RUN_RECEIPT_SCHEMA.to_string(),
        phase: receipt::RECEIPT_RESERVED.to_string(),
        timing: TIMING.to_string(),
        timing_definition: KEYSTROKE_GATE.to_string(),
        role,
        run_id: run_id.clone(),
        launched_unix,
        ended_unix: launched_unix,
        db: db_canonical,
        frames: paths.frames.display().to_string(),
        out: paths.out.display().to_string(),
        raw: raw_path.display().to_string(),
        params,
        #[cfg(feature = "metrics")]
        replica_charge_coefficients: production
            .then_some(deve_ledger::store::JudgingReplica::COEFFICIENTS),
        #[cfg(not(feature = "metrics"))]
        replica_charge_coefficients: None,
        meta,
        host: host_block(),
        build: build_info(),
        build_check,
        official_preflight,
        linux: cfg!(target_os = "linux"),
        db_mount: mount_fs(&paths.db),
        frames_sha256,
        frames_file,
        input_failures,
        setup_audit,
        request_plan,
        launch_cgroup,
        worker_pid: 0,
        worker_cgroup_at_spawn: None,
        worker_cgroup_at_seal: None,
        handshake: String::new(),
        exit_reading: None,
        exit_reading_before_close: None,
        worker_exit: WorkerExit::default(),
        cgroup_end: sample::final_sample(&None),
    };
    // The receipt's space, reserved before the worker can fill the disk
    // (B6 third check 2).
    receipt::reserve_receipt(&receipt_tmp, &rc)?;
    eprintln!(
        "[run] launcher {run_id}: {} input check(s) failed; starting the worker",
        rc.input_failures.len()
    );
    let exe = std::env::current_exe()?;
    let mut command = if production && cfg!(target_os = "macos") {
        let mut time = std::process::Command::new("/usr/bin/time");
        time.arg("-l").arg(&exe);
        time
    } else {
        std::process::Command::new(&exe)
    };
    let mut child = command
        .arg("spike2-run")
        .args(args)
        .arg("--worker")
        .arg("--raw")
        .arg(&raw_path)
        .arg("--run-id")
        .arg(&run_id)
        .args(frames_file.map_or_else(Vec::new, |(d, i)| {
            vec![
                "--frames-dev".to_string(),
                d.to_string(),
                "--frames-ino".to_string(),
                i.to_string(),
            ]
        }))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .context("starting the worker")?;
    let pid = child.id();
    // The worker's cgroup from outside, right after it started: a worker
    // killed before its seal still has this reading.
    let worker_cgroup_at_spawn = sample::cgroup_path_of(pid);
    // The handshake: once the worker reports its seal, read its memory and
    // its cgroup from outside while it waits, then let it exit. It prints
    // `ready`, then `sealed`; the last line read is kept.
    let mut handshake = String::new();
    if let Some(out) = child.stdout.take() {
        let mut out = std::io::BufReader::new(out);
        loop {
            let mut line = String::new();
            match std::io::BufRead::read_line(&mut out, &mut line) {
                Ok(n) if n > 0 => {
                    handshake = line.trim().to_string();
                    if handshake == "sealed" {
                        break;
                    }
                }
                _ => break,
            }
        }
    }
    let sealed = handshake == "sealed";
    let exit_reading = sealed.then(|| {
        let (vm_hwm_bytes, vm_rss_bytes) = sample::proc_memory(pid);
        ExitReading {
            vm_hwm_bytes,
            vm_rss_bytes,
        }
    });
    let worker_cgroup_at_seal = if sealed {
        sample::cgroup_path_of(pid)
    } else {
        None
    };
    // Once more, just before closing the worker's stdin (B6 fourth check
    // 6): the worker is still blocked in its read, so this is its last
    // reading before it exits.
    let exit_reading_before_close = sealed.then(|| {
        let (vm_hwm_bytes, vm_rss_bytes) = sample::proc_memory(pid);
        ExitReading {
            vm_hwm_bytes,
            vm_rss_bytes,
        }
    });
    drop(child.stdin.take());
    let status = child.wait().context("waiting for the worker")?;
    // Immediately: the exit status and the cgroup's final values.
    let cgroup_end = sample::final_sample(&sample::cgroup_dir());
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&status);
    #[cfg(not(unix))]
    let signal = None;
    let worker_exit = WorkerExit {
        code: status.code(),
        signal,
    };
    // Then the receipt, written over its reserved space, synced, renamed
    // and its directory synced, and nothing else: the raw results are
    // parsed by the report, outside this cgroup (B6 second delta review 2).
    rc.phase = receipt::RECEIPT_FINAL.to_string();
    rc.ended_unix = now_utc().0;
    rc.worker_pid = pid;
    rc.worker_cgroup_at_spawn = worker_cgroup_at_spawn;
    rc.worker_cgroup_at_seal = worker_cgroup_at_seal;
    rc.handshake = handshake;
    rc.exit_reading = exit_reading;
    rc.exit_reading_before_close = exit_reading_before_close;
    rc.worker_exit = worker_exit;
    rc.cgroup_end = cgroup_end;
    receipt::finish_receipt(&receipt_tmp, &receipt_path, &rc)?;
    println!("{}", receipt_path.display());
    eprintln!(
        "[run] wrote the receipt {}; next, outside this cgroup: spike2-report --receipt {}",
        receipt_path.display(),
        receipt_path.display()
    );
    if worker_exit.code != Some(0) {
        bail!(
            "the worker ended with {worker_exit:?}; the receipt is written, run the report for the failure artifact"
        );
    }
    Ok(())
}

/// Where the worker's record of itself differs from the launcher's (B6
/// delta review 2 and 6): the run ID in the raw results and the seal, the
/// measurement window, the database, the cgroup path at the worker's start
/// and at its seal, and the generators started.
#[allow(clippy::too_many_arguments)]
pub fn identity_checks(
    id: &super::worker::WorkerIdentity,
    seal: Option<&Seal>,
    run_id: &str,
    params: &RunParams,
    db: &str,
    launch: &LaunchCgroup,
    generators: (usize, usize),
    frames_file: Option<(u64, u64)>,
) -> Vec<String> {
    let mut bad = Vec::new();
    if id.frames_file != frames_file {
        bad.push(format!(
            "the worker read frame file {:?}, the launcher verified {frames_file:?}",
            id.frames_file
        ));
    }
    if id.run_id != run_id {
        bad.push(format!("raw results of run {}, not {run_id}", id.run_id));
    }
    if let Some(s) = seal
        && s.run_id != run_id
    {
        bad.push(format!("a seal of run {}, not {run_id}", s.run_id));
    }
    let warm = std::time::Duration::from_secs_f64(params.warmup_secs);
    let end = warm + std::time::Duration::from_secs_f64(params.minutes * 60.0);
    if (id.warm_end_ns, id.end_ns) != (warm.as_nanos() as u64, end.as_nanos() as u64) {
        bad.push(format!(
            "the worker's window [{}, {}) ns is not the parameters' [{}, {})",
            id.warm_end_ns,
            id.end_ns,
            warm.as_nanos(),
            end.as_nanos()
        ));
    }
    if id.db != db {
        bad.push(format!("the worker opened {}, not {db}", id.db));
    }
    if id.cgroup != launch.path {
        bad.push(format!(
            "the worker started in cgroup {:?}, the launcher is in {:?}",
            id.cgroup, launch.path
        ));
    }
    if let Some(s) = seal
        && s.cgroup != launch.path
    {
        bad.push(format!(
            "the worker sealed in cgroup {:?}, the launcher is in {:?}",
            s.cgroup, launch.path
        ));
    }
    if id.generators != generators {
        bad.push(format!(
            "the worker started {:?} people and agents, the setup has {generators:?}",
            id.generators
        ));
    }
    bad
}

/// Publishes the artifact atomically: written to a new temporary file next
/// to `out` (`<run_id>.artifact.tmp`), synced, then linked to `out`, which
/// fails if `out` exists (no overwrite); the temporary name is removed and
/// the directory synced.
pub fn publish<T: Serialize>(out: &Path, run_id: &str, art: &T) -> Result<()> {
    let tmp = receipt::derived(out, run_id, "artifact.tmp");
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .with_context(|| format!("creating {}", tmp.display()))?;
    let mut w = std::io::BufWriter::new(file);
    serde_json::to_writer_pretty(&mut w, art)?;
    std::io::Write::write_all(&mut w, b"\n")?;
    let file = w.into_inner().map_err(|e| e.into_error())?;
    file.sync_all()?;
    std::fs::hard_link(&tmp, out)
        .with_context(|| format!("publishing {} (it must not exist)", out.display()))?;
    std::fs::remove_file(&tmp)?;
    // The link is durable only once its directory is (B6 second delta
    // review 9).
    sync_parent(out)
}

/// `fsync`s the directory holding `path`, so a new name in it is durable.
/// A bare file name's directory is `.`.
pub fn sync_parent(path: &Path) -> Result<()> {
    let dir = receipt::parent_dir(path);
    std::fs::File::open(dir)
        .and_then(|d| d.sync_all())
        .with_context(|| format!("syncing directory {}", dir.display()))
}

/// Builds the artifact from the worker's raw results and the launcher's
/// receipt (the report process, outside the measured cgroup). It reads
/// nothing of the machine it runs on: the host, the build, the cgroup and
/// the role all come from the receipt.
pub fn assemble(
    params: &RunParams,
    meta: &SetupMeta,
    raw: RawRun,
    launch: LaunchFacts,
) -> Artifact {
    let is_production = launch.receipt.request_plan.is_some();
    #[cfg(feature = "metrics")]
    let mut raw = raw;
    #[cfg(feature = "metrics")]
    let (mut production, production_failures) = super::production::collect(&mut raw, &launch);
    #[cfg(not(feature = "metrics"))]
    let (mut production, production_failures) = (serde_json::Value::Null, Vec::<String>::new());
    let RawRun {
        complete: raw_complete,
        failure: raw_failure,
        warm_end_ns,
        end_ns,
        counts,
        parked_at_end,
        writer: wrep,
        stream,
        interactive_refused,
        bulk_refused,
        bulk_verify_ns,
        bulk_refused_by,
        cold,
        generators,
        round_trip,
        viewer,
        growth: hot_growth,
        samples,
        queues_hwm,
        allocator_run_peak_bytes,
        allocator_live_end_bytes,
        identity: _,
        mut phases,
    } = raw;
    if let Some(p) = launch.seal.as_ref().and_then(|s| s.phase.clone()) {
        phases.push(p);
    }
    let complete = raw_complete
        && launch.worker_ok()
        && launch.raw_errors.is_empty()
        && launch.identity_failures.is_empty();
    let failure = raw_failure
        .or_else(|| launch.worker_failure())
        .or_else(|| (!launch.raw_errors.is_empty()).then(|| launch.raw_errors.join("; ")))
        .or_else(|| {
            (!launch.identity_failures.is_empty()).then(|| launch.identity_failures.join("; "))
        });
    let win = |ns: u64| ns >= warm_end_ns && ns < end_ns;
    let during: Vec<(u64, u64)> = stream
        .iter()
        .map(|s| (s.start_ns, s.completed_ns))
        .collect();
    let in_import = |ns: u64| during.iter().any(|&(a, b)| ns >= a && ns <= b);
    let ks: Vec<&KeyRec> = wrep
        .keystrokes
        .iter()
        .filter(|k| win(k.scheduled_ns))
        .collect();
    let lat = |v: &[&KeyRec]| percentiles(&v.iter().map(|k| k.latency_ns).collect::<Vec<_>>());

    let mut groups: BTreeMap<String, Option<Percentiles>> = BTreeMap::new();
    groups.insert("keystroke".into(), lat(&ks));
    let warm: Vec<&KeyRec> = wrep
        .keystrokes
        .iter()
        .filter(|k| !win(k.scheduled_ns))
        .collect();
    groups.insert("keystroke_warmup".into(), lat(&warm));
    let ki: Vec<&KeyRec> = ks
        .iter()
        .copied()
        .filter(|k| in_import(k.scheduled_ns))
        .collect();
    groups.insert("keystroke_during_import".into(), lat(&ki));
    // By document: each hot document, and long histories (S1, C2) against
    // short ones.
    let long = |h: u16| {
        meta.hot
            .get(usize::from(h))
            .is_some_and(|d| d.label.starts_with("trace:"))
    };
    for (i, d) in meta.hot.iter().enumerate() {
        let v: Vec<&KeyRec> = ks
            .iter()
            .copied()
            .filter(|k| usize::from(k.hot) == i)
            .collect();
        groups.insert(format!("keystroke_doc:{}", d.label), lat(&v));
    }
    let kl: Vec<&KeyRec> = ks.iter().copied().filter(|k| long(k.hot)).collect();
    groups.insert("keystroke_long_history".into(), lat(&kl));
    let kshort: Vec<&KeyRec> = ks.iter().copied().filter(|k| !long(k.hot)).collect();
    groups.insert("keystroke_short_history".into(), lat(&kshort));
    let in_window = |g: &str| -> Vec<u64> {
        wrep.groups.get(g).map_or_else(Vec::new, |x| {
            x.iter()
                .filter(|o| win(o.scheduled_ns))
                .map(|o| o.latency_ns)
                .collect()
        })
    };
    for g in [
        "undo",
        "redo",
        "agent_block",
        "agent_long_branch",
        "agent_edit",
    ] {
        groups.insert(g.into(), percentiles(&in_window(g)));
    }
    let mut control = in_window("undo");
    control.extend(in_window("redo"));
    groups.insert("control".into(), percentiles(&control));
    // The actual counts of each kind (B6 review 19): admitted, in the window
    // and over the whole run.
    let mut ops_by_class = serde_json::Map::new();
    ops_by_class.insert(
        "keystroke".into(),
        serde_json::json!({"window": ks.len(), "whole_run": wrep.keystrokes.len()}),
    );
    for g in [
        "undo",
        "redo",
        "agent_block",
        "agent_long_branch",
        "agent_edit",
        "import_op",
    ] {
        let all = wrep.groups.get(g).map_or(0, Vec::len);
        let w = wrep
            .groups
            .get(g)
            .map_or(0, |x| x.iter().filter(|o| win(o.scheduled_ns)).count());
        ops_by_class.insert(g.into(), serde_json::json!({"window": w, "whole_run": all}));
    }
    let concurrency = serde_json::json!({
        "stale_parents": generators.iter().map(|g| g.stale_parents).sum::<u64>(),
        "multi_head_parents": generators.iter().map(|g| g.multi_head_parents).sum::<u64>(),
        "snapshot_gaps": generators.iter().map(|g| g.snapshot_gaps).sum::<u64>(),
        "cover_waits": generators.iter().map(|g| g.cover_waits).sum::<u64>(),
        "cover_timeouts": generators.iter().map(|g| g.cover_timeouts).sum::<u64>(),
        "syncs_deferred": generators.iter().map(|g| g.syncs_deferred).sum::<u64>(),
        "note": "stale: parents other than the host's current frontier when the op was made; multi-head: two or more parents",
    });
    // Imports may drain past the window, so their ops are reported over the
    // whole run, and named so.
    let imp: Vec<u64> = wrep
        .groups
        .get("import_op")
        .map_or_else(Vec::new, |x| ns_list(x, |o| o.latency_ns));
    groups.insert("import_op_whole_run".into(), percentiles(&imp));
    let cl: Vec<u64> = cold
        .iter()
        .filter(|c| !c.lru_hit && win(c.scheduled_ns))
        .map(|c| c.latency_ns)
        .collect();
    groups.insert("cold_load".into(), percentiles(&cl));
    let hits: Vec<u64> = cold
        .iter()
        .filter(|c| c.lru_hit && win(c.scheduled_ns))
        .map(|c| c.latency_ns)
        .collect();
    groups.insert("cold_open_lru_hit".into(), percentiles(&hits));

    let mut breakdowns: BTreeMap<String, Option<Percentiles>> = BTreeMap::new();
    breakdowns.insert(
        "keystroke_generate".into(),
        percentiles(&ks.iter().map(|k| k.generate_ns).collect::<Vec<_>>()),
    );
    breakdowns.insert(
        "keystroke_wake".into(),
        percentiles(&ks.iter().map(|k| k.wake_ns).collect::<Vec<_>>()),
    );
    breakdowns.insert(
        "keystroke_verify".into(),
        if is_production {
            None
        } else {
            percentiles(&ks.iter().map(|k| k.verify_ns).collect::<Vec<_>>())
        },
    );
    breakdowns.insert(
        "keystroke_writer_queue".into(),
        percentiles(&ks.iter().map(|k| k.queue_ns).collect::<Vec<_>>()),
    );
    breakdowns.insert(
        "keystroke_batch".into(),
        percentiles(&ks.iter().map(|k| k.batch_ns).collect::<Vec<_>>()),
    );
    // Every breakdown covers transactions that started in the window; bulk
    // transactions are split into normal ones and single frames over the
    // 64 KiB cut.
    for (bulk, oversize, name) in [
        (false, false, "interactive"),
        (true, false, "bulk"),
        (true, true, "bulk_oversize"),
    ] {
        let b: Vec<&BatchRec> = wrep
            .batches
            .iter()
            .filter(|b| b.bulk == bulk && b.oversize == oversize && win(b.start_ns))
            .collect();
        breakdowns.insert(
            format!("batch_{name}_bytes"),
            percentiles(&b.iter().map(|x| u64::from(x.bytes)).collect::<Vec<_>>()),
        );
        if !is_production {
            breakdowns.insert(
                format!("batch_{name}_apply"),
                percentiles(&b.iter().map(|x| x.apply_ns).collect::<Vec<_>>()),
            );
            breakdowns.insert(
                format!("batch_{name}_commit"),
                percentiles(&b.iter().map(|x| x.commit_ns).collect::<Vec<_>>()),
            );
        } else {
            breakdowns.insert(format!("batch_{name}_apply"), None);
            breakdowns.insert(
                format!("batch_{name}_commit"),
                percentiles(
                    &b.iter()
                        .filter_map(|x| x.import_commit_ns())
                        .collect::<Vec<_>>(),
                ),
            );
            breakdowns.insert(
                format!("batch_{name}_store_call"),
                percentiles(&b.iter().map(|x| x.apply_ns).collect::<Vec<_>>()),
            );
        }
        breakdowns.insert(
            format!("batch_{name}_materialize"),
            if is_production && bulk {
                None
            } else {
                percentiles(&b.iter().map(|x| x.materialize_ns).collect::<Vec<_>>())
            },
        );
        breakdowns.insert(
            format!("batch_{name}_ops"),
            percentiles(&b.iter().map(|x| u64::from(x.ops)).collect::<Vec<_>>()),
        );
    }
    let iw: Vec<&BatchRec> = wrep
        .batches
        .iter()
        .filter(|b| !b.bulk && win(b.start_ns))
        .collect();
    let (sa, sc, sm) = iw.iter().fold((0u64, 0u64, 0u64), |a, b| {
        (a.0 + b.apply_ns, a.1 + b.commit_ns, a.2 + b.materialize_ns)
    });
    let fsync_share = serde_json::json!({
        "apply_ns": sa, "commit_ns": sc, "materialize_ns": sm,
        "commit_share": if sa + sc + sm > 0 { Some(sc as f64 / (sa + sc + sm) as f64) } else { None },
        "note": "interactive transactions started in the window; commit is the Durability::Immediate commit, fsync included",
    });
    // Hot viewer-text updates by the window rule (B6.7, D41).
    for (class, v) in &wrep.viewer_update {
        breakdowns.insert(
            class.clone(),
            percentiles(
                &v.iter()
                    .filter(|x| win(x.0))
                    .map(|x| x.1)
                    .collect::<Vec<_>>(),
            ),
        );
    }
    // An import's single final materialization, over the whole run.
    for (class, v) in &wrep.materialize {
        let (name, d): (String, Vec<u64>) = if class.starts_with("import_final") {
            (
                format!("materialize_{class}_whole_run"),
                v.iter().map(|x| x.1).collect(),
            )
        } else {
            (
                format!("materialize_{class}"),
                v.iter().filter(|x| win(x.0)).map(|x| x.1).collect(),
            )
        };
        breakdowns.insert(name, percentiles(&d));
    }
    let cold_mat: Vec<u64> = cold
        .iter()
        .filter(|c| win(c.scheduled_ns))
        .map(|c| c.materialize_ns)
        .collect();
    breakdowns.insert("materialize_cold_open".into(), percentiles(&cold_mat));
    let mut materializations: BTreeMap<String, usize> = wrep
        .materialize
        .iter()
        .map(|(k, v)| (format!("{k}_whole_run"), v.len()))
        .collect();
    materializations.insert("cold_open_whole_run".into(), cold.len());
    for (k, v) in &wrep.viewer_update {
        materializations.insert(format!("{k}_whole_run"), v.len());
    }
    let host_internals = serde_json::json!({
        "materializations": materializations,
        "queues_high_water": queues_hwm,
        "bulk_cut": { "bytes": writer::BULK_BYTES, "writer_time_ns": writer::BULK_SLICE.as_nanos() as u64 },
        "interactive_cut": { "ops": writer::MAX_OPS, "bytes": writer::MAX_BYTES },
    });
    let batch_counts = serde_json::json!({
        "interactive_whole_run": wrep.batches.iter().filter(|b| !b.bulk).count(),
        "bulk_whole_run": wrep.batches.iter().filter(|b| b.bulk).count(),
        "bulk_oversize_whole_run": wrep.batches.iter().filter(|b| b.oversize).count(),
        "ops": wrep.batches.iter().map(|b| u64::from(b.ops)).sum::<u64>(),
    });

    // Keystrokes by identity (B6 review 9): never dropped, never doubled.
    let (mut keystroke_counts, identity) = keystroke_identity(
        &generators,
        &ks,
        &wrep.keystrokes_unmaterialized,
        &meta.hot.iter().map(|h| h.label.clone()).collect::<Vec<_>>(),
    );
    let planned = planned_keystrokes(meta, params);
    let mut load_incomplete = identity;
    load_incomplete.extend(plan_against(&planned, &generators, &ks));
    load_incomplete.extend(generators.iter().filter_map(|g| g.incomplete.clone()));
    load_incomplete.extend(production_failures);
    keystroke_counts["planned_in_window"] = serde_json::json!(planned.len());
    keystroke_counts["planned_per_person"] = serde_json::json!(
        (0..meta.people.len() as u16)
            .map(|c| planned.iter().filter(|k| k.0 == c).count())
            .collect::<Vec<_>>()
    );
    keystroke_counts["load_incomplete"] = serde_json::json!(load_incomplete);
    keystroke_counts["completed_warmup"] = serde_json::json!(warm.len());
    keystroke_counts["ops_by_class"] = serde_json::Value::Object(ops_by_class);
    keystroke_counts["concurrency"] = concurrency;

    // Imports.
    let blocked =
        import_schedule_check(&import_arrivals_ns(params, warm_end_ns), end_ns, &stream).blocked;
    let mut imports = Vec::new();
    for (k, sec) in meta.imports.iter().enumerate() {
        let s = stream.iter().find(|s| s.k == k).cloned();
        let w = wrep.imports.iter().find(|w| w.k == k).cloned();
        let keys = s.as_ref().and_then(|s| {
            percentiles(
                &ks.iter()
                    .filter(|x| x.scheduled_ns >= s.start_ns && x.scheduled_ns <= s.completed_ns)
                    .map(|x| x.latency_ns)
                    .collect::<Vec<_>>(),
            )
        });
        imports.push(ImportOut {
            name: sec.name.clone(),
            scheduled_s: s.as_ref().map(|s| s.scheduled_ns as f64 / 1e9),
            first_enqueued_s: s
                .as_ref()
                .and_then(|s| s.first_enqueued_ns)
                .map(|x| x as f64 / 1e9),
            completed_s: s.as_ref().map(|s| s.completed_ns as f64 / 1e9),
            received_s: s.as_ref().map(|s| s.end_ns as f64 / 1e9),
            blocked: blocked.contains(&k),
            wake_late_s: s
                .as_ref()
                .filter(|_| !blocked.contains(&k))
                .map(|s| s.start_ns.saturating_sub(s.scheduled_ns) as f64 / 1e9),
            drained_past_window_s: s
                .as_ref()
                .map(|s| s.completed_ns.saturating_sub(end_ns) as f64 / 1e9),
            admitted_matches_frames: w.as_ref().is_some_and(|w| w.admitted == sec.frames),
            merge_peak_added_bytes: s
                .as_ref()
                .zip(w.as_ref().and_then(|w| w.peak_bytes))
                .map(|(s, peak)| peak as i64 - s.live_before as i64),
            stream: s,
            verify_ns: (!is_production).then(|| bulk_verify_ns.get(&k).copied().unwrap_or(0)),
            refused: bulk_refused_by.get(&k).copied().unwrap_or(0),
            writer: w,
            keystrokes: keys,
            end_content_rule: sec.oracle.end_content_rule.clone(),
            end_content_matched: sec.oracle.end_content_matched,
        });
    }

    // Correctness.
    let mut refused = interactive_refused;
    refused.extend(bulk_refused);
    let import_oracle: Vec<(String, bool)> = imports
        .iter()
        .map(|i| {
            (
                i.name.clone(),
                i.writer.as_ref().is_some_and(|w| w.text_matches_oracle),
            )
        })
        .collect();
    let end_content_failures: Vec<String> = meta
        .hot_oracles
        .iter()
        .chain(meta.imports.iter().map(|i| &i.oracle))
        .filter(|o| o.end_content_rule != "reported" && !o.end_content_matched)
        .map(|o| format!("{} ({})", o.trace, o.end_content_rule))
        .collect();
    // The viewer texts equal `visible()` at hot load and at the end, for
    // every hot document (B6.7, D41).
    let viewer_ok = [&viewer.at_load, &viewer.at_end]
        .iter()
        .all(|c| c.len() == meta.hot.len() && c.iter().all(|r| r.1));
    let past_walks = (!is_production).then_some(counts.past_walks);
    let round_trip = (!is_production).then_some(round_trip);
    let passed = counts.rejected.is_empty()
        && counts.parked == 0
        && counts.duplicates == 0
        && wrep.anomalies.is_empty()
        && refused.is_empty()
        && parked_at_end == 0
        && round_trip
            .as_ref()
            .is_none_or(|r| r.iter().all(|(_, matched)| *matched))
        && viewer_ok
        && import_oracle.iter().all(|r| r.1)
        && end_content_failures.is_empty()
        && imports.iter().all(|i| i.admitted_matches_frames)
        && load_incomplete.is_empty()
        && past_walks.is_none_or(|walks| walks == 0);
    let mut validator = serde_json::json!(counts);
    if is_production {
        for field in [
            "past_walks",
            "walks_document",
            "walks_grant",
            "walks_revert",
            "writer_cold_loads",
        ] {
            validator[field] = serde_json::Value::Null;
        }
    }
    let correctness = Correctness {
        passed,
        past_walks,
        validator,
        anomalies: wrep.anomalies,
        refused,
        parked_at_end,
        round_trip,
        viewer_at_load: viewer.at_load.clone(),
        viewer_at_end: viewer.at_end.clone(),
        import_oracle,
        end_content_failures,
    };

    // Diagnostics run the qualification checks for their role. The declared
    // role also determines whether those checks can support an official result.
    let mut reasons = qualification_failures(
        params,
        meta,
        &launch,
        &stream,
        (warm_end_ns, end_ns),
        &load_incomplete,
    );
    let plan_defaults = meta.params == SetupParams::default()
        && plan_parameters(
            params,
            meta.imports.len(),
            launch.receipt.request_plan.is_some(),
        );
    let checks_passed = reasons.is_empty() && complete && correctness.passed;
    let rc = &launch.receipt;
    if rc.role == Role::Diagnostic {
        reasons.insert(
            0,
            "a diagnostic run (--role diagnostic): never an official verdict".into(),
        );
    }
    let eligibility = Eligibility {
        eligible: reasons.is_empty(),
        reasons: reasons.clone(),
    };
    let swap_used = swap_evidence(&rc.launch_cgroup.at_launch, &rc.cgroup_end);
    let oom = oom_attribution(
        &rc.worker_exit,
        rc.launch_cgroup.at_launch.oom_kill,
        rc.cgroup_end.oom_kill,
    );
    let oom_delta = oom.delta;
    // The worker's high-water mark: the higher of its seal and the
    // launcher's reading after the seal (it can only be higher).
    let sealed_hwm = launch.seal.as_ref().and_then(|s| s.vm_hwm_bytes);
    let parent_hwm = [rc.exit_reading, rc.exit_reading_before_close]
        .into_iter()
        .flatten()
        .filter_map(|e| e.vm_hwm_bytes)
        .max();
    let vm_hwm = [sealed_hwm, parent_hwm].into_iter().flatten().max();
    let (keystroke, memory_gate) = gate_verdicts(&GateInputs {
        ineligible: reasons,
        complete,
        failure: failure.clone(),
        correctness_passed: correctness.passed,
        keystroke_p95_ns: groups["keystroke"].as_ref().map(|p| p.p95_ns),
        load_incomplete: load_incomplete.clone(),
        vm_hwm_bytes: sealed_hwm,
        parent_vm_hwm_bytes: parent_hwm,
        oom_kill: oom_delta,
        swap_used,
    });
    let mut gates = BTreeMap::new();
    gates.insert("keystroke_materialization_p95", keystroke);
    gates.insert("whole_process_peak", memory_gate);
    if !production.is_null() {
        let official_result = rc.role == Role::Official && checks_passed;
        production["unmeasured_fields"] = serde_json::json!({
            "note": "not measured on the production path",
            "fields": [
                "correctness.past_walks", "correctness.validator.past_walks",
                "correctness.validator.walks_*", "correctness.validator.writer_cold_loads",
                "correctness.round_trip",
                "breakdowns.keystroke_verify", "breakdowns.batch_*_apply",
                "breakdowns.batch_interactive_commit", "breakdowns.batch_bulk*_materialize",
                "breakdowns.materialize_import_final*",
                "fsync_share", "imports[].verify_ns", "imports[].writer.finish_ns",
                "imports[].writer.live_before_evict", "imports[].writer.live_after_evict",
            ],
        });
        for (name, threshold) in [
            ("keystroke_materialization_p95", KEYSTROKE_P95_NS),
            ("whole_process_peak", PEAK_BYTES),
        ] {
            let g = gates.get_mut(name).expect("observation");
            g.verdict = if official_result {
                "observed"
            } else {
                "not_evaluated"
            };
            production[name] = serde_json::json!({
                "threshold": threshold, "measured": g.measured,
                "over_target": g.measured.map(|n| n > threshold),
                "classification": if official_result { "observed" } else { "diagnostic" },
            });
        }
        if !official_result && production["d44_measurements"].is_object() {
            production["d44_measurements"]["classification"] = serde_json::json!("diagnostic");
        }
        production["d44_verdict"] = serde_json::json!(if official_result {
            match production["d44_measurements"]["within_d44_bounds"].as_bool() {
                Some(true) => "pass",
                Some(false) => "fail",
                None => "not_evaluated",
            }
        } else {
            "not_evaluated"
        });
        production["validity"] = serde_json::json!(match (checks_passed, rc.role) {
            (true, Role::Official) => "valid",
            (true, Role::Diagnostic) => "diagnostic_checks_passed",
            (false, _) => "invalid",
        });
    }

    let before_end_check = phases.iter().find(|p| p.phase == "before_end_check");
    let memory = serde_json::json!({
        "worker_vm_hwm_bytes": vm_hwm,
        "worker_vm_hwm_before_end_check_bytes": before_end_check.and_then(|p| p.vm_hwm_bytes),
        "worker_sealed_vm_hwm_bytes": launch.seal.as_ref().and_then(|s| s.vm_hwm_bytes),
        "worker_exit_reading": rc.exit_reading,
        "worker_exit_reading_before_close": rc.exit_reading_before_close,
        "worker_seal": launch.seal,
        "worker_phases": phases,
        "oom_kill_delta": oom_delta,
        "oom": oom,
        "allocator_whole_run_peak_bytes": launch.seal.as_ref().map_or(allocator_run_peak_bytes, |s| s.allocator_run_peak_bytes),
        "allocator_whole_run_peak_before_end_check_bytes": before_end_check.map(|p| p.alloc_run_peak_bytes),
        "allocator_whole_run_peak_note": "alloc_count::run_peak_bytes in the worker: updated on every allocation, never reset; each import's own window peak is under imports",
        "allocator_live_end_bytes": allocator_live_end_bytes,
        "vm_rss_max_sampled_bytes": samples.iter().filter_map(|s| s.vm_rss_bytes).max(),
        "swap_evidence_bytes": swap_used,
        "cgroup_final": rc.cgroup_end,
        "cgroup_final_note": "read by the launcher after the worker exited; its vm_* fields are the launcher's own",
        "samples": samples,
        "redb_cache_bytes": if is_production { production["store"]["redb_cache_bytes"].clone() } else { serde_json::json!(store::CACHE_BYTES) },
        "viewer_ropes": {
            "build_alloc_delta_bytes": viewer.build_alloc_delta_bytes,
            "chars_at_end": viewer.chars_at_end,
            "note": "the allocator's live bytes after building the hot documents' ropes at load minus before; each rope's characters at the end (B6.7, D41)",
        },
    });
    let (unix, date) = now_utc();
    Artifact {
        schema: SCHEMA,
        timing: TIMING,
        timing_definition: KEYSTROKE_GATE,
        generated_utc_date: date,
        generated_unix: unix,
        host: rc.host.clone(),
        build: rc.build.clone(),
        role: rc.role,
        run: serde_json::json!({
            "run_id": rc.run_id,
            "receipt": launch.receipt_path,
            "raw": launch.raw_path,
            "launched_unix": rc.launched_unix,
            "receipt_written_unix": rc.ended_unix,
            "host_run_bounds": launch.host_evidence.as_ref().and_then(|h| h.run_bounds().ok()),
            "bounds_note": "host_run_bounds (run-start.txt, run-end.txt, the host's clock) bound the power window; launched_unix and receipt_written_unix are the VM's clock, for information only",
            "db": rc.db,
            "db_mount": rc.db_mount,
            "frames": rc.frames,
            "frames_sha256": rc.frames_sha256,
            "frames_file": rc.frames_file,
            "input_failures": rc.input_failures,
            "build_check": rc.build_check,
            "official_preflight": rc.official_preflight,
        }),
        container_state: launch.container_state.clone(),
        host_evidence: launch.host_evidence.clone(),
        evidence_errors: launch.evidence_errors.clone(),
        container_cid: launch.cid.clone(),
        report: serde_json::json!({
            "binary_sha256": std::env::current_exe().ok().and_then(|p| super::corpus::sha256_file(&p).ok()),
            "note": "the report's own binary; it parses the raw results and reads nothing of the run's machine",
        }),
        eligibility,
        worker: launch.worker_record(),
        complete,
        failure,
        params: params.clone(),
        setup: meta.params.clone(),
        plan_defaults,
        certifies: if production.is_null() {
            CERTIFIES
        } else if rc.role == Role::Diagnostic {
            "D44 measurements, D41 latency and worker VmHWM are diagnostic data."
        } else {
            "On a valid official run, D44 binds the production-store index. D41 latency and worker VmHWM are observations."
        },
        gates,
        groups,
        breakdowns,
        fsync_share: if !is_production {
            fsync_share
        } else {
            serde_json::Value::Null
        },
        keystroke_counts,
        memory,
        cold_loads: cold,
        hot_growth,
        imports,
        correctness,
        generators,
        batch_counts,
        host_internals,
        production,
    }
}

#[cfg(test)]
mod verdict_tests {
    use super::*;

    /// An official, complete run that meets both gates.
    fn clean() -> GateInputs {
        GateInputs {
            ineligible: Vec::new(),
            complete: true,
            failure: None,
            correctness_passed: true,
            keystroke_p95_ns: Some(9_000_000),
            load_incomplete: Vec::new(),
            vm_hwm_bytes: Some(400_000_000),
            parent_vm_hwm_bytes: Some(400_100_000),
            oom_kill: Some(0),
            swap_used: Some(0),
        }
    }

    fn verdicts(g: &GateInputs) -> (&'static str, &'static str) {
        let (k, m) = gate_verdicts(g);
        (k.verdict, m.verdict)
    }

    #[test]
    fn the_verdict_table() {
        type Case = (
            &'static str,
            fn(&mut GateInputs),
            (&'static str, &'static str),
        );
        let off = |g: &mut GateInputs| g.ineligible.push("not Linux".into());
        let cases: [Case; 22] = [
            ("clean", |_| {}, ("pass", "pass")),
            (
                "slow keystrokes",
                |g| g.keystroke_p95_ns = Some(16_000_001),
                ("fail", "pass"),
            ),
            (
                "p95 at the threshold",
                |g| g.keystroke_p95_ns = Some(16_000_000),
                ("pass", "pass"),
            ),
            // Blocker 2: a fast run off the host is never a keystroke pass.
            (
                "fast but not official",
                off,
                ("not_evaluated", "not_evaluated"),
            ),
            (
                "incomplete",
                |g| g.complete = false,
                ("not_evaluated", "not_evaluated"),
            ),
            (
                "a correctness failure",
                |g| g.correctness_passed = false,
                ("not_evaluated", "not_evaluated"),
            ),
            (
                "an unfinished keystroke",
                |g| g.load_incomplete.push("x".into()),
                ("not_evaluated", "not_evaluated"),
            ),
            (
                "no keystroke",
                |g| g.keystroke_p95_ns = None,
                ("not_evaluated", "pass"),
            ),
            // Blocker 1: a missing reading is never a pass.
            (
                "memory.events unread",
                |g| g.oom_kill = None,
                ("pass", "not_evaluated"),
            ),
            (
                "no swap evidence",
                |g| g.swap_used = None,
                ("pass", "not_evaluated"),
            ),
            (
                "no seal",
                |g| g.vm_hwm_bytes = None,
                ("pass", "not_evaluated"),
            ),
            // Fifth check 1: an incomplete load (an agent that stopped
            // early) with a memory breach is never an official `fail`.
            (
                "an incomplete load with a breach",
                |g| {
                    g.load_incomplete.push("agent 7 stopped early".into());
                    g.vm_hwm_bytes = Some(610_000_000);
                    g.parent_vm_hwm_bytes = Some(610_000_000);
                },
                ("not_evaluated", "not_evaluated"),
            ),
            // Second delta review 6: no pass without the launcher's read.
            (
                "no launcher read after the seal",
                |g| g.parent_vm_hwm_bytes = None,
                ("pass", "not_evaluated"),
            ),
            (
                "no reading at all",
                |g| {
                    g.vm_hwm_bytes = None;
                    g.parent_vm_hwm_bytes = None;
                },
                ("pass", "not_evaluated"),
            ),
            (
                "VmHWM over",
                |g| g.vm_hwm_bytes = Some(600_000_001),
                ("pass", "fail"),
            ),
            (
                "the launcher's read over, the seal within",
                |g| g.parent_vm_hwm_bytes = Some(600_000_001),
                ("pass", "fail"),
            ),
            (
                "a sealed breach without the launcher's read",
                |g| {
                    g.vm_hwm_bytes = Some(600_000_001);
                    g.parent_vm_hwm_bytes = None;
                },
                ("pass", "fail"),
            ),
            (
                "VmHWM at the threshold",
                |g| {
                    g.vm_hwm_bytes = Some(600_000_000);
                    g.parent_vm_hwm_bytes = Some(600_000_000);
                },
                ("pass", "pass"),
            ),
            ("an OOM kill", |g| g.oom_kill = Some(1), ("pass", "fail")),
            (
                "an OOM kill ends the run",
                |g| {
                    g.oom_kill = Some(1);
                    g.complete = false;
                    g.vm_hwm_bytes = None;
                    g.parent_vm_hwm_bytes = None;
                },
                ("not_evaluated", "fail"),
            ),
            ("swap used", |g| g.swap_used = Some(4096), ("pass", "fail")),
            // Blocker 1: a breach off the host is a diagnostic, not a verdict.
            (
                "a breach on a run that is not official",
                |g| {
                    g.ineligible.push("not Linux".into());
                    g.vm_hwm_bytes = Some(700_000_000);
                },
                ("not_evaluated", "not_evaluated"),
            ),
        ];
        for (name, edit, want) in cases {
            let mut g = clean();
            edit(&mut g);
            assert_eq!(verdicts(&g), want, "{name}");
        }
        let mut g = clean();
        g.ineligible.push("not Linux".into());
        g.vm_hwm_bytes = Some(700_000_000);
        let (k, m) = gate_verdicts(&g);
        assert!(k.reasons.contains(&"not Linux".to_string()));
        assert!(
            m.reasons.contains(&"not Linux".to_string()),
            "the reasons are kept"
        );
        assert_eq!(
            m.diagnostic_breaches.len(),
            1,
            "the breach is reported as a diagnostic"
        );
        assert_eq!(m.measured, Some(700_000_000), "the raw value is kept");
    }

    #[test]
    fn swap_evidence_needs_the_whole_run() {
        let fin = |peak: Option<u64>, max: Option<u64>| Final {
            memory_swap_peak: peak,
            memory_swap_max: max,
            ..sample::final_sample(&None)
        };
        assert_eq!(
            swap_evidence(&fin(None, Some(0)), &fin(Some(0), Some(0))),
            Some(0)
        );
        assert_eq!(
            swap_evidence(&fin(None, Some(0)), &fin(Some(9), Some(0))),
            Some(9)
        );
        assert_eq!(
            swap_evidence(&fin(None, Some(0)), &fin(None, Some(0))),
            Some(0),
            "no peak file, but swap was impossible throughout"
        );
        assert_eq!(
            swap_evidence(&fin(None, Some(4096)), &fin(None, Some(0))),
            None,
            "swap allowed at launch"
        );
        assert_eq!(
            swap_evidence(&fin(None, Some(0)), &fin(None, None)),
            None,
            "unread at the end"
        );
    }

    #[test]
    fn an_oom_kill_is_attributed_by_exit_and_delta() {
        let killed = WorkerExit {
            code: None,
            signal: Some(9),
        };
        let exited = WorkerExit {
            code: Some(0),
            signal: None,
        };
        let terminated = WorkerExit {
            code: None,
            signal: Some(15),
        };
        let r = oom_attribution(&killed, Some(2), Some(3));
        assert_eq!(r.delta, Some(1));
        assert!(
            r.worker_oom_killed && r.ineligible.is_none(),
            "the worker's OOM"
        );
        assert_eq!(r.victim.as_deref(), Some(OOM_VICTIM_PRESUMED));
        // Second delta review 8: only SIGKILL is an OOM kill.
        let r = oom_attribution(&terminated, Some(2), Some(3));
        assert!(!r.worker_oom_killed);
        assert!(r.ineligible.unwrap().contains("not SIGKILL"));
        let r = oom_attribution(&exited, Some(2), Some(3));
        assert_eq!(r.delta, Some(1));
        assert!(!r.worker_oom_killed);
        assert!(r.ineligible.unwrap().contains("another process"));
        assert_eq!(
            oom_attribution(&exited, Some(2), Some(2)),
            OomReading {
                delta: Some(0),
                ..OomReading::default()
            },
            "no OOM"
        );
        assert!(
            oom_attribution(&killed, Some(2), Some(2))
                .ineligible
                .unwrap()
                .contains("unknown cause")
        );
        assert!(
            oom_attribution(&exited, None, Some(0))
                .ineligible
                .unwrap()
                .contains("unknown")
        );
        // A counter that went backwards is unknown, never a delta of 0.
        let r = oom_attribution(&killed, Some(3), Some(2));
        assert_eq!(r.delta, None);
        assert!(!r.worker_oom_killed);
        assert!(r.ineligible.unwrap().contains("backwards"));
    }

    #[test]
    fn the_worker_identity_must_match_the_launcher() {
        let params = RunParams::plan(5);
        let warm = std::time::Duration::from_secs(120);
        let end = warm + std::time::Duration::from_secs(1800);
        let id = super::super::worker::WorkerIdentity {
            run_id: "r1".into(),
            cgroup: Some("/".into()),
            db: "/data/db.redb".into(),
            frames_file: None,
            warm_end_ns: warm.as_nanos() as u64,
            end_ns: end.as_nanos() as u64,
            generators: (4, 8),
        };
        let launch = LaunchCgroup {
            path: Some("/".into()),
            at_launch: sample::final_sample(&None),
        };
        let seal = Seal {
            run_id: "r1".into(),
            cgroup: Some("/".into()),
            ..Seal::default()
        };
        let check = |id: &super::super::worker::WorkerIdentity, seal: &Seal| {
            identity_checks(
                id,
                Some(seal),
                "r1",
                &params,
                "/data/db.redb",
                &launch,
                (4, 8),
                None,
            )
        };
        assert!(check(&id, &seal).is_empty());
        let other = super::super::worker::WorkerIdentity {
            run_id: "r0".into(),
            ..id.clone()
        };
        assert_eq!(check(&other, &seal).len(), 1, "results of another run");
        let moved = Seal {
            cgroup: Some("/other.scope".into()),
            ..seal.clone()
        };
        assert_eq!(
            check(&id, &moved).len(),
            1,
            "the worker moved to another cgroup"
        );
        let short = super::super::worker::WorkerIdentity {
            end_ns: id.end_ns - 1,
            ..id.clone()
        };
        assert_eq!(check(&short, &seal).len(), 1, "another window");
        let fewer = super::super::worker::WorkerIdentity {
            generators: (1, 8),
            ..id.clone()
        };
        assert_eq!(check(&fewer, &seal).len(), 1, "fewer people");
    }

    #[test]
    fn a_truncated_raw_file_is_reported_not_fatal() {
        let dir = std::env::temp_dir().join(format!("deve-b6-raw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("raw.jsonl");
        let (r, s) = super::super::worker::read_raw(&p);
        assert!(r.is_err() && s.is_err(), "missing");
        let full = serde_json::to_string(&RawRun::default()).unwrap();
        std::fs::write(&p, &full[..full.len() / 2]).unwrap();
        let (r, s) = super::super::worker::read_raw(&p);
        assert!(r.is_err() && s.is_err(), "truncated");
        std::fs::write(&p, format!("{full}\n")).unwrap();
        let (r, s) = super::super::worker::read_raw(&p);
        assert!(r.is_ok() && s.is_err(), "no seal");
        let seal = serde_json::to_string(&Seal::default()).unwrap();
        std::fs::write(&p, format!("{full}\n{seal}\n")).unwrap();
        let (r, s) = super::super::worker::read_raw(&p);
        assert!(r.is_ok() && s.is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_database_files_own_mount_is_found() {
        let info = "\
22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw
25 22 0:21 / /tmp rw shared:2 - tmpfs tmpfs rw
26 22 8:2 / /srv/data\\040disk rw shared:3 - xfs /dev/sdb1 rw
30 22 0:50 /db.redb /srv/db/run.redb rw shared:4 - tmpfs tmpfs rw
31 22 8:1 / /srv rw shared:5 - ext4 /dev/sda1 rw
32 31 0:60 / /srv rw shared:6 - tmpfs tmpfs rw
40 22 0:70 / /merged rw shared:7 - overlay overlay rw,lowerdir=/l,upperdir=/u,workdir=/w,volatile
1234 1200 254:1 /docker/volumes/spike2/_data /data rw,relatime - ext4 /dev/vda1 rw,discard
";
        let fs = |p: &str, dev: &str| mount_for(info, Path::new(p), dev).map(|m| m.fstype);
        // A Docker named volume (D40): ext4, accepted.
        assert_eq!(fs("/data/spike2.redb", "254:1").as_deref(), Some("ext4"));
        // A file bind mount from tmpfs, inside a directory on ext4: the
        // file's own device finds tmpfs.
        assert_eq!(fs("/srv/db/run.redb", "0:50").as_deref(), Some("tmpfs"));
        // A symlink is resolved before the lookup: its target's path and
        // device decide (here a file on /tmp).
        assert_eq!(fs("/tmp/real.redb", "0:21").as_deref(), Some("tmpfs"));
        // Stacked mounts on one mount point: the device picks the layer.
        assert_eq!(fs("/srv/x.redb", "0:60").as_deref(), Some("tmpfs"));
        assert_eq!(fs("/srv/x.redb", "8:1").as_deref(), Some("ext4"));
        // An escaped mount point, and the deepest prefix.
        assert_eq!(fs("/srv/data disk/db", "8:2").as_deref(), Some("xfs"));
        assert_eq!(fs("/home/u/db", "8:1").as_deref(), Some("ext4"));
        // A volatile overlay is found as overlay, and overlay is not allowed.
        let o = mount_for(info, Path::new("/merged/db"), "0:70").unwrap();
        assert_eq!(o.fstype, "overlay");
        assert!(o.super_options.contains("volatile"));
        assert!(!DB_FILESYSTEMS.contains(&o.fstype.as_str()));
        // A device no mount lists: unknown.
        assert_eq!(fs("/data/x", "9:9"), None);
    }

    #[test]
    fn keystroke_identity_sees_a_swap_that_a_count_would_not() {
        // The reviewer's case: one slow long-history keystroke missing and a
        // fast short one doubled leave the totals equal.
        let g = GenReport {
            client: 3,
            window_keys: vec![(1, 0), (2, 1)],
            ..GenReport::default()
        };
        let rec = |seq: u32, hot: u16| KeyRec {
            scheduled_ns: 0,
            latency_ns: 1,
            generate_ns: 0,
            wake_ns: 0,
            verify_ns: 0,
            queue_ns: 0,
            batch_ns: 0,
            hot,
            client: 3,
            seq,
        };
        let labels = vec!["trace:S1".to_string(), "short-0".to_string()];
        let (a, b) = (rec(2, 1), rec(2, 1));
        let (counts, wrong) = keystroke_identity(std::slice::from_ref(&g), &[&a, &b], &[], &labels);
        assert_eq!(counts["completed_in_window"], 2);
        assert_eq!(counts["not_completed_in_window"], 1);
        assert_eq!(counts["doubled"], 1);
        assert_eq!(wrong.len(), 2, "{wrong:?}");
        // Attributed to the wrong document.
        let c = rec(1, 1);
        let d = rec(2, 1);
        let (counts, wrong) = keystroke_identity(std::slice::from_ref(&g), &[&c, &d], &[], &labels);
        assert_eq!(counts["misattributed"], 1);
        assert_eq!(wrong.len(), 1);
        // Clean.
        let e = rec(1, 0);
        let (_, wrong) = keystroke_identity(&[g], &[&e, &d], &[], &labels);
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    #[test]
    fn an_import_is_blocked_only_by_the_previous_ones_completion() {
        let rec = |k: usize, scheduled_ns: u64, start_ns: u64, end_ns: u64| StreamRec {
            k,
            scheduled_ns,
            start_ns,
            completed_ns: end_ns,
            end_ns,
            frames: 1,
            first_enqueued_ns: Some(start_ns),
            live_before: 0,
            file_id: None,
        };
        // Import 1 is scheduled at 10 s; import 0 completed at 10.9 s: blocked,
        // with no grace. Import 2 woke 2 s late on its own: not blocked.
        let s = [
            rec(0, 5_000_000_000, 5_000_000_000, 10_900_000_000),
            rec(1, 10_000_000_000, 10_900_000_000, 12_000_000_000),
            rec(2, 15_000_000_000, 17_000_000_000, 18_000_000_000),
        ];
        let at = [5_000_000_000, 10_000_000_000, 15_000_000_000];
        let end = 20_000_000_000;
        let check = |s: &[StreamRec]| import_schedule_check(&at, end, s);
        assert_eq!(check(&s).blocked, vec![1]);
        assert!(check(&s).unknown.is_empty());
        // Completed on time (9.9 s, before the next arrival at 10 s), but
        // the streamer received the report late (10.2 s): not blocked.
        let mut late_receipt = s.clone();
        late_receipt[0].completed_ns = 9_900_000_000;
        late_receipt[0].end_ns = 10_200_000_000;
        assert_eq!(check(&late_receipt), ImportCheck::default());
        // The reviewer's case (fourth check 1): S2 (import 0) completes
        // late, then S3's (import 1) commit fails, so it has no record. The
        // schedule still sees import 1 blocked, and import 2's eligibility
        // as unknown; adjacent records alone saw nothing.
        let cut = [s[0].clone()];
        let c = check(&cut);
        assert_eq!(c.blocked, vec![1]);
        assert_eq!(c.unknown.len(), 1, "{c:?}");
        // Completed on time but the next record is missing: unknown.
        let c = check(&late_receipt[..1]);
        assert!(c.blocked.is_empty());
        assert_eq!(c.unknown.len(), 1);
        // A successor scheduled after the window: no claim.
        assert_eq!(
            import_schedule_check(&at, 12_000_000_000, &late_receipt[..1]),
            ImportCheck::default()
        );
        // A record at another time than the plan's: unknown.
        let mut moved = late_receipt.clone();
        moved[2].scheduled_ns += 5_000;
        assert_eq!(check(&moved).unknown.len(), 1);
        // And the gates: with the memory breach of that run, its
        // ineligibility keeps the breach a diagnostic, never an official
        // `fail`.
        let mut g = clean();
        g.complete = false;
        g.ineligible = c_reasons(&check(&cut));
        g.vm_hwm_bytes = Some(700_000_000);
        g.parent_vm_hwm_bytes = Some(700_000_000);
        let (_, m) = gate_verdicts(&g);
        assert_eq!(m.verdict, "not_evaluated");
        assert!(!m.diagnostic_breaches.is_empty());
    }

    fn c_reasons(c: &ImportCheck) -> Vec<String> {
        let mut r: Vec<String> = c
            .blocked
            .iter()
            .map(|k| format!("import {k} blocked"))
            .collect();
        r.extend(c.unknown.iter().cloned());
        r
    }

    #[test]
    fn the_trace_pins_are_compiled_in() {
        for t in ["S1", "S2", "S3", "C1", "C2", "A1", "automerge-paper"] {
            assert!(sha_for(TRACE_PINS, &format!("{t}.json")).is_some(), "{t}");
        }
    }
}
