# 0030. Rules 2 for partial adoption, whole undo and fixed forks

- Status: Proposed
- Date: 2026-12-30

## Context

A reviewer wants to keep one paragraph of an agent's edit and later merge the rest without
duplicating text. Someone undoing a move and two edits must never leave a peer with only the
move undone. Someone continuing from yesterday's notebook needs yesterday's tree, even if
the file has since moved to Trash on MAIN. A following proposal still needs current MAIN.

## Decision

Keep the original edits, authors, intents and character identities. Record the reviewer's
decision separately. One signed control event carries ordered Undo, Cancel and Mask items
on one line, grouped by document and tree. Admit, retain, transmit and include it in a
version as one unit. A later cancellation can name one item by event ID and ordinal.
Check one grant against the whole event, preserving each item's own inherited requirements.

One receipt names one source and version. It can approve work on MAIN, create a fork
named by the receipt ID, or import into a fork. Each view combines native work, its base
and incoming decisions. A proposal follows MAIN. A fork fixes its base. Check the fork's
own version and placements on writes. A device grant can include MAIN, proposals,
forks by its author across devices and named forks. Only own_forks enables creation.
Keep old scopes. Transfers check destination rights and original crossing controls.

## Consequences

D178 accepts a change to the signed format and to B5 F4. A body may touch several DAGs.
Indexes, requests, delivery and sync must retain one ID and project per target. Refuse a
decision that exceeds one body and keep the draft. A full merge can still take three steps.
S2 §§2.2–2.3 now judge a fork independently. Return to MAIN requires explicit review.

[Op v1](0025-op-v1.md) remains frozen. Emit v1 whenever it expresses the same event.
D177 signed the earlier text. D179 settles the amendment, including the cost of schema
conversion and idle forks pinning history. The [byte annex](../work/adoption-store.md)
holds the store and the messages. Two repairs of it come before the code. After acceptance and before a real
repository writes rules 2, ask again to freeze the bytes in a separate ADR.

## References

[Normative draft](../work/adoption-spec.md) · [Gate](../work/adoption.md) ·
[D96, D176–179](../research/2026-11-18-decision-log.md) · [Local deletion](0028-deleting-old-history.md)
