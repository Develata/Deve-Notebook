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
