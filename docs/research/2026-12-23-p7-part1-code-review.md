# Review of P7 part 1: the command line's frame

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
