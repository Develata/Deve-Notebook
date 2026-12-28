> Historical record. For current scope and status see [work/2-p6.md](../../work/2-p6.md).

> Record. What Claude changed after the [fourth review](review-wire-r4.md) of the [wire document](../../work/2-p6-wire.md), 2026-12-20. It found no blocker, so these fixes were not reviewed again (the stop rule). No rule of the document changed, only examples.

| # | Fix | Evidence |
|---|---|---|
| S4-01 | The two one-byte examples inject 1,363 instead of 1,427 as `snapshot_bytes`. The part alone is then over the limit, so a host that judges message by message resets as soon as one that judges the whole page. | The checker accepts them. The reviewer ran a message-by-message host on the same limit. |
| N4-01 | Three new examples: `stream.open.full-low`, `stream.commit.unread`, `stream.ack.unread`. An oversize commit at zero credit sends nothing, and the acknowledgement brings the reset. | With the rule removed from `host.py` in memory, `stream.commit.unread` fails. |
| N4-02 | Three new examples: `stream.close.waiting`, `stream.ack.after-waiting`, `stream.ack.after-end`. The subscription that waits for the snapshot slot is closed, and the running snapshot goes on once. | With the guard `other.n is None` removed in memory, `stream.ack.after-end` fails. |

Two examples changed and six are new. The other 600 are as reviewed. The two damages were made once, in memory. They are not among the checker's 183 controls, which all pass. After the fixes `check.py`, `--sizes`, `--controls`, `gen.py --check` and `--sweep` exit 0 (46,716 example and 2,184 table mutations).
