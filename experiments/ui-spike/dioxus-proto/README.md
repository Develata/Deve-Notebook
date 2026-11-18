# Dioxus side of the native-UI spike — status at stop (2026-11-18)

**Stopped early by owner decision:** the native client goes self-drawn and Dioxus Native will not be adopted. This file records what was built and found up to that point. No measurement campaign was run.

Tags: **[V]** = verified (I ran it or read it in source). **[I]** = inferred, not run.

## Versions

- dioxus `=0.7.10` (matches the installed `dx` 0.7.10). It resolves to blitz-dom 0.2.4, blitz-shell 0.2.3, blitz-paint 0.2.1, parley/fontique 0.6, winit 0.30.13, anyrender 0.6.2, anyrender_vello 0.6.2 (vello 0.6 / wgpu 26) and anyrender_vello_cpu 0.8.1 (vello_cpu 0.0.4, softbuffer). [V]
- ratex-parser / ratex-layout / ratex-svg `=0.1.16`, with `ratex-svg` features `standalone` and `embed-fonts`. [V]
- The 0.8 line (dioxus `=0.8.0-alpha.3`, blitz `=0.3.0-beta.4`) was fetched and its source read. `v08/` holds only a fetch manifest; that line was **never built or run**.

## Layout and commands

Standalone crate with an empty `[workspace]` table. It is not part of the root workspace. All builds use `CARGO_TARGET_DIR=experiments/ui-spike/target/dioxus` (`build.sh` sets it).

| Variant | Command | Notes |
|---|---|---|
| D-gpu | `./build.sh gpu` | Builds `cargo build --locked --release --features native` and hand-rolls `artifacts/SpikeDioxusGpu.app`. |
| D-cpu | `./build.sh cpu` | Same with `--features native-cpu`, giving `artifacts/SpikeDioxusCpu.app`. |
| D-webview | `./build.sh desktop` | Runs `dx bundle --desktop --release --features desktop --package-types macos`, giving `artifacts/SpikeDioxusWebView.app`. |
| D-web | `./build.sh web` | Runs `dx build --web --release --features web`. **Never run** (see "Not done"). |
| diagnostic | `cargo build --release --features native,snapshot` | Same as D-gpu plus SIGUSR2 → PNG snapshot. Not for measurement. |

- **Executable name:** each native `.app` is hand-rolled with its executable at `Contents/MacOS/StickyMD`, because `stickymd-smoke`'s `fixture.rs` hard-codes that path. `dx` 0.7.10 does not know this crate's own `native` feature.
- **Release profile:** follows the SPEC (opt 3, thin LTO, codegen-units 1, strip, panic=unwind).

### Runtime switches (native builds)

| Variable | Effect |
|---|---|
| `STICKYMD_DIAGNOSTIC_INPUT_LATENCY=<file>` | Turns on the latency recorder. SIGUSR1 writes the file. |
| `SPIKE_RECORD_SCROLL=1` | Also records scroll-wheel NSEvents as `key` lines. |
| `SPIKE_IME_LOG=<file>` | Logs winit `Ime` events. |
| `SPIKE_CARET=end` (default), `start`, `down:N` | Where the caret starts. |
| `SPIKE_WINDOW=WxH` | Logical window size; default 1100x760. |
| `SPIKE_SELFTEST=keys:N:ms` or `scroll:N:ms[:lines]` | Permission-free self-injection through `-[NSApp postEvent:]`, plus `SPIKE_SELFTEST_OUT`. |
| `SPIKE_SNAPSHOT=<png>` | Snapshot path; `snapshot` feature only. |

## Architecture (no vendored patches)

- **Shared tree:** one component tree (`src/app.rs`, `src/formulas.rs`) shared unchanged by all builds: a file tree of `git ls-files docs` minus `overview/` and `report/` (193 files plus their directories, collapsible and selectable), a formula strip, and the framework's own `<textarea>` with `value` set once (uncontrolled).
- **Own launcher:** the native builds use their own launcher (`src/native/mod.rs`) instead of `dioxus::launch`, so the renderer type can be switched by a cargo feature. In 0.7.10, `dioxus-native` hard-codes Vello/wgpu except on the iOS simulator. [V, source: `dioxus-native-0.7.10/src/dioxus_renderer.rs`]
- **Deviations from stock `launch_cfg`:**
  - no tokio runtime and no `blitz-net` (a `data:`-only net provider instead)
  - no accesskit, no hot-reload, no `blitz-html`, no file dialog
  - no document/history contexts

  These lower memory and size relative to a stock dioxus-native app.
- **Instrumentation wraps blitz-shell's own `BlitzApplication` in an outer `ApplicationHandler`** (`src/native/shell.rs`). **No crate was vendored or patched.** [V]
  - Key and wheel timestamps come from an NSEvent local monitor, ported unchanged from StickyMD's `input_latency.rs`. The output format is `stickymd-input-latency 4`; SIGUSR1 is delivered through a GCD signal source on the main queue. [V]
  - Frames: `drawn` runs from the start of Blitz's `RedrawRequested` handling (style + layout + paint + render) to its return. For Vello/wgpu, the return comes after `present` **and** `device.poll(Wait)`, so it covers GPU completion. For softbuffer it is after `present`. [V, source: `anyrender_vello-0.6.2/src/window_renderer.rs:193-232`, `softbuffer_window_renderer-0.1.0/src/lib.rs:84-122`]
  - The `presenter a b c d` line has no StickyMD presenter behind it. It means frames recorded / redraws skipped while the renderer was inactive / surface creations / 0. [V]
- **App-level behaviours** that the harness needs:
  - Focus `#editor` and put the caret at the end after the first frame. This uses a synthetic Cmd+End through Blitz's public `handle_ui_event`.
  - Map Cmd+Down/Up to Cmd+End/Home. blitz-dom 0.2.4 treats Cmd+Down as a one-line move. [V, `blitz-dom-0.2.4/src/events/keyboard.rs`]
  - Load `<dir of .app>/note/note.md` when it exists, using the same rule as StickyMD's `program_dir_of`.
  - On SIGTERM, save the editor text atomically and exit 0.

## Findings

### Built-in textarea with the 100k document (dioxus 0.7.10 / blitz 0.2.4)

- **Loading and editing:** the 100,000-char corpus loads into `<textarea>` and edits. [V]
  - Snapshots show the text rendered and the caret placed at the end. Keys were posted through AppKit's own queue (`SPIKE_SELFTEST`).
  - In a harness-style fixture (≈100 KiB note beside the binary, 40 keys, then SIGTERM), the saved note was exactly the original plus 40 `x` and the exit status was 0.
- **CJK renders as tofu (□) inside the textarea.** [V, snapshot `results/raw/dioxus-smoke/snap2.png`] There are two independent causes, both in framework internals:
  1. `create_text_editor` copies only FontSize, LineHeight and Brush from CSS into the parley editor, so the textarea ignores `font-family`. [V, `blitz-dom-0.2.4/src/layout/construct.rs:532-558`]
  2. fontique 0.6 indexes only `*/Library/Fonts/`, but on this macOS PingFang lives under `/System/Library/AssetsV2/…`. CoreText fallback returns "PingFang SC", which fontique cannot resolve, so there is no CJK fallback at all. [V, `fontique-0.6.0/src/backend/coretext.rs:34-73`, plus `find` on disk]
  - Ordinary elements work around it by naming a scanned font: the status bar with `"Hiragino Sans GB"` renders CJK correctly. [V] The textarea cannot, because of cause 1.
  - Fixing this needs a patch to blitz-dom internals, which counts against Dioxus under decision rule 3. 0.3.0-beta.4 applies FontFamily to the editor and fontique 0.12 enumerates fonts via CoreText, so both look fixed there. [I, source only, not run]
- **No scroll-to-caret:** the textarea does not scroll to the caret. With the caret at the end, the view stays at the top. Text also overflows the textarea's box into the status bar below it. [V, snapshots]
- **Per-keystroke cost (source):**
  - every keystroke clones the full editor text into the `input` event (`raw_text().to_string()`)
  - parley's `PlainEditor` re-lays out the whole text on every edit
  - blitz-dom prints `Sent ime event to N` to stdout on every IME event

  [V, `events/keyboard.rs`, `events/ime.rs`]
- **Latency smoke check only** (self-injected through `NSApp postEvent`, which bypasses the WindowServer, so the queue stage is **not** comparable; D-gpu, 1100x760 @2x): [V]

  | Case | Keys | p50 total | p99 total | Draw p50 |
  |---|---|---|---|---|
  | 100k corpus | 60 | 30.7 ms | 93.6 ms | 14.2 ms |
  | ≈100 KiB harness-style note | 40 | 25.3 ms | 33.3 ms | 13.0 ms |

  In both runs every key paired with a frame. These are smoke numbers, not M2 results.

### IME (M1)

- **IME events reach the app (0.7.10):** composition events arrived through winit and Blitz on 0.7.10. During an early run, keystrokes typed through the macOS Pinyin source landed in the app window, which had taken focus on launch. The log recorded `Enabled`, `Preedit "h"/"ha"/"hai"` (with cursor positions), `Commit "hai"` and `Preedit ""`. [V, `results/raw/dioxus-smoke/ime.log`]
  - This was not a planned M1 run. Inline preedit display and the commit's effect on the text were not checked visually.
  - blitz-dom 0.2.4 does handle Preedit (parley `set_compose`) and Commit. [V, source]
- **No candidate-window positioning (0.7.10):** blitz-shell 0.2.3 never calls `set_ime_cursor_area`; the whole crate plus blitz-dom 0.2.4 and dioxus-native(-dom) 0.7.10 were grepped. Only `set_ime_allowed(true)` is called, once at window creation. So the candidate window cannot follow the caret, and M1 fails on 0.7.10. [V, source]
- **0.3.0-beta.4 only sets the area on focus:** it calls `set_ime_cursor_area` only from `Node::focus`, with the **textarea's whole content box** and not the caret rectangle. So the candidate window would sit at the textarea origin, not at the caret. [I, source `blitz-dom-0.3.0-beta.4/src/node/node.rs:722-738`, not run]
- **M1 overall:** NEEDS MANUAL CHECK. It cannot pass on 0.7.10 because no cursor area is ever set.

### Formulas / RaTeX (M5)

- **Pipeline:** RaTeX 0.1.16 renders all 6 formulas to self-contained SVG, with glyphs as outline paths from the embedded KaTeX fonts. Each becomes a `data:image/svg+xml;base64` `<img>`. Blitz shows them through blitz-shell's `DataUriNetProvider` (feature `data-uri`) and usvg. [V, snapshot `snap2.png`] All 6 look correct, including the matrix, `\binom`, `\mathbb{E}` and `\mathbf{1}`.
- **Cost:** parse, layout and SVG generation for all 6 took 1.2–2.0 ms at startup. [V, stderr]
- **Sizing gotcha:** ratex-svg sets `width`/`height` in `pt`. Without an explicit CSS height, Blitz laid the strip out at roughly half the window height. With `height: 40px` it is correct. [V]

### CPU renderer

- **0.7.10:** the CPU renderer is not selectable through `dioxus-native`, but `anyrender_vello_cpu` 0.8.1 (softbuffer) plugs straight into blitz-shell's generic `BlitzApplication<R>`. It builds as `SpikeDioxusCpu.app` [V] but **was not launched or inspected**.
  - Its softbuffer path allocates a fresh full-frame RGBA `Vec` on every frame and then converts it per pixel. [V, source]
- **0.8.0-alpha.3:** `dioxus-native` offers `vello`, `vello-hybrid` (default), `vello-cpu` (pixels/softbuffer) and `skia` as features. [V, Cargo.toml]

### Sizes (M4, stripped release, before the last CSS edit; rebuild before quoting)

| Artifact | Size |
|---|---|
| D-gpu binary | 18,246,256 B (`.app` 17.3 MiB) [V] |
| D-cpu binary | 14,497,696 B (`.app` 13.8 MiB) [V] |
| D-webview binary (`dx bundle`) | 7,543,600 B (`.app` 7.2 MiB) [V] |
| D-web wasm | not built |

These bundles were built **before** the CSS edits for the status bar, Hiragino and the image height (`app.rs`). Rebuild with `./build.sh` before quoting any numbers.

### Memory (one incidental reading, not M3)

The first D-gpu run had the 100k document and was idle. `footprint` reported 382 MB, of which 257 MB was graphics. [V, single reading, not M3 protocol]

### LOC

| Group | Lines |
|---|---|
| Shared across all four builds (`app.rs`, `formulas.rs`) | 202 |
| Native-only (launcher, shell, recorder, signals, IME log, self-test) | 868 |
| Diagnostic-only (`snapshot.rs`) | 57 |
| Native + desktop note contract (`note.rs`) | 62 |
| `main.rs` | 34 |
| `build.sh` | 62 |

The native-only figure is mostly instrumentation and harness glue. The prototype itself (tree, editor, formulas) is about 200 shared lines.

## Not done

- **Harness runs blocked by permissions:** `stickymd-smoke mac-latency` and CGEvent injection need Accessibility and PostEvent. All four permissions (PostEvent, ListenEvent, AX, ScreenCapture) are false here (`CGPreflight*`/`AXIsProcessTrusted`). [V] The harness was not run, and the step stopped as instructed.
- **No `spike-inject`:** not written. `SPIKE_SELFTEST` covers the recorder smoke check without permissions.
- **Not run:** the scroll self-test, M2/M3 campaigns, the D-cpu launch, the D-webview launch, the web/wasm build, the wasm compatibility of `ratex-svg` `standalone`, and the 0.8.0-alpha.3 build. Only a fetch-only manifest exists in `v08/`.

## Dead ends and side effects

- **No screen capture:** `screencapture -l` and computer-use failed without Screen Recording permission. The workaround is the `snapshot` feature, which paints the live document with Blitz's own painter into Vello CPU and writes a PNG.
- **Focus stealing:** launching the app steals focus; the winit app activates on launch, and the self-test calls `activateIgnoringOtherApps`. The owner's Pinyin keystrokes once landed in the spike window. Close other input before using `SPIKE_SELFTEST`.

## Time and evidence

- **Time:** about 1 h 15 min of agent time.
- **Raw evidence:** `experiments/ui-spike/results/raw/dioxus-smoke/` (git-ignored) holds the snapshots, IME log, latency recordings and the self-test fixture.
