# Building the Markdown folder

> Implementation record. [Phase 3](3.md) and its five specs govern the folder.

The contract is [3.md](3.md) and its five parts. The experiments and the models remain unchanged. Steps 1–5 exercise pieces before there is a folder in a repository. They add no acceptance row yet.

## 1. From bytes to splices

In `deve-core/src/diff.rs`, the same Myers grid, clipped diagonals, predecessor choice, left slide and replay serve both users. The request still stores rounds of coordinates and reports the v1 trace. The folder (`diff/lines.rs`) keeps two rows and one direction bit per point (`diff/path.rs`), retraces the winning moves and reads the matching runs forward again. The forward pass charges one probe even for an unreachable point, and one per matching item. It never charges the over-budget match. Replaying a winning path is outside this count.

- Follow `diffs.py` for trimming. Trim the **line keys** before matching lines, then the characters in each block. Keys omit only leading and trailing spaces and tabs and the following run of CR/LF. Discard all anchors on a failed line search. Replace an unmatched block for crumbs when the kept scalar count is below four times the number of gaps between non-break changes.
- For the last file version and a save changing only CR/LF, try direct inclusion in either direction. Search other gaps to distance 10,000 independently of work, comparing eight bytes at once on long runs. Charge the distance, or 10,000 on fallback, against 100,000. Older comparisons spend the shared work instead. The op count belongs to the builder after base choice.
- A table entry is 16 bytes. Above 2²⁰ lines fall back to scalars. Non-ASCII scalar searches index every 32nd byte position **by scalar count**. Provisional scripts may have more changes than the final edit. Keep distances between splices and lengths in memory, normally four bytes per hunk, and stream them for sliding and replay. Nothing of that representation goes to disk.
- `cargo test --locked -p deve-core --lib --test diff` includes the v1 oracle. `lines_vs_model` streams 3,982 vectors from `tests/oracle/folder.py` (Python 3, isolated, no cache writes), including all 21 README families, seeded random Unicode, limited work, and every pair of break runs through length four. Compare splices, work, fallbacks and the search count. Other tests count allocated bytes on the test thread, prove the two sides of the line-table bound, and replay 99,999 and 100,000 searched changes with a free direct insertion of 100,001. The next searched change fails the whole save.
- Temporary controls caught and restored. Charging ordinary work on a gap replaced 12,000 characters instead of 6,000. Refusing equality lost the 100,000 case. Allowing one more line broke the ceiling. Lowering the crumb threshold from four to one disagreed with vector 1.

Serves `folder_bytes`, `folder_line_endings`, `folder_ambiguous` and `folder_too_many_changes` in [3-rows](3-rows.md). The tests here say nothing yet about actual ops, persistence, the watcher or RSS.

## 2. The choice of version

`deve-core/src/folder/base` takes a save and a narrow view of the history. The caller identifies already known texts and exact older texts. A changed piece is a maximal run of IDs on just one side of a pair of versions. Use insertion runs for identity, Unicode scalars for ranges and bytes for the 24-byte test. A piece of an earlier save can be overwritten by a second program. It gets a separate `SavedOver` mark. Where the app brought the missing piece, `Kept` means it stayed and `TakenBack` means the save removed it. The check also considers what MAIN still had after a concurrent deletion.

- Compare the text to N and go to older texts only if something went back. Measure the actual distance before collapsing a suffix of saves to N. The newest version wins a tie of identical texts. The command's `Changes::since` computes Q9 overlap and slide ranges for this path too. A candidate always uses N's script.
- The Python model's [listed differences](../research/2026-12-24-projection-diff/README.md#where-the-script-differs-from-the-spec) stay in the model. D151 separates the comparisons with N and older versions. The comparison with N for changes of CR/LF alone keeps its own bound. For a cut list there is only the oldest dropped witness. A lost piece across that gap needs no assumption about the writer.
- `bases_vs_model` streams the original `small_cases`, 88,992 exhaustive histories (including the one-byte threshold control family) and seeded longer histories. It checks reason, chosen version, splices, and which ranges have piece marks. Separate tests cover cut lists, repeated candidates and saves from another file, the work bound and seven versus eight three-byte characters.

- Controls caught and restored. Skipping the exact return, counting characters in place of bytes, reversing the cut, saves and ambiguity checks, and ignoring what disappears only in the merge each failed. Without the duplicate check `abXYc` was an edit instead of an ask. The old read charges were removed under D151.

Serves `folder_stale_buffer`, `folder_exact_old_text`, `folder_ambiguous`, `folder_two_programs`, `folder_candidates` and `folder_too_many_changes`. Real history readers, the marks after a commit, file quiet time and the candidate transaction are M3 work.

## 3. File names and scans

In `deve-core/src/folder/names` the caller supplies two ordered listings with directory times, and records with node IDs. Directory identity precedes directory paths. Resolve each child's home under the directory **as found**, and apply each rule to the whole set before the next. Only a rename interrupted and matched by path asks for `OtherFile`. A directory rename costs one move. A name at which a host rename arrived counts for the place that the row named. A competing ledger change wins, and the outside name then has no binding to the old place.

- A byte hash is available for the text pass, from a read or from matching saved file attributes. A path alone cannot take a scan-deleted node out of the trash. A deletion in the ledger is still a deletion when a file is found for it. A first observation of absence starts a ten-second wait. Counts of the cohort ten minutes back and the answer to a halt belong to the caller. The pure part decides when to ask and when to forget the answer.
- Only pre-filtered entries can pair. The root rules are built from supplied lines with `ignore::gitignore`. Excluded parents and dot components stay closed. The matcher never looks for other files. Proposals preserve a safe name, or append the extension, then offer successively longer even-length hex prefixes. They stop at all 64 digits. Identifiers are not inferred from names.
- `ignore` 0.4.35 with default features off adds eight packages to the lock, including itself, `globset`, `regex-automata`, `aho-corasick`, `bstr`, and crossbeam's deque, epoch and utils. One compiled set per root, no visitor, thread pool or other rules. Cost depends on patterns. With no product caller yet, linked two macOS probes against the release build, same CLI argument traversal and dot checks, rustc edition 2024, opt-level 3, one codegen unit, thin LTO, debuginfo stripped. Adding the builder, `add_line`, `build` and `matched` over those arguments grew 429,120 bytes to 1,551,632 (+1,122,512). This is the cost of making those paths reachable in a small binary. Product RSS and sharing with other code remain unmeasured.

- `names_vs_model` compares pair indices and marks for both identities, with and without a directory, over all pairs of outside/app steps and sampled states of seeded walks through host steps and kills (20,118 vectors here). The extractor must check the recorded path of an absent directory even if its number appears again. The comparison caught a document mark incorrectly made for a directory.
- Reversible controls caught swapping identity for path, skipping the staged file, an ambiguous hash, ignoring directory times, using the current ledger name on interrupted arrival, reversing the node order, permitting a reserved name or dot component, forgetting consent on a first miss, and postponing the second observation at exactly ten seconds.

Serves `folder_two_sources`, `folder_names`, `folder_renamed_outside`, `folder_deleted_outside`, `folder_lost_candidacy`, `folder_halted`, `folder_ignore` and `folder_names_random`. Directory transactions, actual renames and recovery, creation of IDs for new entries, statistics of earlier scans and their durable consequences are M4.

## 4. Files

The engine will use one interface in `deve-core/src/folder/files`. The macOS and Linux adapter depends directly on the workspace's `libc` (already linked). No new package. The open folder anchors each relative operation. Open the parents one component at a time without links. Compare device and, where supplied on Linux, mount ID. Recheck attributes before and after a bounded read. Enumerate names as OS strings on independent directory streams. Only the operation for `.deve/run` can replace, and only from `.deve/new`. Other moves are exclusive or exchanges. Mode copies the nine permission bits, never the set-ID bits.

- macOS uses `renameatx_np`, `F_FULLFSYNC` and `O_EXLOCK`. For a public file and the status hint, resolve the open parent for `proc_listpidspath` and keep no descriptor on the file while asking. For old files and the attachment trial use `linkat` and `unlinkat` as described under M6 (D151). Linux uses `statx`, `renameat2`, `fsync`, `flock` and a write lease. Its fresh create and lock are one call of Files, but two system calls on Linux. A contender that got the lock first prevents this caller from proceeding.
- The test wrapper works only inside a temporary root of its own. Fail before call n or stop immediately after it, including reads. On simulated power loss undo uncommitted name changes in reverse, as units. A two-directory move needs both syncs. A new file whose name alone is durable loses its bytes. This tests one loss schedule, not all storage hardware, partial sector outcomes or arbitrary outside writes. It is not a claim to have cut power.

- Tests cover absolute and parent paths, intermediate and terminal links, root replacement on the same device, read limits, permissions, mtime, collision, exchange, and a failure or stop after each of eight calls. Four negative controls each failed their own test: accept any root on the volume, force 0600, keep unsynced bytes, require only one directory sync. All restored.

Serves `folder_inside`, `folder_two_renames`, `folder_open_file`, `folder_one_host`, publish, intake and their fault controls.

## 5. The trials of attach

In `deve-core/src/folder/trials`, take a new exclusive lock and try a second handle after an injected one second. Refuse a system that gave both handles the lock. Contention on the actual lock is `FolderInUse`. In a private fresh subdirectory of `new/`, try an occupied and a free target, exchange, compare both identities and read back both contents. Require two file syncs and directory syncs. A missing capability to exchange selects two renames. A false or unavailable answer to any of open, mapped or closed selects the ten-minute fallback. Each invocation of the probes has its own nonce.

The tests `apfs_exchange_identity_and_open_probe` and `image::hfs_plus_two_renames_identity_and_open_probe` run on macOS, the latter creating and detaching a 48 MiB image with bounded `hdiutil` calls. Both had identity and could answer the three open questions. Only APFS had exchange. The test clock checks the delay requested. On Linux run `linux_rename_and_open_probe` on ext4, tmpfs and overlayfs. Inverting the exchange flag failed both Mac tests. Pretending success on an occupied trial name and ignoring the mapping answer also failed. The adapter supplies a broken lock and injects rename and sync errors. These are components of `folder_attach_refused`, `folder_one_host`, `folder_two_renames`, `folder_open_file` and `folder_old_files`. No product command yet.

### Review against the pre-folder tree

Two counterexamples failed before the fixes. With two records for hard links a and b, renaming a to c let a take b's undisturbed home. Reserve all matching homes before considering a link elsewhere. For a deleted 24-byte piece, two insertions of 12 bytes with a concurrent gain between them incorrectly counted as a return. Inspect the merged run order, including MAIN-only gains. Without that gain the same two insertions do restore the piece. Tests cover both.

## M1. The folder and its records

### Ledger, writer and the failure boundary

The eight local tables have their bytes and examples in [3-publish](3-publish.md#stored-bytes-schema-1-folder-rows-version-1). A table-only job never issues a receipt, a commit number or a delivery row. A signed job and its local changes use a single immediate transaction. Validate and stage local rows before judgment mutates any resident replica. A refusal or a stale cut discards both. Reuse the same signing, admission, wakeups and post-commit work as the command path. The queue carries at most 16 hints with up to 512 IDs each. Losing a hint demands a scan.

The initial implementation failed three checks. Reading a truncated record stopped the store, a header could be deleted with children left, and counting kept files read payloads. Local row errors now stop only the projection. An unknown version has its own code. The full audit checks canonical encodings, ownership, a single active binding, paired keys, lengths and hashes. Normal opening and rebuilding do not interpret folder values. A database failure, including a bad page or a redb type error, remains a store failure. Forget uses the detached ID prefix under the writer. It consults keys, including unreadable rows, leaves global evidence alone and requires confirmation for outstanding work. A missing scoped table can be re-created after the last binding is retired. The host cannot infer missing global data.

- The command tests compare the reference ledger and local state through failed signings, wakeups, rebuilds and restarts. A generated sequence checks that any accepted change on a valid cut still passes audit. A fault on either side of the durable commit never separates an op from its record.
- All eight tables were truncated, given a later version and removed in turn on intact pages. In each case a new edit committed, reads worked, and rebuilding, reopening and recovering retained the exact primary ops. The product test uses two real hosts, a CLI write and offline check and recovery.
- Controls failed for a bad frontier, trailing bytes, omitting the audit or a table, losing local rows, admitting a frame one byte over budget, treating a new version as damage, bypassing the paired length or final owner checks, keeping the maximal ID prefix, routing a local error into Stop and reporting a folder error as store damage.

### Binding, stops and controls

The host's device and repository both belong in the identification of a binding. The marker carries the repository ID, a hash of the device's public key and the folder ID. A fresh binding is assembled under an exclusive private name. The same lock spans the rename and store write. Reattaching first compares the run number. If it disagrees, even the private capability probes wait. The two-number handover tolerates a stop after either durable step. An older copy of the store sees the lock or a restored folder.

The Files adapter now takes a mode for mkdir, and can only unlink below its own private directories. Newly created public directories take their parent's mode. On Darwin, an extended ACL, a different owner, group or other write access, or a failed ACL query prevents a negative process-list answer. Even then, a privileged process can be invisible to the caller. On Linux a descriptor asks for SIGURG before acquiring a lease. The test `competing_open_during_lease_survives` holds the window open in a child. Run it and the lease probe on Linux, including a control without F_SETSIG.

- Stop at every call of attach and start, with and without loss of unsynced state. Sync trial cleanup in both the private directory and its parent before publishing a fresh binding. The first tests found reversals under a directory already moved away. Rewinding now respects replacement identities, including both sides of an exchange, a prefix of durable names, empty, half or complete contents and an error after a successful call.
- APFS, HFS+ and exFAT were exercised here. The image tests now use private subfolders in 64 MiB disk images. The first HFS+ root probe after the ACL change reported that open detection was unavailable. On a fresh subdirectory it saw both handles and the final close. exFAT refused the transaction, leaving the directory unchanged.
- Negative checks caught group and ACL access, losing parent rights, deleting an ordinary file, undoing a rename over a later file, ignoring a post-call error, forgetting the durable prefix, retaining all bytes in the half case, accepting another device or an old run, and probing before a restored run was recognized.

### Commands at this cut

`folder.status` reads the binding and the external author's current grant. `folder.forget` accepts the ID and a confirmation flag. Both are local methods without receipts. A local change closes the bind window and requires the host key, as for other host work. A malformed header cannot invalidate the protection of a different, active folder. On damage, status reports the folder code and a detached prefix can still be removed with explicit confirmation. Confirmation names up to 32 old files and 32 open publishes, indicating any truncation. These paths use the product binary over its own socket with JSON, a pseudo-terminal, no controlling terminal and repeated cold starts. The controls caught a missing author hidden from status, an unconfirmed removal, a non-host mutation, missing names without a terminal and an active ID hidden by damage. A missing table and two active headers each keep all readable active IDs protected.

At the Phase 2 pin for this part, P7 part 6 has not supplied the external editor in the initial grant. Tests use a fixture grant. The two CLI commands that depend on the new initialization, `attach` and `detach`, are pending that pin. Their three end-to-end rows remain planned. The grant checks use the existing S2 maximality, lease, clock and revocation rules. The watcher, last scan and document details of status depend on the later parts.

### M1 follow-up before publishing

A bad input to a folder job is a refusal (`FolderRefused` inside the ledger). No row is written, the caller retains its reason and the store stays live. The same bad bytes on a checked page are `FolderCorrupt`. A folder attached to this store answers `FolderAlreadyAttached` on another attach or a forget of that ID. `FolderInUse` means another handle has the lock. Neither has a receipt tag. A previously unknown rejection keeps its name. Exactly one live connection can submit jobs. Dropping it permits the next worker to connect.

**Size of a stored record.** With all options, the two names have a and b UTF-8 bytes, and the 256 visits plus the witness have H heads in total, counting repetitions across visits. A `folder_files` value has **12,856 + a + b + 32 H bytes** in this case. The key adds 48. The 12,856 consists of 263 bytes outside the visits and 257 × 49 fixed bytes inside. Every missing option or absent visit saves bytes. With one head per visit this gives 21,080 + a + b value bytes. Version 1 does not cap H below what fits in a row. The hard bound for a stored value is redb 5.0.0's 3,221,225,472 bytes (`MAX_VALUE_LENGTH`, tree_store/page_store/base.rs). This is no working memory guarantee. For instance 32,768 heads per visit would cost 269,496,888 bytes plus names before decoding and copying. A smaller storage limit, or truncating history early, would change the contract. A new Windows path form will need its own row version. The replace-file tag alone does not make a Windows path valid.

The complete vectors spell the two names, two times, full history, every optional field, every code and four publish variants independently of the writer. The kill test stops the child inside the actual commit and compares every table of a recovered copy with the complete prefix on either side. One entry signs two ops and changes several tables. The other multi-table test fills all eight and removes rows across seven in the same change as two new ops. A normal command checks for preservation of the detached tables under the current host. The same test takes an earlier product binary through `DEVE_TEST_PHASE2_BINARY` to check an actual Phase 2 writer.

The code was broken on purpose in three builds. The tests caught all seven field and tag swaps, writing only the first table, skipping both grant checks or the active-binding guard, missing a grant or reset, reporting proposals as main and accepting two workers. The crashed-child oracle also rejected a mixed recovered image assembled from two valid cuts. With a host built separately at `c1ebd8ef8`, a create on a store with a detached folder and an open removal succeeded. The current host resolved the new node after restart. The audit passed and all eight local tables compared equal byte for byte.

## M2 · Publish, settle, retire

`Bound::batch` takes one text at a time. A batch of at most 64 shares Open and Close, even if a different swap fails in between. Look compares whole bytes through a bounded stream. Equal bytes can advance the heads without touching the file. Stage sets mode and the later mtime, then makes the contents and the name durable. A fresh name excludes open publishes, records of old files and both directories, even if no row knows an old file. Nothing overwrites a name in either private directory. A collision after drawing halts the folder.

Move makes the departure from `new/` durable before Swap. Swap exchanges, or moves the displaced file first and syncs both parents before an exclusive rename. A directory or link that raced with the host goes back. Close names the version from Open even if a newer edit has since arrived. No ledger callback waits for the folder. On a failed call or on restart, settle repeats the directory syncs before pairing. If a parent has itself moved we sync the first surviving ancestor and the new parent supplied by pairing. The caller closes the publish with the name changes. A complete staged text in the public file, or its absence from both private positions, witnesses a visit. A different public text remains unread. Only a settled old file can go, after a fresh link count, open check and fingerprint, and the row stays until its directory is durable. If the clock is missing it cannot start or finish a grace period.

The tests exercise a real engine, APFS descriptors and shared mappings, and an HFS+ volume. The schedule in `publish::tests` interleaves the ledger jobs with the filesystem calls. For both strategies it fails each call before and after the effect, stops at every call and rolls back different suffixes with absent, partial and complete contents. It restarts on the same store and requires convergence without an op. A second schedule races a durable editor save at the rename, stops at every subsequent call and counts the surviving copies. These are injected stops and a model of lost writes. The ledger kill test separately uses a child process. Passing on a Mac says nothing about a Linux lease at runtime.

The scan supplies the paired path, takes in changed old files and does the next publish. Integration with real edits, restarts of the product and CLI evidence follows in M3–M6. The nine product rows remain planned.

A restart itself may be interrupted. At each call up to and including the closing job, a test reports an error both before and after the effect. Only the acknowledged or actually committed job may have removed the open row. It must still be possible to recover an unentered prefix from the old file. If a directory or link is displaced and a second one has reached the public path, reversal reports `PathBlocked` and leaves the publish open. Otherwise each retry would exchange two unrelated trees and hide a different one under `old/`. The next retry with a free path restores the first.

Negative controls changed the delay, grace period, group and byte limits, removed the link, open, fresh hash and collision guards, moved the mtime back, advanced an unseen version, overwrote the earliest witness, ignored the previous record and omitted syncs during Move, Durable, recovery and retirement. The tests caught these, a repeated exchange on recovery and a wrong length from the streaming reader. The first streaming control selected zero tests without the store feature. It failed as intended with that feature. No control remains in the implementation.

## M3 · Intake

### Ordinary saves and the search budget (D151)

A one-space change at the search limit and a suffix on 50,240 characters with 120 changed words both edit N. The former charge for reading is gone. The rule for counting overlapping returns supersedes the old scan for non-overlapping matches.

`diff::lines::Comparisons` compares N once. It replaces the remainder of a block when the 10⁷ search steps are gone. That script also serves for truncation and for every proposal. A second allowance of 10⁷ steps covers all comparisons with earlier visits. Only exhausting this one asks with `TooMuchWork`. The line-ending exception and `TooManyChanges` still apply. Derive earlier lengths in scalars by undoing each visit's gains and losses. Read no earlier text when only saves intervene or when its length difference exceeds the best possible distance so far. Include equal distances.

Look up distinct deletions together, including the dropped witness when needed. Count each start, even within a match. Occurrences wholly inside unchanged runs cancel pairwise. Convert the script to byte offsets once and merge the ranges of starts that touch an edit or cross a seam. Short words of each size share a lookup table. For long words a prefix table avoids comparing a long repeated string at every offset. A new 24-byte window must touch an edit in E. Check for its absence everywhere in N, since an unchanged occurrence far away would disqualify it.

The CLI first produced a second `TooMuchWork` for an ordinary rewrite. Check all 256 published fingerprints of a 100,000-character document, stop the host, rewrite 6,000 characters and lose a 24-byte app passage. The question preserves that save on its own branch. Repeat on the same history retaining the passage. This time the file enters MAIN. Reopen and compare both texts and the earlier checkout. A separate test reads all 255 earlier texts on a tie. The original Python vectors now pass their own work limits to both sides. For 1,024 generated Unicode cases compare grouped results with whole-string counts and novel windows.

Sharing the first counter, charging reads, skipping equality, reading an all-save history, ignoring a tighter distance, losing seam matches and treating old windows as new each failed. The sources were restored and compared after each control.

### From one saved file to the ledger

The worker supplies a quiet interval and the last observed file identity and attributes. Wait for two seconds of quiet and up to one minute for an open file. Require an unchanged read, then sync the file and its parent and recheck the file. Invalid, oversized and otherwise unenterable saves return their code and, where bounded, their exact bytes to the retention step in M5.

The worker loads MAIN and the last published or saved version N. For each pair of visits, reconstruct their visible insertion intervals from MAIN's named diffs. Take the set differences in visible order. The surviving common ranges do not require looking up their text. Only the differing runs contribute characters to the evidence search. On an append over five visits the reader now reconstructs one text view rather than five. Only the search for the nearest version can require more whole texts. A visit referring to a head absent from the loaded replica invalidates the folder. Database errors while obtaining the replica keep their normal meaning.

Three cases required care.

- In a run of 10,000 equal bytes truncated to 4,096, the leftmost deletion ends at 5,904. Its rightmost equivalent reaches the end. Treat this as possibly cut short. Use the leftmost alignment for the ops. The tests include zero, 4,000, and a 4,096-byte change that preserves a distinctive suffix.
- A displaced file inherits its previous visits. A visit also in this file's own list is no evidence of a later save from another file. An exact return to it can be an undo.
- After Swap and before Close a writer can put the record's original text back at P. The staged version can belong in the list even though the observation still matches the previous bytes. As the recovery table requires, do not add an undo. An explicit choice to take the files after a restore can instead make the earlier version current.

The worker decides the base, overlaps and marks outside the engine. The writer rechecks the folder, file, old row if present and current MAIN heads. For new ops it also checks the external grant, branch and intent on its own cut. The same edit cursor and body splitter serve a command (10,000 ops) and the folder (100,000 ops). A dry pass retains the actual terminal heads, including both sides of a replacement. The first signing pass resets the cursor. Limit the new ranges before cloning their frontiers. A test produced 4,097 copies for 1,000 retained marks before this correction. One transaction updates the visits, observed version and latest 1,000 marks, or creates a proposal rooted at N and its local reason. A proposal enters no version on the MAIN list. Limits leave no prefix. Admission of bytes the host must keep is separate from a successful edit.

Tests include a 512-case interval subtraction oracle against individual characters, random whole-file replacements through the store, overlapping versions, an ambiguous slide, separate short-write proposals, restart and revocation. A narrow body forces one-byte chunks. For 99,999 and 100,000 ops the plan reaches a refusing signer. For 100,001 it stops before signing. No large transaction was measured. The existing command tests independently check 10,000. Controls caught switched limits, missed sync, quiet, space and stale-cut checks, lost replacement heads, ambiguous changes, missing proposal deduplication, replayed visits, recovery misclassification, excess marks and a revoked grant reported as I/O.

Eight M3 acceptance rows are waiting for the product host. Earlier folder rows now use the platform lanes and governing sections named by [3-rows](3-rows.md).

### A missed descriptor during acceptance

An HFS+ trial with the full suite running returned false for a live descriptor, true for a live mapping, false after close. The same test passed by itself. Darwin's [descriptor walk](https://github.com/apple-oss-distributions/xnu/blob/main/libsyscall/wrappers/libproc/proc_listpidspath.c#L310-L338) can stop on an unrelated descriptor error and [skip that process](https://github.com/apple-oss-distributions/xnu/blob/main/libsyscall/wrappers/libproc/proc_listpidspath.c#L581-L595). This is one possible explanation. The test did not capture the kernel calls.

Confirm an empty process list once for the quiet period. Two misses still cannot establish that a file is safe to delete. M3 used Darwin's [AT_NODELETEBUSY](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/vfs/vfs_syscalls.c#L6336-L6355) for files under `.deve/old/`. A busy file and its row stay for the next pass. D151 later added a separate preflight and explicit capability trial for older systems. See M6 below. With the process answer forced to false, the old code retired an open file. Both APFS and an HFS+ disk image now refuse the unlink for a live descriptor or a mapping alone and allow it after close. The single lookup control missed a positive second result.

## M4 · Names and the tree

The scan loads places at a tree cut and records at the attached folder. It walks twice from the bound root while holding the folder lock. Both listings must agree on names, file identities, directory times and blocked paths. When only a document's bytes or attributes change in place, leave that document for the next pass. Its name still counts as present, and intake waits for quiet. Dot names and ignored subtrees are never file inputs. Normal scans can use a saved hash only on a match of identity, size, mtime and ctime. The two-second window and one further scan force a read, as does a full scan. An unreadable subtree is no evidence for deletion.

A plan resolves parents before children for creations, and children before parents for absences. It uses the same signing and graph code as the commands. One intent and one transaction cover a portion of moves, record changes, marks, and closure of interrupted publishes. It checks both the tree frontier and every document frontier on which a decision depended, then the exact old rows. The engine never opens the directory. A saved choice survives portions and the first miss. A ten-minute cohort excludes new arrivals, retains recent scan deletions and counts each document once. Consent to missing files ends their old interval of presence. A restore preserves the answer on the record through old files and the public file. When an app deletion leaves an old file without a record the folder keeps the answer until those bytes are accounted for.

The outgoing pass uses exclusive renames. It parks a case change or the first half of a swap under a reserved name. If the other file has not moved at restart the parked file can return exclusively to its source, so both moves can be planned again. A move to an existing directory moves only owned documents. A blocked child keeps the parent record. While an interrupted move is blocked neither half of that directory is imported or considered missing. An app deletion sends an unread text to an old row even if its node has no place now. Removing an empty directory uses a separate directory-only system call.

A file deleted with an unpublished edit needs its missing ancestors as well. When another node has taken its place, even with identical bytes, filling the gap is create-only and the alternate name is recorded with Open. Only a verified match to an unbound document can avoid creation on the first scan. A distinct text at that path gets its own node, and invalid bytes keep their path without a node.

The real-store tests include switched folders, simultaneous names and stale plans, partial portions, first and second misses, 20 files disappearing one at a time, link substitution, ignored children, unread saves after deletion, occupied directory moves, swap interruptions, and a staged file moved over a second document without identity. They drop volatile changes on either side of an exclusive swap. The short seeded walk compares paths, IDs, texts and records with an independent owner map. The longer `folder_names_random` is ignored. The pure pairing decisions also run against `names_model.py` via `names_vs_model`. The thirteen rows await their product surface or heavy execution.

Three reversible changesets gave 6, 5 and 9 failing cases respectively. They removed the frontier checks independently, disabled identity and consent, bypassed ignore rules on a split, bound an arbitrary first file, stranded pending ancestors, forgot an orphan's answer and a blocked child's parent, reimported a partial move, skipped unread bytes and OtherFile, or failed to finish swaps. Restored the sources byte for byte.

## M5 · Bytes that cannot enter the document

An untracked invalid file has no document and stays where it is. For a tracked path, the quiet read first checks the size. At most 16 MiB passes to the UTF-8 check and intake. A pause can also come from the edit builder or ledger limits. No partial edit is committed. Before reporting a copy the worker syncs the observed file and parent. A single local writer job checks the binding, record, open publish and any displaced row again, then commits the exact bytes and pause together. A displaced file now expects those bytes. It can go by the normal rules without another intake. An app deletion that has already retired the public record has no public file to pause. Its old row and copy still commit together.

The 64 entries and 256,000,000 bytes apply across the store. An identical copy for that document costs no new slot even at capacity. The lookup verifies the payload as well as the size index. The job checks free space for the bytes in addition to the 256 MB reserve. With no room for another kept version the pause says `KeptFull` and authorises no replacement. An oversized file is left in place without a copy. The expectation of an old file advances only for a kept version.

A valid save at the public path ends a public byte pause. Only a settled deletion ends a public pause through absence. If the pause came from an old file, another write of invalid bytes can make a further kept copy. Valid text in that old file waits too, even after a restart. Only a document-level resume releases it. The document's history stays at its last text. A per-document restore retries the best spelling of a held alias and will not replace unkept bytes.

Run `cargo test --locked -p deve-core --lib -- folder::kept:: folder::intake::tests::more::held_by_the_character_limit`. All 16 passed here. These include a real character limit, changing the binding or the displaced file between the read and the job, a missing or damaged half of the copy, a re-opened folder, and failures before and after each sync. Duplicate versions share one entry. The quota tests check the inclusive last byte and last slot. Seven CLI rows enter as planned pending product restarts in M6.

Before the fixes, a valid edit of a paused old file entered the document, a missing public path let the scan trash it, a held spelling survived a restore, and a damaged length could allow a replacement. Breaking the quotas and free-space check, deduplication, sync, stale checks, pause or answer rules, capacity code and the missing-length check made 6, 7, 4, 7 and 3 tests fail in five builds. Each edit was undone and compared with the original.

## M6 · The running host

### Folder thread and watcher

The engine lends one connection to a worker. The worker owns the descriptor, the lock, each scan, and the only text comparison. It submits one job at a time. The writer serves at most one such job before returning to the client ring. Requests that need the folder wait on their own connection. Status reads the last progress report even if a device call has stopped. On drain the stop flag prevents new work, the engine closes the store and only then can it wait up to five seconds for the worker. An idle host must learn its binding before it arms the idle timer.

`notify` 9.0.1 is the native watcher specified for the Unix host. It supplies hints, never evidence for an entry or deletion. Use the core event mask, without following symbolic links. A full channel, dropped batch or rescan flag requests a fresh scan. An error also switches to the 30-second fallback. Full name checks normally recur every five minutes. The monotone clock bounds the delay of an app edit to two seconds of quiet or thirty seconds of continuous edits. The retry delay for a fault doubles from one second to five minutes. The missing-file and short-write windows have separate rules. An explicit scan waits through a stale pair, quiet periods, name portions and newly displaced files, and can return with a reported fault.

**Space estimate, before measurement.** The event channel holds up to 256 paths, not 256 events of arbitrary size. The schedule coalesces up to 512 different paths. At a 4 KiB path this is about 3 MiB of path bytes in total plus allocations, excluding the system or library's own batch and watch state. A single display or export can retain one revision between calls. Kept data is bounded by the file limit for one item, unknown files use positional reads. A candidate difference can be larger than either input. The metadata for a scan and the platform's watch records grow with the tree. Neither a 512 MB fit nor a measured cost of the new dependency is claimed here.

### Controls and surfaces

`deve repo status` follows the unchanged Phase 2 call with `folder.status`. The worker does not change the response of `repo.status`. Problem and review pages carry at most 32 items. A block is at most 65,536 bytes with a revision stamp. Text blocks end on a scalar boundary. The client checks advancement and identity before publishing an exclusive export. A damaged length refuses both export and discard. A missing or replaced root does not hide the store's copies and supplies no stranger's files.

An expired editor grant prevents intake. A clean file can still follow an edit with a valid author. A missing wall clock admits an unlimited grant only. A missing run number needs a decision. The folder stays halted through the durable installation of a new number. Clearing the halt and saving the answer share the last transaction. Otherwise a kill can leave a confirmed answer which the next start will not recognise. The CLI identifies unresolved requests and asks once for consent. It leaves the journal as it found it.

The product tests in `cli_folder` use the command binary, a real store, outside writes and a second start. Tests needing a barrier use a child host with named hooks and a controlled clock. They exercise withheld and live notifications, fault and idle times, HFS+ gaps, active mappings, interleaved authors, kills at each publish step and restores from each of those backups. The ignored `folder_random` prints its seed. A shorter walk runs normally.

Three reversible control builds failed 8, 7 and 7 checks respectively. They extended publication and retry deadlines, allowed a link traversal or overflowing event, mixed readers or page offsets, permitted changes from another key, armed idle too soon, suppressed an errno, missing indicator or watcher failure, trusted an inconsistent length, hid store copies, refused clean neighbours, or omitted spelling, stale scan, durable answer or journal checks. All changed sources were compared with their originals on restoration.

### Attachment and grants

The editor from `init` is the one which enters the files. With an older store, a terminal on an owner build offers a separate P7 grant. The root signs for the host's device and a single external editor with text and tree rights. A returning folder needs the same actor. The prompt shows the scope and always asks, even after `attach --yes`. Without that key path the refusal gives the exact grant command. An unprivileged build does not link owner operations.

The host tries the directory before showing counts. Declining releases the lock and removes only the trial directory it created. Confirmation repeats the trial and compares the root, spelling, file contents, visible frontiers and counts to the preview. A changed offer needs a new decision. A grant, a preview and a confirmed attempt are the most a single invocation can do. The committed binding is visible to status and protected against forget even before the worker replies. The client requests a scan so an immediate detach after a successful first scan leaves the exported files. Detach itself keeps both the records and the files.

The 11 product checks passed. They include a real first grant and undo, declining a proposed grant, revoke and re-grant, a changed preview, document collisions, switching directories, a foreign marker, an ineffective second lock, exFAT with the pre-existing files compared by name and bytes, and a kill at seven steps through installation. Disabling the preview, grant, detach and refusal checks failed seven tests. Using a cached active ID let forget remove a just-committed binding. Before the status fix the same pause reported `NoFolder` instead of the ID. Both controls were restored.

### Renames on a disk that folds case

On a case-insensitive volume, moving `a.md` to `A.md` and `b.md` to `a.md` together could strand an unread save in the private directory. Look up the target slots before moving the sources at each level. A document already in that slot has priority. Other contenders are ordered by ID. Once moved, a file no longer offers its slot to the next arrival.

Make the reservation in `folder_old` in the same commit as opening a rename through a private name. The document and its history remain available there. The open rename excludes that hop from intake and retirement. Release it in the transaction that closes the rename. After a kill with both names occupied, use the same exclusive retry as on a live pass. Persist each changed destination before the attempt. These are existing rows.

The short permutation test selects three distinct spellings from `a.md`, `b.md`, `c.md` and their initial capitals in all 120 orders. It appends to all three open files at each rename and directory sync, imports the saves and checks the placements again after restarting. The product cases exercise a case change in a chain and a SIGKILL with a late descriptor save, new occupants and two restarts. The store test also stops after a changed name has landed but before syncing it, without file identity. Four controls failed 2, 2, 1 and 3 checks respectively by omitting the reservation and exclusive retry, leaking a reservation, allowing early retirement, or failing to respect the current occupant and record the new target. All were restored.

### When a broken file still needs an answer

One missing scan could release a pause even when the same bytes came back before the second. Keep it until the absence is settled or the user asks to fill the gap. A restore answers the copied bytes once. Consume the answer when recording them, even if publication has to wait. Compare against the previous copy too, in case another save already reached the file before that job. A later broken save stays on disk with its own pause.

Before discarding a kept version, check its document in every binding, including detached folders, and both possible expectations of every displaced file. This check and the deletion use the same writer job. A reference refuses the command with `PathBlocked` and the command explains why. The product tests cover a return after one miss, a kill after the answer before publication, a detached reference and a displaced file still held open. Controls that spent an answer again, ended a pause on one miss or ignored the second possible fingerprint failed four tests. Ignoring the active records and the main old-file expectation let both product discard commands succeed. The original sources were restored and compared. All 18 retention and 13 invalid-file product checks passed.

### A directory removed outside the notebook

Deleting a directory can take only its visible children. A hidden child keeps the directory and all its ancestors in the ledger. It does not ask for a new directory on disk. A live child which needs a file there does, including a move with a record still under a different parent. Decide these bottom up and do not pass a parent's block over a child's existing reason.

Keeping the ancestors exposed another error. Even after the ten seconds had expired, the host waited forever for a directory with a hidden child. A product scan ran out of time again in isolation. Status at eleven seconds showed one pending ancestor and a spurious `PathBlocked` on another. After its own interval the directory no longer adds a wait. A child that needs more time keeps its own. The 21 related core and three product tests passed. Three core tests caught the reversed name rules. A separate control left both ancestors pending in the product. Sources were restored exactly.

### Writes during a scan

A regular file can change before a read is complete or between the two lists. Keep its name and identity, and withhold both hashes. Do not infer a rename, a deletion or a first publish from those bytes. When the disk has no reliable identity, defer a competing text match as well. A real change of names, directory times or file identities still requires a fresh pair. Schedule another look even for an untracked file. A different hash breaks the two seconds of quiet even within one timestamp tick.

The first version left two hazards. Omitting an unstable but present file from a group of three made the other two disappearances halt the folder. Dropping the user's answer on a deferred file could import a restored text after a kill. Count the file as present. Save the answer on its record without ending an unfinished publish. Through a first publish with no record yet, keep the answer on the folder.

One test changes the same file on three consecutive scans of 200 files. The other 199 get their names on the first pass. The product cases combine an in-place writer, a clean edit from the notebook and an external import. The writer settles last and its text is admitted once. Tests also cover both identity modes, the lost answer at both points and quiet on matching attributes. Controls that discarded the decision or the home, removed a changing entry, admitted the unstable name or kept the original quiet deadline all failed and were restored byte for byte.

### Directory spelling on HFS+

A successful create can give a name back with different bytes. Observe the exclusive trial in the private staging directory on this volume before opening a publish or a rename. Its directory spelling goes in the destination and the record. The original ledger name stays in `chosen_for`. These fields already exist. Leave filenames elsewhere on the volume alone. On first contact with a populated directory, preview and intake both look up the proposed names on that directory. A single-link file or a directory can be matched by its current slot. This lookup does not rely on identity surviving a move.

Two HFS+ cases first failed with `PathNotFound`. Fixing the outgoing side alone still offered to import and export two equal documents. The CLI now counts both as equal. A nested directory and its document retain their original spellings and IDs through restarts with no new ops. Two renames in the notebook, one edit and an outside rename add exactly four. An outside change of normalization on APFS still renames the node. The five product checks and 40 normal scan tests passed. Using just the requested spelling on write, then just literal equality on attach, each reproduced one failure. Both controls were restored exactly.

### Errors in the ignore file (D151)

Parse each physical line of `.deveignore` as UTF-8 and a gitignore rule. A bad pattern gives `FolderIo` and bad bytes give `NotUtf8`. Skip those lines and show the first one in `folder status` and `repo status` using the existing `deveignore_line`. Count blank lines and comments. Do not echo the pattern. Recheck the file's bytes after pairing, since writing in place can leave both the directory times and file size unchanged. The attach preview also covers the rule bytes.

Keep both good rules on either side of a bad line. Existing documents can still move, take in a save or receive a publish. A deferred document counts as blocked in the preview. Give it no new ledger node or otherwise empty ancestors until the repair. Reattaching or restarting does not waive that check.

When the file cannot be read at all, keep the last scan time and report the path and cause. Leave outside saves and missing names for the retry. Continue publishing to active, recorded places after checking their bytes, excluding those known to be frozen. Choosing a new path, renaming or restoring a missing file needs a name pass and waits for readable rules. An exchange of two identical files first sent an app edit into the wrong one. On volumes with identity also check inode and birth time at Look. Without identity the path and whole text still decide.

The original scan refused malformed lines and lost progress on a neighbouring publish under `EACCES`. The product tests remove read permission as an ordinary user, restore it without a watcher hint and check file contents, document identities, status, history and authors after a restart. Controls caught a stale pair, wrong preview, missing warning, discarded later rules, premature admission, thawing an excluded document, a wrong target and stalled publication. All control edits were restored and compared.

### Which file times can stand for a read

On HFS+ two writes of four bytes in one second had equal identity, size, modification and change times. After a restart an ordinary scan reused the first hash and missed the second text. Check both times against the wall clock sampled before the look. Only attributes at least two seconds old, to the nanosecond, can enter the record or supply a cached hash. Use the same decision at intake, both sides of pairing, an equal publish and the end of an open publish. Without a clock, read again.

A matching fingerprint can still settle this pass. That includes an unchanged file at its original name if another name in the transaction was refused for lack of an editor grant. Stage checks the bytes again. No persistent state is added.

Four reproductions failed before the fix. Allowing young attributes at all sites failed six checks, including the HFS+ restart and both publishing strategies. Requiring stored attributes after the grant refusal failed the clean neighbour case. The sources were restored and compared. The affected suites passed 110 ordinary core checks and six product checks. Two ignored checks were left for the heavy suites.

### Marker errors

A read failure at the root, the marker or the run number must leave the binding unchanged. A missing or different marker still halts the folder. A persistent absence used to submit the same halt transaction on every retry. Once recorded, the same reason needs no writer job.

Fault tests inject EIO before and after the calls of verification. The product test removes read permission from each marker separately. Initially the two displays gave only `FolderIo`. The new folder status response now includes the OS error number. An edit commits while the file stays unchanged. Restoring permission lets the next automatic scan publish without a decision, and restarting adds no op. The two marker checks and four product tests passed. Treating a failed read as missing and repeating a halt broke two checks. Suppressing the OS error number broke the CLI test. All sources were restored and compared.

### What can be tidied after a crash

An extra directory under `.deve/new` stopped an ordinary scan with `FolderIo`. A regular file with an unknown name was silently removed. Read “emptied” as removing recognisable private material only. The host reserves names of 32 lower-case hex digits for stages. An open publish protects its stage. A run temporary must carry a prefix of its number. A regular file needs one link and the host's owner. An outsider who exactly imitates a private stage on this account cannot be identified from its name or contents.

Give a spelling check its own exclusive directory, so an interruption no longer leaves an arbitrary name at the top of `new`. Check the entire shape of a trial or a spelling directory before removing any member. Never recurse into another directory. A new occupant at the final sync stays and prevents just that directory's removal. Leave unknown files, links, directories and the contents of `old` alone.

Four core checks and a product restart failed before the fix. Tests stop after each call of the spelling check, include mixed and malformed trials, a write during cleanup and interrupted stages, and check another publish through two restarts. Taking foreign names or an open stage, leaving a probe and refusing the late arrival failed five checks. Misrecognising run or probe contents failed two. Both controls were restored exactly.

### Random schedules for saves

The ordinary test `folder::walk::every_outside_save_has_a_file_or_a_verified_version` runs seeds 19, 2006, 5001, 5006 and 5008 with exchange and two renames. Even seeds ask about open files. Odd seeds use the ten-minute rule and close the handles within that time. Two editor buffers write in place, save by rename, use a backup or keep writing through a descriptor. Saves, removals, app edits, stale jobs, I/O errors, stops and loss of unsynced changes can interleave. Only an outside overwrite or removal releases an obligation. At every step, compare the remaining saves with files and ledger texts actually reconstructed at their named heads. After twelve quiet steps the record, file and main text must agree, no open publish or staging or old file may remain, and every previously verified text must still read back.

The release test `folder::walk::folder_save_walk` prints the seed and strategy for 5,120 seeds under both strategies, on up to eight threads. It is ignored here. Run it with `TMPDIR` on a memory disk: its power losses are simulated, so nothing depends on a real flush, and on the disk of a Mac those flushes take over four hours in one thread. These walks check the preservation of outside saves. A separate question about a mark for an app passage in a combined publish awaits a rule.

To reproduce the `old` control, in `Displaced::inspect` prevent both the length mismatch and the fingerprint mismatch from selecting `Changed`. Run `cargo test --locked -p deve-core --lib -- folder::walk::every_outside_save_has_a_file_or_a_verified_version --exact`. On this Mac seed 19 with exchange first reported a lost outside save at step 16. Failing the last quiet pass also failed the test. Both edits were removed and the restored sources compared. All ten ordinary walks passed.

### No idle folder thread after detach

A preview that ends without consent and a one-off review of a detached store need a worker only for that call. A detach ends the ongoing run. The worker hands its single engine connection back to the engine queue. The queue alone can submit a new command. It returns the connection only for a pending request or an unfinished block sequence whose reader is still connected. A disconnected caller cannot cancel a request already sent to the folder. Neither the command nor this handoff makes the engine wait.

Two product tests timed out waiting for the thread to exit, then failed again separately. They now observe the thread actually starting and ending, a new attach, reading all three blocks of an export, disconnect after one block, and the bytes after restart. Ending the thread between blocks caused a second start and failed the IPC barrier. The control was restored byte for byte. Twelve product tests of the lifecycle and detached requests passed.

### Signer and builder errors on a scan

A rejection unknown to the builder kept its name inside core, but reached a waiting scan as `FolderIo`. The peer also rejected a signer's actual refusal for that call. The command now carries the same code as a write that fails for this reason. As with other builder defects, the name from the ledger stays in the core error and the existing wire detail is empty. Only writes through the host can report a builder defect. Among folder calls, only the scan can directly report an error signing an op. The grant check at attach can also report a missing clock.

Both boundary tests failed first. Confusing the two signing failures and allowing the client to accept a signing error for a read broke the two tests again. After restoring both files, the twenty related checks passed.

### A scan breaks quiet when the file disappears

A missing file could reappear with the previous inode, length and coarse timestamps. An earlier observation still supplied two seconds of quiet. The folder also kept typing clocks after a document left the live tree. At the end of a complete scan, retain clocks only for live edits and observed files. A retry skipped by backoff keeps its evidence of quiet unless the public path was missing. A displaced file and the public file have independent intervals.

Both cases failed before the change. The six pace tests passed. Retaining stale timers broke three cases. Resetting quiet during backoff broke one. The sources were restored and compared. Thirty ordinary core checks and 18 product cases passed. One long walk was left ignored.

### Select the same mark or the same bytes

Clearing the newest mark can free its number. A second save can put another mark there. A request using the first key used to clear the second mark, including after a restart. The identifier printed by `folder marks` now includes a hash of the canonical mark value with the document and number. Check it on show and in the writer job that clears the mark. The table is unchanged.

A name left in `.deve/old` without a row can still receive a save. Its old key used to export or discard the later bytes. Include the content digest with the exact native name in the key. Fingerprint only the requested page, at most 32 files. Check ownership again on every operation. Require the same digest and a single link to discard. Refuse a visible holder. Outside interference with the private directory or a writer invisible to the system after this check remains outside the guarantee.

On HFS+ a writer even restored the original bytes between the second and third 64 KiB blocks without changing the reported times. Checking just the file at the end missed the mixed copy. The host checks the final revision and the CLI checks the digest of the blocks actually written before the export becomes visible. The tests also cover 65 files and a new hard link. Omitting the checked keys, link guard and client digest failed four product checks. Misaligning the second page, showing a later mark or dropping the final read failed three. Both controls were restored byte for byte. The twelve related product tests and both Clippys passed.

### Tests after connecting the worker

Remove the provisional dead-code allowances for the diff and the folder. The real two-device test checks the order of first publishes, so the unit test can exercise the suffix iterator without a second implementation of the selection rule. The worker needs only the outcome of a candidate write. Four tests now read back the only candidate from the committed store. A second candidate and skipping an available spelling failed three tests. All three passed again after restoring both files. The 57 affected core checks, the product case and Clippy for both targets passed.

### A move can change the volume

Copying an APFS folder to HFS+ with the same marker and run, then using `move` and `restore`, left the host reporting the old exchange strategy. An inode and birth time are local to a volume. An explicit move under lock now repeats the probes even if those numbers agree. When the folder is halted it keeps the question. Recheck on a whole-folder answer and commit the results with the answer after the new run is durable. A failed probe cannot release the halt.

The HFS+ product test failed first. It checks the original file and run before consent, the candidate with the external save, two renames after restart and a subsequent edit. Core tests failed with stale capabilities for both a restored directory and a matching root, including a move during a missing majority. Reusing the previous results broke two tests. Skipping the probe for a missing majority broke one. Both controls were restored exactly. Eleven binding tests and the product tests of a move, lost acknowledgement and missing majority passed.

### The first equal file can fail independently

A new binding can encounter a file with the name and contents of a known document. A failed sync of the file or its parent, or a change before the last check, aborted the pass and blocked a neighbouring import. Use the same durable observation for this case, intake, publication and restart. On failure reserve the name for this pass, without binding it or publishing a second spelling. The next look can match it or import the new text separately.

Both checks failed before the fix. They inject EIO before and after each of the three calls and a late in-place save before the final check. Failing the whole pass again broke both tests. Comparing only the inode missed the late save. Both edits were restored and compared. The 38 core cases, four product tests and both Clippys passed.

### One session check

A write to the folder requires the host session. Check once before choosing the engine or the worker. Extend the existing rebound-session test to both attachment commands. The test passed on both sides of the refactor. Returning a different refusal for each new case separately failed the test twice. Both controls were restored and compared. Five product checks and both Clippys passed.

### Publish and recover through the product

The macOS `cli_folder` image tests allow 180 seconds per `hdiutil` call
and report its exit status on failure. A guard covers creation and
attachment. It detaches the whole device from the attachment reply. If
the reply is lost, it looks up the exact image path in `hdiutil info`.
The tests reject a partition or a different image, drop a real HFS+
attachment without its reply and check that the image is gone. A failed
detach leaves the temporary directory intact.

The CLI restart tests run 80 publish scenarios. The native volume supplies 16 stops or failures across the eight steps and 20 saves before the swap. The HFS+ image repeats those, adds a stop and a failure between renames, and stops there with each of the same four saves. Two more cases create a new file in the gap, once followed by a kill and once with the host still running. Reopen the store after the last host exits. Check for no open publish, confirm the record against the heads of MAIN, and replay the actual heads of both the document and any candidate. A hash alone cannot show that the named version still gives those bytes.

For a suffix deletion that leaves just `begin\n` of `begin\nend\n`, either newline could have survived. The app appended at the edge of that slide. Preserve the prefix in an `AmbiguousSlide` candidate. With the prefix `begin` alone the insertion and deletion are unambiguous. Both enter. In the 10,000-byte case the 4,000-byte file enters at two seconds and its previous version remains readable. Empty files and 4,096 bytes still have no candidate at 59,999 ms. At 60,000 ms both copies are in candidates and the documents are back on disk.

The two product checks failed with a 59-second wait and a public collision treated like a collision in the private directory. Pointing the published row at its previous heads and a candidate at its base, while retaining the right fingerprints, failed all five replay tests. Both controls were restored exactly. All 111 ordinary cases in `cli_folder` and Clippy for both targets then passed. Its ignored entry point only runs as a child of a test.

### A busy unlink at the end of recovery (before D151)

With four test threads the interruption schedule once failed at its first retirement assertion (187 passed, one failed, three ignored). Alone it passed. That assertion did not report the inspection result, so the cause of this occurrence remains unknown. Holding a real descriptor through one unlink on macOS reproduced the failure with `Waiting` after `remove`, even after the grace period had passed.

At that point only the test's final convergence check changed. Keep every numbered call and transaction in the fault schedule. Afterwards allow up to three scans for a busy unlink, checking the last call, the unchanged row, the single link and the actual bytes on each wait. Both a late change and a descriptor still held on the third attempt failed their controls. Restored the source after each control. The four-thread rerun passed 189 core tests with three ignored. Both Clippys, 141 model and protocol tests and the server build check passed.

### An older store on the server build

The ordinary test client always builds the default product. Test a separate server and attach client built with `--no-default-features` and check that their dependency tree omits the root libraries. At a terminal this client must give the grant command without asking for a root file or touching the directory. After a restart, supply the root file to the owner product and pass it exactly the printed grant arguments. The server client can then attach. Check the text, external author and binding again after a cold start.

Omitting tree rights in the advice failed this test and the default client's non-interactive case. After restoring and comparing the source, all eleven attachment tests passed. An earlier Phase 2 binary at `c1ebd8ef8` also repeated the detached-store check successfully. Both Clippys and the no-default-features check passed.

### Limits through the product

Bind the CLI rows to the product tests, including the platform-specific volume trials separately. The long randomized names comparison remains planned until its release run. The product now exercises an unrepresentable base by reducing only the test host's body size to 150 bytes. This is the normal builder refusal with a small base. A history with 32,000 heads was not constructed.

Use the real limits for a 16 MiB plus one byte file and 65 consecutive invalid versions. Even an explicit restore must leave the uncopied bytes in place across restart. Check the pending app edit after the large file is replaced. For the 65th version discard the first, export the newly retained bytes and require a fresh restore decision. Check the export again after restart.

The new base case first failed without the injected bound. Raising the retention count, reporting invalid UTF-8 for the oversized file and removing the body limit failed all three cases. Restored the sources exactly. All five product limit tests and 18 core retention tests passed.

### Several writers in one publish (D151)

Compare a published passage one insertion at a time when each insertion supplies at least 24 bytes. Join shorter neighbours before testing. Consecutive runs of one insertion still belong together across a gap in its offsets. Only adjacent marks of the same kind from the same original passage join. Returning deletions retain their original extents. None of this changes a stored row.

A save can insert between two retained characters. That ends the run of matching bytes even when no character was removed there. Translate these gaps from the chosen base to MAIN for the second check. Earlier app insertions do not end the run. Keeping every character is still sufficient. This insertion rule is in the spec and absent from the Python model. The accepted limit remains for adjacent short insertions from several writers.

Walks 19 and 2006 first lost the app's passage without a mark. Check every app passage in those schedules except one removed from an editor's own buffer. Replay both original histories from `marks.py` independently of the calls each volume needs. The product also lost the eight Chinese characters at the start of a combined publish. With and without a restart before the next save, `marks show` now gives those eight and a checkout at the original heads gives the complete publish. Test both sides of 24 bytes in English and Chinese, a 60-byte passage interrupted by insertions, an earlier app change, the gap witness and touching ranges in different visits.

Disabling the cut failed the exact model replays and both scheduled walks. Joining across visits, separating a returning deletion and dropping insertion boundaries failed five checks. Splitting one op at a missing offset and ignoring the shift of the app's prefix failed two. All changes were restored and compared.

### macOS old files (D151)

A negative process lookup cannot authorize retiring an old file. The host still uses libproc for a public file's quiet period and for the best available holder in status. The kernel now answers for a private old file. Changes to the question, the clock and the trial do not change stored bytes.

- At attach, ask by making a hard link and trying to remove it with `AT_NODELETEBUSY`. Require refusal for a descriptor, refusal for a mapping alone and success after close. With no usable flag, including injected `EINVAL`, the ten-minute grace period and the unflagged final unlink apply. This leaves the documented risk of writes through a descriptor after the ten minutes. macOS 15 was not available.
- For a single name with a successful trial, ask on `new/held-<old token>` before reading. On a refusal remove only the new link without the flag. Treat `EBUSY` as busy, a permission denial as a per-file grace period, and an I/O error as a failed check. A group-writable file can now go immediately if closed. Extra names belonging to others still prevent retirement.
- After the question, require the original file with a single link. Compare all attributes across the read. Sync `new/` before removing the durable name so that the second link cannot return alone after power loss. Then check the whole stat again, remove with the flag, sync `old/`, and finally retire the row. Never weaken the flag after a failed final unlink. During startup remove a stranded second name only with the row and both links to the same file. Recognise the trial's alias only within the complete set of expected trial files.
- Linking and unlinking change ctime. Compare the previous final stat with ctime **before** this question for quiet only. Also compare a digest when reading a changed old file within the intake bound. Carry an unanswered save from the name scan to the text pass without asking twice. A writer can hold a file over 60 quiet seconds. Then its edit is taken, but the file stays until close.

Four tests failed before the change. The fault adapter now undoes a link removal by linking the surviving inode. Tests stop or fail each step through the transaction, including the extra cleanup after a busy answer. Power-loss schedules drop different suffixes of unsynced changes. A test kills a child host while the second name exists. Parent writers opened the file before the link, after it, and between the last stat and unlink. Each late edit entered once and survived a cold restart. A manual clock checked 59,999 and 60,000 ms. The initial convergence helper expected every busy wait to end at the final unlink and failed also alone. Its assertion now permits the earlier busy result and still checks the bytes, link and row.

Controls substituted the process list, skipped the public check, mistook our own ctime change for a save, missed a write within one clock tick, ignored `EINVAL`, treated `EIO` as a permission denial, omitted a sync, removed unrelated names, leaked trial names, mishandled a busy answer, removed the final guard and shortened the wait. The affected tests failed and the controls were restored byte for byte.

### P7's complete command table with the folder

The first test gate on the final Phase 2 pin stopped in `cli_json_catalog`. The help now listed 13 additional leaves. The original traversal also missed three lists that are commands even with no subcommand. Read both signed tables, traverse optional groups as well as leaves and keep the three original exclusions. For each of 48 JSON commands check success, refusal and a usage error with its complete name. Use an actual directory, a saved-over passage, a kept file, a candidate, a move and cold starts for the 16 folder commands. The fixture owns its attached hosts even when an assertion fails.

Four more assertions failed in the status and concurrent launch tests. All five failures repeated alone. Keep the exact Phase 2 `repo.status` result with and without an attached folder. After success, require the second `folder.status` request, the human summary and a separate JSON page when attached. On refusal of the first request there is still no second call.

Removing the second query failed all five checks. Making the marks subcommand mandatory or dropping the final word of `folder marks clear` failed the catalog. Restored each control byte for byte.

### Exclusions across a restart or a directory move

Two product checks found writes to a file that should have stayed frozen.

- Exclude `c.md` after its first publish and edit the document in the app. Restart with the rules file unreadable. The file received the pending edit while status correctly reported `FolderIo`. The record has the same bytes whether a rule froze it or it remained active. To keep the freeze without changing the record format, wait for a full classification of the bindings in this run before allowing publishes during an outage (D151). A partial name pass can change those bindings. A pass stopped at the initial read of the rules leaves them alone. No wall clock is required for this decision. A previously classified active file can still receive an edit during an outage.
- While detached, edit `one/c.md` and rename `one` to `two` in the ledger. The rule `two/c.md` applied on reattachment, but one publish had already happened. A child can keep the same parent ID and leaf while the parent's rename changes the full path. Check the current path even for a retained name.

Both cases now keep the file unchanged until the rule goes. Check the document, its author and the saved bytes after restart. A test with a controlled clock reproduced a retry deadline hiding a new exclusion, first at the same path and then during a parent rename. Resolve the child's full path before skipping a retry. A new exclusion also supersedes the old error when recording this pass. Removing the rule takes effect on that scan. Controls allowing the early writes and retaining the earlier error failed all three checks. Keeping the exclusion past its removal or skipping the new status after a parent move also failed. Restored each control byte for byte. Both product scenarios also passed independently in fresh repositories.

### Follow-up on retained passages

A saved insertion that survives an edit of an older base is Kept. The test
`a_saved_piece_surviving_an_older_base_is_kept` failed with SavedOver for
the saved insertion next to a retained app insertion. The comparison with
13,800 histories (seed 4242) then had no mark differences. One decision
differed. The model slid already placed edits again, shrinking the first
range from [0, 2] to [0, 0] in case 8715. With the original slide ranges,
every decision agreed. In 160 cases both asked for different reasons.
