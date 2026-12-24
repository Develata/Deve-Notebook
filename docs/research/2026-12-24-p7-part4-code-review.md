# Review of P7 part 4: the writes and the journal's commands

- **What was reviewed:** the code of part 4 at `d041a9d36`, against `docs/work/2-p7.md`, S2, P6's text and the wire document.
- **Reviewer:** Codex, of another model family than the author, read-only. The ordering session wrote its brief. A review of the journal ran beside it, and its findings are in [part 2's record](2026-12-23-p7-part2-code-review.md).
- **Result:** twenty blockers, five should-fixes, two points it could not settle, and tables of what the tests would miss. The author checked each one against the source. **None could be refuted.** The ordering session decided what to do with each.
- **Not done by the reviewer:** it built and ran nothing. Linux, a real power loss and signals are not covered.
- **The fixes** are in `8785e0a23`, `74b3ec11d` and what follows them. **Nobody has reviewed them yet.**

A test in the last column fails when its fix is taken back. That was tried for each one on a copy ("Negative controls" in part 4's record), in place of a run of the new tests on the old source, with which most of them do not compile.

| # | Finding | Answer | Test |
|---|---|---|---|
| B01 | A write had committed, its receipt was given and its entry gone. When the last line then could not be written, the exit was 1, which says that running it again is safe. | The receipt decides: 0, or 1 for a rejection | `a_result_that_was_given_decides_the_exit` |
| B02 | The same after a last fsync that failed: exit 3 for an entry that is gone. | **With the owner,** since the text has a gap. Built as recommended: the receipt decides, and the failed fsync is the notice `unsynced`. It is one place, `Step::SyncGone` in `journal/mod.rs`. | `a_failed_fsync_after_the_end_is_a_notice` |
| B03 | The deadline began after the start and was not looked at before the entry got its name. A `--deadline-ms` over 30 s did not bound the wait for a lock. | It counts from the command's start, and the clock is read right before the link and before the send. An explicit one is the only bound of a wait for a lock. | `a_deadline_that_passes_at_the_files`, `a_rerun_waits_half_a_minute_in_all` (heavy) |
| B04 | `doc edit --file` published an entry that this version's host always refuses, and that nothing could settle. | One constant of the library, `host::WHOLE_TEXT`, says whether the host takes a whole text, and the CLI's check reads it. Until P6 part 9 it is false, and `--file` ends with exit 2 before anything is published. | `a_wrong_input_contacts_nobody` |
| B05 | One ID stood for "not looked up yet". A user who names it passed the guard. | An option says it. The ID in the request is only a filler until then. | `an_id_is_known_whatever_it_is_and_a_path_is_not` |
| B06 | `request list`, `resend` and `abandon` shared one row, which none of them has in the text. | Each has its own result | `cli_journal_list`, `a_resend_of_several_tells_each_apart` and others |
| B07 | In `request list --status`, a damaged entry got the status of the one before it. | Each row starts with nothing | `cli_journal_list` |
| B08 | Why the host closed was lost, so a Close with `StoreCorrupt` counted as a lost connection. | `transport::Error::PeerClosed` has the code and the reason. A damaged store gets one more host, by whatever it was said: an answer, a `StoreStopped`, a Close, also at `hello`. | `a_close_says_why`, `a_damaged_store_is_reported_however_it_is_said`, `a_host_that_stops_for_damage_is_believed` |
| B09 | Every refusal of a page counted as a lost connection, and the request was asked about again. | Only `ReceiptChanged` does | `a_refused_page_is_no_lost_connection` |
| B10 | A host with a smaller limit of a request: the CLI made the entry, and said that nobody answered. | The smaller of the two limits counts before anything is made. An older entry over it ends with `RequestTooLarge`. | `a_request_over_the_limit_of_this_host` |
| B11 | An error about a destination was answered with a second lookup, which could hide it. | The destination is looked up once, at the source's version | `an_error_about_the_destination_is_the_hosts` |
| B12 | A link or a directory with an entry's name ended `request list` and `resend --all`. | It is a damaged entry, as the look has it | `cli_journal_corrupt_entry`, `look::a_damaged_entry` |
| B13 | A state root inside the store was taken. The mode and the owner of an entry's file were not looked at. | Both are `StateInsecure`: the first by the real paths, before the journal is used, the second on the open descriptor. `repo.pin` is checked in the same way. | `a_state_root_inside_the_store_is_refused`, `a_journal_out_of_reach_stops_a_command`, `every_directory_on_the_way_is_checked` |
| B14 | `--merge` asked about a base by its first four heads only. | The question has the document's ID and the version's fingerprint too | `a_question_names_one_version_and_no_other`, `cli_merge_confirmation` |
| B15 | `request resend` of a committed `grant` does not say whether it is revoked now. | **Goes to part 6,** with `grant`. The CLI cannot make a `grant` yet. | |
| B16 | `json::splices` took splices that the wire refuses: out of their order, or over a bound. | It has the wire's rules | `json_splices_alone` |
| B17 | The client named the host's author for a session that is bound to another key. | It names none | `a_session_of_another_key_has_no_author` |
| B18 | A new branch's random ID could be `main`'s. | It is drawn again | `a_new_branch_is_never_the_main_one` |
| B19 | Files outside "Boundaries" were changed. | Granted, and named there | |
| B20 | Seven tests asked for the wrong shape, or stood for a case that they do not have. | They compare whole objects now. The seventh, a frame of `revoke` for `cli_journal_rerun_guard`, needs a command of part 6. | |
| S01 | When a step after the link failed, the last line did not name the request. | It does | `a_request_that_may_be_there_is_named` |
| S02 | When the second of two entries failed, the result that the first one gave was not what the command ended with. | The result comes first, and the message has the rest | `a_result_comes_before_what_failed_after_it` |
| S03 | Whether a `StoreStopped` came from damage was read off its printed text. | The cause is a field of the refusal | `a_damaged_store_is_reported_however_it_is_said` |
| S04 | The path of a rejected record was printed raw. | On one line, as every name. A path that is no UTF-8 is percent-encoded for programs. | `the_path_of_a_record_is_one_line` |
| S05 | A foreign file in `rejected/` was not listed where there is no `journal/`. | It is | `a_foreign_file_is_listed_without_a_journal` |
| V01 | `request list --status` without a host lost the whole list. | It lists what it could, the last line has the host's error, and the exit is 1. | `a_listing_says_what_it_can` |
| V02 | Does a rejected receipt with a longer detail have to be shown whole? | No, below | |

**V02, by the text.** `2-p7.md`, "Results": "Both hold the receipt's inline part only; a longer detail of a rejected request is whole in its rejected record". And S2 §1.8 lets `request resend` go "up to step 3", which writes no record. So the inline part and the record are enough.

## The tests

**Taken:** every clause that the review's section 5 lists, except what is named below; the controls that it expected to survive (4.2); the shared helpers (4.4). A killed CLI's exit code is checked, only a directory that is not there counts as empty, both pipes of a child are drained while it runs, and faults are chosen by the decoded method, not by a word in the text. The one argument of 128 KiB, which Linux refuses at `exec`, is a message of 16,385 bytes.

**From 4.3,** what finds a fault in the data or a second effect: a restart between the steps of `cli_write_commands`, the whole receipts where a result is given again, the entry's bytes in a record, a resend under another key, a second page that is refused, the order of the questions after a commit error, and each integrity check of an entry alone.

**Left out, and why:**

- How often the input file or a path is read, beyond `tree delete`, where it is counted. A second read whose result is dropped has no effect, and the bytes that are sent are compared.
- The barriers inside a commit (`Inside(n)`). They are the store's, and P6's own tests go through them. For the CLI a host dies before the commit or after it.
- The choice among several authors of a device. It is not in P7: such a session has none (`2-p7.md`, "Not in P7").
- Every kind of output at each exit code. The exit is decided in one function, and each kind is tested with a success and an error.
- The upper end of a wait for `--deadline-ms`. A close bound fails on a busy machine. The tests ask that the command ends with the deadline's code, before the test's own limit.
- Short writes of the last line. A line that is not whole and one that is not there take the same way.
- A frame of `revoke` in `cli_journal_rerun_guard`, and the resend of a `waiting` request: parts 5 and 6 have the commands for them.
