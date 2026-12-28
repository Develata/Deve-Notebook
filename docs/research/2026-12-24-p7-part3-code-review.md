# Review of P7 part 3: the reads and `checkout`

> Historical record. For current scope and status see [work/2-p7.md](../work/2-p7.md).

- **What was reviewed:** the code of part 3 at `e20af1e1f`, against `docs/work/2-p7.md`, S2 §5.6 to §8 and the wire document.
- **Reviewer:** a fresh Claude Opus agent, read-only, with a neutral brief that named no verdict. **It is of the same model family as the author.** The Antigravity CLI (D94) had no quota.
- **Asked for:** an input, a state of the disk, a timing or a host's behaviour that leads to a wrong or incomplete file, to an export that depends on the paging, to a listing that drops, repeats or mixes rows, to raw bytes on a terminal, to an ID read as a name, to a wrong code or last line, to a wait past the deadline, or to a test that would miss the fault it names.
- **Result:** one blocker, two should-fixes and ten smaller points. The author checked each one against the source: all are real.
- **It also ran things:** three probes with the product binary on macOS, and 12 one-line mutations, on a copy. It did not run Linux, a real bind mount, or a file system without hard links.

| # | Finding | Answer |
|---|---|---|
| 1 | **Blocker,** though rare. A path was looked up at `tip`, and what it led to was read at `tip` again. When somebody gave the path to another node in between, `tree list` printed paths that lead nowhere at the version it printed, and `checkout` printed a version at which the path is another document. | Both are now of one version (`2-p7.md`, part 3, point 1). `a_path_and_what_is_read_are_of_one_version` makes that change before each call of the four commands. |
| 2 | `--deadline-ms` does not end a write to a standard output that nobody reads. | O4 did not name the case. Put to the owner. D107: the bound does not hold for a write to standard output, and O4 says so. |
| 3 | Eight mutations passed: a grant's header for each fragment; no revocations or proposal scopes; no way out where hard links are missing; a version that is dropped twice; three checks against a host that pages wrongly; either fsync of a checkout. | Each has a test now, and a control. |
| 4 | `pages` never compared the versions of two pages. | It does, for every listing. The export's own check of the same thing is gone. |
| 5 | An ambiguous path said "name one with --id", also for `tree resolve`, which has no `--id`. | "go on with the ID of one of them" |
| 6 | `PathNotADirectory` from the CLI has no detail, and the host's has one. | Named as a reading. |
| 7 | S2 §6.3 has a listing of aliases start again when they change. The CLI stops. | Named for the ordering session (point 4), and the text says to run the command again. |
| 8 | A version of more than 524,287 known heads that was dropped ended as `HostIo`. | It ends with the host's code. |
| 9 | A bind mount of a directory below the store is not seen, and O11 said that none hides it. | Named for the ordering session (point 3). |
| 10 | With `--json` on a terminal, U+009B in a name came out raw. | On a terminal such a character is spelled `\u009b` in its string, which is the same value (point 2). |
| 11 | "No method does" was not exact: a view of the tree has every node's kind. | "no method looks one up" |
| 12 | The record had no controls, and did not say that the rows wait for part 0b. | It has both. |
| 13 | `session::node` has no caller in the product, and `read::find` is close to it. | Left. Part 4 takes it for a write's base, which needs the version for an ID too. |

## The fixes

A second fresh Opus agent, read-only, read what came after the first round, D107's points included, at `11321e7e9`, since that round had a blocker. It ran probes and five mutations on copies of its own. **No blocker;** five should-fixes and six smaller points, all real:

| # | Finding | Answer |
|---|---|---|
| 1 | The fix of the blocker first read the repository's version. With more than 64 heads the CLI could name it only by the host's reference, so a read of one narrow document could end with `FrontierRefExpired`. | That version is no longer read. See the next one. |
| 2 | It also made each read of a document by its path linear in the repository, on the thread that serves writes. | The CLI asks at `tip` only: the path, the document's version, the tree again. It is this reviewer's idea. A version is asked for by its name only if something is newer by then. |
| 3 | An export's first page was no longer compared with its first line. | `pages` takes the version that an earlier answer fixed, and holds every page to it. |
| 4, 5 | Two mutations passed: a wide version read at the tip, and a path on a proposal branch read on `main`. | Both cases are in the tests. |
| 6 | The terminal's JSON case had no character that JSON lets through. | It has three. |
| 7 | No test for the key's directory in "fsyncs nothing". | `cli::tests::a_read_fsyncs_nothing_on_its_way_to_the_host` |
| 8 | A comment said that the CLI never reads for ever. Two tokens in turn would do it, from a host that is wrong. | The comment says what is checked. |
| 9 | "Or the user named them" does not hold for heads of which one is below another. | Named for the ordering session (point 5). |
| 10, 11 | The sentence on bind mounts, and the listing of aliases that stops, depart from signed text. | Points 3 and 4 there. |

Left as it is: if the host drops a version of more than 64 heads, which the user named, between its registration and the first call that uses it, the lookup of a path ends with the host's code. O11 speaks of the pages.

**What came after this round had no independent review:** the reads at `tip`, `Start` in `session.rs`, and the tests above. The ordering session read `document`, `find`, `newest`, `Start`, `pages` and the last test below at `a799b893f`, and found nothing to change. That is a check by a session of the same model family. **The cross-model review of part 3 is owed,** with that of part 1.

**Found after it, by the author:** every page went by the first answer's reference. Had the host really dropped that one, the heads would have been given again before every later page. The tests did not see it, since the host in them only said so. `a_version_that_the_host_forgot_is_given_to_it_once` makes a host drop it.

## The cross-model review

Codex, of another model family than the author, read-only, read the code of part 3 on `main` at `be8fd7c13`, after the two rounds above. The ordering session wrote its brief. **Thirteen blockers, two should-fixes, and a table of what the tests would miss.** The author checked each one against the source, and the ordering session decided what to do with it. It built and ran nothing.

The assumption that decides B2 and B3 is stated once, in part 4's record in [`2-p7.md`](../work/2-p7.md): nobody defends against another process of the same user, or another user who may write the directory of `--output`, that renames our own directories or temporary files while a command runs; and a random name of 64 bits does not come twice, and is not the one given to `--output`.

| # | Finding | Answer | Test |
|---|---|---|---|
| B1 | The directory that was opened and the path whose ancestors were compared could be two. | The way up goes from each open directory to its own parent (`openat(fd, "..")`), since `74b3ec11d`. | `a_directory_is_judged_by_where_it_is` |
| B2 | A name in the target's directory is linked and removed by its name, which another process can have given to another file. | **No change,** by the assumption. | |
| B3 | The temporary name can be the one that the user asked for. | **No change,** by the assumption. | |
| B4 | The text promises no file after a kill, and after the link there is one. | **An error in the signed text,** corrected by D116. The product and its test are right. | `a_killed_checkout_leaves_its_target_whole_or_absent` |
| B5 | A slow disk could carry a checkout past its deadline, and it still published. | The clock is read right before the link. A call into the file system is not interrupted. | `a_checkout_that_is_late_at_the_disk_leaves_nothing` |
| B6 | The reported version had the first page's reference, which the host may have dropped by then. | It has the last page's | `a_file_is_named_by_the_last_reference_to_its_version` |
| B7 | Known heads were registered again between two pages only, not for the calls before them. | For each call, once. A listing goes on by the tree's own version, which is most often narrow. | `a_version_is_named_again_before_the_first_page`, `a_listing_goes_on_without_the_reference_that_led_to_it` |
| B8 | Heads that are not the version's were given to the host, whose answer to that hid the first one. | Their number and fingerprint are compared first | `a_dropped_version_is_registered_again_if_its_heads_are_known` |
| B9 | Another document's text, an answer with nothing in it, and a page that comes twice were taken for a success, and a page was printed before it was checked. | Each page is compared with the question and with the page before it, before anybody gets it. | `a_host_that_pages_wrongly_is_not_followed`, `session::pages::tests` |
| B10 | The heads of a wide version were not compared with its fingerprint. | Number, order and fingerprint, by the protocol's own calculation; also those of a registration | `a_host_that_names_other_heads_is_not_believed` |
| B11 | JSON lines on a terminal had `\u{202e}` in them, which is no JSON. A test asked for it. | `\u202e` | `a_terminal_gets_no_raw_control_character` |
| B12 | A name that two nodes have was printed as a path, which leads to neither. | With its `--id` | `an_ambiguous_path_names_every_node_it_found` |
| B13 | The test of a dropped version whose heads are not known had a narrow one, which a host never forgets. | A wide one, and a host that forgets it | `a_dropped_version_whose_heads_are_not_known_ends_the_read` |
| S1 | People got the first candidates of an ambiguous path only. | All of them | `an_ambiguous_path_names_every_node_it_found` |
| S2 | The first line of an export was made in memory, several times over. | It is written head by head, and not at all where a program gets the pages. | |

**The tests of its table** are all taken, with two differences. A temporary file that another process exchanges is B2, so there is no test. That a checkout leaves the ledger alone is shown by what it asks: the relay in front of the host sees only calls that read.
