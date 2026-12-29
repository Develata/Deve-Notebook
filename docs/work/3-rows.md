# Phase 3 spec: acceptance rows, and where the old behaviours go

- **Status:** [Phase 3](3.md) spec (D125, D129, D132, D151). See [build steps and evidence](3-build.md).
- **Read at `main` 9cb72b8e1:** the roadmap's gates, ADR 0022 and [2-p8.md](2-p8.md).

## Rows for `flows.toml`

Each part enters its rows in the change that builds the flow. All have `phase = "3"`, `mode = "automated"` and the lane `linux+macos`, unless the row says otherwise. `spec` and `quote` point at the section named in the last column.

**How they are tested.** The test starts the product's host on a real folder, saves files as a program outside would, and reads back through the CLI, the files, and the CLI again after a restart. A test build of the host can be stopped or killed at a named step, as P6's crash tests do. "Kill at every step" runs through all named steps.

### The roadmap's gates

| ID | Outcome | Gate | Due | Surface | Section |
|---|---|---|---|---|---|
| `folder_missed_event` | With a watcher that reports nothing, a save is entered by the next scan, once, by the external editor. | A1 | M6 | `cli` | host, Watcher and scan |
| `folder_cut_short` | A program that dies after 4,096 of 10,000 bytes, or with an empty file, leaves the document as it was. After a minute the file is whole again, and a candidate has the short text. One that dies after 4,000 bytes is taken as an edit, and the history has the rest. | A1 | M3 | `cli` | intake, When a text is taken |
| `folder_stale_buffer` | A program that loaded a version before the last publish adds a line and saves: the document has its line and the edit published meanwhile, and `marks` shows `Kept`. If both changed the same words, or `MAIN` has an edit that was never in the file and the text looks nearest to that, no text of the app's goes: `MAIN` is unchanged, or keeps it. | A1 | M3 | `cli` | intake, Which version |
| `folder_exact_old_text` | A save that is exactly an older text takes the later edit back in one edit by the external editor, `marks` shows `TakenBack`, and the history still gives the text that went. | A1 | M3 | `cli` | intake, A save that is exactly |
| `folder_kill_after_confirm` | The host is killed right after an edit was confirmed, with a save outside not yet read: after a restart both texts are in the document or its candidate, and the file has the document's text. | A1 | M2 | `cli` | publish, After a crash |
| `folder_write_fails` | With the folder read-only or full, an edit is confirmed and reads back, `status` names the document and the fault, also after a restart, and the file follows when the folder can be written. | A1 | M6 | `cli` | host, When something fails |
| `folder_save_before_swap` | A save `E` just before the swap of `N`, and a kill at every step after it: `E` is entered exactly once, by the external editor, on the version that the file held, and the author of `N` is unchanged. The same if `E` is exactly the beginning of `N`. If `E` is empty, a candidate has it. | A1 | M2 | `cli` | publish, A publish |
| `folder_kill_every_step` | Killed at every step of a publish, or with each call failing once, and no save outside, the host adds no op, and the file, the record and the document agree in the end. | A1 | M2 | `cli` | publish, After a crash |
| `folder_two_renames` | The same two on HFS+, and a file made in the gap is not replaced but entered. Lane `macos`, on a disk image. | No exchange (D120) | M2 | `cli` | publish, A publish |
| `folder_windows_1177` | After error 1177 of `ReplaceFileW`, and a kill in that state, the document's file is there again and no text is missing. Lane `external`, `phase = "6b"`. | 1177 | 6b | `external` | publish, A publish |
| `folder_blocked_document` | While one document's path is blocked and another's file is no text, edits of a third are confirmed and reach its file. | A3 | M6 | `cli` | host, Who does what |
| `folder_two_sources` | Two devices each made `计划.md`. Whichever order their entries arrive in, both texts are in the folder in two files, and both read back. | names | M4 | `ipc` | names, Two nodes for one name |
| `folder_interleaved` | Edits by the CLI and saves of files alternate, the host is restarted between them, and content and authors are right at the end. | both | M6 | `cli` | intake, What is written |

### ADR 0022

| ID | Outcome | Due | Surface | Section |
|---|---|---|---|---|
| `folder_bytes` | CR, CRLF, mixed endings, a BOM, NFD, NUL, U+2028, U+2029, NEL, tabs and no last newline: after a publish, a forced scan and a restart the file's bytes are the document's, no op was added, and the Frontier is unchanged. | M2 | `cli` | intake, Which diff |
| `folder_line_endings` | LF, CR and CRLF conversions, mixed endings and a last newline added or removed give the smallest set of CR and LF insertions and deletions. Each searched gap is minimal through distance 10,000. Above that it is replaced whole and counts as 10,000. Every other character keeps its ID and author. With the op count below its limit, searched gaps totalling 99,999 or 100,000 pass, and 100,001 gives `TooManyChanges`. Include gaps needing no search, which count as zero. | M3 | `ipc` | intake, Which diff |
| `folder_ambiguous` | An item added to equal items is one insertion. If the document changed the items meanwhile so that the place matters, a candidate has it and `MAIN` is unchanged. | M3 | `cli` | intake, What counts as ambiguous |
| `folder_not_utf8_new` | A new `.md` file that is no UTF-8 is untouched, `status` names it with `NotUtf8`, and no document is made. | M5 | `cli` | publish, Bytes that are not a text |
| `folder_not_utf8_tracked` | A tracked file becomes invalid at the first scan or while the host runs, with and without an edit waiting: no op, `NotUtf8` for this document only, nothing written over it. | M5 | `cli` | the same |
| `folder_not_utf8_resumes` | When it is a text again, that text is entered once by the external editor, as an edit of the version last written if its writer had that one. | M5 | `cli` | the same |
| `folder_not_utf8_old_file` | Invalid bytes found in the old file, after a kill that followed the swap or by a write through an open descriptor: the document pauses, and only `resume` ends that, once. The record does not move by it. | M5 | `cli` | the same |
| `folder_kept` | Each version of such bytes that `status` has named, since then its transaction has returned, is exported byte for byte, after a restart and from a copied store too, until it is discarded. | M5 | `cli` | the same |
| `folder_pause_kill` | Killed at every step of a pause and of a resume, the host has the bytes and the pause, or neither, and then looks at the file as it is by now. After `resume` the bytes are still in `kept`, without a pause. | M5 | `cli` | the same |
| `folder_recovery_states` | A kill after the swap, and then `P` holds the new version, the old one, a new text, invalid bytes, or nothing, each with and without a still newer edit: files, record, base and authors are as the table there says. | M5 | `cli` | publish, After a crash |
| `folder_path_taken` | Before a document's first publish its path holds the same text, another text, or invalid bytes: bound without an op; two documents in two files; the file untouched and the document beside it. | M4 | `cli` | publish, A path that is taken |
| `folder_lost_candidacy` | `a.md` renamed to `a.txt`, then a new `a.md`. If two scans 10 seconds apart have found no `a.md` in between: the first document is in the trash with its history, and `a.md` is a new one. If not, also after an hour in which no scan ran: `a.md` is an edit of the first document. In both, `a.txt` is untouched and no document. In the first case, renaming it to `b.md` takes the first document out of the trash. | M4 | `cli` | names, Which files |

### What this spec adds

| ID | Outcome | Due | Surface | Section |
|---|---|---|---|---|
| `folder_attach_refused` | A folder on exFAT (`FolderUnsupported`), one where a second handle gets the lock (the same code), a copy of a folder that another store has, and one whose `.deve/` is not a folder's, as the home directory with the host's own `.deve/run` (`FolderBoundElsewhere` for both), are refused, and nothing in them has changed. Killed at every step of `attach`, a folder can be attached again. The first in lane `macos`; the second through the wrapper of `Files`, and by hand in a folder shared into a container. | M1 | `cli` | publish, The folder |
| `folder_open_file` | A program holds the file open during a publish and writes afterwards, also through a mapping: its text is entered as an edit of the version it had. | M2 | `cli` | publish, How an old file goes |
| `folder_old_files` | Where it cannot be asked whether a file is open, an old file goes after its time, and at most 21 of a document exist. A random name that a file in `.deve/` has already is drawn again, and that file is untouched. Beyond the bound, and with little space left for the store, publishes wait, edits are still confirmed, and `status` says so. With an injected clock. | M2 | `cli` | publish, The disk it costs |
| `folder_restored_store` | After an older copy of the store, of the folder or of both is put back, over the files or into them, from a copy made at any step of a publish: with another number of the run, or none, the folder is halted and nothing in it changes. With an open request in the journal, `resume` and `restore` name it and ask once; without a terminal they answer `NeedsConfirmation` and change nothing, and with `--yes` they go on and leave the request as it is. After `restore` each file has the document's text, no document's text has changed, and what a file or an old file with a row had and the notebook did not is a candidate, also if the host is killed at any step after the answer. After `resume` newer texts are entered. In both, a file that the scan pairs with a renamed or deleted document gives it its old name or takes it out of the trash, and any other becomes a new document. In both, no file in `.deve/old/` that the store does not know is deleted, also no empty one. With the same number, a folder put back alone gives marks and loses nothing from the history. | M2 | `cli` | publish, After a restore |
| `folder_one_host` | A copy of the store gets `FolderInUse` while the first works in the folder, in the same process or, with a copied device directory, in another. After the first has stopped it finds `FolderRestored`. Stopped at every step of a start, with what was not made durable forgotten, no host finds its own number after another has worked in the folder, and each directory that the host made is there as soon as something was moved into it. | M1 | `cli` | publish, One host |
| `folder_second_name` | A file with a second hard link is not published over, and a save through either name is entered. A link that is made during a publish keeps the old file until it is gone. | M2 | `cli` | publish, How an old file goes |
| `folder_two_programs` | Two programs loaded one version. Both save, one after the other: the document has the second text, `marks --saved-over` names what went, and the history has it. | M3 | `cli` | intake, The rule |
| `folder_old_file_and_app` | A program saves into the old file, the app writes a passage of 24 bytes or more right beside that text, and one publish brings both. The program has not loaded it and saves its buffer again, with one more change: the document has the program's text without the passage, a mark names the passage, and the history has it. Also with the host restarted before the last save. | M3 | `cli` | intake, Several writers in one publish |
| `folder_candidates` | A candidate is listed after a restart with document, reason, time and difference. The same text saved again makes no second, and another text makes one with its own reason and time. | M3 | `cli` | intake, Asked |
| `folder_section_anew` | A program that has the last version writes 6,000 characters of a section anew: an edit, and nobody is asked, also with 256 versions of 100,000 characters on the list, as long as nothing goes that the app wrote. If such a thing goes, and the older versions take more than their bound: a candidate with `TooMuchWork`. | M3 | `cli` | intake, The work of one save |
| `folder_too_many_changes` | Exceed each limit separately, on ops and on the line-ending searches. No op from the save is entered. Only this document's projection pauses with `TooManyChanges` in `status`. Edits in the app continue. After a restart the file and `kept export` both match the saved bytes. An op the engine cannot number does the same with `CapacityExceeded`. If a save, a name or a staged file does not fit with 256 MB to spare, nothing of it is written, `status` says `LowSpace`, and it is entered or published when there is space. With injected bounds. | M3 | `cli` | intake, A text that cannot be entered |
| `folder_names` | `Plan.md` and `plan.md`, `é` in both forms, `a.txt`, and a name that the file system refuses: each document has its own file, the ledger's names are unchanged, and a rename of such a file outside renames the node. | M4 | `cli` | names, From a node to a file |
| `folder_inside` | With a symbolic link in place of a directory or of a file, nothing is read or written through it, and the documents below it are `PathBlocked`. | M4 | `cli` | names, A path stays inside |
| `folder_renamed_outside` | A file renamed, moved, moved and edited, or renamed over another document's, two files swapped, and a directory renamed, keep their `DocId`s, also if the host is killed at any step, one between a swap and its transaction included. A file that is found only by its path after an interrupted rename of the host gives the mark `OtherFile`. A file renamed and then changed without a change of length is read, also if the host is killed between the names and the texts. In a folder without identity, a file renamed over another after a kill in the middle of its publish still belongs to its own document. | M4 | `cli` | names, What a scan finds |
| `folder_deleted_outside` | A deleted file or directory puts its documents into the trash with one intent. One with an edit that was never in the file comes back. A file that is put back takes its document out. One that was deleted in the app stays in the trash, also if a scan runs before its file is moved. | M4 | `cli` | names, A file is gone |
| `folder_halted` | The folder is unmounted, replaced, or emptied at once: no document goes to the trash until `resume`. Of 20 documents emptied file by file, it halts at the eleventh, and `restore` brings all back. Of two, both at once halt it. With more changes of names than one transaction takes, it halts once, and after `resume` or `restore` all of them go in by portions, also if the host is killed between two. With an injected bound. | M4 | `cli` | names, A file is gone |
| `folder_other_folder` | Detached and attached to an empty folder, five documents are written there and none goes to the trash. Attached to the first folder again, a save that was taken in before is not taken in again, and one made meanwhile is an edit of the version that the file had. | M4 | `cli` | names, The first scan |
| `folder_names_random` | Random renames, swaps, copies, saves, moves by the CLI and kills over a tree, against `names_model.py`: each file stays with its document. Surface `engine`, heavy. | M4 | `engine` | names, What a scan finds |
| `folder_deleted_unread` | A program saves over `a.md`, the CLI deletes the document before the save is read, and the host is killed at every step: the saved text is in the history of the document, which is still in the trash. The same if the CLI undoes the creation of the document instead: it is in no place of the tree before and after, and its history has the text. A command on either is refused as before (`TargetTrashed`, `TargetUnplaced`). | M4 | `cli` | names, What the ledger does |
| `folder_moved_by_ledger` | A directory renamed or put into the trash through the CLI, killed at every step: its images are still there, and no document is deleted or made twice. | M4 | `cli` | names, What the ledger does |
| `folder_ignore` | A file that `.deveignore` or a dot covers is not read. A document that becomes covered is frozen, and goes on when the rule goes. With a line that has no meaning, `status` names it, the other lines hold, and a new file becomes a document only when it is corrected. | M4 | `cli` | names, Which files |
| `folder_watcher_failed` | With a watcher that cannot start, every read and edit works, saves are entered by scans, and `status` says `WatcherFailed`. | M6 | `cli` | host, Watcher and scan |
| `folder_restore` | All files are deleted while the folder is halted: `restore` writes them again byte for byte. `attach` on an empty folder gives the whole notebook. | M6 | `cli` | host, Commands |
| `folder_author` | After `attach` the commands of the CLI still have the person as author, saves have the external editor, and undo by one does not touch the other. | M1 | `cli` | host, Who signs |
| `folder_host_stays` | An attached folder enters a save past the idle threshold. A spawned process without instances or connections exits after ten minutes. With an injected clock. | M6 | `cli` | host, Start and stop |
| `folder_random` | Random edits, saves, renames, faults and kills over many documents against a plain model of the ledger and the folder: no text is lost, none entered twice, and the files are the documents in the end. Guards invariants 7 and 10. Surface `engine`, heavy. | M7 | `engine` | publish, Why nothing is lost |
| `folder_editors` | Vim with `backupcopy` `yes`, `no` and `auto`, Neovim, Emacs, nano and `sed -i` on Linux, and VS Code on macOS, each save a file while the host publishes: every text is in the ledger once. Lane `external`; VS Code by an agent. | M7 | `external` | intake, When a text is taken |
| `folder_power` | A virtual machine loses its power at random moments of publishes and saves: after its start no text that `fsync` had confirmed is missing. Lane `external`. | M7 | `external` | publish, Why nothing is lost |
| `folder_memory` | Observation: resident memory of the host with 10,000 documents, at rest, during the intake of the largest file, and during a save of 100,000 ops in as many places of a document that is open in the app. For that save also the time of its transaction, and the longest wait of an edit in another document. The size of the old files over a day of edits. Lane `external`. | M7 | `external` | host, Memory |

**Windows and a loss of power** need a machine that this project does not have now. The gate on error 1177 is Phase 6b's (D125). The state that it leaves is tested on macOS and Linux by `folder_two_renames`.

## Where the old behaviours go

The 21 parts that `2-p8.md` gives to Phase 3, and what other texts left to it.

| Part | What it asks | Where |
|---|---|---|
| STORE-001c | The locator of the Markdown folder | The `folder` row (publish, What is stored). One row in the store, no file of its own |
| STORE-002b | Folder names of two repositories do not collide | `attach DIR`: the user names the folder. Two stores cannot have the same one (`folder_attach_refused`) |
| STORE-006b | Bytes of the files round-trip | `folder_bytes` |
| STORE-007 | The watcher | host, Watcher and scan |
| STORE-008 | The folder is rebuilt from the ledger | `deve folder restore` (`folder_restore`) |
| STORE-013a | What a broken folder or watcher blocks, and must leave alone | host, When something fails. **Changed:** it blocks nothing in the ledger (D125) |
| STORE-014A.e, REPO-FEAT-05a | The watcher cannot start for a new repository | A repository has no folder at first. `attach` succeeds, and scans replace the watcher (`folder_watcher_failed`) |
| STORE-015a, doc_edit_confirmed_op.d | An edit stays confirmed when its file cannot be written; the fault lasts until repaired | `folder_write_fails` |
| STORE-016 | The watcher's bounded capture and rescan | host, Watcher and scan: events are hints in a bounded queue, and full means scan |
| STORE-024 | A path stays inside the folder | `folder_inside` |
| STORAGE-FEAT-04 | Ignored files do not come in | `folder_ignore` |
| STORAGE-FEAT-05 | A directory deleted outside shows as a change | `folder_deleted_outside` |
| STORAGE-FEAT-06a | A failed watcher stops the writes that need the folder, and no read | `folder_watcher_failed`. **Changed:** no write of the ledger needs the folder (D125) |
| repo_file_operations.f | A broken folder stops file operations | **Not carried over (D125).** Operations on documents go to the ledger, and the folder follows when it can. Refusing them protected the files when they held the state |
| cli_export_inspect.d | The whole notebook as Markdown files | `attach` on an empty folder (`folder_restore`) |
| cli_projection_workspace_indexing | Choose the folder, scan it, watch it | `attach`, `scan`, `status` |
| cli_repair_admin.c | Restore the files | `deve folder restore` |
| `plan/20` §8 | Inspect, rebuild, relocate | `status`, `restore`, `move` |
| `plan/22` §6, 6.2 | Damage of the locator or folder, the watcher, the durable fault | `FolderHalted`, `WatcherFailed`, and host, When something fails |

| Left to Phase 3 by | What | Where |
|---|---|---|
| D117, R3 | How a name with `\` becomes a Windows file | names, From a node to a file |
| B5 §A.8 | A stable mapping of names with a reverse binding; `a.md` to `a.txt` | The record holds both names; names, Which files |
| B5 G9 | Choose a base that can be represented | intake, A text that cannot be entered: the document pauses, no base is shrunk |
| S2 §2.5 | Case folding and clashes of the file system | names |
| `2-p5.md`, step 5e | Whether anything reads the tree inside a batch of late tree ops | Nothing does. The folder thread reads the tree after a commit, and once for many commits |
| `2-p6.md`, D98 | A restored store gives commit numbers again | Records name versions and hashes (publish, What is stored). Between repositories that sync it is Phase 5's question; and the host guide says so |
| ADR 0027 | A repository with no folder, and how one is turned on | host, iOS |
| Audit, finding 1 | A version of the rules for what this phase needs | None is needed |
| Audit, finding 3 | Files that are not documents | names, Files that are not documents |
| Audit, finding 9 | A derived table of current texts | **Not in Phase 3.** Publishing reads a text once and compares hashes, which the record has. Search or the first screen may want the table, and it can be built then without a change here |
| Audit | Are review marks in the ledger or on the device | On the device (intake, Marks) |
| Roadmap | Legacy code worth porting: `watcher_ignore.rs` | names: the same syntax and file. Pairing of renames is written anew, since the old one trusted the inode |

**Two old behaviours are turned around on purpose:** a change of line breaks alone was no change, and a file was written in place. ADR 0022 and architecture §6 say the opposite.
