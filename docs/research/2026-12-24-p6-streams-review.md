# Review of P6 part 9: the streams

> Historical record. For current scope and status see [work/2-p6.md](../work/2-p6.md).

- **What was reviewed:** the 13 commits of P6 part 9 on `main` that run pushes, answer `hello` on the I/O thread, let a client give up its wait (`event_or`) and set the replica and codec budgets, against `docs/work/2-p6.md`, `2-p6-9.md` and `2-p6-wire.md`.
- **Reviewer:** Codex, read-only, on a bundle of the difference and the final tree (D113). It built and ran nothing. Its counterexamples come from the code paths and the encoded lengths. The bundle held neither `deve-ledger` nor `deve-crdt` whole.
- **Result:** 12 findings called blockers, two should-fixes, three points to verify and a table of tests that would miss a fault. Its report is in Chinese and is not copied here.
- **Who checked:** the session that runs P6 read the code for B1 to B4 and B6 to B8. The author of the fixes, a Claude agent, checked every finding it was given against the source and, where a fix followed, with a test that failed before it.

| # | Finding | Answer |
|---|---|---|
| B1 | **A first snapshot part waits for ever.** `snapshot.begin` takes credit and the client returned none. A first part longer than what the begin left of the window waited with no read deadline and held the connection's snapshot slot. | Real. The client acknowledges the begin as it does a part, and the host holds 8 KiB of a push's room back from a first part, for a client that does not (`ipc_snapshot_first_part_fits_beside_begin`, `a_first_part_longer_than_the_begin_leaves_follows_the_begin_ack`). No other push holds credit that a later message alone releases: a part's is its acknowledgement's and an end's is its installation's. |
| B2 | **A tree stream's version is not a read's.** The tree's version is `T` (S2 §5.3). `stream.open`, a resume and a commit reduced it by causal cover, so a head that another names only in `auth_deps` dropped out. | Real. One projection by scope serves all three (`a_tree_stream_gives_the_version_a_read_gives`, `streams_give_the_versions_of_reads_over_three_siblings`). The claim in `2-p6-9.md` that both ways agreed is corrected. |
| B3 | **Queued pushes start after a fatal stop.** A driver sent the run it had queued before its Close. | Real. The session asks its host, and drops what is queued once the store has failed (`ipc_fatal_drops_queued_pushes`). The first fix forgot the subscriptions with the pushes, which numbered a `stream.open` before the drain 1 again. The author's own check found that (`a_failure_drops_the_queued_pushes_and_keeps_the_subscriptions`). |
| B4 | **A failed view update publishes the tip.** | Real, small. No tip is published once a failure is recorded (`a_failed_view_update_publishes_no_tip`). |
| B5 | **A drain still takes calls** that the session answers by itself, so a `stream.open` succeeded and never started. | Real. While its host drains, a session drops a message unread (`drain_orders_answers_and_unlock`, extended). |
| B6 | A `hello` that overlaps a commit can take the author of before it. | **Not a finding.** The text asks that a client which has the commit's answer finds the new session, and `ipc_session_author_fixed` holds it. One sentence in `2-p6.md` now says that an overlapping `hello` may come first. |
| B7, B8 | **A wait that does not return leaves a usable connection:** a dropped future leaves a read clock running or a pong unsent, and a read past its deadline still takes the next call. | Real, both. `event_or` holds the socket as a call does: a wait that fails or is dropped takes the connection (`a_wait_that_fails_or_is_dropped_takes_the_connection`). The other way, keeping the connection usable, was larger. |
| B9 | **Past a version without heads the client decodes what follows** and holds several windows. The wire text allows one window in wire form. | Real: the code decoded it. Later pushes stay raw until the held end is installed, and a host that sends over the window is at fault (`what_follows_a_held_end_is_kept_in_wire_form`, `what_follows_a_held_end_is_bounded_and_a_reset_passes_it`). |
| B10 | **A run can replay a page twice:** a small `commit.end`, then a page that loads a view and does not fit beside it. | Real. The text is corrected: each run can cost one replay more than single turns, which over a history that alternates small ends and pages that fill a message is up to twice the loads. No one-line condition avoids it, since the host knows a page's length only once it has replayed. Part 9 counts the loads. |
| B11 | **The writer's bound is too strong:** a write behind its own connection's jobs, or without a reply slot, waits longer. | Real. The bound is claimed from the head of the connection's queue with a slot free. |
| B12 | **A kept stream entry is charged too little,** and the quoted reservation of a connection was stale. | Real, both. A set of heads is charged as the B-tree it is, and the delivery heads with their index. The reservation is 25,798,397 bytes, and a test holds the records to `reservation_bytes()` (`a_cut_is_charged_for_the_nodes_its_sets_hold`, `a_frontiers_bound_covers_what_it_frees`, `the_documented_reservation_is_the_computed_one`). |
| S1 | **Streams of one connection are not fair.** A subscription that ended moved the round's turn, so a ready stream could be passed over again and again. Replies also go before pushes. | The turn keeps its place (`a_subscription_that_ends_does_not_move_the_turns_of_the_others`). That a connection can starve its own streams with calls stays, as `2-p6.md` says, now with its boundary. |
| S2 | **A run's `stream.reset` passes the queue's bounds.** The host as it is does not make that input. | It waits in a slot of its own behind the queue (`a_reset_is_not_counted_into_a_full_queue`). |
| V1 | `open` against a creator of the same store | Shown from `deve-ledger/src/store/lifecycle.rs`, no new test. `create` takes the publication lock before it writes and holds it while it opens what it made, so the temporary file and `ledger.redb` (a hard link to it) appear only under the lock. `open` and `recover` remove none of these, and nothing removes the lock file. The lock file's own name is there before it is locked. An `open` or a `recover` that takes the lock in that moment finds no `ledger.redb` and answers `StoreMissing`, which is true then, and writes nothing. |
| V2 | A store error in the read of the host key's session, after a write has settled | The write's receipt stays, since it is true, and the host stops after it. The table of "Failures" in `2-p6.md` has the case. No test injects a failure there. |
| V3 | What runs of pushes hold and peak at | Goes to part 9's measurement ([2-p6-9.md](../work/2-p6-9.md), section 1, row 17). |

Nothing of this changes the wire or a signed rule. B1 and B9 bring the client to what the wire text says.

The fixes are commits `b5f511847..cb368c16d` on `p6-9-live-view`, with `6dc6b195b` for the texts, `32c59b496` for the tests and one that moves an import. New rows of `flows.toml`: `ipc_snapshot_first_part` (B1), `ipc_fatal_queued_pushes` (B3) and `ipc_drain_takes_no_call` (B5).

## Tests

The report's table names tests that a fault would pass. Taken: those that hide one of the faults above, and those that compared only counts or lengths.

| Test | Now |
|---|---|
| `ipc_stream_keeps_up` | each `commit.end` is at its write's version, in order, through the writes that go on |
| `ipc_snapshot_handover` | several parts; the snapshot's own version and content against a read; its cursor resumes to the same commit |
| `ipc_stream_run_differential` | each commit against a read; the default run length among those compared; every acknowledgement succeeds |
| `a_run_stops_at_the_bound_of_its_pull` | the pushes' numbers and what each installs, not only their lengths |
| the stream fixtures of `deve-core` | the histories with sibling heads (B2). `streams_follow_*` compared content and versions already |
| the drain test, `ipc_fatal_drops_queued_pushes`, the wait tests, the reservation test | B5, B3, B7 and B8, B12 |

Controls for the four strengthened ones, each failing at its assertion: every commit's version read at the tip (`ipc_stream_keeps_up`, `ipc_stream_run_differential`); a snapshot that states another version at both ends (`ipc_snapshot_handover`); a run that numbers its pushes alike.

**Left, and why:**

- The two clock tests of the transport: the faults they would miss are none of those found, and `transport/tracker/tests.rs` checks the time that is left.
- `a_wait_that_is_given_up_loses_nothing` (its commits fit the window): no fault found there.
- `hello_does_not_wait_for_the_engine` checks no author: `ipc_session_author_fixed` does, across a commit.
- `fatal_write_has_unknown_outcome_and_stops_the_queue` queues its second write after the cause: `ipc_fatal` checks at the host that a write queued behind the failing job is not tried.
- `host_budgets_reach_the_engine`, the codec's and the writes' memory probes: no fault found; what the budgets hold is part 9's measurement.
- `open_refusals_and_create_cleanup` has no racing creator: V1 is shown from the code.
- `a_host_of_another_version`, the session's run, credit, reset and close tests, `an_offset_core_did_not_give_resets_one_stream_and_logs_it`: the faults they would miss are none of those found. One gap did hide one: the property over run lengths does not count a reset, and S2 has a test of its own.
- `ipc_stream_run_ends_at_a_replay` counts turns, not loads: B10 is a matter of text until part 9 counts them.
- `ipc_stream_no_history_walk` asks no second page of a tree, and the random histories of `streams_follow_*` edit documents only: the trees with sibling heads are in the fixtures.
- A push that is more than 300 ms late after the last expected one is not seen by the stream suites.

## Also left

- The view cache of earlier phases charges a fixed key 32 bytes a name and does not charge an entry's heads. A stream's kept entry has neither. Part 9's measurement sees them.
- Commits that are complete and not yet taken stay decoded. The client acknowledges no part while one waits, so they are at most a window of wire form for each subscription, and larger decoded.
- That no pong stays unsent after a wait has no test of its own: the connection that would carry it is gone.

**These fixes have no independent review yet.** They touch `deve-core`, `deve-ledger`, `deve-protocol` and the host.

## The narrow re-review

- **What was reviewed:** the fixes above and those of Codex's review of step 1 ([2-p6-9.md](../work/2-p6-9.md), section 10), at `41594d90c`.
- **Reviewer:** Codex, read-only, on the difference and the final tree. It built and ran nothing.
- **Result:** 12 blockers, two should-fixes, gaps in the tests and three points to verify. The session that runs P6 read the code behind the blockers and took all of them, not all with the repair proposed. The rule for this round was to remove a mechanism or a claim rather than add one. None was refuted.

| # | Finding | Answer |
|---|---|---|
| 1 | **After a fatal cause the session still takes `stream.open`** until the drain begins, and the pushes it drops count as sent in the next acknowledgement. | Real. The session asks its host whether the store has failed, answers every call `StoreStopped`, those it answers itself included, and asks for no run (`a_failure_stops_every_call_and_every_push`). The count after dropped pushes is not repaired: no acknowledgement reaches it now. |
| 2 | **A fatal stop can send a clean `Close`,** whose reason was chosen before the cause was recorded. | Real. A queued `Close` carries no reason; the driver reads the shared cause when it hands the frame to the codec (`the_close_carries_the_cause_known_when_it_is_sent`). |
| 3 | **A dropped wait leaves staged events readable** after the connection is gone. | Real. `event_or` looks at the socket first (`a_dropped_wait_offers_nothing_that_was_staged`). |
| 4 | **A stop can hide an expired deadline,** when both are ready on one poll. | Real. The deadline is checked before the stop is honoured (`an_expired_deadline_is_not_hidden_by_the_stop`). |
| 5 | **A `Session` without the driver cannot release a held end.** | Real. `Session::installed` is public and the driver's `Client::installed` is that and the round trip (`a_session_releases_a_held_end_once_installed`). |
| 6 | **Resets pile up:** each ends a subscription and leaves what was complete before it. | Real. A subscription counts against the subscription limit until its reset has been taken, so what is kept stays within subscriptions times a window. The events before the reset are kept. A call the client refuses for this is `Failure::State`, and the limit is the one the connection was opened with (`a_subscription_counts_until_its_reset_is_taken`). |
| 7 | **A new subscription can pass over a ready one,** since the turn was a place in the list. | Real. The list is the round: the one served goes to its end, a new one is added at its end (`a_stream_is_not_passed_over_for_one_that_came_later`). The snapshot slot goes to the smallest number. That is also the order of the list, since a subscription that waits for the slot is never served and so never moves; no test tells the two apart. |
| 8 | **The second trim,** when a step is inserted, can push the live view out after the replica is gone. | Real. One trim in place of two fails both tests of the replica, so the code stays and the promise is withdrawn: where the cache cannot keep the view beside what the commit makes, the stream replays once, which costs a load and no byte. |
| 9 | **Two followers that overtake each other** rebuild the delivery heads by a scan for each `commit.end`. | Real. The end's version is the kept step's (`an_overtaken_stream_reads_no_delivery_rows_for_its_commit_end`). Where the step is gone, the heads are still read from the log. |
| 10 | **"At most twice" the loads does not hold.** | Real. Both bounds are withdrawn. The rule stays, that a run ends after a page that replayed, and part 9 counts the loads. |
| 11 | **The cache's indexes and entries are not charged.** | Real. An entry pays for its places in the indexes, for the heads it keeps beside its replica and, at a fixed version, for its key's set; the figures are in `2-p6-9.md`, checked with the allocator (`entries_charge_their_places_in_the_indexes`). One test's byte budget moved from 5,200 to 6,200. |
| 12 | **A stream's open reads the position and the heads in two transactions.** | Real. One read gives both (`a_stream_opens_at_one_read_of_the_log`, and `every_prefix_matches_both_models` holds it to the model); the reduction of a document's heads is a second read, as before. |

**Should-fixes,** both taken. A tree page seeks to its position (`a_range_is_the_part_of_the_tree_in_its_bounds`, `a_tree_page_reads_no_node_before_its_position`), through a read accessor in `deve-crdt` and one in the ledger. A second follower of a tree uses the kept step where a replica at its end is there, and builds it again where none is (`a_second_tree_follower_uses_the_kept_step`). The claim that nothing past a held end is decoded is corrected: each push is decoded on arrival and again when it is released.

**Gaps in the tests.**

| Gap | Now |
|---|---|
| `ipc_fatal` allowed several pushes after the cause | under half of the run that waited, in bytes: what the socket holds differs by platform, and a bound on the count failed on Linux |
| the core's rollback hid the host's guard on the tip | `a_failed_answer_publishes_no_tip` |
| the pre-trim test renewed the live view by a page at the tip | it takes the commit's one page; the old form did not fail without what it tests |
| the differential compared version fingerprints over repetitive text | the text and the tree a client builds from the pushes are what a snapshot shows, and every step writes its own text |
| the catch-up test required no write while it caught up | at least three. This holds the test, not a line of the product: with both bounds of a run taken off the host it still passes, since the session takes no more than `run_pushes` of a run |
| the two tests of the renewal on a stream's read passed without it, since a page at the tip renews the view too (step 1's controls, run again, found it) | they use the other views again after that page, and take the commit's one page |
| V1: no test races two creators | `crash_create_racing_create`: without the publication lock the second clears the first one's temporary file away |
| V2: no failure is injected into the session refresh after a write | `a_failed_session_refresh_keeps_the_settled_answer` |
| V3: what runs of pushes hold and peak at | goes to part 9 |

This round supersedes some of the answers above: B3's test, which is now `a_failure_stops_every_call_and_every_push`; B10's "up to twice"; S1's "the turn keeps its place"; V1's and V2's "no test"; the row of the Tests table for the differential; under Left, the racing creator of `open_refusals_and_create_cleanup`; and under Also left, that a kept entry's heads and a fixed key's set are not charged.

**Controls** of this round, each failing at an assertion: the gate off; runs asked for after a failure; the cause read when the `Close` is queued; staged events offered after the loss; the stop before the deadline; a session that installs nothing; ended subscriptions not counted; no round; the version of an end read from the log; no slot charged; the open read twice; a tree page from the start; the tree step built again; what was queued kept; the tip published after a failure; a failed refresh that drops the answer; the replica counted in the trim; an insert going on at its start; a tree change not sent; creators that do not wait; the heads of the tip misplaced; a page at the tip that renews nothing; and, on the test's side, a writer held back.

**Left.**

- A `Session` without the driver can release a held end but has no public way to learn what credit a part owes.
- The test with an I/O failure in the view update injects it before the step is recorded and checks no event and no receipt.

**The fixes of this round have no independent review.** They touch `deve-core`, `deve-ledger`, `deve-crdt`, `deve-protocol` and the host.

## The third review

- **What was reviewed:** the fixes of the narrow re-review, at `d12fae163`.
- **Reviewer:** Codex, read-only, on the difference and the final tree. It built and ran nothing.
- **Result:** seven blockers, four should-fixes (one of them the tests) and one point to verify. The session that runs P6 read the code behind most of the blockers. Each was built from the reviewer's sequence before it was answered; none was refuted.

| # | Finding | Answer |
|---|---|---|
| 1 | **Two carriers of one order.** The shared flag of the store's failure and the connection's inbox let a connection see its own `StoreStopped` before the failing call's error, or a fatal answer before any `Halt`. | Real. The flag is gone. The engine's thread sends `Halt` with the cause to every open connection before it hands over the failing answer, and again before each `Close` it issues from then on; a session learns the cause from its inbox alone (`2-p6.md`, "What a stop holds back"). A `hello` still reads the cause from the opening's watch on the I/O thread: it is the first thing its connection is told, so it reorders nothing. Tests: `fatal_write_has_unknown_outcome_and_stops_the_queue`, `a_fatal_cause_stops_input_ahead_of_the_failing_answer`, `a_failed_run_of_pushes_tells_every_connection`, and the order at the host in `ipc_corruption_stop`, `ipc_read_io_stop` and `ipc_view_update_failure`. |
| 2 | **A resume judged before the cause** was admitted after it. | With 1 the judgement is ahead of the cause in the connection's inbox, so its success is true and is said to be (`2-p6.md`, the same paragraph). No push of the subscription starts (`a_resume_ahead_of_the_cause_succeeds_and_no_run_is_queued_after_it`). |
| 3 | **Complete events pile up** where a caller of the bare `Session` acknowledges what it has not taken. | Real. `Session` refuses a `stream.ack` past the end of the first complete event not taken (`an_ack_does_not_pass_an_event_that_was_not_taken`). The bound stated above, "subscriptions times a window", did not hold: for each subscription it is one snapshot or commit within `snapshot_bytes`, and one window after it (`2-p6.md`, "What a client holds of a subscription"). |
| 4 | **A reset kept what was complete and not taken,** against the wire text. | Real. A reset drops it (`a_subscription_counts_until_its_reset_is_taken`), and a closed session offers no event (`a_closed_session_offers_nothing`). A `stream.close` before the reset is taken gives up the reset and the place together, and P6 says so. |
| 5 | **A deadline that ran out while the caller's `stop` was polled** was paused away. | Real, small. The pause reports it (`a_deadline_that_passes_in_the_stop_is_not_paused_away`). |
| 6 | **Each page loads again** where the budget holds the live view and not the replica. | Real, counted: an empty document given 64 KiB at once, a budget of exactly its live view after that and pages of 16 KiB make four loads for four pages; four times that budget makes none (`a_replica_that_cannot_be_kept_is_loaded_for_each_part`). The sentences that promised one replay say "where the replica can be kept". No code. |
| 7 | **The roots of the cache's indexes are charged to no entry.** | Real: one node of each of the three indexes, 3,680 bytes on a 64-bit target, now stated as lying beside the view budget. The charge test goes through the cache's own insert and remove, with a real text replica, and allows exactly that (`entries_charge_their_places_in_the_indexes`). |

**Should-fixes.** An `Installable` belongs to the connection that gave it, which is stated and not checked. A kept list or step still reads the one row that checks a position, and a document's version takes a second read transaction: both sentences are corrected. A terminal `Session` went with 4.

**Found by the author's own check of the fix to 1.** `take_push` no longer looked for the cause, so a run handed to the session after `fail` was sent. This host hands none over behind the cause; the session alone now drops one (the same test as 2).

**Gaps in the tests.** The stream client's tree now checks each change's kind and previous place, and the tree install renames a node so that there is one to check: without the rename the control that drops `before` passed. A later scope that fails publishes no event and leaves a receipt. The count after a fatal cause is exact where it can be, at the codec under a blocked pipe (`a_fatal_cause_drops_every_push_not_begun`); at the host, what reaches a subscriber still depends on what its socket holds, so `ipc_fatal_drops_queued_pushes` keeps its bound in bytes.

This round supersedes, above: that the session asks its host whether the store has failed (B3 of the first round, 1 and 2 of the second); "subscriptions times a window" and "the events before the reset are kept" (6 of the second); the test of 9 of the second, now `an_overtaken_stream_scans_no_delivery_rows_for_its_commit_end`; and the second round's "Left" bullet on the failed view update's checks.

**Controls** of this round, each failing at an assertion: what is ready kept at a reset; a closed session that offers events; a deadline paused away; no `Halt` at the failure, at the engine and at the host; the `Halt` after the answer; no `Halt` before a `Close`; the queued pushes kept; the inbox shut while closing; an ack past an event not taken; a tree change without its previous place, and with the other kind; a run queued after the cause; no slot charged; no slot for a text.

**Left.**

- A call that a connection had not read when its `Halt` came gets no answer, as at a clean stop; `2-p6-wire.md` says each call still queued gets `StoreStopped`, which holds for the calls queued for the engine's thread.
- `ipc_stream_run_ends_at_a_replay` counts turns and would allow an extra end after each replay.
- A `Session` without the driver can release a held end but has no public way to learn what credit a part owes.
- What a run's extra page holds at its peak goes to part 9's measurement.

The fixes are commits `12b242c5e..c89002af6` on `p6-9-live-view`. **They have no independent review yet.** They touch `deve-core`, `deve-protocol` and the host.

After the merge of `main` (`ecb08408f`, which also rewrites P7's `a_close_says_why` to send the cause by `Halt`), two commits more. `f7669b0fc` narrows the order check of `ipc_corruption_stop` and `ipc_read_io_stop` from three connections to two: the third only holds the engine and is dropped before the failure, so its disconnect can reach the engine first, as it did once in the run of the merge. `fe85cd49d` gives the row `ipc_drain_takes_no_call` the sentence `4656a6152` had rewritten, which only the acceptance check saw.

## The last review

- **What was reviewed:** the fixes of the third review, at `5c3873042`.
- **Reviewer:** Codex, read-only, on the final tree and the difference. It built and ran nothing.
- **Result:** seven blockers and three should-fixes. The owner decided that they are fixed and the part then lands, with no further round. Each blocker was reproduced by a failing test before its fix; none was refuted.

| # | Finding | Answer |
|---|---|---|
| B1 | A connection registered after the failure was in no broadcast, and could be answered before it had the cause. | Real. The engine sends the `Halt` at registration, before anything else reaches that inbox (`a_connection_registered_after_the_failure_is_told_before_its_answer`). |
| B2 | The greeting's watch said the failure before the inboxes did. | Real. A failure is only recorded where it is found; the broadcast comes first, then the watch and the host's stop (`a_greeting_does_not_tell_of_a_failure_ahead_of_the_engine`). Found while fixing it: a connection whose registration the engine had not come to read the failed watch and was answered with no `Halt` in its inbox. A `hello` that finds the failure is now answered by the engine, behind the registration (`a_greeting_that_tells_of_the_failure_comes_behind_the_cause`). |
| B3 | A cause could follow a clean Close that the driver had taken, when it no longer read its inbox. | Real. `Completion::Close` carries its reason, decided when the engine issues it, and the driver takes nothing after it (`a_close_s_reason_is_the_one_known_when_it_was_issued`). The `Halt` before each Close and `Session::cause` are gone. A connection whose Close was issued before the failure is told 1001 (D121 (2)). |
| B4 | A failed restoration replaced the storage error that stops the host. | Real. The first error is returned; after an ordinary judgment the restoration's is (`a_failed_restoration_does_not_replace_the_storage_error_before_it`: both fault points; an error of the preparation, one of a trial that has written, and an ordinary refusal; the rows unchanged after a reopening). |
| B5 | A plain `stream.ack` passed a version without heads that was not installed. | Real. `Session` refuses it (`a_plain_ack_does_not_pass_a_version_that_is_not_installed`). The wire text already said so ("While it waits for the heads, it acknowledges nothing on that subscription past the corresponding `snapshot.end` or `commit.end`"). |
| B6 | One subscription's events could keep another's owed ack waiting without end. | Real. Before an event is given, each subscription gets at most one ack, in order (`an_owed_ack_goes_out_before_the_next_event`, `an_owed_ack_goes_to_each_subscription_in_turn`, `an_owed_ack_does_not_pass_an_event_that_was_not_taken`). An event that is ready waits for at most one ack round trip for each open subscription: a count, not a time. |
| B7 | A deadline that passed during the last read was cleared by the frame that read completed. | Real. The time of the read is compared with the deadline before the tracker moves, and late bytes are not given to the codec (`a_message_whose_last_read_ends_late_is_not_taken`). |

**Should-fixes.** The unread call is now sent by a peer that writes its own frames, and the Close is the next frame it reads (`fatal_write_has_unknown_outcome_and_stops_the_queue`). A reset frees its events' room, and a session that closes drops what it had staged (`a_reset_and_a_closed_session_free_what_they_held`); a connection that fails in its transport keeps its staging until the `Client` is dropped. The promises on queued writes and late greetings are qualified in `2-p6.md` and, in commits of their own, in `2-p6-wire.md`, which is signed (D121 (2)).

**Checked further**, at the request of the session that merges: the schedule of B1 and B2 together (`a_connection_greeted_before_its_registration_is_answered_only_at_hello`); one order after each of the three places that find the store failed (`every_failure_is_broadcast_before_it_is_said_elsewhere`); and that nothing is owed behind a Close, which the engine now asserts in debug builds (`a_drain_closes_behind_the_answer_of_every_write_it_found`).

This round supersedes, above: 1 of the third review where it says that the `Halt` is sent again before each `Close` and that a `hello` read from the watch reorders nothing; and that review's first "Left" bullet.

**Controls** of this round, fifteen, each failing its test: no `Halt` at registration; the watch before the broadcast; a failed `hello` answered on the I/O thread; a driver that takes a cause after a Close; a Close without its cause; the restoration's error first; an ack past a held end; an event before what is owed; what is owed always from the first subscription; an ack owed past an event not taken; late bytes taken; a reset that keeps its room; a closed session that keeps its staging; the host's stop said before the broadcast; a Close issued with work still in the list.

**Review of these fixes.** The change to `deve-ledger` (B4, `471a34995`) got one look of its own by Codex (D121 (1)), below. The rest, in `deve-protocol` and the host, has no independent review; the session that merges read the host's change (`f9f297b87`).

## A look at the ledger change

- **What was reviewed:** `471a34995`, B4's change. **Reviewer:** Codex, read-only. **Result:** the change holds (the order of the cleanup, the resident state, the stop, which error comes first). One defect that was there before, and two faults of tests.

| # | Finding | Answer |
|---|---|---|
| 1 | Corruption that redb itself finds, in an operation's error or in a commit's, was reported as `StoreIo`, though O5 keeps that code for a storage error that is not corruption, and opening a store already named it `StoreCorrupt`. | Real. `StoreError::class` is the one sorting, and the host's codes, the stops and the stream page ask it. The error keeps what was found. A rebuild that found it left the store open, and so did a read; both stop now (`errors_redb_finds_are_classed_as_its_own`, `corruption_redb_finds_stops_a_commit`, `corruption_redb_finds_stops_a_rebuild`, `ipc_redb_corruption_stop`). |
| 2 | B4's test passed with the judgment returned before the restoration was tried. | Real. It now counts the fault points passed and the trial's applies, finds the handle stopped before it is dropped, uses a first error of a second kind and fails the restoration after a signer's failure. |
| 3 | The testkit's injected engine faults replaced a real error. | Real. They take the place of a success only. |

**Controls,** six, each failing its test: redb's error without its class; a commit's without it; a read stopping on this crate's corruption only; a rebuild doing so; the host naming by variant; the judgment returned before the restoration.

The repair of 1 is new ledger code and got the same look; its findings and answers are in [2-p6.md](../work/2-p6.md), "The review of the classification".
