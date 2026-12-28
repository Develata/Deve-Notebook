# Handoff: desktop input probe, step 1 — map the roadmap's questions to StickyMD's existing evidence

> Historical record. For current scope and status see [work/6b.md](../../work/6b.md).

## Goal

Deve-Notebook's roadmap has a desktop input probe that must finish before Phase 6a freezes its composition (IME) interface. The owner decided (D64, 2026-12-17) that the probe first maps its questions to the evidence StickyMD already has, and only then fills the gaps. The roadmap's earlier note that StickyMD's IME and latency were untested dates from 2026-11-19 and is out of date. This step is read-only research: produce the map and the list of gaps, so the owner can decide what step 2 measures.

## Context

- Deve-Notebook: `~/gitclone/Deve-Notebook` at `7a7bca57c`. Read:
  - `docs/roadmap.md`, "输入探针" and "Phase 6" (the questions and gates);
  - `docs/architecture.md` §9 (composition protocol, platform gaps);
  - `docs/adr/0020-self-drawn-native-clients.md` and `docs/adr/0021-live-render-editor-mode.md` (the editor gates: real Pinyin composition, p99 event-to-present ≤ 16.7 ms on a 100k-character document, typing and scrolling, live and source modes);
  - `docs/research/2026-11-18-decision-log.md`, D16, D20, D21, D22, D64.
- StickyMD: `~/gitclone/StickyMD` at `7264efc` (read-only; another project, do not modify). Start from:
  - `docs/plan/07_editor_and_ime.md`;
  - `docs/plan/11_testing_and_release.md` (G4-06, Phase 16, the acceptance matrix);
  - `docs/acceptance-cases/` (phase-14, phase-16, phase-18 and others that mention IME, latency or rendering);
  - `docs/report/` (performance, IME automation design, phase reports);
  - `experiments/macos-probes/`;
  - the IME and rendering code under `crates/` and `apps/` as needed.

## Questions to answer, each with the evidence's path and what it actually shows

1. **Real Pinyin composition** on Windows, macOS and Linux (Wayland, X11): which IMEs, which operations (composition, commit, cancel, selection replace, undo, search), automated or manual, on which build and date, passed or not.
2. **Candidate window position:** observed where and how (manual, screenshot, automated geometry).
3. **Latency:** any event-to-present measurement for typing and scrolling; document sizes; percentiles; source, split, preview modes; machine; how measured. Is there anything at 100k characters and p99?
4. **Known gaps:** winit 0.30.x limits (for example `replacementRange` on macOS, `DeleteSurroundingText` on Wayland, IMM32 versus TSF on Windows), and how StickyMD handled them.
5. **What this means for Deve's composition protocol** (architecture §9): which semantics the evidence already supports, and which remain unverified.

## Scope and constraints

- Read only. Do not modify either repository; do not build, run tests, or start apps. No commit, push or destructive operation.
- Distinguish what the evidence shows, what you infer, and what is unverified. Cite file paths and line numbers. Do not count a document that only plans a test as evidence that it ran.
- Write the report in Chinese.

## Report back

A table "roadmap question → StickyMD evidence (path, date, mode, result) → gap", then the list of gaps with a proposed step-2 measurement for each (platform, method, pass criterion, whether it needs the owner's hands or devices), and the open questions for the owner.
