# Claude's positions, written before reading Codex's report (2026-12-22)

> Historical record. For current scope and status see [work/2-p5.md](../../work/2-p5.md).

- **Is it a problem:** Yes. S1 §8 chose the replay and left its cost to NV1, so this is NV1's result, not a defect. But a stale base is ordinary here: any commit that lands before a client's next command makes that command stale. At 10,000 events the reported cost (0.11 s) is already far over the 16 ms keystroke goal, so a constant-factor speedup of the replay is not enough.
- **The fix:** derive the base's view from the resident replica, with work that follows what changed since the base, not the document's history.
  - Undoing recent visible edits is not enough. A client that types ahead sends as its base its own previous op. After another client's commit that version was never a state of the live replica.
  - So the version must be general. The kernel's internal state already moves to an event's parents to place it; I expect a read of the visible runs at that version to be the smallest exact form. It needs the identities of characters deleted since the critical prefix; I have not checked how they can be had.
  - The replay stays as the fallback and as the oracle of a differential test.
- **Off the writer:** worth having for old bases, but second. It protects the others, not the client itself, and it needs a second engine thread and a second transient replica.
- **A version cache:** no as the main answer. Each version costs a whole replica (about 18 MB at 163,000 events by the charge formula), and typing ahead gives a new version for every key.
- **Cold documents:** the same replay happens for a current base when the document is not resident. S1 §8 accepts cold loads; I would leave them, and say so.
- **The tree:** the stale tree load has the same shape and needs a figure before a fix.
