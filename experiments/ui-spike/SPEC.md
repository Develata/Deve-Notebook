# Native UI stack spike — spec (frozen 2026-11-18, before any measurement)

Purpose: inform the native-client foundation choice (decision log D7, D14, O2b). Not a gate: the owner is fine with building the native client ourselves over time.

## Candidates

| ID | Stack | How it is measured |
|---|---|---|
| S | StickyMD self-drawn stack (winit + softbuffer + tiny-skia + cosmic-text + comrak + ratex) | StickyMD `1fb1894` (branch `feat/phase-17-copy-notices`, the checkout's HEAD at build time; `fc97e83` was HEAD when this spec was drafted) built fresh by `scripts/build-stickymd.sh` with `CARGO_TARGET_DIR=experiments/ui-spike/target/stickymd`; StickyMD repo is never edited. No file tree (gap recorded; tree cost estimated separately). |
| D-gpu | Dioxus Native, Blitz with Vello (wgpu) | `experiments/ui-spike/dioxus-proto`, dioxus `=0.7.10` first. Any "Blitz can't do X" must be retested on dioxus `0.8.0-alpha.3` / blitz `0.3.0-beta.4` before it is recorded. |
| D-cpu | Same tree, Blitz with `anyrender-vello-cpu` | Same crate, feature switch (0.8 line if 0.7 cannot switch). |
| D-webview | Same component tree on Dioxus desktop (system WebView) | Memory baseline for the "lighter than WebView" claim only. |
| D-web | Same tree compiled to wasm/DOM | wasm size; share of code common to native and web. |

## Shared inputs

- Document: `corpus/doc-100k.md` — exactly 100,000 chars of real Markdown from this repo's most Chinese-heavy docs (29,723 CJK chars, ≈30% of chars / ≈46% of display width; 2,513 lines; longest line 2,093 chars), ending with a `$$…$$` math section.
- Formulas: `corpus/formulas.txt` (6 display formulas: integral, LDP rate function, matrix inverse, binomial sum, indicator expectation).
- Release builds, same profile settings for every candidate (`opt-level=3`, `lto="thin"`, `codegen-units=1`, `strip=true`, `panic="unwind"`).
- Host: this MacBook Pro (arm64, macOS 27.2). Windows/Linux: unverified here; a self-logging build plus checklist is delivered instead. Android: winit Android IME support assessed from source/issues; device/emulator runs only if the owner authorizes the multi-GB SDK install.

## Metrics

- **M1 IME (CJK composition).** Log `Ime::Enabled/Preedit/Commit/Disabled` events and every `set_ime_cursor_area` rect. PASS needs: real composition through the macOS Pinyin input source (not paste, not synthetic Unicode injection), preedit shown inline at the caret, candidate window at the caret, committed text inserted once. If real composition cannot be driven automatically → "NEEDS MANUAL CHECK" (one-minute checklist), never PASS.
- **M2 Latency on the 100k doc.** In-app timestamps: key event received → first frame drawing started after it → `present` returned. Cases: typing `x` in the middle of the document (≥120 keys at 40 ms) and scrolling (≥120 wheel steps). Report p50/p99 of event→present. Prefer StickyMD's existing `stickymd-smoke mac-latency` protocol (`STICKYMD_DIAGNOSTIC_INPUT_LATENCY` recorder + CGEvent typing) for both stacks so numbers are comparable; otherwise an equivalent injector, documented.
- **M3 Memory.** `footprint -p <pid>` (phys_footprint) and `vmmap --summary` at: idle with empty doc; 100k doc loaded; after M2. Not `ps` RSS (undercounts GPU allocations).
- **M4 Size.** Stripped release binary, and the bundled `.app` (including fonts/assets).
- **M5 RaTeX.** All 6 formulas render correctly inside the app; record the integration path (native glyph drawing vs SVG via `ratex-svg` vs other) and its cost.
- **M6 Web reuse (Dioxus only).** wasm size (gzip), and lines shared unchanged between native and web builds vs platform-specific lines.
- **M7 Android.** Soft keyboard + IME via winit's Android backend: what works per source/issues; device result if authorized.
- **Effort.** Lines of code and agent time for each prototype, especially the file tree and the editor.

## Decision rule (fixed before numbers)

1. **Editor.** A stack's built-in editing "passes" if M1 passes and M2 p99 event→present ≤ 16.7 ms for both typing and scrolling on the 100k doc. If Blitz's built-in editing fails, the editor is custom-built in either option, and Dioxus's value reduces to app chrome + web reuse — record that explicitly.
2. **Chrome framework.** Dioxus Native is acceptable for app chrome only if its best renderer (D-gpu or D-cpu) has M3 footprint with the 100k doc ≤ 2× S and below D-webview, and M4 bundle ≤ 3× S.
3. **Maturity.** A blocker that needs patching framework internals (beyond adding instrumentation) counts against Dioxus.
4. **Ties go to the self-drawn stack** (owner preference, D14).

## Out of scope

Any change to the main workspace; any change to the StickyMD repo; production-quality UI.
