# Review of P7 part 4: the writes and the journal's commands

> Historical record. For current scope and status see [work/2-p7.md](../work/2-p7.md).

- **What was reviewed:** the code of part 4 at `d041a9d36`, against `docs/work/2-p7.md`, S2, P6's text and the wire document.
- **Reviewer:** Codex, of another model family than the author, read-only. The ordering session wrote its brief. A review of the journal ran beside it, and its findings are in [part 2's record](2026-12-23-p7-part2-code-review.md).
- **Result:** twenty blockers, five should-fixes, two points it could not settle, and tables of what the tests would miss. The author checked each one against the source. **None could be refuted.** The ordering session decided what to do with each.
- **Not done by the reviewer:** it built and ran nothing. Linux, a real power loss and signals are not covered.
- **The fixes** are in `8785e0a23`, `74b3ec11d` and what follows them. Their own review is [below](#the-review-of-the-fixes-2026-12-24).

A test in the last column fails when its fix is taken back. That was tried for each one on a copy ("Negative controls" in part 4's record), in place of a run of the new tests on the old source, with which most of them do not compile.

| # | Finding | Answer | Test |
|---|---|---|---|
| B01 | A write had committed, its receipt was given and its entry gone. When the last line then could not be written, the exit was 1, which says that running it again is safe. | The receipt decides: 0, or 1 for a rejection | `a_result_that_was_given_decides_the_exit` |
| B02 | The same after a last fsync that failed: exit 3 for an entry that is gone. | The text had a gap, which D116 closed as it was built: the receipt decides, and the failed fsync is the notice `unsynced`. It is one place, `Step::SyncGone` in `journal/mod.rs`. | `a_failed_fsync_after_the_end_is_a_notice` |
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
| B20 | Seven tests asked for the wrong shape, or stood for a case that they do not have. | They compare whole objects now. The seventh, a frame of `revoke` for `cli_journal_rerun_guard`, was said to need a command of part 6. It does not: `equal_frames_of_two_commands_are_two_actions` makes the entries itself. | |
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

## The review of the fixes (2026-12-24)

Codex read the fixes of all four parts, in two reviews with a narrow brief: the writes and the journal (A), and the command line's frame, the reads and `checkout` (B). It built and ran nothing. The author checked each finding against the source, and the ordering session decided what to do with it. This was the second round with blockers. There is no third one for these parts: the ordering session reads the changes itself, and the final review of P7 looks at them again.

A test in the last column fails when its fix is taken back.

### A, the writes and the journal

| # | Finding | Answer | Test |
|---|---|---|---|
| A1 | An entry had its name, the fsync after that failed, and the lock was released. Another run of the same action settled it. The first command then looked for the name, found nothing, and exited with 1 without naming the request. | `Work` knows that the name was given, from the link on. Nobody looks it up again. | `a_request_that_may_be_there_is_named`, with a competitor; `a_temporary_name_that_stays_is_no_failure` |
| A2 | The state root is outside the store, and the store is `journal/` itself. | `journal/` and `rejected/` are asked about, by the function that asked about the root | `a_store_in_the_place_of_the_journal_is_refused` |
| A3 | A request over the host's `request_bytes` that fits one message was sent. | Such a host does not start: `request_bytes` is at least `message_bytes`. No user can set either yet. | `a_request_fits_however_it_is_sent` |
| A4 | With a small `message_bytes`, no full part fits a message, and the entry could never be sent. | Such a host does not start either | the same |
| A5 | `request resend --all` passed over an entry whose damaged head names another store. | It decides who is damaged as the listing does, and ends with `JournalCorrupt` | `a_damaged_entry_is_listed_whatever_store_it_names` |
| A6 | Damage that was met at the last reconnection was not the reason; damage of an entry that had settled was the reason of the next one's failure. | It belongs to the work on one entry | `a_damaged_store_is_reported_however_it_is_said`, `damage_is_forgotten_with_the_request_that_met_it` |
| A7 | A failure that tells of another one lost that one's advice. | One constructor keeps it | `what_to_do_is_said_however_the_command_ends` |
| A8 | The line on how to clear an entry came after the receipt. When it could not be written, the exit was 3. | It is part of what is written and flushed as the receipt | `a_result_that_was_given_decides_the_exit` |
| A9 | A failed fsync after an entry was given up without a result promised "the same result". | It has a sentence of its own | `a_failed_fsync_after_the_end_is_a_notice` |
| A10 | The reason of a Close could add lines to a question. | It is one line | `a_reason_of_a_host_makes_no_lines_in_a_question` |
| J-B14 | The models excused an answer from before a restore from its record too, and had one record for two judgments. | Only the truth of the answer is excused, and each history has a record of its own. In all three models. No state broke. | `an_answer_from_before_a_restore_needs_its_own_record`; the variants `old-unsynced` and `old-no-fsync` |
| J | Two claims of completion were wrong. | Corrected: here in B20, and in [part 2's record](2026-12-23-p7-part2-code-review.md) | `equal_frames_of_two_commands_are_two_actions`; `cli_journal_abandon_waiting` sends a waiting request again |

**Of its table of tests** also the last row: `cli_journal_rejected_record` and `a_record_names_the_op_that_failed` compare the record's whole copy of the receipt with the host's own.

### B, the frame, the reads and `checkout`

| # | Finding | Answer | Test |
|---|---|---|---|
| 5 | A file at the place of a store that moved counted as a store. | It must be a directory | `the_repository_of_a_store` |
| 6 | **A fault of the last fix:** `request list` failed for a store that is gone. | Only where a host is contacted must the store be there | `the_requests_of_a_store_that_is_gone_are_listed` |
| 7 | `deve host` looked the link up twice, and could advise about another store than the one it opened. | It looks it up once. `boot` did not change. | `the_advice_names_the_store_that_was_opened` |
| 8 | A root of mode 0444 and a pin of 0200 were `StateIo`. | What is there and cannot be opened by its user is `StateInsecure` | `an_insecure_state_root`, `the_repository_of_a_store` |
| 9 | Damage that a host speaks of had another meaning for a read. | One function decides it for answers and Closes, and the advice comes with it | `damage_is_the_reason_of_a_read` |
| 11 | A refused target or a host that did not start hid the number of orphaned entries. | They are counted first | `the_open_requests_are_counted_before_anything_else_fails` |
| 14 | Any error on a later page of an ambiguous path became "and more", and candidates of another version were taken. | Only a dropped version does. No renewal. | `a_host_that_pages_an_ambiguous_path_wrongly_is_not_followed` |
| 15 | An empty last page ended a document as if it were whole. | A page that was asked for with a token has something in it | `a_host_that_pages_wrongly_is_not_followed` |
| 12, 13, 18 | Three sentences claimed too much. | 13: the account is also asked for where no `--runtime-dir` is given. 18: a token that comes back is seen if the host answers it in the same way. 12: no sentence claims that a read starts nothing after its deadline. A read has no effect, so a late one breaks nothing. | |
| The ACL test | It ended before the last error number of Linux. | It goes to the last one of each system | `acl::tests` |

**Of its table of tests:** a write that fails in the middle of a checkout, `a_checkout_that_cannot_be_written_to_its_end_leaves_nothing`; an orphaned entry beside a target that is refused; and the default of the runtime directory, `a_read_does_no_more_than_it_needs_on_its_way_to_the_host`.

### Not accepted

| # | Finding | Why not |
|---|---|---|
| 1, 2 | The directory of `--output`, or the temporary file in it, is exchanged while the command waits. | Who can write a directory can also replace the finished file, so no check of ours would keep the result. The stated assumption names another user who may write that directory too. |
| 3 | `--output` has the name that the temporary file then draws. | It takes 64 random bits that agree. It is in the same assumption. |
| 4 | A kill after the link leaves a file, and the signed row says none. | The product is right. The erratum is D116's. |
| 10 | HTTP 400 with `Content-Length: 00`. | No host of ours writes it. The one place that refuses a subprotocol writes `Content-Length: 0` (`transport.rs`). |
| 16, 17 | Replies of a broken host: a row whose parts name different authors, a header and a page with different numbers of heads. | A host that lies is not defended against. What is one comparison is done: the number of heads together with the fingerprint, in one function for every page. |
| 19 | A tab or a newline in a usage error. | It comes from the user's own arguments |

### Found by the ordering session's runs

`an_fsync_that_fails_stops_the_work`, a test of the last round, failed on Linux. The fault was the test's: it broke a descriptor before the product had checked the file's mode through it. It does so after that check now, and the broken descriptor leads to the null device.
