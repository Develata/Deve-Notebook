# UI spike results (in progress)

The original spike ran on a MacBook Pro arm64 with macOS 27.2. The D65 host now runs 27.3. See [SPEC](../SPEC.md) and git-ignored `results/raw/`.

## S — StickyMD stack (M3/M4 at `1fb1894`, M1/M2 probe at `7264efc`)

| Metric | Result | Status |
|---|---|---|
| M3 footprint, empty note, 6 s after launch | 43 MB (peak 44 MB); `ps` RSS 92 MB | verified |
| M3 footprint, doc-100k loaded, 5–8 s after launch | 44 / 52 / 45 MB over 3 launches (peak = same); RSS 103–117 MB | verified |
| M4 size | stripped binary 9.6 MB; `.app` 9.1 MB on disk (no extra assets; fonts from the system) | verified |
| M1 IME · VM | Not run: the IME call survey moves to 6a's interface design (D68). Guest reachable since 2026-12-17 evening. [Access log](raw/preflight.log) · [binary SHA-256](raw/ARTIFACTS.sha256) | SKIPPED (D68) |
| M2 latency · VM | Not run: rehearsal only, no M2 data (D68). Latency is verified at 6a's acceptance on Deve's own editor. [Host load](raw/host-load.tsv) · [binary SHA-256](raw/ARTIFACTS.sha256) | SKIPPED (D68) |
| M5 RaTeX | built in (native math preview, StickyMD feature); in-app check pending | — |

## S — macOS desktop input, D64/D65 (2026-12-17)

**VM BLOCKED.** No guest GUI session was reached. No real input was posted, no screenshot
was captured, and no latency percentile or IME call sequence is available. Leave both
gates open. The host campaign is a separate step even if VM p99 is below the limit.

**Update, 2026-12-17 evening: rehearsal only, then stopped by D68.**

- **Transport resolved.** SSH from the agent's own process tree stays blocked by the host's
  Local Network privacy control (the shell descends from the Claude app). Run from
  Terminal.app, which holds the grant, the runner reaches the clone with the existing key.
- **Guest preflight RAN PASS** (`raw/probe-check-preflight-1797508468343117000/`): macOS 27.2
  (26B123), VirtualMac2,1, 4 vCPU, 8 GiB; 1024×768 points at scale 2.00, max 60 FPS;
  AX 1, PostEvent 1, screen capture 1; source `com.apple.keylayout.ABC`; ABC and
  Pinyin – Simplified (`com.apple.inputmethod.SCIM.ITABC`) enabled. Transferred inputs verified.
- **Rehearsal RAN PASS, not M2 data.** Trial receipts `raw/trial-S-{typing,wheel,idle}-*`
  pass `analyze.py`'s per-receipt checks: saved bytes, event counts (120/120/10), clock
  order and offset, viewport advance for the wheel. They ran under a host 1-minute load
  of 12–46, so their latencies are not reported.
- **D68 (owner).** No performance measurement before the editor exists: the recorded
  campaign was stopped before its first round (zero `record-S-*` receipts). The IME call
  survey moves to 6a's interface design; latency is verified once at 6a's acceptance on
  Deve's own editor. The clone `deve-probe` is stopped and kept.
- **Host load log.** `raw/host-load.tsv` also holds the evening's samples (19:56–20:47 UTC+8).
  A second sampler, started by mistake, overlapped for about a minute around 20:23; no
  gate decision used that window.
- **Evidence.** `raw/SHA256SUMS` is regenerated over every raw file. The evening's evidence
  is archived in `target/deve-probe-step2-d68.tar.gz` (SHA-256
  `f985bdfdaf57776636560980b89226e50a13b3993bf997bbd8c0eadae647b5a4`), beside the
  earlier `target/deve-probe-step2.tar.gz`.

### Identity and environment

| Scope | Observed evidence |
|---|---|
| Notebook / StickyMD | `914508194c97892cc2e032e47e5f5c8175146dce` / `7264efc68b994d59d3f0671571b5f629ee2f21ec`, winit 0.30.13. See `raw/source.log`. Historical S M3/M4 above used `1fb1894`. |
| VM M2 package, all three cases | SHA-256 `49b7713b61ca557f0cbfd223f665a42d702cbabf6e57a3a6bad07c18be1626b9` · `raw/build.log`, `raw/ARTIFACTS.sha256` |
| VM M1 trace package | SHA-256 `eea1a0339cbac648f5407528907bc8d4ddbd36bdebc3aae56cdf1389ba5b2bce` · `raw/build-ime.log`, `raw/ARTIFACTS.sha256` |
| Host | Mac18,1, Apple M6, 12 CPUs, 32 GiB, macOS **27.3** 26C62 arm64 (SPEC recorded 27.2). Rust 1.97.1, clang 21, Python 3.13.18. AppKit binaries rebuilt for minimum 27.0 after checking LC_BUILD_VERSION. See `raw/deployment.log`. |
| VM | Tart 2.41.1, `tart clone mac-test deve-probe`, headless, no audio or clipboard sharing. Configured 4 vCPU, 8192 MiB, 50 GB, display setting 1024×768. Guest 27.2 from handoff only. Live guest OS, effective pixels, scale, refresh rate, source, AX/PostEvent, capture privileges and backend unverified. Clone **suspended**, original stopped. See `raw/vm-end.log` final read. |
| Transport | `raw/preflight.log` shows matching Tart and ARP address, SSH exit 255 before authentication, `No route to host`. `raw/guest-agent.log` shows a failed control-socket connection. No guest receipt. A host Local Network restriction is plausible given StickyMD's 2026-11-10 report (line 149). The cause was not established. |
| Host load | `raw/host-load.tsv` contains Unix time and 1/5/15-minute load every ~2 s, 05:56:13–06:05:35 UTC+8. All 280 one-minute readings were ≥8.014 (max 20.252), including build activity. Zero qualifying two-minute windows below 4. |

**RAN PASS** for source and offline checks only. `raw/exports.log` verifies both exports
against all 1,243 files in the pinned Git archive and reproduces both patches byte for byte.
The M2 delta is exactly `apps/stickymd-mac/src/platform/macos/input_latency.rs`.
The local monitor adds wheel events, preserves key timestamps, labels the two kinds in
format v5 and returns each original event. Editing, scrolling and rendering are unchanged.
M1 separately traces all winit Ime events, current document selection in bytes and both
physical cursor-area call sites in desktop shell `handler.rs` and `presentation.rs`.
No M1 logging enters the M2 build. Both packages use the spike's Release overrides and
`target/stickymd`. Both signatures verified. SHA-256s identify built artifacts only.

### M2 · VM · Source

| VM workload | VM recorded / planned | VM queue | VM wait | VM draw | VM seen→present | VM event→present | VM status |
|---|---:|---|---|---|---|---|---|
| Typing at scalar 50,000 | 0 / 3 × 120 | — | — | — | — | — | SKIPPED (D68) |
| Wheel | 0 / 3 × 120 | — | — | — | — | — | SKIPPED (D68) |
| First key after ≥3 s idle | 0 / 3 × 10 | — | — | — | — | — | SKIPPED (D68) |

Every dash means p50/p95/p99/max unavailable. The frozen comparison is p99 ≤16.7 ms
for each sustained workload separately. Idle is descriptive. Neither comparison is possible.
The original host test is **NOT TESTED**. The VM would inform 6b but cannot close M2.

Planned method ([runner](../macos/README.md), unverified in guest):

- `stickymd-smoke mac-latency` fixes its own byte-sized fixtures, types at EOF and
  expects an x-free document. The equivalent driver posts virtual keys, uses the unique
  case-insensitive `te-feat-03` match, collapses to its end and advances 57 graphemes
  outside the timed window. The required saved result is exactly the UTF-8 prefix
  of length 86,809, the injected x bytes and the original suffix. The frozen corpus
  has 100,000 scalars, 166,526 bytes and 175 x characters.
- VM typing and wheel use 40 ms deadlines. The wheel targets the window centre, one
  line down per event. After flush, check that the selected prefix there matches the
  corpus and ends beyond the midpoint, and that the saved file is unchanged. This
  endpoint check alone cannot prove the viewport moved for each individual step.
- VM queue = NSEvent timestamp → main-thread observation, wait = observation → first
  subsequent draw start, draw = start → present return. Start is present minus drawn
  duration. Sum per sample before computing nearest-rank percentiles. Shared frames
  remain counted. No compositor or physical scanout timing. Preserve drops, missing
  frames, out-of-order events, clock offsets, late sends and save failures.
- **RAN PASS** for the offline analysis only. Seven tests include rejection cases.
  Historical v4 differential replay matched the reference clock offsets and all four
  stage distributions for 24 IOSurface runs, 1,560 keys and eight pooled groups.
  The initial parser rejected the historical stderr trailer. The replay now separates
  it before parsing. See `raw/replay.log` and `raw/verification.log`. Historical
  end-of-document samples are excluded from this campaign.

### M1 and native ranges · VM · SKIPPED (D68), survey moved to 6a design

All rows are **BLOCKED** by transport. Both native calls and winit deliveries are
**NOT TESTED**. No guest note saves, text commits, preedit movement, selection changes, undo, rects or
candidate positions were observed inside the guest. The following lists capture targets,
with no visual judgement. D64 requires two independent judges on the same evidence.

| VM case | Input and expected capture | Objective evidence still needed |
|---|---|---|
| Compose and commit | nihao, image during preedit, Space | Actual source, inline preedit, one 你好 commit and one saved insertion |
| Cancel | Image before Esc | No commit, byte-identical note |
| Selection | Select old on the final line, image during composition | Original target, replacement once, prefix unchanged |
| Undo | Image before Space, save and press ⌘Z once | Committed file followed by exact original |
| Arrow keys and Backspace | Images before Left/Right and after Backspace, restore o | In-preedit byte cursor movement and shortening, no stray edits |
| Unicode | Select the final line, image during nihao | Native UTF-16 vs document bytes, preedit-relative bytes and full saved text |
| Accent | ABC, hold e, capture picker, choose 2 | Native insert/mark replacement ranges and actual selection vs stock winit keys and Ime |
| Prepared negative control | Native client offsets the returned rect 380 pt right and 180 pt down | A visibly distant candidate window with the same inline caret. Control implemented, screenshot missing. |

**Source evidence, not a guest trace.** In winit 0.30.13
`src/platform_impl/macos/view.rs:262–420`, selectedRange returns the absent sentinel,
attributedSubstring returns nil, and firstRect uses the supplied cursor area. Both
setMarkedText and insertText ignore replacementRange. Preedit can express a temporary
string and its internal UTF-8 selection. Commit carries only text. Neither conveys
an explicit document replacement interval. For an enabled, non-control insert with
marked text, winit queues empty Preedit before Commit. Unmark can also produce empty
Preedit. An insert without marked text does not take that Commit branch. StickyMD
disables the accent picker in process (`app.rs:97–110`), hence the separate stock
manual probe. Which real calls supply finite ranges, and whether press-and-hold
works by injection, remain unknown. NSTextView and winit may elicit different calls.

**RAN PASS** for host Foundation fixture arithmetic only (`raw/units.log`).
The fixture is `中a😀be\u{301}文\na😀be\u{301}中` with a decomposed acute.
The final line spans scalars [8,14), UTF-16 [9,16) and UTF-8 [16,28).
The emoji occupies UTF-16 [10,12) and UTF-8 [17,21). The boundary at UTF-16 14 /
byte 23 splits e from its accent. Winit clamps the two relative endpoints to the
marked string's UTF-16 length and counts UTF-8 prefix bytes. This works at valid
scalar boundaries by construction. Surrogate interiors require separate validation.
A document selection cannot be recovered from those relative offsets. Actual conversion
during Pinyin is **NOT TESTED**.

**Implication for 6a (inference).** Keep the composition target and its baseline,
the internal marked-text selection and an optional native replacement range distinct.
Preserve the difference between absent and explicit empty ranges. Do not discard the
target solely on empty Preedit before a possible Commit. Group replacement and commit
in one undoable edit. Validate native boundaries against the right snapshot. Decide
on a supplemental AppKit bridge after real traces. No interface decision is frozen here.

### Human prerequisites and one-minute check

Item 1 is resolved: run the runner from Terminal.app (see the evening update above).
Items 2–3 apply when 6a's interface design resumes the IME survey (D68).

1. On the host check System Settings → Privacy & Security → Local Network for the
   application running Codex. If already enabled, confirm direct SSH connectivity to
   the clone and that Remote Login is on inside it. Recheck via the linked runner.
   Avoid changes to mac-test. Do not route around TCC.
2. Resume only deve-probe. Confirm its admin desktop is unlocked. If missing, enable
   ABC and Pinyin – Simplified in Keyboard → Text Input → Edit. If guest preflight
   reports missing access, grant the indicated SSH responsible process
   (historically `/usr/libexec/sshd-keygen-wrapper`) Device Control and Data Access /
   Accessibility and Screen & System Audio Recording for capture. Grant Input
   Monitoring only if actually required. Restart the affected guest session and recheck.
3. With the trace build ready in the clone, spend about one minute on nihao → Space,
   nihao → Esc, then select old → nihao → Space → save → one ⌘Z. Repeat on the
   Unicode line. Type nihao, Left, Right, Backspace, o, Space. Preserve the
   precommit screenshots, saved files, Ime events and every rect. Repeat with the
   native client, then use ABC for the accent probe and Pinyin for the bad control.
   Human review of preedit and candidate placement remains separate.

### Retention before removing the worktree

Preserve `target/deve-probe-step2.tar.gz` and `target/deve-probe-step2-d68.tar.gz` outside this worktree before removal.
It contains the following ignored evidence plus the scripts, patches, corpus, SPEC
and report. The archive is the portable copy of these files. Build caches and exported
sources can be regenerated. Paths below are relative to `experiments/ui-spike`.

```text
results/raw/SHA256SUMS
results/raw/ARTIFACTS.sha256
results/raw/build.log
results/raw/build-ime.log
results/raw/build-winit.log
results/raw/deployment.log
results/raw/exports.log
results/raw/guest-agent.log
results/raw/host-check.log
results/raw/host-load.tsv
results/raw/preflight.log
results/raw/probe-check-preflight-1797458482459482000/expected.sha256
results/raw/probe-check-preflight-1797458482459482000/transport.log
results/raw/probe-check-preflight-1797458723938731000/expected.sha256
results/raw/probe-check-preflight-1797458723938731000/transport.log
results/raw/replay.log
results/raw/retry.log
results/raw/source.log
results/raw/units.log
results/raw/verification.log
results/raw/vm-end.log
target/apps/S/StickyMD.app/Contents/Info.plist
target/apps/S/StickyMD.app/Contents/MacOS/StickyMD
target/apps/S/StickyMD.app/Contents/_CodeSignature/CodeResources
target/apps/S/stickymd-smoke
target/apps/IME/StickyMD.app/Contents/Info.plist
target/apps/IME/StickyMD.app/Contents/MacOS/StickyMD
target/apps/IME/StickyMD.app/Contents/_CodeSignature/CodeResources
target/driver
target/client
target/manual/release/manual_probe
```

Verify from the spike root with `shasum -a 256 -c results/raw/ARTIFACTS.sha256`
and `(cd results/raw && shasum -a 256 -c SHA256SUMS)`.

## D — Dioxus Native 0.7.10 / blitz 0.2.4 (stopped early by owner decision D16; details: `../dioxus-proto/README.md`)

| Metric | Result | Status |
|---|---|---|
| Built-in `<textarea>` with doc-100k | loads and accepts typing; whole text copied and whole document re-laid out per keystroke; no scroll-to-caret; text overflows its box | verified |
| CJK glyphs in textarea | rendered as empty boxes: blitz-dom ignores `font-family` for textarea, and fontique 0.6 finds no CJK fallback on this macOS | verified |
| M1 IME | preedit/commit events arrive, but blitz 0.2 never sets the IME cursor area → candidate window cannot follow the caret; 0.3 beta sets it once per focus with the whole box (source only) | fail on 0.7.10 (verified); 0.3 not run |
| M5 RaTeX | `ratex-svg` → `data:` URI image renders all 6 formulas (≈1–2 ms total) | verified |
| M2 latency | not measured (Accessibility/PostEvent off); self-posted-key smoke only: 30.7 ms p50 / 93.6 ms p99 — not comparable | — |
| M3 footprint, GPU build, idle with doc-100k | 382 MB (257 MB graphics), single reading | verified, n=1 |
| M4 stripped binary | GPU 18.2 MB, CPU 14.5 MB, WebView 7.5 MB (pre final CSS change) | verified |

Against the frozen decision rule: Blitz's built-in editing fails rule 1 (M1), and the GPU build's footprint (382 MB vs S 44–52 MB) fails rule 2 by a wide margin. Owner chose the self-drawn stack (D16) before the full campaign; the remaining D measurements were not run.

## M7 — Android IME (source/issue reading, no device run yet; notes: `../notes/android-ime.md`)

- Stock winit (0.30.13 and 0.31.0-beta.4) on Android shows/hides the soft keyboard but never emits `Ime::Preedit/Commit`; android-activity `TextEvent`s are dropped with a `warn!`. Upstream fixes (#4451, #4459, #4736, #4837) are open, GameActivity-only. — verified (source)
- Blitz / dioxus-native 0.8 alpha builds on Android (NativeActivity) with ASCII-level key events only; 7 IME PRs unmerged. 0.7.x does not claim Android. — verified (source/PRs)
- Consequence: **CJK input on Android is in-house work for both S and D.** Paths: (A) GameActivity + polling `AndroidApp::text_input_state()` beside stock winit, ~1 week to demo (inferred); (B) own Java `InputConnection` via embedded dex (Slint/Makepad pattern; Slint's Java is GPL — design reference only, Makepad MIT), ~2–3 weeks to Gboard/Sogou quality (inferred). cosmic-text has no preedit concept.
- Desktop: Windows via IMM32 (TSF missing, winit #4843); Wayland text-input-v3 works; X11 XIM fragile (#4839, #4777, #4525). — verified (issues)
- All-Rust Android (notes §4): NDK r30 has no composition API (only show/hide soft input); ART's JNI `DefineClass` is a no-op, so a dex is unavoidable. Smallest piece: ~2.6 KB dex with two classes (a `View` subclass and a class implementing `InputConnection`, all methods `native`), generated by the pure-Rust `smali` 0.6.2 crate with no JDK and loaded via `InMemoryDexClassLoader` (API 26+). Zero-bytecode alternative: a hidden JNI-created `EditText` polled from Rust (AOSP source only). Gradle-free APK packaging exists in pure Rust (xbuild's `apk` crate, stalled since 2025-08; newer `rust-apk`/`apksig-rs` are weeks old); otherwise `apksigner` needs Java. Estimate ≈3 weeks (2.5–4) — inferred. Unverified on device: ART accepting all-native overrides, dex version 039 on API 26/27, real IME call sequences.
- Next: ~1-day device spike logging Gboard Pinyin's `setComposingText`/`commitText`/`finishComposingText` sequence on the owner's phone.

Side finding (not a spike metric): 1 of 4 launches crashed with SIGSEGV during shutdown after SIGTERM (`objc_release` from `-[NSThemeFrame dealloc]` while popping an autorelease pool; crash report `StickyMD-2026-11-18-231008.ips`). The note was already saved intact. Not reproduced in the next 2 runs. The owner may have closed that window by hand at about the same moment, so the likely trigger is a manual close racing the SIGTERM shutdown; the footprint sample (taken before the kill) is unaffected. Built with the spike's profile overrides (`panic=unwind`, `lto=thin`), not StickyMD's own release profile.
