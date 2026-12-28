> Historical record. For current scope and status see [work/2-p6.md](../../work/2-p6.md).

> Record. The [third review](review-wire-r3.md) of the [wire document](../../work/2-p6-wire.md), 2026-12-20. The starting point was `a7c5df896` on `p6-0-wire`. It adds the review to the tree reviewed at `721ffd830`.

**All four gaps reproduced.** D51 is reachable with the existing bodies. W means the wire document. Other files are in [wire](wire/).

| # | Before | Fix and evidence |
|---|---|---|
| B3-01 | With pulls stopped at zero credit, only `stream.reset.spent` failed among 440 host examples. | W "Streams", P6:286 unchanged. Commit, ack and resume use one pull loop (`host.py:1530`). The snapshot costs 315 + 304 + 493 = 1,112 wire bytes. One byte left permits the read. The reset takes 126. `r3 no pull without credit` checks both 1,428 and 1,427 as limits. Only the ack brings the change or reset. |
| S3-01 | Acknowledging later parts while paging heads let the next commits accumulate. | W "What a client installs". Return credit through the end, then hold later data in wire form. Calls need no credit (P6:70). At zero credit a direct probe read 1,024 heads and one more, then acknowledged. With the ref evicted between pages it got `FrontierRefExpired`, closed and reopened without an ack. |
| N3-01 | `hello.limits` marked its own 1,257 volatile. | W "The examples", `check.py:543,797`. Exclude paths set by the example. `r3 an injected limit marked volatile` puts the path back. |
| N3-02 | Removing the claim check and the reason check left the old cases green. | `controls.py:1065,736`. In `r3 a live claim shields c0`, g4 initializes the store. After a bad copy, c0 waits for g1 and m1 waits for c0. In `r3 expiry despite a listed revocation`, the resealed detail still says LeaseExpired. Its grant shows Revoked (S2 §2.6). |
| W27 | The model took both cuts at 4 and refused the intervening commit. P6:291 and S2 §5.3 leave the time open. | W "Streams" and W27. Take the cut in `host.py:1404` when the slot opens. The second snapshot shows commit 5 once. |

**One extra window.** The review's delete case gives **7,521,496 charged bytes**. The shortest text part takes 112 + 29 × 72,311 = 2,097,131 wire bytes. One more delete takes it to 2,097,160. The charge is 1,024 + 128 + 104 × 72,311. Inserts and tree changes cost less per wire byte. Each extra part has at least 112 bytes around its rows for a charge of 128. Each completed commit has a 292-byte cursor plus its version to cover the fixed charge and any inline IDs. Only the last commit can lack its end. This calculation excludes unlisted heads. A later wide end can name 524,287 heads in a few hundred bytes. Leave those messages buffered until their turn, so the actual extra data stays within 2 MiB.

## Example changes

Against `a7c5df896`, two renamed, one changed in place, five added. The other 594 are unchanged. Lines refer to [examples.json](wire/examples.json).

| Line | Example | Change |
|---|---|---|
| 83 | `hello.limits` | Drop `result.limits.snapshot_bytes` from `volatile`. |
| 642 | `stream.commit.queued` | New. Edit at the first snapshot's heads after both opens have answered. |
| 643 | `stream.close.after-commit` | New. Release the slot. The second snapshot has `a🙂` and the cursor at 5. |
| 644 | `stream.open.full` | New. Spend all 1,112 bytes. |
| 645 | `stream.commit.paused` | New. Edit at the snapshot's heads without a push. |
| 646 | `stream.ack.paused` | New. Return credit and receive messages 4 and 5. |
| 651 | `stream.open.one-byte` | Was `stream.open.spent`. Ask for and grant 1,113 bytes. |
| 652 | `stream.reset.one-byte` | Was `stream.reset.spent`. Pull with one byte left and reset. |

Of the earlier 179 controls, only `r2 a zero credit reset withheld` changed. It is now `r2 a reset withheld with one byte left`. Four controls are new. These checks use the model. Real IPC awaits the host.
