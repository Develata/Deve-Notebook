# Review of P7 part 2: `state` and `journal`

> Historical record. For current scope and status see [work/2-p7.md](../work/2-p7.md).

- **What was reviewed:** the code of part 2 at `5577354ad`, against S2 §1.8 and §6.2, D101 and `docs/work/2-p7.md`.
- **Reviewer:** a fresh Claude Opus agent, read-only, with a neutral brief that named no verdict. **It is of the same model family as the author.** The Antigravity CLI (D94) was asked first and had no quota for the next five days.
- **Asked for:** a state after a kill in which an entry is lost, sent twice with another identity, or removed without its record.
- **Result:** no blocker. Five should-fixes and five smaller points. The author checked each one against the source: all ten are real. Eight are taken, and two stay as they are, for the reasons below. No one has reviewed the fixes.
- **Not done by the reviewer:** it built and ran nothing. A power loss on a real disk, NFS, and the commands of the later parts are not covered.

| # | Finding | Answer |
|---|---|---|
| 1 | The end of a `--batch` action removed every batch record of the device. Once the cut file is gone, another run can begin the next action beside it, and lose its first record. That run could then not be continued. | It removes only the records of its own cut. `cut::tests::an_ending_action_leaves_the_next_one_alone` |
| 2 | A resumed `--batch` run that settled one entry and met another one held by a process went on. The greatest outcome was taken first, and the run's stand applied after. | `After::all` applies the stand to each entry, and is the only way to ask. `step::tests::after_the_look` |
| 3 | An entry that could not be opened or read for a passing reason (`ENFILE`, `EIO`) was listed as damaged, so a command of the same action went on and could repeat the request. | It stops with `StateIo`, as P7's "Other rules" have it. A link or a directory with an entry's name is `JournalCorrupt`, as before. `look::an_entry_that_the_system_does_not_give_stops_the_look` |
| 4 | A rejected record copied the entry from the file again, after the check. Damage in between went into the record under a valid checksum, and the entry was then removed. The model did not show it. | The record is written from the checked entry in memory. `work::a_record_is_made_of_what_was_checked` |
| 5 | The durability tests counted fsyncs, but did not show what each one covered. | The tests now keep, for each fsync, the names or the bytes it covered. Before each send, each result and the end they ask what a power loss would leave. Every fsync of the two modules has a control. |
| 6 | After the link, a missing temporary name was an error, although the entry was there. | It is no error, as S2 §1.8 has it. |
| 7 | An exclusive lock on a read-only descriptor fails over NFS on Linux. | Files that are locked are opened for writing. Not run on NFS. |
| 8 | Leftover batch records stay when the next run finds nothing to revoke. | **Left.** Removing them without a cut file would have no lock, which is finding 1 again. They have no effect, and the next cut file's run removes them. |
| 9 | `abandon` cannot remove an entry that the system does not open or read. | **Left.** It reports the path and the error. The tool does not remove what it could not look at. With finding 3's answer such a file stops the other commands too. A link or a directory no longer makes `in_flight` fail. |
| 10 | The exhaustive test's header did not name all that it left out: a record damaged later, no power loss beside four processes, and no restore to a claim. | The first is named, as an excuse. The other two are explored now. |

**From finding 10:** with a restore to a claim, the test showed that its third excuse was too wide. It allowed any result while the host had no record at all. It now allows an outdated result only from a command that had its answer before the restore. No fault of the journal came out of it.

## The second review, by another model family (2026-12-24)

- **What was reviewed:** the journal at `d041a9d36`, with part 4's change to it, against S2 §1.8 and §6.2, D101 and `docs/work/2-p7.md`; its tests, and the two Python models.
- **Reviewer:** Codex, read-only, with a brief of the ordering session. It is the cross-model review that the first one was not.
- **Result:** fourteen blockers and six smaller points. The author checked each one against the source, and none could be refuted. Six are also in [the review of part 4](2026-12-24-p7-part4-code-review.md), under the numbers in brackets.
- **Not done by the reviewer:** it built and ran nothing. A real power loss is not covered.
- **Nobody asked it about files that somebody edited by hand:** a FIFO, very long names, odd modes. The brief left that question out. So the author's tests of it had no review by another model.
- The fixes are in `74b3ec11d` and `a05d22645`. Their own review is in [part 4's record](2026-12-24-p7-part4-code-review.md), A.

| # | Finding | Answer |
|---|---|---|
| B1 | The second look at the journal was left out when the target was an ID from the start. Another command of the same action that had made its entry meanwhile was not seen. | It comes always. `an_entry_that_was_made_meanwhile_is_found`. Two commands that look at the same moment stay a limit (S2). |
| B2 | A temporary name that comes twice: a cleaner that holds the lock of the old file removes the new one. | **No change of the lock.** It takes one name of 64 random bits twice within one such window. S2 should state the assumption (below). |
| B3 | The failed last fsync | [B02], decided by D116 |
| B4 | A damaged head hides an entry from its own action, also when only its `repo` or `instance` changed. `request list` then left it out without a word. | A listing checks an entry before it filters by its head: `a_damaged_entry_is_listed_whatever_store_it_names`. That the action itself can repeat is accepted by S2, but one sentence of its list of tests says otherwise (below). |
| B5, B6, B7, B8, B10, B13 | | [B07], [B12], [B13], [B13], [B08], [S05] |
| B9 | A lock that came free after the deadline was taken. | After a lock was refused once, the clock is read before each further try. Only the wait for a lock counts against the 30 s. `a_lock_that_is_free_after_the_deadline_is_not_taken`, `a_work_says_how_long_it_waited_for_the_lock` |
| B10, its second half | For a key that is not the host's, one try could be two connections. | It is one. `an_entry_of_another_key_is_only_sent_under_that_key` |
| B11 | A store that moved | Decided by D116: the row's clause holds for a replaced key only |
| B12 | Batch records with any `start` were written and read. | The first has none, and each other one starts where the one before it ended. `a_batch_starts_where_the_last_one_ended`, `a_damaged_or_foreign_file_is_refused` |
| B14 | The models looked for a rejected record only once the entry was gone. A result given before the record's fsync passed. | They look at the moment the result is given, in every state that a power loss could leave: `model::one_request` and both Python models. The order of the steps was right, and no state broke. The variants without the fsync now fail without any power loss. **Not enough,** by the review of the fixes: one record stood for two judgments across a restore ([part 4's record](2026-12-24-p7-part4-code-review.md), J-B14). |
| S1 | A `CutRun` could be ended through another journal than the one it locked. | It keeps its own directory |
| S2, S3 | Two comments promised more than there is. | They say what holds: one lock for each `Journal` object, the rest by the order of the callers; and a page of the right length is trusted as the host's under its fingerprint. |
| S4 | A length in a damaged file led to an allocation of up to 4 GiB. | It is compared with its field's bound first. `a_length_over_its_bound_is_never_allocated` |
| S5 | Drafts, the state of a `grant` now, and D103's fsync are not there. | Parts 5 and 6. Their tests are due with the real commands, not with the model. |
| S6 | Which calls is a Rust `sync_all`? | In our toolchain, rustc 1.97.0, `library/std/src/sys/fs/unix.rs`: `fcntl(fd, F_FULLFSYNC)` on Apple's systems, `fsync(fd)` on the others. For a directory it is the same function. `key_file.rs` says so. What a disk does with it was not tested. |

**What the models cover** is the pure function `State::next` and the names in the directories. They do not cover what makes its events: two makers at once, the reading of a head, the order of several entries, pages, `--batch`, and the reuse of a name or an inode. Tests with real files are for those.

**From the review's list of tests that would miss their fault:** eight of nine are repaired as it asks. For the reuse of a temporary name (B2) there is a test with two cleaners, and none in which a publisher draws a name that was used before: the test has no such publisher. That a name does not come twice is assumed, not shown. The first, `cli_journal_commit_error_resend`, compares the order of the questions and the whole request that is sent again. **From its windows of a kill:** after a directory is made and before its parent's fsync, a file that is half written, and a last fsync that fails. Not taken: a kill after each page of a record, which leaves the same temporary file as the half-written one; and one between a send and its answer in the general client, since P6's crash points kill the CLI there with its host.

**Proposed for S2,** and in its §1.11 since D116, as two conditions of the list:

1. §1.8, "The lock", on temporary files: it assumes that a random name of 64 bits does not come twice while another process handles a file of that name.
2. §1.11, "no re-run makes a second request while the first has, or can still get, an effect the user was not told of": as long as the entry's head was not damaged. §1.8 says that a damaged head can "hide that it is of the same action", and the list has a damaged file among its cases without that condition.
