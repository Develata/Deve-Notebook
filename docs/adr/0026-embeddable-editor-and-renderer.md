# 0026. An independent project with an embeddable editor and renderer

- Status: Accepted (owner, 2026-12-17; decision D57)
- Date: 2026-12-17

## Context

An outside application may use Deve's editor and renderer as its base. The first candidate is MitosLoop's Whiteboard, whose side is in [MitosLoop/whiteboard#4](https://github.com/MitosLoop/whiteboard/issues/4) (private). The owner framed the relation: Deve-Notebook is a fully independent project, and the application decides at implementation time whether to use it at all. A joint study with Codex ([joint record](../research/2026-12-17-embeddable-libraries/joint-record.md)) found that a host-neutral editor helps Deve itself: the editing model, layout and source mapping are then testable without the engine, and Deve's own shells stay thin.

Until now `docs/architecture.md` §5 said that `deve-editor` and `deve-render` depend on `deve-model` and "the API that core exposes". An outside host that links them would then link the engine, `deve-ledger` and `redb` too.

## Decision

- **Independence.** Deve-Notebook's first consumer is its own notebook. An outside consumer decides for itself whether to use it. Dependencies run one way, from a consumer to Deve; Deve schedules nothing for a consumer's stage and ships versions it can evaluate. A consumer pins a full Git SHA. D22 (no shared repository with StickyMD) is unchanged.
- **The boundary.** `deve-editor` and `deve-render` can be linked directly by an outside host.
  - They depend on `deve-model` and on an editing interface that the host implements, and never on `deve-core`, `deve-ledger` or `redb`.
  - Through that interface the host supplies document reads and writes, permissions, acknowledgements, history and platform services.
  - Deve's own UI implements the same interface over the client protocol, reaching the host through `deve-protocol`.
- **One layout.** Measuring, line breaking, hit testing and the caret use one set of metrics. A host that shapes glyphs natively hands its measurements back to the same layout pass; no second engine breaks lines.
- **Batched calls.** Frequent paths pass the visible content in batches: no callback per glyph, and no copy of the whole text per frame.
- **Files stay as they are.** A component in a document is an ordinary Markdown reference, such as an image, with its structured state in the host's own records. No instance IDs or hidden markers go into `.md` files (ADR 0022 §1). New fenced syntax, if Deve ever needs it, is a dialect decision under ADR 0022 §7, not a consumer's.

Not decided here: crate names, bindings and the ABI, each left to a work item with data. UniFFI is compared with a C ABI plus a thin wrapper by experiment first.

**Not authorized:** this ADR does not let any outside document take Deve's ledger as its authority, and no embedding work item carries that authorization. For an application with a store of its own, the study showed that two stores with their own commit points cannot form one atomic publish; if it is ever needed, it is a case of its own, which first shows: one publish point on the device; idempotence; a frozen version can be read back; correct permissions; restore from backup.

## Consequences

- **The gate.** For an outside render-host fixture, `cargo tree` shows no `deve-core`, `deve-ledger` or `redb`. It runs with Phase 6a's build checks. The Phase 6a work item registers it as a row of the acceptance matrix (D61), and it passes only on execution evidence.
- **Three proofs of the boundary,** before any outside consumer relies on it:
  1. two in-memory hosts replay one input stream, and one of them refuses a write;
  2. small independent Swift and Kotlin hosts on real devices measure input methods, the screen reader, calls across the boundary, latency and memory;
  3. Deve's own host, with Phase 3's real published files.

  A mock host that only ever succeeds proves nothing.
- Phase 6a reports evidence at three levels: the library passed, a platform shell passed, the whole of Deve passed (D59).
- `docs/architecture.md` §5 states the new dependency rule. The crate direction stays bottom-up.

## References

- docs/research/2026-12-17-embeddable-libraries/joint-record.md (items 1 and 4)
- docs/research/2026-11-18-decision-log.md (D22, D57, D59, D61)
- docs/architecture.md §5
- docs/adr/0020-self-drawn-native-clients.md, 0021-live-render-editor-mode.md, 0022-projection-dialect-and-byte-fidelity.md
