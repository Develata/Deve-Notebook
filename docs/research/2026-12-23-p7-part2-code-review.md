# Review of P7 part 2: `state` and `journal`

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
