# Review of P6 part 9: the streams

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
