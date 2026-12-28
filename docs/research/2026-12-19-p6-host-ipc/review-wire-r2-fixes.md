> Historical record. For current scope and status see [work/2-p6.md](../../work/2-p6.md).

> Record. What each finding of the [second review](review-wire-r2.md) changed in the [wire document](../../work/2-p6-wire.md), its examples and the checker, 2026-12-20. The starting point was `01c8d41b3` on `p6-0-wire`. It adds the review to the tree reviewed at `b1ad0065d`.

**All 18 findings reproduced.** The first column of evidence gives the old result or the gap in the text. W means the wire document. Other files are in [wire](wire/). Control names below omit `r2 `. A negative control needs its own diagnostic. A legal chain needs no report. A direct probe checks a result or a specific fault.

## Blockers

| # | Before | Document and fix | Examples and controls |
|---|---|---|---|
| B2-01 | The empty tree cost 0. A commit of 65 heads and no changes cost just the IDs. | W "Streams", W16. Charge 1,024 from the first message. Count requested bytes and exact capacity. See the sum below. `host.py:1509`, `gen.py:1378`, `sizes.rs:59`. | `stream.open.empty-tree`, both limit pairs. The fixed cost and UTF-8, an empty tree charged zero, the fixed charge removed, an insert charged without text. |
| B2-02 | Both an empty wait and a rejection for a dependency supplied later passed. | W "Checks". Keep each frame's result. Judge external gaps and earlier refusals after the last frame. Admit the pair in dependency order. `host.py:889`. | `entry.submit.ordered`, `.parked`, `.supplied`. Waiting with no missing op, a rejected dependency supplied later. |
| B2-03 | A second ID for the same Anchor failed in replay and in status. | W "OpEntry". Check the ledger and the earlier occurrences. A pure duplicate adds no commit. `host.py:654,851`, `check.py:323`. | `anchor.create.at-t0`. A duplicate command, a duplicate command in status, no commit for a duplicate. |
| B2-04 | Resume sent an end after reset. A second snapshot started while the first lacked credit. | W "Streams", "Order on the connection". End the loop and discard the queue on reset. Keep one snapshot slot. `host.py:1390,1429,1441,1533`. | `stream.resume.reset`, `stream.open.queued`, `stream.close.release`. A message after reset, two snapshots at once, a second snapshot after the first end. |
| B2-05 | Adding g4 after hello changed the bound author from absent to P. | W "session.bind". Read the author at hello. A proof of the host key keeps that value. `host.py:547,568`. | `session.bind` proof on a D2 host. A grant after hello, a revocation after hello. |
| B2-06 | gH names K and has no expiry. r1 revokes g2. A resealed change of reason passed across pages. | W "The examples", `fill`. Build and hash the ops independently. Check the grantee, term and target of known ops after joining. `gen.py:761,822`, `check.py:269,392,1029`. | `receipt.wide-detail`, both pages and the three refusals below. A grant for another key, expiry of an unlimited signing grant, expiry of an unlimited alias grant, revocation of another grant, a new reason across detail pages. |
| B2-07 | A token for t0 and m1 passed on a tree page returning m1. The model refused a legal history fragment. | W "Reads". Check the scope's projection. Replay the continuation when joining history and alias pages. `host.py:455,1167,1239,1318`, `check.py:1108,1146`. | `tree.list.page-2.by-heads`, `history.list.fragment-2`, `branch.alias.list.page-2`. A token for unprojected heads, the fragment continuations. |
| B2-08 | The test hello advertised defaults. A proof worked on two connections. | W "Limits", "The test host", W26. Report effective budgets. Count up in big-endian order from the fixture's challenge on this test host only. `host.py:484,505,547`, `gen.py:296,699`. | `hello.limits`, `hello.next`, `session.bind.stale-proof`, `other-key.bind`. The three default limits advertised, the first challenge reused, a stale session proof. |

### The fixed charge

One possible 64-bit record in [sizes.rs](wire/sizes.rs) takes **224 + 56 + 64 + 32 + 24 + 16 + 32 + 128 = 576 bytes**. It leaves 448 of the 1,024 bytes.

| Held across messages | Bytes |
|---|---:|
| Raw cursor, 219 bytes and 5 for alignment | 224 |
| Fingerprint, ref, count and flags, 32 + 16 + 4 + 4 | 56 |
| Eight counters at eight bytes each for subscription, message, part, parts, charge, limit, position and runs | 64 |
| Four paging words | 32 |
| Header of the one allocation of exactly `count` head IDs | 24 |
| First and last part pointers | 16 |
| Last ID for checking order | 32 |
| Hash state and scratch space | 128 |

Each part has 128 bytes for its own headers, including up to 48 for `Snap` or 32 for `Content` and 32 for links and bookkeeping. The elements, names, text and head IDs have their own rows. Count padding in the requested layout. Allocator rounding is outside the sum. A wide version fills its one allocation by page. One decoded message uses the connection budget. The scope, credit and installed cursor stay in the active stream's slot. Staging lasts from the first message through installation or discard.

The compile-time assertions check this layout and the element widths. Part 1 must check the real types. This is no measurement of a running client. The 65-head case costs 3,104. A document snapshot costs 1,258. Its edit costs 1,428, including the four UTF-8 bytes of the insert.

## Other findings

| # | Before | Document and fix | Examples and controls |
|---|---|---|---|
| S2-01 | Splices bypass the diff. A clock error on an entry, eviction on status and a bare proof Close passed. | W "The examples". Enable the diff only in the test case. Check the whole edit and digest. Keep methods and Close causes together. `wire.py:496,606`, `check.py:915,944,1345`, `gen.py:649`. | `row.BuilderDefect`, `strict.whole`, the three Closes below. A splice sent to the diff, a diff in the product, ClockUnavailable on an entry, eviction on a status call, a bare proof Close. |
| S2-02 | A missing detail, an unrelated child of ROOT and frame index 4,294,967,295 passed. | W "Receipt", "FailingOp", "Checks". Join codec pages by request ID, digest, fingerprint, section and page. Check both lengths and the complete seal. Rule out direct path contradictions. Even the length words must fit in 16 MiB after the 39-byte header. `check.py:190,227,314,1029`. | `receipt.TargetTrashed`, `receipt.BadSignature`. A receipt without pages, a missing second page, an omitted ops page, another node under ROOT, an unreachable frame. |
| S2-03 | An empty alias fragment and extra empty parts passed. The version rule included calls without At. | W "Reads". Separate token and numbered pages. Count empty parts in order and check scope before flattening. Require progress. `check.py:1065,1111,1146`, `gen.py:1196`. | `view.checkout.page-2`. An empty alias fragment, empty parts outside the scope, a missing empty document, a repeated empty document. |
| S2-04 | After reading A, adding C still displaced A instead of B. The model refused a cut between anchors. | W "Version". A lookup refreshes the ref. Try a page's sets together before holding them. Point to the first row left out. Even an empty grant page needs both sets. `host.py:577,600,1138,1296`. | `identity.grants.empty-too-wide`. A ref read and then evicted, a page cut by its refs. |
| S2-05 | Resume already accepted ACK 0. The text excluded it. No example spent the last byte before reset. | W "Streams", "stream.ack". Message 0 is the resumed cursor. Control checks and reset need no credit. `gen.py:1423,1490`. | `stream.ack.resume-zero`, `stream.open.spent`, `stream.reset.spent`. Resume without boundary zero, a zero credit reset withheld. |
| S2-06 | The text left a changed inode unclassified. A socket named / and a blank remedy passed. | W "EndpointReason". Leave the replacement in place and use NameInUse. Check the socket name and remedies. `check.py:723,1006`. | `pipe.EndpointRefused.NameInUse`, `.TooLong`. A switched socket ignored, a socket called root, a blank remedy. No filesystem race was run. |
| S2-07 | A new upload got 4,294,967,296. No deadline or subscription exhaustion check existed. | W "Multipart writes", W22. Retry first. Stop at the last number. The test clock expires the assembly 60,000 ms after the first begin. `host.py:944,977,1377`. | Frontier retry and both stream calls. The last upload number, both subscription calls at exhaustion, retries at the deadline. |
| S2-08 | A length of 2³² reached the u32 encoder. | W "Version", "Unavailable". Check width before hashing a held set or issuing a page token. `host.py:577,676,1161`. | `next-base.unavailable`. Width before encoding uses a length alone for the read, page and next base. |
| S2-09 | All six damages passed. Array item 4 of six and the choices table were skipped. | W "Checks". Distinguish padding from pad bits. Check selected source text, limits, the full charge table, remedies, the domain and budget names. `wire.py:348,454`, `check.py:653,708`, `host.py:484`, `controls.py:1167,1291,1354`. | `strict.base64-pad-bits`. Padding without data, a three byte part, an insert charged without text, a blank remedy, the token domain, an unknown budget, a different S1 page bound, a different P6 token tag, the sweep sample. |
| N2-01 | The rationale assumed every parser path enforced the same bound. | W "The order of checks", W19. The protocol limits all paths to 127. The existing scanner counts nested containers. | `envelope.too-deep`. A skipped member over depth. |

## Example changes

Against `01c8d41b3`, 13 added, 26 changed, none removed. The other 558 are unchanged, including `doc.edit`, `tree.list.page-1`, `write.entry` and `write.entry.begin`. Line numbers refer to [examples.json](wire/examples.json) in this draft.

| Line | Example | Change |
|---|---|---|
| 83 | `hello.limits` | New. Report 202, 1,257 and 619 for the three injected limits. |
| 84 | `hello.next` | New. Show the second challenge. |
| 95 | `session.bind.stale-proof` | New. Refuse the first proof on the next connection. |
| 131 | `envelope.call-id.in-flight` | Give the duplicate call ID as the cause. |
| 231 | `row.BuilderDefect` | Use a whole edit on the live C7 base with the test diff enabled. |
| 238 | `fatal.idle` | Give StoreIo as the cause. |
| 239 | `clean-stop` | Give the clean stop as the cause. |
| 251 | `other-key.bind` | Use D2's proof of the second challenge. |
| 262 | `entry.submit.ordered` | New. Commit c0 then m1. |
| 263 | `entry.submit.parked` | New. Commit m1 supplied before c0. |
| 264 | `entry.submit.supplied` | New. Supply c0 after an earlier rejection. |
| 274 | `receipt.wide-detail` | Seal 2,100 root revocations of D2's g4. |
| 275 | `request.detail.detail-0` | Bind the first slice to that fingerprint and fill from the sorted op IDs. |
| 276 | `request.detail.detail-1` | Do the same for the tail. |
| 307 | `receipt.SigningRefused:LeaseExpired` | Use a grant to K with term 1,800,000,000. |
| 309 | `receipt.AliasNotAuthorized:Revoked` | Use g2, the grant to K revoked by r1. |
| 310 | `receipt.AliasNotAuthorized:LeaseExpired` | Use the same leased grant as the signing refusal. |
| 570 | `view.checkout.page-2` | Include the empty text of a.md in document order. |
| 588 | `identity.grants.empty-too-wide` | New. The empty page needs c0 and g1 with room for one. |
| 603 | `stream.open.doc` | Charge 1,258. |
| 604 | `stream.commit` | Give the edit's new charge in the note. |
| 617 | `stream.open.next` | Charge 1,258 on the next subscription. |
| 619 | `stream.ack.resume-zero` | New. Acknowledge the resumed cursor before any push. |
| 633 | `stream.open.window-cap` | Charge 1,258 at the capped window. |
| 637 | `stream.open.after-close` | Charge 1,258 after release. |
| 638 | `stream.open.credit` | The end message now takes 493 wire bytes. |
| 639 | `stream.ack.credit` | The released end reports 1,258. |
| 640 | `stream.open.queued` | New. Answer the second open without starting its snapshot. |
| 641 | `stream.close.release` | New. Start that snapshot after the first close. |
| 642 | `stream.reset.snapshot` | Reset at 1,257. |
| 643 | `stream.reset.snapshot.exact` | Succeed at 1,258. |
| 644 | `stream.reset.commit.open` | Charge 1,258 under a limit of 1,427. |
| 645 | `stream.reset.commit` | The edit exceeds 1,427 by one. |
| 646 | `stream.open.spent` | New. Spend 315 + 304 + 493 = 1,112 bytes of credit. |
| 647 | `stream.reset.spent` | New. Reset at zero credit on the known oversize commit. |
| 648 | `stream.resume.reset` | New. At 1,056 bytes commit 3 resets the stream. Commit 4 sends nothing. |
| 650 | `stream.open.tree` | Charge 1,388. |
| 655 | `stream.open.doc-and-tree` | Charge 1,290 for the two-head snapshot. |
| 657 | `stream.open.empty-tree` | Charge 1,024 even without parts. |

## What the checks establish

All 120 earlier controls keep their meaning. `a reset one byte early` uses 1,257 in place of 233. `r1 the fingerprint of a receipt with a long detail` expects the general receipt-page diagnostic. `an op reported as a duplicate, resealed` still concerns an op known to be new. The 59 new controls include two legal chains and twelve direct probes.

The sweep samples changes under `EXPECTED` and `GIVEN` in [controls.py](wire/controls.py). It drops roots and object members, changes scalars and trims, repeats or reverses arrays. Only the first four items and the last are visited recursively. It skips example IDs, classes, notes, fixtures and store definitions. A changed host expectation is compared with a saved exchange. Other changes run one example and the page checks without a new coverage pass. Only an actual replay with equal final reply, pushes, Close and HTTP status counts as the same answer. Other survivors must fit `ACCEPTED`.

The table sweep drops data rows and changes selected cells per `rewritten`. It skips headers, separators and tables headed by `#`, including the choices. It runs through coverage and sizes unless stopped earlier. Both sweeps count exceptions and model refusals apart from rule reports. Neither is evidence that a rule found the damage.

The limits in W "Checks" apply. The test clock, near-exhausted counters and length-only set avoid long waits and large allocations. The diff fault is a codec case. Real host replay, fault injection and resource measurements remain for implementation.
