# Peer messages after Open

[Phase 5 §7](../work/5-sync.md) defines the exchange. [Vectors](../../experiments/sync-model/wire.jsonl)
fix the JSON spellings. Run `python3 -B experiments/sync-model/wire.py` to reproduce them.
One text push names the method as in §7. Parameters start with the binding, then the source lane,
sender number m and optional reply before the method's own fields. Credit has only binding, lane and
through. Stop and Abort apply to the connection. Omit absent options, including a slot's received.
P6 decimal strings carry counts, indices and timestamps. Frame lengths and profile constants are u32.
Masks, salt, target and generation use Bytes. States are one byte in the order of §7.
The bounded schema itself keeps metadata under 4096 bytes. No free text or extensions.
The peer catalogue is independent of the local endpoint.


## Driving a lane

`deve_protocol::sync::Socket` upgrades an existing stream. Poll reads while flushing, including
control frames. Supply each validated `Push` and its sender to `Lane::receive`. Use `Lane::send`
at local handoff. False leaves the message unsent. Both endpoints account for both directions.
Take the latest `credit` after staging, ahead of more data, including midway through a page.
The 5-4 driver checks that `skipped_versions` is disjoint from the receiver’s own supported rules.
The driver coordinates both Hello and Cut barriers, authority, clocks, terminal priority and lane rotation.
Discard both lanes on any error, terminal or transport loss. A short exchange conveys no completion.

`Scratch` supplies verified equal-group counts and remembers distinct IDs across pages.
Seed comparison membership with inferred heads. Use a separate set per plan. The driver owns
spill and release at Boundary and End. Rounds start at zero. IDs increase within each round.
Bloom uses all bits of its allocated bytes as in core. Selection and state masks have zero padding.
The receiving driver reserves `Assembly` at Direct or Want for a nonempty selection.
Stage each validated Part before credit. Verify all original IDs via `finish` and pass the charged
`Frames` to the writer. Emit receipts only on durable results. The lane checks the transcript,
including sticky gaps. It cannot infer ledger answers, membership or the truth of an offered timestamp.
