# Review of P7 part 1: the command line's frame

> Historical record. For current scope and status see [work/2-p7.md](../work/2-p7.md).

- **What was reviewed:** the code of part 1 at `803d01b8c`, against `docs/work/2-p7.md`, S2 §7 and §8, and D98.
- **Reviewer:** a fresh Claude Opus agent, read-only, with a neutral brief that named no verdict. **It is of the same model family as the author.** The Antigravity CLI (D94) was asked first and had no quota for the next five days.
- **Asked for:** an input, a state of the disk or a host's behaviour that leads to a wrong host or pin, to a contact before the checks, to an exit code or a last line that is wrong, to raw bytes on a terminal, to a wait past the deadline, to an ID read as a name, or to a read that changes a file.
- **Result:** one blocker, seven should-fixes and three smaller points. The author checked each one against the source: all eleven are real. Eight are taken, and three need someone else's decision.
- **Not done by the reviewer:** it built and ran nothing, and it had no earlier version of the tree to compare P6's texts with.

| # | Finding | Answer |
|---|---|---|
| 1 | **Blocker.** The advice after a refused start (D98) printed the store's path as raw bytes, so an ESC in it reached the terminal. | Such a path, one with a newline or a tab, and one that is no UTF-8, stands there in the shell's `$'…'` form. Every other path keeps D98's bytes. `error::tests::a_path_in_the_advice_is_one_word_of_a_shell` runs each form through a shell. |
| 2 | `--state-dir DIR/` and one with `..` ended as `StateIo`. | The root's parent is resolved first, and the name in it is kept. `the_repository_of_a_store` |
| 3 | The tests of usage errors and of `--help` looked for traces at places that the command had not been given. The record said otherwise. | Each line gets its places wherever the command takes them. |
| 4 | On Linux the ACL case passed without the ACL check, since the entry also changed the mode. | The entry has an empty mask, and the test asserts that the mode is still 0700. It passes on Debian (`2-p7.md`, "On Linux"). |
| 5 | A Linux file system without POSIX ACLs stops every command with `StateIo`. P6 decided otherwise for the runtime directory. | Put to the owner, since the check also guards the device key, and it is P4's. D105: it is no entry, as P6 has it. |
| 6 | `deve recover --json` is a usage error, and the signed text says two things about it. | Put to the owner. D105: `deve recover` has no `--json`. |
| 7 | `StateInsecure` covered less than "every directory in it". | `device/` is checked where it is the root's own. The rest is a named reading. |
| 8 | With standard output closed before the start, the answer is lost and the exit is 0. | Named as a limit. Part 4's row is tested with a broken pipe. |
| 9 | Under `--json` every local failure loses its cause, not only a usage error. | Put to the owner. D105: the error has a `message`. |
| 10 | A `yes` typed before the question was shown counted as the answer. | The terminal's input is dropped before the question. The test types one too early. |
| 11 | One test compared a refusal's code with itself. | It compares it with the message's. |

## The fixes

A second fresh Opus agent, read-only, read the fixes alone at `746b39229`, since the first round had a blocker. **No blocker;** one should-fix and two smaller points, all real and all taken:

| # | Finding | Answer |
|---|---|---|
| 1 | `--state-dir missing/../state` and `--state-dir /` still ended as `StateIo` with a wrong reason. | The first now gives the system's error, and `/` is `StateInsecure`. `state::tests::a_root_is_one_place_in_every_spelling` |
| 2 | The ACL case on Linux named UID 0, so it would fail for a test run as root. | It names a group. |
| 3 | "Every other path keeps D98's bytes" was not true of a newline or a tab. | The sentence names them. The code was right. |

## After D105

A third fresh Opus agent, read-only, read what came after the second review at `1c2cc52d0`: the answers above, and the code and texts of the owner's five points (D105). **No blocker;** three should-fixes and one smaller point, all real and all taken:

| # | Finding | Answer |
|---|---|---|
| 1 | `--state-dir ../fresh/state` ended as `StateIo` while `fresh` was missing, although it is known where that `..` leads. | What is there is resolved, and the names of the rest are kept. Only a `..` behind something missing is `StateIo`. |
| 2 | The guide promised a check and a code that `deve host` and `--device-dir` do not give. | It says for each directory who checks it. |
| 3 | The limit named NFSv4 alone, but holds for every file system whose ACLs are of another kind. | The texts say so, with NFSv4 as the example. |
| 4 | The record said that `argument_errors` compares the message whole. | It looks for a part, and the record says that. |

These last changes have had no review of their own.

## The cross-model review

Codex, of another model family than the author, read-only, read the code of part 1 on `main` at `be8fd7c13`. The ordering session wrote its brief. **Eleven blockers, four should-fixes, one point that it could not settle, and ten weak tests.** The author checked each one against the source, and the ordering session decided what to do with it. It built and ran nothing. The assumption about processes of the same user is stated once, in part 4's record in [`2-p7.md`](../work/2-p7.md).

| # | Finding | Answer | Test |
|---|---|---|---|
| B1 | After a store was moved, the host that still runs answered for its old path, where nothing is. | A store that is not there is refused before a host is asked. **A limit,** named in part 1's record: another copy at the old path gets that host's answers while it runs. | `the_repository_of_a_store` |
| B2 | A link that changed after the lookup led the new host, and D98's advice, to another store. | Both get the real path that was looked up | `a_command_stays_with_the_store_that_it_looked_up` |
| B3 | Each directory of the state root was checked, and the next one then opened by its path. A new one was made by its path, and the fsync went to the directory opened before. | Each is opened, made and fsynced in the open one above it | `a_directory_is_made_in_the_root_that_was_opened` |
| B4 | `repo.pin` was not checked as a private file. | Done with part 4's B13 | `every_directory_on_the_way_is_checked` |
| B5 | A directory open to others that its user cannot open ended as `StateIo`. | `StateInsecure`; since the review of the fixes, for whatever its user cannot open | `a_directory_that_its_user_cannot_open_is_refused` |
| B6 | A host that runs is reached through a runtime directory that a start would refuse. | **Refuted,** below | |
| B7 | `IncompatibleClient` lost its detail, and a `StoreStopped` in answer to `hello` became `HostIo`. | The detail is kept. The second was part 4's: the start goes on to the next host, and says if the store is damaged. | `a_host_of_another_version`, `a_host_that_stops_for_damage_is_believed` |
| B8 | A host that refuses the subprotocol counted as a lost connection, and got a rival. | It is final | `only_a_refused_subprotocol_is_final`, `client_upgrade` |
| B9 | A read said nothing of open requests. | Part 4 has it, in `Notices::counted` | `cli_journal_own_action`, which now has a read that fails too |
| B10 | Three waits had no bound: the lookup of the account, calls into the file system, a write to standard error. | The account is looked up only where it is needed. For the rest O4 has a sentence since D116, and it is built so: the clock is read after such a call, before the next step that has an effect. | `a_named_root_needs_no_account`, `the_deadline` |
| B11 | The heads of a wide version were not compared with its fingerprint. | Part 3's B10 | `a_host_that_names_other_heads_is_not_believed` |
| S1 | An answer that could not be written was reported in the system's raw words. After `recover` nothing said that the store was rebuilt. | Spelled out, and said. There is no code, as the text has none for a receipt. | `a_part_of_an_answer_is_no_success`, `a_recovery_whose_report_is_lost_says_that_it_is_done` |
| S2 | A tab in what a host wrote reached the terminal. | Only the lines are the CLI's | `what_a_host_wrote_is_shown_line_by_line` |
| S3 | A child that never stops writing kept the launcher from its clock. | One piece each time | `a_look_at_a_child_takes_one_piece`, `a_child_that_never_stops_writing_holds_nobody` |
| S4 | Two tokens in turn made a listing endless. | A token that comes back ends it, however long the round is, if the host answers the same token in the same way. It takes the memory of one token. | `a_listing_of_ops_does_not_go_round` |
| V1 | A child that publishes its socket may wait for ever in `connect`. | It is the host's, and went to P6 | |

**B6, by P6's text.** `2-p6.md`, "The endpoint", on the check of the runtime directory: "It runs before the store is reached, and again right before `bind`, since a repair can come between." That is the host's, which publishes. For the client it has: "The client checks the host's UID the same way, then that `hello.repo` and `hello.instance` are the ones it expects. A mismatch ends the connection, and nothing is sent." So the client owes the check of its peer, not of the directory.

**The tests,** E1 to E10, are taken. What is not in them: a call of the system that fails while an ACL is read (E2), since only the error's number decides and every number is tested; an exchange of a directory between two checks (E3), by the assumption; and hosts that start at once, or stop, under a deadline (E6), which `launch.rs` has without the CLI.
