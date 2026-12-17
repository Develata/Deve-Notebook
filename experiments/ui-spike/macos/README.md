# D65 macOS probe

Run from `experiments/ui-spike` on this arm64 Mac. Python 3.13 stdlib controls the run.
AppKit provides a real text client. Carbon reads the input source and supplies key codes.
CoreGraphics posts keys and wheel events. No new Cargo or third-party dependencies.
Never launch the GUI executables on the host.

## Rebuild in a fresh target only

Keep the two exports separate. Cargo shares the target directory, so package S before
building IME. Use the signed bundles under target/apps, never the loose Cargo executable.

```sh
set -eu
export STICKYMD_REVISION=7264efc68b994d59d3f0671571b5f629ee2f21ec
mkdir -p target results/raw
for tree in stickymd-src ime-src; do
    mkdir "target/$tree"
    git -C "$HOME/gitclone/StickyMD" archive "$STICKYMD_REVISION" | tar xf - -C "target/$tree"
done
(cd target/stickymd-src && patch -p1 <../../patches/stickymd-scroll-latency.patch)
(cd target/ime-src && patch -p1 <../../patches/stickymd-ime-trace.patch)
python3 -B macos/verify_sources.py
(cd target/stickymd-src && sh ../../scripts/build-stickymd.sh "$PWD")
(cd target/ime-src && sh ../../scripts/build-stickymd.sh "$PWD" "$PWD/../apps/IME")
(cd target/stickymd-src && CARGO_TARGET_DIR="$PWD/../manual" cargo build --locked --release \
    --manifest-path experiments/macos-probes/Cargo.toml --bin manual_probe)
sh macos/build.sh
python3 -B macos/test_probe.py -v
swift -module-cache-path "$PWD/target/swift-cache" macos/boundaries.swift
# Optional differential check using StickyMD's local November receipts.
python3 -B macos/replay.py
```

## Resume the clone

Use only `deve-probe`. Resume it with
`tart run --no-graphics --no-clipboard --no-audio deve-probe` in its own terminal.
For human interaction the owner can omit `--no-graphics`. Keep clipboard sharing
disabled. The wheel check copies a prefix to the guest pasteboard. Confirm the guest
console is unlocked and dedicated to the probe. The runner resolves the clone via Tart,
uses the existing VM SSH identity and stores known hosts under target. It transfers
only the required binaries, guest script, hashes and fixture into a new guest directory.

```sh
python3 -B macos/run.py check preflight
```

Read the receipt's session.log including OS, display points, scale, maximum FPS,
AX, PostEvent, screen access and source. Stop at missing prerequisites. Never bypass TCC.
Select an already enabled source inside the clone before each group and confirm its ID.
A missing screen grant blocks screenshots. Missing AX or PostEvent blocks posting.
Stop on a mismatch, lost focus or unexpected application. Each invocation prints
a new receipt path. Keep unsuccessful attempts too.

## Source latency

Rehearse each case without `--record` first. Verify saved bytes, event counts, timings,
source, presenter, focus and viewport evidence. The host sampler appends to host-load.tsv.
Preserve the sealed prior raw directory before continuing. Run one sampler in a separate
terminal with `python3 -B macos/load.py`. It samples every two seconds for up to two hours.

For ABC, after rehearsal and the quiet window, run the following serially. For US, supply
`com.apple.keylayout.US` after the case name. The controller checks the preceding two
minutes before each recorded round. It rejects gaps over four seconds and readings ≥4.

```sh
set -e
for round in 1 2 3; do
    for case_name in typing wheel idle; do
        python3 -B macos/load.py check
        python3 -B macos/run.py S "$case_name" --record
    done
done
python3 -B macos/analyze.py results/raw/record-S-*
```

Analyze exactly nine directories of one campaign. Use explicit paths after retries.
Record failed or partial campaigns separately. Each driver log retains the window and
all injection times. The app emits v5 on SIGUSR1. Count shared frames and retain long
samples. Inspect actual spacing, late sends and post-run prefix in addition to p99.

## Input methods

Select system Simplified Pinyin and verify its exact ID. Confirm that the first
candidate for nihao is 你好. A different candidate requires review of text and logs.
Stop automated Pinyin attempts after about two hours total. These are separate
runs with common key codes. NSTextView and winit may elicit different callbacks.

```sh
set -e
source_id=com.apple.inputmethod.SCIM.ITABC
for case_name in commit cancel selection undo edit unicode; do
    python3 -B macos/run.py IME "$case_name" "$source_id"
    python3 -B macos/run.py client "$case_name" "$source_id"
done
python3 -B macos/run.py client bad "$source_id"
python3 -B macos/check_ime.py results/raw/probe-IME-*
```

For accent selection, switch to ABC and run both commands. StickyMD itself disables
the picker. The stock winit probe records keys and Ime events with a fixed rect.
A timed hold does not prove that the picker appeared. Confirm actual accent selection
in the native trace or leave it for the owner.

```sh
python3 -B macos/run.py client accent
python3 -B macos/run.py winit accent
```

Use app.log for ordering and ranges. Check driver.log for source and capture status.
Review the exact saved note and undo's intermediate save. Reserve images for two
independent D64 judges. Escalate disagreement to the owner. Regenerate raw checksums
after the sampler stops and all receipts have been collected.
