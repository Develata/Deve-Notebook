# Phase 6a: `deve-editor`, the model of editing one document

- **Status:** `E0` through [E3](#layout-commands-e3) are built on the integration branch. The independent reviews of the E1 repairs and E2 found additional cases, repaired and [checked again](#the-integrated-editor). Three cross-model reviews of the interface found 14, 12 and 13 blockers, and this version answers the last ([record](#record-the-reviews-of-2026-12-25)). The owner decided its questions (D126), also that there is no fourth review: each rule of the editor that the third one changed has a test and a control, and the rules for the adapter wait for `E5`. The host interface below is the contract, and `E1` is its code.
- **Phase:** 6a ([roadmap](../roadmap.md)). The sibling item for layout and rendering is `6a-render.md`.
- **Base:** `main` at `4341751f6`, merged with `b8da0602c`.

## Goal

`crates/deve-editor` holds everything about editing one open document that does not depend on a platform or a store: the text on screen, the caret and selection, the commands, and the text that is not in the document yet. A host drives it with events and carries out its requests. Deve's own clients are one such host. An outside application may be another (ADR 0026).

## Scope and parts

| Part | Content | Waits for |
|---|---|---|
| `E0` | Text and positions, grapheme and word movement, the algebra of changes, the names of characters and the step after a host's report, and a model of the replay test with two in-memory hosts. No public host interface. | — |
| `E1` | The host interface of this document: session states, batches, drafts, backups, access, undo and redo | — |
| `E2` | Selection and source commands: insert, delete, move, line commands, the Enter rules, syntax commands as target-state intents (ADR 0022 §6). What needs the parse is computed by R7 of `deve-render`; here is the way in (["Commands"](#commands-e2)). | `E1` |
| `E3` | Everything that needs a layout: visual lines, hit testing, reveal, pointer selection | `6a-render.md`, "Interface" |
| `E4` | Composition | the probes on real devices (D68, D112) |
| `E5` | Deve's adapter over `deve-protocol` for host-signed mode, outside this crate, and its tests against the real host | `E1`, and a place for it (["What others must decide"](#what-others-must-decide)) |

**Not here:** layout, drawing and hit testing (`deve-render`), windows and input method bridges (6b, 7, 8), Markdown parsing, the outbox and signing (ADR 0024) with the adapter for device-signed mode and what the interface still needs for it ([open](#device-signed-mode-is-open)), several carets, an author gutter, and any network, file, thread, clock or random source.

## Boundaries

- Its only Deve dependency is `deve-render` for E3. An editor without a layout can omit it with `default-features = false`. A host outside Deve need not know an `OpId`.
- It never depends on `deve-core`, `deve-ledger`, `deve-protocol`, `deve-crdt` or `redb`.
- It builds for `wasm32-unknown-unknown` and `aarch64-apple-ios`.
- Events in, requests out. The caller passes the time in. The same events at the same times give the same requests, so a session can be replayed.

### Dependencies

| Crate | Why | Memory |
|---|---|---|
| `ropey` 1.6.1, already in the workspace | Text with O(log n) edits, indexed by Unicode scalar, the ledger's frozen unit (F1). `clone` is O(1) and shares nodes, which the step after an answer relies on. | The text once, plus the tree's overhead. A clone adds only the nodes that differ. |
| `unicode-segmentation` 1, new | Grapheme and word boundaries (UAX #29). Grapheme queries use rope chunks directly. Word queries need a contiguous string for each [part](#units). | Static tables in the binary. The editor joins a part only if it spans chunks. |
| `thiserror` 2, already in the workspace | Library errors | — |
| `deve-render`, optional, feature `layout` on by default | D127's layout, including hit testing. One document serves all the views. | Attached on the first frame. One string and the parser's data, a shared root of the current rope, one pair of affinities and the current gesture. No text copy on another frame. |
| `proptest`, development only | Property tests | — |

## What was taken from elsewhere

- **CodeMirror 6, [collaborative editing](https://codemirror.net/examples/collab/):** one central authority. A client keeps its unconfirmed changes apart, has one push in flight, recognises its own changes when they come back, and maps the rest over what others did. It warns that an authority which only refuses can starve a slow client. Not taken: it shows a remote change at once, over unconfirmed text (["The rule"](#the-rule-for-concurrent-changes)).
- **Xi, [CRDT details](https://xi-editor.io/docs/crdt-details.html):** a change as "copy this range, insert this text" over a base of known length. Its CRDT was in the editor. Here the ledger has that role.
- **Zed, [CRDTs](https://zed.dev/blog/crdts) and [coordinate systems](https://zed.dev/blog/zed-decoded-text-coordinate-systems):** a character is named by its insertion and an offset in it, a position has a side, and coordinate systems are separate types. Only the published articles were read, not the source.
- **Android, [`InputConnection`](https://developer.android.com/reference/android/view/inputmethod/InputConnection):** a caret is an empty selection, the composing range is independent of the selection, and calls come in batches. It shapes the questions in ["Composition"](#composition-open).
- **The strong list specification:** Attiya, Burckhardt, Gotsman, Morrison, Yang, Zawirski, *Specification and complexity of collaborative text editing* (PODC 2016; TCS 855 (2021) 141–160), Definition 7; Weidner and Kleppmann, *The Art of the Fugue* ([arXiv 2305.00583](https://arxiv.org/abs/2305.00583)), Theorem 1 and the remark that its proof holds for FugueMax.

## Words

- **Scalar:** a Unicode scalar value. Positions and lengths towards the host are `u32` counts of scalars, as in the ledger (F1–F3).
- **Revision:** the host's name for one text of the document. An opaque number. The editor compares revisions for equality only.
- **Name:** the host's name for one character: a run and an offset in it. Every character of a document has one, always the same one, also while it is deleted and when it comes back.
- **Edit:** one request to change the document. It gets an `EditId` from a counter when it is queued. An edit that goes again after a refusal gets a new one.
- **Settled:** the host knows for good whether the request of an edit was carried out. That is a fact about the host, and not the same as the end of the edit in the editor (["Two ends"](#two-ends-two-owners)).
- **Step:** one user action, the unit of undo, named by a `StepId`. One step can span several edits. Both numbers belong to one editor session: two windows on one document have two sessions, and the adapter keeps their numbers apart.
- **Confirmed text `S`:** the host's text at the revision `r` that the view was last brought to. [While the pointer is down](#while-the-pointer-is-down) it can also have an edit of the user that was answered since.
- **In flight `P`:** the one edit that was submitted and has not ended.
- **Queue `Q`:** edits made on screen and not submitted yet. The last one may still be open, that is, growing.
- **View:** what is on screen, always `S∘P∘Q`: `S` with `P` applied, then `Q`.
- **Held changes `H`:** the way from `S` to the host's text at the editor's **head**, the last revision that it took in. The view does not show them yet.
- **Draft:** edits that left the view, kept for the user. They are the same chain as `P` and `Q`, only not shown.

# The host interface

## Authority

The host owns the document's text and its versions. The editor owns the caret, the selection, the composition and the text that is not in the document yet, and nothing else.

| Copy | Who keeps it | How it is known to be current |
|---|---|---|
| The document and its history | The host (for Deve, the ledger) | It is the authority |
| `S` at `r`, with the names of its characters | The editor | It starts from a snapshot that names its revision. A change set is applied only if its `from` is the editor's head, the lengths match, and its names fit. Anything else is a gap. |
| The view | The editor | After every host event it is made again as `S∘P∘Q` from `S`, sharing its nodes |
| The request of an edit, from `Submit` until it is settled | The host | Encoded once per `EditId`, resent unchanged, kept whatever the editor shows |
| Every text that is not known to be in the document | The editor, and the host's last backup if it keeps any | Every backup is whole and replaces the one before |
| Layout and glyphs | `deve-render` | By the number of the view's version, which every step increases |

The checks find a lost or repeated change set, and names that contradict each other. They do not find a change set with fitting names and wrong letters. Deve's adapter has the stronger check: a cursor and the version's fingerprint, compared by the host at `stream.resume` (`StateMismatch`). Its tests compare the editor's text with `view.get`.

## The messages

These are the crate's types (`src/host.rs`), shortened. The exact Rust shapes may still change in the review of `E1`'s code, as long as the meaning stays.

**From the host to the editor:**

```rust
pub enum HostEvent {
    /// The whole text at one revision: at the start, and after `Resync`.
    Snapshot { revision: Revision, text: Text, names: Names, answer: Option<Answer> },
    /// Everything that changed from one revision to a later one.
    Changed { from: Revision, to: Revision, changes: Changes, answer: Option<Answer> },
    /// The edit is settled: it is not in the document and never will be.
    Refused { edit: EditId, code: Code, then: Then },
    /// The editor will not hear more about the edit. It may be in the document.
    Unknown { edit: EditId, code: Code },
    Access(Access),
    /// The session is over: the document is gone, or the host stopped.
    Closed { code: Code },
}

/// The text after the event includes the edit.
pub struct Answer {
    pub edit: EditId,
    /// The names of all the text it inserted, in its order.
    pub names: Vec<NameRun>,
    /// For an undo or a redo: the end of its last change, in the text after the event.
    pub place: Option<Pos>,
}

pub enum Then {
    /// Send it again at once, on the new text, as a new edit.
    Again,
    /// Take it out of the text.
    Draft,
}

pub enum Access {
    ReadWrite,
    /// The host cannot write now, but it goes on trying: no connection, no clock.
    Paused(Code),
    /// Writing is not possible: no grant, revoked, in the trash, an old version.
    ReadOnly(Code),
}
```

**From the editor to the host:**

```rust
pub enum Request {
    Submit { edit: EditId, base: Revision, step: StepId, action: Action },
    /// The editor's text cannot be continued. Send a snapshot, and say whether
    /// it includes this edit.
    Resync { edit: Option<EditId> },
    /// The user does not wait for the edit any more. Nothing is withdrawn: the
    /// host settles its request as always.
    Abandon { edit: EditId },
    /// Every text that is not known to be in the document. It replaces the last
    /// backup, and is on the disk before a later `Submit` goes out.
    Backup(Vec<Kept>),
}

pub struct Kept {
    /// The edit that the text is or was submitted with, or will be. If that is
    /// in the document, the text is. None for text that no edit has, and for
    /// everything that an earlier session left.
    pub edit: Option<EditId>,
    /// The text may be in the document, whatever becomes of `edit`.
    pub perhaps: bool,
    pub words: Words,
}

pub enum Action {
    /// Ordered, pos + len < next pos, positions in the base's text.
    Splices(Vec<Splice>),
    /// Undo everything this user did in one earlier step.
    Undo(StepId),
    /// Take back one earlier undo, named by its own step.
    Redo(StepId),
}
```

- **`Text`** is built from pieces, so a snapshot that arrives in parts is never joined first.
- **`Changes`** is built from a list of inserts and deletes applied one after another, as the wire has them. An inserted piece carries the name of its first character. The others have the names behind it.
- **`Name { run: RunId, offset: u32 }`** is opaque: `RunId` is 32 bytes that the host draws and the editor only compares. A `NameRun` is the first name and a length. Its constructor refuses a run that would pass `u32::MAX`, and no name enters another way.
- **`Words`** is what a change took away and what it put there, piece by piece, in the letters of the text the user saw. It has no place: after a restart there is no revision to give it one.
- **`Code`** is a string the editor does not interpret. It only hands it on to be shown (ADR 0023: errors stay codes).
- **At the start** the host gives a snapshot, the access, the `Kept` that an earlier session left, whether it keeps backups, how long it may take for a snapshot, and two limits: the most bytes one edit may insert, and the most bytes that may be pending. The second one counts the inserted text of every edit without an answer and of every draft. At it the editor takes no more text and says so, but still deletions. It never drops text. Everything but the text and its names has a default.
- **Time** is a number of milliseconds that never goes back, passed with every call. If it does go back, the editor keeps the last one. The editor says when it next needs to be called, or never. It has no clock. The best one stands still while the device sleeps, since nobody can answer then.
- **Adding to it later.** A new `HostEvent`, or a new start value with a default, breaks no host that only makes events. The states that a shell reads are `#[non_exhaustive]`. `HostEvent` and `Request` are not, on purpose. Whoever matches on them, a host that carries out requests or a program that records or passes on events, must learn of a new case from the compiler. For those a new event is a breaking change.

**What the shell calls,** each with the time. A call that can move the view returns the step from the last view to the new one.

| Call | What it does |
|---|---|
| `take(event)`, `requests()`, `tick()`, `next_call()` | The host's side: an event in, the requests out after every call, and the clock. `tick` can move the view too: what waited for the pointer shows there. |
| `may_change()` | Whether the user may change the text now, and if not, why (["One gate"](#one-gate)) |
| `select`, `insert`, `delete` | Typing: one splice that can go on in the open batch |
| `edit(splices, selection)` | One command: an edit and a step of its own |
| `end_step()` | The window loses the focus |
| `undo`, `redo`, `can_undo`, `can_redo`, `lost_undos` | ["Undo and redo"](#undo-and-redo) |
| `give_up()` | The user does not wait for the first edit |
| `drafts`, `put_back`, `discard`, `earlier`, `put_in`, `discard_earlier` | ["Drafts"](#drafts) |
| `view`, `version`, `selection`, `pending_text`, `access`, `closed`, `backup` | What to show, and what to ask before a window closes |

Input that cannot be taken is refused with a reason (`InputError`) and changes nothing: the host cannot write, for now or for good, the session is over, the text is too long for one edit, too much text is pending, a place is not in the text, or a text of an earlier session only deleted. A command that was computed for another version is refused too (["Commands"](#commands-e2)).

**What a host must do:**

1. **Order.** `Changed` events are consecutive: each `from` is the previous `to`. They need not wait for an answer.
2. **An end for every edit, and no silence.** An edit ends once: with an answer, with `Refused`, with `Unknown`, or with `Closed`. Within a time that the host sets it ends, or the host says `Paused` and goes on trying. After `Resync` a snapshot comes within the time given at the start, counted over all resets and pauses together. Only the time under `Paused` does not count.
3. **One identity.** One `EditId` is one request for ever. The editor sends `Submit` for an `EditId` once. Only the host resends, and it resends the same bytes, as long as that can help. It keeps them until the request is settled, whatever has become of the edit in the editor.
4. **Whole answers.** The text after an answering event includes the edit completely, and may include more: other people's changes in the same commit, or later ones, which may already have deleted part of the edit's text. The answer names all the text that the edit inserted, also what was deleted since. If the edit changed nothing, or its change has been reported before, `to` can be `from`, with no changes.
5. **Honest names,** in both directions: one name is one character, with one letter, at one place in the order of the text, and one character has one name. For ever, so also after a deletion, an undo, a restart and a restore, and in every snapshot, change and answer alike.
6. **Safe keeping, if it keeps backups.** A host may say at the start that it does not. Then the editor sends no `Backup`, and this duty falls away. Otherwise:
   - **A backup is written when it comes.** It waits only for the write that is under way, never for a submission or its answer. Of several backups that wait, only the newest is written, at the place of the first.
   - **A `Submit` waits for the backups before it.** It leaves only when each of them, or a newer one, is on the disk.
   - If it cannot write, the host says `Paused`.
   - **After a crash** it gives back every `Kept` of the last backup except those whose edit it knows to be in the document. It takes all numbers away, since they mean nothing in a new session. It sets `perhaps` wherever it cannot rule out that the text is in the document. Its file holds exactly what it gives back before the new session begins.
   - **A backup belongs to one window.** Two sessions that start from one file would offer the same text twice.

### Which character is which

Three cases need to know whether two characters are the same one: the user's own text in an answer, a character that was deleted and restored while the change was held, and a snapshot. **They are one case here.** The editor keeps the names of `S` beside its text. A step first takes the user's edit back and then applies the host's report. What goes and comes under the same name has stayed. A snapshot is the report "everything goes, everything comes".

So letters are never compared to find out which character is which. Two equal letters of two writers are never confused, and the editor never guesses.

**Every character has a name, always.** This is an assumption about the host (duty 5), and the editor cannot check it in full. Suppose a host gives a character another name. That says "it went, and an equal one came", which is also what happens when someone deletes a letter and types it again. The two cases give the same events, so nothing can tell them apart. A deletion of the old character that waits in the queue then has nothing left to do. A test holds this limit (`a_renamed_letter_is_another_letter`).

**What can be found is found,** in every report and before anything is taken in:

- a name that goes twice or comes twice, also in the first snapshot;
- a name that comes at another place in the order than it went, or with another letter;
- a character without a name, and an answer that names more or less than the edit inserted;
- a length that does not match, and a run of names past the last number.

**One thing is not found: a name that is already in a part of the text that the report does not touch.** If both characters are still there at the next snapshot, that one finds it. If the first has gone by then and comes back, the second is taken for it, and a queued deletion of the second hits the first (`a_letter_under_a_name_that_is_there_misleads`). Only a host that breaks duty 5 can do this. An index over all names would find it at once. It is left out: every honest host would pay for it, with about the memory of the names again.

**Nor is a name that comes back with another letter, if the editor no longer has the first one.** Within one report the letters are compared. But the character can have gone with an earlier report, or with the user's own deletion that the report answers. Then nothing is left to compare with, and the new letter is taken for the old character. That too breaks duty 5.

**What this costs a host with a plain text** (ADR 0026). It has an adapter that gives the names:

- **A number for each write,** as the run. The offset counts the characters that the write inserted. If the number can come again, for example when an older file is restored, the run also holds a random number drawn at each start. There is room for both.
- **The names beside its text,** only if it may have to send a second snapshot. The crate's `Confirmed` keeps both and takes the change sets that the host reports anyway.
- **A decision when another program changes the file.** The host sees two texts and must say what stayed, for example what is equal at both ends, or the result of a better comparison. An editor without names would have to make the same guess, and knows less.

**A wrong decision there moves a selection to another letter.** The file has `ab`, the user has selected the `a`, and another program writes a second `a` before it: `aab`. A comparison from the front keeps the first `a` and calls the second one new. The selection is now on the letter that the program wrote, and typing replaces that one. The editor cannot see it. Only a host that decides for itself what stayed has this, so Deve's does not.

What is lost is that such a host cannot say "I do not know". Before, the editor then took the queue out of the text as a draft. Now the queue stays on screen, beside the text that the host calls new. `a_host_with_a_plain_text` shows both a change that keeps the user's place and one that does not. No typed text is lost in either.

**Memory.** Names are kept as runs in chunks of at most 64, and two neighbouring chunks never fit into one. A run takes 40 bytes. For a document of 100,000 characters, counted by the allocator:

| The document came as | Runs | Names |
|---|---|---|
| one import | 1 | 152 bytes |
| ten characters per operation | 10,000 | 409 KB |
| one character per operation, the worst case | 100,000 | 4.07 MB |

Only the names of `S` are kept. The view and the queue have none. A step copies the chunks it touches and makes the list of chunks again.

**Deve's names.** The run is the inserting op's whole `OpId`, and the offset is the one the wire gives, which stays the same when a run is cut or joined. An `OpId` is the SHA-256 of the op, so duty 5 holds in both directions, also after a restore. The adapter needs no table. A shorter form would save at most 16 bytes a run and would need a table with a check for collisions.

## The life of an edit

One edit at a time is with the host. Everything behind it waits in the queue. So the state of the session is the state of the first edit that is not done, and a queue:

| State | In the view | Others' changes | Can it leave by itself |
|---|---|---|---|
| **Idle:** there is none | — | shown at once | — |
| **Queued:** on screen, may still be growing | yes | shown at once, the edit is carried over them | it is submitted when its batch closes and access is `ReadWrite` |
| **In flight:** the host has it | yes | held until it ends | the host must end it, or say `Paused` (duty 2). The user can give it up at any time. |

"At once" has one exception: [while the pointer is down](#while-the-pointer-is-down), others' changes are held in the first two states too.

An edit is **done** when an answer includes it, or when others have already done all of it, so that nothing of it is left to submit. Then it is dropped without a request.

**Every state against every event.** The document is `ab`. The user typed `hel`, whose edit has the number 1, and then `lo`. If nothing is in flight, both are one batch that is still open. The host speaks of the edit 1. The cell gives the new state and the view, then the draft, then what the editor asks for. `{hel?}` is text that may be in the document, `{lo}` is text that is not. The dash means that nothing changes. A test holds this table cell by cell.

| Event | Idle | Queued | In flight |
|---|---|---|---|
| others change the text | Idle `Xab` | Queued `Xabhello` | — |
| a change with the edit | Idle `abhel` | Queued `abhellohel` | Queued `abhello` |
| the edit, and nothing is left of it | — | — | Queued `ablo` |
| a snapshot without it | Idle `Xab` | Queued `Xabhello` | — |
| a snapshot with it | Idle `Xabhel` | Queued `Xabhellohel` | Queued `Xabhello` |
| refused, again | — | — | +Backup +Submit |
| refused, again, while read only | — | Idle `ab` {hello} | Idle `ab` {hello} +Backup |
| refused, draft | — | — | Idle `ab` {hello} +Backup |
| unknown | — | — | Idle `ab` {hel?} {lo} +Backup |
| a change that does not follow | +Resync | +Resync | +Resync(1) |
| a change that does not fit | +Resync | +Resync | +Resync(1) |
| a snapshot that does not fit | Closed `ab` | Closed `abhello` {hello} +Backup | Closed `abhello` {hel?} {lo} +Backup |
| no snapshot in time | Closed `ab` | Closed `abhello` {hello} +Backup | Closed `abhello` {hel?} {lo} +Backup |
| paused | — | — | — |
| read only | — | Idle `ab` {hello} +Backup | In flight `abhel` {lo} +Backup |
| read and write | — | — | — |
| closed | Closed `ab` | Closed `abhello` {hello} +Backup | Closed `abhello` {hel?} {lo} +Backup |
| the user types | Queued `ab!` | Queued `abhello!` | In flight `abhello!` |
| time to submit | — | In flight `abhello` +Submit | — |
| time to submit, while paused | — | — | — |
| time to submit, inside a gap | — | — | — |
| time for a backup | — | In flight `abhello` +Backup +Submit | +Backup |
| the user gives up | — | Idle `ab` {hello} +Backup | Idle `ab` {hel?} {lo} +Abandon +Backup |

- **The conditions.** Access is `ReadWrite` and there is no gap, unless the row says something else. A refusal under `ReadOnly` ends in a draft, whatever `then` says, and the draft of the queue joins it. The times are the defaults. "Time for a backup" is one second after the content first differed from the last one, so the batch is over by then too, and leaves behind the backup. An edit that is refused with `Again` is in flight again at once, under a new number.
- **What a call brings counts before what is due.** If the shell comes back late, one call can bring both the end of a batch and a word of the host. The word counts first, and so does a user who gives up. So a batch that has not left does not leave after `Closed`, `ReadOnly` or `Paused`, or inside a gap, and it does not get the mark of a text that was sent. Input of the user is the other way round: a batch that is over takes no more keys.
- **An event about an edit that is not in flight** changes nothing but the text. So a late answer after `Unknown` is anyone's change, and a second end is no end.
- **Typing goes on in every state** except under `Paused` and `ReadOnly` and after `Closed`: also behind an edit in flight, and inside a gap.

### One gate

**`Editor::may_change()` answers "may the user change the text now?".** It gives nothing, or a reason: `Locked::Paused(code)`, `Locked::ReadOnly(code)`, or `Locked::Closed(reason)`. A session that is over comes before what the host said of access.

**The editor also refuses by itself, and by this one function.** Every call that changes the text asks it before it changes anything: typing, deletion, a command, a plan of the renderer, paste, undo and redo, a draft put back, a text of an earlier session put in. The `InputError` has the same reason without the code. So the answer that a shell gets before it acts and what the editor then does cannot differ. The other way was that the editor takes input under `Paused` and only the shell refuses it. Then the rule would stand in two places: `ReadOnly` and `Closed` here, `Paused` there. One way in that forgets to ask would let the user type into a document that says it is read-only (ADR 0024).

- **What changes no text goes on in a pause:** to select and move, to end a step, to give up an edit, and to discard a draft or an earlier text. `give_up` has to: it is how the user ends a pause that does not end by itself.
- **What was typed before a pause is held, not refused.** The pause closes the open batch. It stays on screen and in the backup, and leaves once and whole when the host can write again.
- **It does not know the shell's own reasons:** a pane in preview ([below](#layout-commands-e3)), or a document that is being left. The shell asks for those beside this.
- **A composition that is open when the pause begins** may still commit or be cancelled once. That is not something new, so its commit will not go by this gate ([below](#composition-open)).

`every_state_against_every_input` holds the answer against every call, `a_pause_refuses_nothing_that_changes_no_text` the calls that go on, and `a_held_batch_leaves_after_the_pause` and `an_answer_in_a_pause_lets_nothing_leave` what is held.

### Two ends, two owners

**An edit ends in the editor. Its request is settled by the host.** Mostly that is one event. But the editor can stop waiting when nobody knows the outcome: after `Unknown`, after `Closed`, and when the user gives up. Then the text leaves the view as a draft that says "may be in the document", and nothing else happens. The host keeps the request's bytes, resends them as long as that can help, and settles the request under its own rules, as if the edit were still on screen.

**The editor never gives an old text a new number by itself.** It does so only after `Refused` with `Again`, by which the host says that the old request is settled and did nothing. When a user puts back a text that may be in the document, that is a new action of theirs, after a warning.

**While the host cannot get a request done, the edit stays in flight.** Take a clock that is not available for an hour. The host says `Paused` with the code, keeps the bytes and tries again. The text stays on screen, marked with the code. The document is read-only, and others' changes are held. If the user does not want to wait, they give the edit up: it becomes a draft, and the held changes show. This is what ADR 0024 asks for unsent text: it stays on screen, with retry, copy and abandon.

**The rule has no exception for a defect of the client** (D126 (10)). A request that is not valid leaves no record either, so its edit stays in flight and paused with its code. Only the resend by itself falls away, since the same bytes would fail again. The user gives the edit up.

### A gap

It begins when a `Changed` does not start at the editor's head, or does not fit in its length, its names or the place it gives the caret. The editor sends `Resync` once, naming the edit in flight, forgets what it held, ignores every `Changed` until the snapshot, and submits nothing. What was held can also turn out not to fit when it is about to show. That is a gap too.

- **The snapshot says everything again,** also an answer that was in an ignored event: with an `answer`, the edit is in that text. Without one it is not, and its end is still to come. `Refused` and `Unknown` count as always. A snapshot can also come unasked, after a reset or a reconnect, with the same meaning.
- **A gap ends.** If no snapshot comes within the time that the host gave, the session is over as after `Closed`: everything pending is in drafts, and the last screen can still be read. The time begins with the `Resync` and runs on over every reset and every pause. It never begins again. Only the time under `Paused` itself does not count.
- **A snapshot that does not fit ends the session** in the same way. The host's word contradicts itself, and asking again would not help. The user can open the document again.

### Drafts

**A draft is the chain that left the view,** edit by edit, each on the text of the one before it. It is what `P` and `Q` are, only not shown. Its first edit is on the host's text, or on an edit that is still in the view. Every step of that text is carried through the draft by the queue's own rule ([4 and 5](#the-rule-for-concurrent-changes)). So a draft keeps what it deletes in the text of another edit.

- **Example.** `cat` is in flight, and the user has typed `u` over its `a`. `ReadOnly` takes the queue out of the view, and then the answer comes: `cat` is in the document. The draft put back gives `cut`.
- **If the edit below a draft leaves the view too, the draft joins the new one,** behind it. So a draft is never on another draft. The new one has the later reason.

**It is offered in two parts,** because two different things are true of them:

| How it came | Perhaps in the document | Not in the document |
|---|---|---|
| `Refused` with `Draft` | — | the edit and the queue behind it, as one text |
| `Unknown`, `Closed`, a gap that ends without a snapshot that fits, or the user gives up an edit that the host has | the edit | the queue |
| `ReadOnly`, or the user gives up an edit that the host does not have | — | the queue |

- **"May be in the document" sticks to a text.** An edit without an answer has this mark. So has every edit made from its text, by putting a draft back or by typing in what an earlier session left, whatever becomes of the new edit: the first one can still arrive. The first part goes up to the last edit with the mark. So it can also hold text without it that was typed before that one.
- **Each part is put back, copied or discarded on its own.** Putting back is a new step, with a new `EditId` for each edit of the part. These edits do not grow any more. Before the first part is put back, the user is told that the text may already be there. The second part needs no such warning, so the end of a sentence is not lost or doubled with its beginning.
- **The second part stays on the first.** If the first part goes back, the second is on it there, in the view and later in the document: `cat` and then `a → u` give `cut`. If the second goes back without the first, what it deleted there has gone, and its insertions keep their place.
- **A draft never disappears by itself.** If the edit turns up in the document after all, the user sees both and decides.
- **A draft whose edits cancel out is none.** `x` was typed and deleted again, and then its edit is refused. Nothing is left that the user would want back. If the `x` may be in the document, the two parts keep both edits.
- **The place** is carried over what really changed, not over the raw report: a snapshot that brings the same characters again leaves a draft where it is. The words stay as the user typed them.
- **One special rule is left.** Text with the mark can come in with a step, and nobody says that it is this text. What the user typed behind it must stay behind it. So where a marked edit of a draft meets an insertion in its own gap, it goes behind it, not before it as a queue does. The same holds where others have replaced the text around it, or the text that it replaced itself: it goes behind what came there. `a → hel` is given up, `lo` was typed behind it, and `hel` comes after all: the second part put back gives `hello` (`the_rest_stays_behind_a_replacement_that_came_late`, `the_rest_stays_behind_a_text_that_came_with_a_replacement`). This also holds if what has come does not show yet, because an edit is in flight, the pointer is down or a snapshot is awaited. The second part is then in the view at once, and what was typed behind the beginning of the first part keeps this rule until everything shows, in the view and in a draft. So the user's own texts come into the same order as if they had put it back a moment later (`it_is_the_same_to_put_the_rest_back_now_or_later`). Two things are not behind it: what replaced text before the first part and some of it, and what was typed after the user had deleted all of it. What others put into the gap of such an edit goes before it too, also if it has nothing to do with the first part. Rarely it is then between two texts of the user's. After that it is queued text like any other. So a first part that comes only later goes behind it, or to where the ledger puts it (`a_first_part_that_comes_only_later_goes_behind_the_rest`). **Two more cases are not covered.** An edit has one place in this rule. If one edit of the second part has text on both sides of the first, as when a word is made bold, all of it goes behind (`an_edit_on_both_sides_of_the_first_part_goes_behind_it`). If the first part has text in two places, what was typed directly before the second goes behind that too (`the_rest_goes_behind_the_last_text_of_the_first_part`). And another text of the user's can stand between the two parts, if everything between it and them has been deleted. **The limit:** what the second part deleted in such a text stays. `cat` is given up, comes after all, and the second part put back gives `catu` (`nobody_says_whose_text_came_late`).
- **When an edit leaves the view, everything queued behind it leaves too.** It was typed on top of it. If `hel` were refused and `lo` kept, the text would say `lo`.
- **An undo has nothing on screen,** so no text depends on it. An undo that is refused or unknown is gone with a notice, and the text in the queue stays. A redo of it goes too (["Undo and redo"](#undo-and-redo)). Undos queued behind an edit that becomes a draft are dropped, with a notice.
- **What an earlier session left** has words and no place. The user copies it, or types it in at the caret. With the mark it may be in the document, without it it is not. One that only deleted has nothing to type. Then the editor says so, and it stays until the user discards it.

**`Then::Again` is for hosts that accept an edit only against their latest text.** Such a host can starve a slow client, as CodeMirror's documentation warns. Nothing is lost meanwhile, since the text stays in the view. Deve's host merges instead (["Deve's adapter"](#deves-adapter)).

**Too large.** The editor refuses a paste over the limit before it shows, and nothing changes. It does not split it: that would be several commits, and half a paste after a refusal.

**Near 2^32 scalars the room is counted twice for the edit in flight.** A text has fewer than 2^32 scalars, and the editor takes nothing in that could pass this with all the user's text in it. When the edit is answered, its text counts in the host's text and still as the user's. So an answer can be refused although it fits, and the session ends with a draft. That needs a document that is closer to the end than the pending text is long.

## The rule for concurrent changes

**The rule.**

1. At most one edit is with the host.
2. Changes that arrive while it is in flight are composed into `H` and **not shown**.
3. When it ends, everything known is applied at once. If an answer includes it, the text becomes the host's text `T`. If not, the text becomes `S∘H`. Under a pressed pointer, what others changed can wait longer (rule 7).
4. The queue is carried over that step, and the next edit is submitted against the new revision.
5. Where the queue and a foreign insertion meet in the same gap, **the queue's text goes first**. A replacement keeps the place of what it replaces, on both sides: what others inserted directly before a word that the queue replaces stays before it, as in the ledger ([S2](2-s2.md) §2.2: `bc → Z` in `LXbcYR` gives `LXZYR`). Text the queue deletes stays deleted, except for what others inserted inside it, which survives.
6. With nothing in flight, a change is shown when it arrives, by the same steps 4 and 5.
7. While the user holds the pointer down, a change goes to `H` also with nothing in flight. It is shown at the release, or 10 seconds after the press if that is earlier, by the same steps (D146, ["While the pointer is down"](#while-the-pointer-is-down)).

**Three cases of rule 5 that are easy to get wrong:**

- **Both replace the same word.** The queue has `a → Q`, and the host reports `a → R`. Nothing is left that `Q` could replace, so `Q` has lost its place and is a plain insertion. It goes first: `QR`. Both texts are there, as in the ledger.
- **Splices that touch are one replacement.** `a → x` and `b → y` on `ab` are `ab → xy`: one splice, deleted as a whole and inserted as a whole. What someone else puts between `a` and `b` meanwhile is before or behind `xy`, never between. So the contract has `pos + len < next pos`.
- **A deletion that is already done is done.** If a character that the queue deletes is gone at a revision that the editor takes in, the deletion has nothing left to do. The same holds for a character that the user's own edit in flight deletes: a draft that goes back has nothing left to do there, also if the report that answers the edit brings the character back (`a_draft_does_not_delete_again_what_the_user_deleted`). If someone restores the character later, it is on screen again. If it was gone only within one held stretch, it never went, and the queue still deletes it.

**Why wait.** Suppose the text is `ab`, the user inserts `X` between the two, and someone else inserts `Y` in the same place. The ledger orders `X` and `Y` by its CRDT, and for concurrent inserts in one gap that can depend on their `OpId`s. In host-signed mode the client learns its own `OpId` only from the receipt. So nobody on the client can know whether `aXYb` or `aYXb` is right. An editor that shows `Y` at once must guess, and after a wrong guess the text moves under the caret. Waiting costs one round trip of delay for other people's changes, and only while the user is typing.

### Why nothing moves

For a set `X` of this document's text ops that contains the `parents` of each of its members, let `txt(X)` be its replay. This is the text's own DAG. A **version** of the ledger is closed under `parents ∪ auth_deps`, and `auth_deps` can bring in more ops of the document: S2 §2.7 has the example, where the text at `{e1}` is `Xa` because the grant's past brought `tX`. So `B ∪ E` need not be a version, and its text as a version need not be what is on screen. The proof does not use it. For a version `V` on the viewed branch, let `D_V` be the document's text ops in its view. They contain their parents ([B5](1b-b5.md) §B.3, the theorem "views are replayable"), and the text at `V` is `txt(D_V)`.

Assumptions, for Deve's host:

- **(A1)** `S = txt(D_B)`, where `B` is the version the edit was submitted against.
- **(A2)** There is one total order `<` on all characters ever inserted into the document, and each `txt(X)` is the visible characters of `X` in that order. This is Definition 7 of Attiya et al., and Theorem 1 of the Fugue paper for FugueMax, the ledger's algorithm ([1a-semantics](1a-semantics.md)). Those theorems have inserts and deletes only. Undo and redo do not disturb it here: they change visibility, and "undo never moves a character", because the tree "depends only on the inserts and their origins" ([1b-undo](1b-undo.md) §3.1).
- **(A3)** For an edit of splices with the ops `E`: each op's `parents` are the heads of `D_B` or ops of `E`, whatever else the host has admitted by then ([S2](2-s2.md) §2.1: "the target DAG's exact `parents` from the restored view"; §2.2 keeps "positions read in `B`" under `--merge` too). So `D_B ∪ E` contains its parents, and `txt(D_B ∪ E)` is `S∘P`.

**Claim 1.** Let the view show `S∘P` with `P` an edit of splices, or `S` with an undo, a redo or nothing in flight. Let `T` be the text of any version `C` on the branch whose `D_C` contains `D_B`, and `E` if there is one. Then the step from the view to `T` only deletes and inserts characters. No two characters that are visible before and after change their order.

*Proof.* The view is `txt(X)`, with `X = D_B ∪ E` by (A3), or `X = D_B` by (A1). `T` is `txt(D_C)`. By (A2) both list their visible characters in the same order `<`. So the characters visible in both appear in the same order in both. ∎

For an undo or a redo, `P` is not on screen, and the claim says nothing about where restored text appears. It appears at its old place in `<`.

**An edit that was answered while the pointer is down** (rule 7) is still on screen as `S∘P` and is in flight no more. The view is then `txt(D_B ∪ E)` as before, with nothing in flight, and the next `T` contains `D_B ∪ E`. So the claim holds for the step at the release with the same `X`. There is never a second such edit, since nothing is submitted before `H` has shown.

**Claim 2 (names are enough).** Under duty 5, the step that the editor computes keeps exactly the characters that are visible before and after. *Proof.* Add to every text a first and a last character that are always there. The editor writes the way from the view to `T` as "take `P` back, then `H`". This keeps some characters, among them the two that were added. Between two neighbouring kept ones it deletes some and inserts some. Let `c` be visible before and after and not kept. Before, it is between two neighbouring kept characters `k < c < k'`. By Claim 1 it is between the same two after. So it is deleted and inserted in the same stretch. In each stretch, the characters that are on both sides are in the same order on both sides, so one pass finds them all by their names. Conversely, what it keeps has one name on both sides, so it is one character. ∎

**Claim 3 (the queue).** After the step the queue deletes exactly the characters it deleted before, as far as they are still there, and its insertions are between the same surviving neighbours. *Proof.* By Claim 2 the step deletes a character of the view only if it is gone. Carrying the queue over the step drops the deletion of a character that the step deletes, and no other, and moves an insertion past no character that the step keeps. ∎ The queue is then submitted against the new revision with the positions shown, and Claim 1 applies to it in turn.

**Claim 4 (the caret).** Let the caret split the view into the characters `L` before it and `R` after it. After a step, every surviving character of `L` is before the caret and every surviving character of `R` after it, **except** in two cases: the caret moves forward to the end of a grapheme cluster ("Positions"), and it goes to the restored or removed text after the user's own undo or redo ("Undo and redo"). *Proof.* The step keeps the order of the survivors, and the position map below puts the caret between the last survivor of `L` and the first survivor of `R`. ∎ "The caret does not jump" means this claim with its two exceptions.

**A limit of the claim, when the user gives an edit up.** The text `xy` of the edit is reported without an answer, so it is held. Then the user gives the edit up. The user's `xy` leaves the screen and the host's `xy` comes, and nobody says that they are the same letters. A caret between the two has no surviving letter beside it. It goes before them (`a_caret_in_a_text_that_was_given_up_goes_before_it`).

**What is not covered:** a host without (A2), in which a character can move and keep its name. A command that moves a paragraph must delete it and insert it with new names. Otherwise the report does not fit. The editor asks for a snapshot, and if that does not fit either, the session ends.

### While the pointer is down

Text that moves under a pressed pointer makes the user select something else. So the change of somebody else waits (D146). There is one mechanism for it and for an edit in flight: `H`, and one place where `H` shows. The pointer is only a second reason to hold it.

- **From when to when.** From `Press`, `Extend` or `Word` to `release_pointer`, or to the next command of the user, which ends the drag as before. `Frame::pointer_down` says the same. It ends after 10 seconds at the latest, counted from the press by the editor's clock. Moving the pointer does not begin them again. Neither does another press while something waits that a press has held already, also if it waits for an edit in flight as well. What only an edit in flight has held so far waits 10 seconds from the first press. After them the user can go on dragging, and every change is shown when it arrives, until the next press. An edit in flight then still holds changes as always.
- **What waits:** the text of others in a `Changed`, in an answer to the user's own edit and in a `Snapshot`. An undo or a redo of the user that is answered meanwhile shows at the release too, because one report has it and the changes of others together. The caret then stays where the press put it.
- **What does not wait:**
  - **An answer.** The edit is settled at once: it is not marked as pending any more, it can be undone, and the next backup does not have it. Its text goes into `S`, and `H` becomes the way from there on.
  - **An edit that can leave.** It is submitted against a text of the host, and that must be the text on screen. So `H` shows first, before the release. This is the one case in which others' changes show early. It needs a second batch that was typed before the press, a batch that ends during it, access that comes back, or a refusal with `Again`. If others have done all of the edit already, it is dropped then and nothing is submitted.
  - **A text that leaves the view:** `Refused`, `Unknown`, `ReadOnly` and `Closed` act at once, and the drafts are there.
  - **Backups.** They look at the user's text and the clock and not at the pointer.
  - **`Resync`,** and the end of a gap. The snapshot is taken in when it comes and only its text waits, so the time for a snapshot is over then.
- **When it shows.** In the next `tick` or `take`, or when the user gives an edit up. Never in a command that names a place or changes the text: its places were read from the screen as it was. After a release `next_call` is now, and otherwise the end of the 10 seconds.
- **What was held and does not fit** is found when it is to show, as behind an edit in flight, and is a gap then.

**Why the edit is not submitted against the head instead,** with its places carried over `H`, so that nothing had to show early. The screen and the ledger could then have two orders. The text is `abc`, others delete the `b`, and the user's `x` behind the `b` is submitted in the text `ac`. By the ledger's rule ([1a-semantics](1a-semantics.md)) it goes right behind the `a` there, before the deleted `b`. That was read and not tried with the ledger. That such a report does not fit was tried with this crate. If the `b` is restored before anything shows, the host has `axbc` and the screen `abxc`. Claim 1 would be wrong.

**What a host sees.** A host without a layout sees nothing of this. One that uses the pointer has two things to do. After every call, `release_pointer` included, it asks `next_call` and calls `tick` when that says so. And it takes the step that `tick` returns like the one of `take`. It sends its events as they come and holds back nothing by itself. The base of a `Submit` is still the last revision that the editor took in. `revisions()` can give two numbers with nothing in flight, and `confirmed()` can then be a text that the host never had.

### How the step is computed

The way "take `P` back, then `H`" is one list over the view: keep, delete, insert. The names that go are sorted, and the new pieces are looked up in them. The cost is that of the report, plus a few looks at each chunk of names. For a snapshot the report is the whole text.

These are not contradictions, and tests hold them: a commit that wakes foreign ops, later commits included in the answer, own text partly deleted, and text restored by an undo.

### Positions

A gap is the place between two kept characters. In a step, a gap can lose a deleted run `[a, b)` and receive inserted text. A position `p` with `a ≤ p ≤ b` goes to one of the two sides of the inserted text:

| Position | Side |
|---|---|
| The caret (an empty selection), and a pending plain insertion | before it; but after it when `a < b` and `p = b`, so a caret behind a replaced word stays behind the new word |
| A pending replacement, as long as the first character that it replaces is left | where that is, so behind text inserted before it (rule 5). Otherwise it is a plain insertion. |
| The start of a selection | after it |
| The end of a selection | before it |

**Text that someone inserts at the edge of a selection stays outside it, and typing over the selection does not delete it, unless it joins a grapheme cluster that is selected.** An accent that someone puts on the last selected letter is selected with that letter, and typing deletes both: half a cluster cannot be selected, shown or typed over. If the start then lies behind the end, the selection collapses to the caret's place.

**Grapheme boundaries.** Positions are scalars, so a foreign change can leave a position inside a cluster: the caret is behind `e`, and someone inserts a combining accent there. After every step a caret inside a cluster moves **forward** to its end, so that it stays behind what the user typed. A selection's start moves back and its end forward. Local commands move and delete by clusters and never create such a position. An end of a selection that is set behind the text is at the end of the text, before anything else is looked at. A caret that is set between a CR and its LF goes before the CR (["Commands"](#commands-e2)).

### Liveness

While an edit is in flight, other people's changes wait. So the time must be bounded, and one end is not enough: a host can be unable to give one. The table lists what can delay an answer from Deve's host and what ends the wait.

| Delay | What ends it |
|---|---|
| The network or the host is silent | After 10 s without an answer to a call, or to the opening of a stream, the adapter says `Paused` and goes on waiting on the same connection (D143). A new one would not wake a host that hangs, and would take another of its places. "Try now" drops the connection. After reconnecting, for this or another reason, the adapter asks `request.status`, and on `unknown` it sends the same bytes again. |
| The host answers with an error and records nothing: no clock, no key, no session, a conflict, a request that is not valid ([S2](2-s2.md) §1.5, every row without a record) | `Paused` with the code. Where it can help, the adapter sends the same bytes again: when the user says so, after a reconnect, and by itself with growing pauses (["Deve's adapter"](#deves-adapter)). If this never succeeds, the user gives the edit up. |
| The event with the answer is lost in a gap | `Resync` names the edit, and the snapshot answers for it. |
| The snapshot does not come: the stream is reset again and again, for example with `SnapshotTooLarge` | The time for a snapshot, which no reset and no pause begins again. Then the session ends, with drafts. After a second `SnapshotTooLarge` it ends at once (D143), since the next snapshot would be as large. |
| The answer changes nothing, so no commit comes | The adapter answers at the editor's own revision ("Finding its own commit"). |

A pointer that is held down is not in the table: it delays others' changes for 10 seconds at most, and no answer.

Under `Paused` the held changes stay held, and the document is read-only, with a banner. `H` is one composed change set, so it does not grow with the number of reports. **It is not bounded by the text that it inserts.** It has that text, one record for each run of names in it, and one for each hunk. There are at most as many runs as inserted characters. Between two hunks at least one character stays, so there is at most one hunk more than characters that stay. Others who delete every second character of a document of `2n` insert nothing and leave `n` hunks. So the bound is linear in the text that the editor has and the text that the host has.

On a slow link, other people's changes show once per round trip while the user types without pause.

## Batches

**One request per batch, not per key.** A batch is one adjacent insertion, or one adjacent deletion, or the splices of one command. An insertion and a deletion are never joined, so that the history keeps every character that was typed (D2). The open batch closes:

- when the next edit does not continue it, or is of the other kind. A deletion continues only where the caret is;
- when the caret moves, on any command, on undo and redo, and when the window loses the focus;
- after a pause of 500 ms;
- when it would pass the host's limit;
- when it is one second old and could leave. Behind another edit or during a gap it can only wait, so it keeps growing. If it closed there, each answer would find one more edit in the queue, and a slow link would never catch up;
- when the host says `Paused`.

**One step per action.** A new step begins for each of these reasons except age and size. Text that others put into the open batch cuts the edit, but not the step: the user types on at the same place. So a sentence typed without a pause is one step and may be several edits.

The two numbers are a start (D126 (4)). 500 ms is CodeMirror's default for the same decision ([`newGroupDelay`](https://github.com/codemirror/commands/blob/main/src/history.ts)). They are configuration, not part of the contract.

### What a crash can lose

**Without backups there is no bound.** One edit leaves per round trip. If an answer takes `t` seconds and the user closes a batch every `c < t` seconds, then after `τ` seconds about `τ/c − τ/t` edits are only in memory. With a second per answer and nine short edits a second, that is 80 edits after ten seconds, and it grows as long as the user types. If no answer comes at all, it is everything since the last submission.

**With backups the bound is the backup interval and two local writes,** however slow the answers are: the write that may be under way, and the next one. The interval is a value of the start, one second by default. What was typed longer ago than that is in the document or in the backup. There are three conditions. The editor must be called when it asked to be. The host must begin the write when it gets the backup or when the one before is done, whatever else it waits for (duty 6): behind a submission that takes five seconds, a backup would be five seconds late. And the disk must take the write. If a write fails, the host says `Paused`, and the user cannot type into the void. That others' changes wait [while the pointer is down](#while-the-pointer-is-down) changes nothing here.

**A backup is every text that is not known to be in the document, as a whole:** the edit in flight, the queue and the drafts, edit by edit, each with its number if it has one and with its mark, and what an earlier session left. Its size has two parts:

- **what was inserted.** The limit counts drafts and earlier texts too. An earlier session may already have left more than today's limit. Further insertions then wait until they fit.
- **what was deleted.** The pending limit counts no deletion. In the view each character can be deleted once, so what is gone fits in the document and the pending insertions together. A draft keeps the bytes deleted when it was made, even if the document is now empty. Add those bytes for every draft, and the deletions left by earlier sessions. A deletion of a million characters can fill a backup under a limit of one byte.

The editor sends it

- one interval after the content first differed from the last backup. If it is the same again by then, there is nothing to send. A backup takes what has no answer at the moment when the editor makes it, and nothing else. So an edit that is answered soon may be in a backup or may not. It is in one if the interval of an earlier edit ends before the answer, or if one of the next three reasons asks for a write before it. Otherwise it is in none, also if an interval was running all the time. And it is on the disk only when the host has written that backup (duty 6);
- at once when a draft is made, put back or discarded, and when an edit with text is refused. An undo or redo that is refused has none, and what else waits keeps its time.
- before a later submission could pass an unsent deletion that was in the file and that others did in full. Both requests could otherwise be `unknown` after a crash and only the deletion would have the mark. The editor asks for this write whenever it skips such an edit, also in the rare case that the file did not have it. Duty 6 orders the write before the submission.
- on closing, if one is waiting for its time. A closed editor asks for no timer, so the last write also clears edits that cancelled without leaving a draft.

**Why nothing comes back twice.** The number says whose a text is. If the edit is in the document, so is its text, and the host leaves the entry out. A text that is put back gets the number of its new edit, and that backup is on the disk before the edit leaves (duty 6). Its first edit may still arrive, and the mark says so for as long as the text exists. So at no moment does the disk offer as "not in the document" a text that is on its way there.

**What the user sees after a crash.** The text comes back as drafts without a place. The host marks what may be in the document. That is at most what one edit has, beside what had the mark before: earlier texts, and edits that the user gave up (["Deve's adapter"](#deves-adapter), "After a crash").

**Undos and redos that had not been sent are lost with a kill.** A backup holds text, and they have none. The text they were for is in the document as before.

A backup may be as old as the interval. So a draft can contain a deletion that others have done since. Nothing is lost by it.

A host that keeps no backups says so at the start. Everything else in this interface stays the same, and there is no bound.

## Undo and redo

They are ledger operations (D30): an undo is an op by its author, and takes back one intent of that author, wherever others have edited since. So the editor does not compute the result.

- **Undo** closes the open batch and queues `Undo(step)` behind it. Everything typed is submitted first, so the undo's base contains every edit of its step that has an answer.
- **Nothing changes on screen until the answer.** The answer is an ordinary change set. If the user typed on meanwhile, that text is carried over it.
- **The editor keeps two lists,** of steps to undo and of undos to redo. An undo takes the last step that is not undone. A redo takes back the undo that was asked for last. Mostly that is the one of the first undone step, but not after an undo that got lost and was tried again. A new edit clears the second list. After a redo, its step can be undone again. An answer that changed nothing is accepted: the entry is used up, and the shell may say so.
- **An undo takes back what of its step is in the text it is based on.** That can include an edit that the user gave up, since it has the same intent (S2 §2.4). It depends on the order. If the edit arrives before the undo is sent, the undo takes it back too, and its text is only in the draft (`an_undo_takes_what_was_given_up_if_it_is_below`). If it arrives later, its text stays in the document, and the draft says that it may be there (`an_edit_that_was_given_up_is_not_undone_with_its_step`). The user deletes it like any other text.
- **A step stays in the list as long as something of it is in the document, or may be.** A step can be half accepted: its first batch is in, the second was refused. Undo then takes back the first. A step leaves the list when all of it became a draft that is not in the document, when nothing of it was left to submit, or when its undo was refused. What the user types after that is a new step, also without a pause.
- **An undo can get lost,** and left nothing on screen. So the editor keeps the reasons for the shell (`lost_undos`). One that was refused is used up. One without an answer, or one that never left, counts as not asked for, and can be tried again, also if the user typed on meanwhile. For a redo there is one difference. It may have been done, so a step whose redo got lost is one to undo again as soon as a new text ends the redos.
- **What has nothing to take back does not go out.** That is an undo of a step that has left the list, and a redo of an undo that was refused or got lost. The host would refuse it, and for a lost undo the adapter has no receipt, so it could not even name the op. The editor drops it from the queue with a notice. The reason is that of what is missing, or `NothingLeft` if others had done all of the step. So a refused undo takes its redo along, and a lost one leaves its step as one to undo.
- **A limit:** if an undo without an answer was done after all, a second undo of the step adds nothing, and a redo takes back only the second. The text then comes back only from the history view. This follows from how the ledger builds an undo. No test has run it, and `E5` checks it.
- **After its own undo or redo, the caret goes to the end of the last change,** which the answer gives as `place`, unless the user has typed, selected or undone something since. Without a `place` it stays.
- **The lists begin empty** when a document is opened. Undoing older work belongs to the history view, which can name intents.

## Everything that can go wrong

| Event | What the editor does | What the user sees |
|---|---|---|
| **A gap:** `from` is not the head, a length does not match, a position or the caret's place is out of range, names contradict each other | `Resync`, and waits for the snapshot. Typing goes on into the queue. | Nothing, or a short delay for others' changes |
| **A snapshot after a gap, a reset or a reconnect** | A report like any other, held like one while an edit is in flight. It keeps every character that stays. | Others' changes at once |
| **No snapshot in time, or one that does not fit** | The session ends: everything pending becomes a draft. | The last screen, the draft, the reason, and a way to open the document again |
| **The connection is lost, or the host refuses without a record:** `Paused` | The open batch closes. What is pending stays in the view, marked. Nothing is submitted, and [no new change is taken](#one-gate). | Read-only, with the text in place (ADR 0024) |
| **It comes back:** `ReadWrite` | The host settles the edit in flight first. Then the queue goes on. | The mark disappears |
| **Permission revoked, document in the trash, an old version:** `ReadOnly` | The queue becomes a draft. An edit in flight waits for its own end. If that is a refusal of any kind, both are one draft. | Read-only, with the draft |
| **The document is gone or the host stopped for good:** `Closed` | Everything pending becomes a draft. The last screen stays readable. No more requests but backups, of that draft and of what the user then discards. | The text, the draft, the reason |
| **An answer for an edit that is not in flight** | Takes the text as anyone's change | Nothing |
| **The app is killed** | — | At the next start, all text but the last moment's as drafts, if the host writes backups |

Nothing that a host sends makes the editor panic. Whether to ask before closing a window with pending text or a draft is the shell's business (ADR 0024). The editor says whether there is any.

## Cost

With `n` the length of the document, `k` the pieces of a change set, `e` the edits that wait and those in drafts, `q` their pieces together, `m` the runs of names, and `s` the steps with text in the session:

| Event | Work | Allocations |
|---|---|---|
| Typing one scalar | O(log n) in the rope, plus the context needed for the grapheme and a look at each piece that is pending or in a draft | the nodes on one path, and now and then the batch's text growing |
| Enter and line commands | Enter scans the first line for the preferred break. Line commands scan the lines in question. Either can read the whole document. | The scans use rope iterators. |
| A word | O(log n) rope access and a scan per part visited, plus the grapheme check at the target. Deletion stops at the line break. | At most one contiguous part at a time. A line without a safe cut can be as long as the document. |
| A syntax command with `k` replacements | O(k log n) for the positions, then the work of one edit if accepted | O(k) positions and references. A rejection for access or either byte limit copies no replacement text. |
| A submission | O(q) | the splices and their text |
| A change set | O(k log k + (k + q) · e) for the algebra, since each edit that waits is carried over all of it, O((k + q) log n) in the rope, and a few looks at each chunk of names. If others have done a part of what waits, or an undo is answered: O(s) | proportional to `(k + q) · e`, and two new lists of chunks, 24 bytes for each chunk |
| A snapshot | O(n + m log m) to form and check the report, then the change set above if applied. Across e queued edits the report can carry Θ(n) new bytes each time. | the text and its names, plus the change set's allocations |
| An edit that leaves the view, or a draft that goes back | Each join of e edits with q pieces and w inserted bytes costs O((e + q + w) log(e + 1)) by pairing neighbours. Add O(s) for steps, rope edits, the text copied for a draft and the cost of carrying it. A departing chain can join prefixes and suffixes again for each draft on it. | Each join allocates at most its work in bytes, in addition to the rope and the carries. |
| A new step, an undo or a redo, and the question whether there is one | O(s). The editor keeps every step until it is undone and a new text follows. | none, or that of the lists |
| A backup | Walk the chain, apply its changes to a shared copy and copy the inserted and deleted text. A skipped edit brings a write forward, as above. | the edits, text and changed rope nodes |
| A frame | nothing: the renderer reads the chunks it shows from the view | — |

Tests count allocations at two document sizes, and the looks at chunks of names for a snapshot and for a change set with many pieces. In `the_editor_does_not_see_the_length`, typing one more `字` in the open batch allocated 296 bytes in three calls for both 2,000 and 2,000,000 scalars. No time is measured before acceptance (D68).

`S` and the view are two ropes that share nodes. After an answer the view is made again from a clone of `S`, so copies do not pile up.

## Deve's adapter

It lives outside this crate and maps the interface to `deve-protocol`. This section is about **host-signed mode**, where the host builds and signs the ops. It checks that today's methods are enough ([wire document](2-p6-wire.md)). One adapter serves one open document in one window.

| Interface | Protocol |
|---|---|
| `Revision` | A counter. The adapter keeps the version's heads and cursor for the editor's head and for the base in flight. |
| `Snapshot` | `stream.open` on the document: `snapshot.begin`, `.part`, `.end`. For a version of more than 64 heads, `frontier.heads` first, as the wire already requires before installing. The names are the snapshot's runs. |
| `Changed` | `stream.part` and `commit.end`: one or several commits. The wire's changes are already sequential and in scalars. |
| `Submit` with splices | `doc.edit` with `input: splices` and **`merge: true`**; with a wide base, as a multipart write |
| `Submit` with `Undo` | `undo.intent` with the session's author and the step's `IntentId` |
| `Submit` with `Redo` | `redo.ops` with the `OpId`s from the receipt of that undo. There is one: the editor sends a redo only of an undo that has its answer. |
| `StepId` | One random `IntentId` per step and session, drawn by the adapter |
| `EditId` | One `RequestId`, drawn by the adapter when it first hears of the edit, in a `Backup` or a `Submit` |
| `Backup` | No protocol. A file for each window in the client's private storage, replaced as a whole. |

**What an answer of the host means for the edit.** The adapter keeps the request's bytes until S2 calls the request settled ([S2](2-s2.md) §1.7, rules 2 and 3), and tells the editor:

| Answer | To the editor | The request |
|---|---|---|
| A receipt with `committed` | the answer, as soon as the edit's text is there (next paragraph) | settled |
| A receipt with `rejected` | first the rejected record on the disk, then `Refused` with `Draft` | settled. The record is S2's duty, with or without backups. |
| `RequestConflict`, `DigestMismatch`, or the request is not valid (`InvalidParams`, `SplicesOutOfOrder`, `RequestTooLarge`) | `Paused` with the code. The edit stays in flight until the user gives it up. The user sees it as a defect. | open, and not sent again, since the same bytes would fail again (rule 5). For a conflict the user can discard it, with a rejected record (S2 §1.8, D51). |
| The host signs with another key now | `Unknown` | given up, as `request abandon` does it when the old key is gone (D51). Nothing is asked (D143): the client cannot act for the old key, and `unknown` under the new one would mean nothing. A request that is open with `RequestConflict` gets its rejected record first. |
| Any other error: `ClockUnavailable`, `SignRefused`, `DeviceKeyUnavailable`, `CommandNeedsHostSession`, `AuthorNotBound`, a transfer in parts that broke off | `Paused` with the code. The edit stays in flight. | open. The same bytes go again. |
| No answer for 10 s, or a lost connection | `Paused` | open. While the connection stands, the adapter waits (D143). After reconnecting, `request.status`, and on `unknown` the same bytes. |
| The host is gone for good, or the stream ends with an error that a new one repeats | `Closed` | open |

The user can give up at any time (`Abandon`). For the adapter that changes nothing: it goes on with the request.

**What stays open for ever.** Under the host's key of now, a request that the host does not know can be impossible to settle, because each resend is refused without a record. There are two cases:

1. **The host's key has lost the author.** An edit is sent, the connection is lost before the host has it, and then the key's only grant is revoked or one for another author is added. The host derives a session's author from the key's grants when the session opens (S2 §1.2), so each resend gets `AuthorNotBound` (row 5). `deve request abandon` may remove such a request (D128 (3); P7 writes it into S2 §1.8).
2. **The request is not valid** (rows 1 and 3). That is a defect of the client.

**The editor needs no journal for these cases.** Giving up the edit leaves its text in a draft. The adapter keeps the canonical request in memory only while the client runs. [S2 §1.7 rule 2](2-s2.md#17-retry-rules-every-client) records this exception (D126 (5), D131).

**Finding its own commit.** A write's answer and the pushes of its commit come "in no fixed order", and before the receipt the client cannot tell its own commit from another. The adapter need not hold anything back: it passes every commit on, and the editor holds it. After a receipt with `committed`:

1. **No ops** (`op_count` is 0): the request had nothing to do, and no commit will come. The answer goes out at the editor's head, with no changes.
2. **Otherwise it reads all pages of the receipt's ops.** Page 0 has at most 1,024 (`request.detail` has the rest).
3. **All of them are `new`:** they came in together, so where one of them is included, all are. A commit that inserts text of one of them, or has one of them as a head, shows that this op is included at that version. **It does not show that this is the edit's own commit,** and nothing here needs that: an undo of a later deletion names the old insertion again, and an op that had waited can come in with others. If no commit shows one, that proves nothing (the parked child below), and `view.inclusion` decides.
4. **One of them is not `new`:** another device delivered it, and each delivery has a commit of its own. So `view.inclusion` is asked for **all** ops at the editor's head. One op that is there says nothing about the others.
5. **All are included:** the answer goes out with the next event, or at the head with no changes. Claim 1 allows any later version. **Not yet:** the adapter asks again at each further commit.

These cases were run against the real engine (`deve-core` over `deve-ledger`, [record](#record-the-reviews-of-2026-12-25)):

| Case | What the engine does |
|---|---|
| **A parked child.** The host was restored from a backup from before the edit. Another device has sent an op that builds on the edit's op, and it waits. The client sends the same request again, and nothing else has changed beside it. | The same op is built again, with the same `OpId`. One commit has both ops, and **the child is the only head.** For an edit that only deletes, nothing in the commit names the edit's op. |
| **A duplicate.** Another device delivered the edit's op before the request came again | The receipt says `new: false`. **There is no commit.** |
| **Half a duplicate.** Another device delivered the deletion of `a → b` and not yet the insertion | The first commit has only the deletion, and the text is without `a` and `b`. The receipt later says `new: false` for both ops. |
| **A deletion that came second.** Someone deleted the same text first | One op, and a commit without changes |
| **Nothing to do,** all splices empty | `op_count` is 0, and no commit |

**Names of the edit's text.** The host builds the splices last to first, for each the deletion and then the insertion, and the receipt lists the ops in that order. If the count of ops is the count of deletions and insertions in the request, each insertion is one op, and its length is that of the splice's text. If there are more, a long text was cut into chunks ([S2](2-s2.md) §2.2, D50), and **the receipt does not say where.** The adapter then takes for each insertion the characters it has seen under that op's name, in the `insert` changes of whatever commit. A name is the op and an offset in it, so it does not matter which commit showed it. No op has fewer characters than were seen. So if the numbers add up to the edit's text, each of them is the op's length. The engine check has a commit with six ops whose lengths add up. If they do not add up, because a commit also deletes some of the text, or if the text came as a snapshot, `history.list` at that version gives each op's text. An answer never goes out without its names. If the connection fails before they are known, the adapter says `Paused` and asks again. If the host refuses the question for good, the edit ends with `Unknown`.

**After a reset.** The adapter settles the edit in flight by a resend, opens a new stream, and asks `view.inclusion` for the receipt's ops at the snapshot's version. All `included`: the snapshot has an answer. Otherwise it has none, and the commits follow in the stream. If the stream is reset again before a snapshot is complete, it tries again, with growing pauses, until the time for a snapshot is over, which stands still under `Paused`, or a second `SnapshotTooLarge` comes (D143).

**Exactly once has a limit: the history that the ledger still has.** The host's record of a request makes a resend harmless. If the ledger is restored to a point before the request, the record is gone, and the resend is carried out on the text as it is now. Then it can build other ops than the first time. The engine shows it: `ab → xb` is lost to a restore, then someone inserts `Y` before the `a`, and the resend gives `Yxb` with other `OpId`s. If a third device still has the first ops and delivers them, the text is `xYxb`. The CLI's journal has the same limit (D101), and this document adds no mechanism against it. Nothing is lost, and the user sees both.

**The marks after a crash have the same limit.** "Not in the document" is reliable only if the ledger was not restored from a backup since the text was first sent, in whatever edit and session (D143). That includes a draft that was taken over from an earlier session, and one that a refusal made. A restore removes the record of an edit, and another device can bring its ops back. The host then answers `unknown`, and a text can be offered as not in the document although it is there.

**After a restore a refusal can be wrong about the text.** An edit is committed and its answer is lost. The ledger is restored to a point before it, and another device brings the edit's ops back. Then the document goes to the trash, and the resend is refused, with a record. That is true of the request the host has now. But the editor offers the text as not in the document, and it is there. The adapter never learned the ops' `OpId`s, so it cannot ask. The user sees both when the document comes back.

**After a crash.** There is a backup file and no journal of requests (D126 (5)). Beside each `Kept` with a number stands its `RequestId`, and the digest once the request was sent. If the editor asks for no new backup within a second of the sending, the adapter writes the file again for the digest. At the next start it asks `request.status` for every entry with a `RequestId`, in the order of the file. An entry without a digest is asked for with any digest: the host then answers `RequestConflict` if it has a record under that ID, and `unknown` if it has none ([S2](2-s2.md) §1.5).

| Answer | What the entry is |
|---|---|
| A receipt with `committed` | in the document, so it is left out |
| A receipt with `rejected` | not in the document |
| `RequestConflict` | marked: the request arrived, and nobody can say what became of it |
| `unknown`, with a digest | marked |
| `unknown`, without a digest, and no entry before it was `unknown` | marked |
| Every other `unknown` | not in the document |

**With another store or another key of the host nothing is asked,** and every entry with a `RequestId` is marked (D143). The file names the store and the key it was written under. Under another key the host answers `unknown` also for what it committed. So the table, and the bound of one text below, are for the same store and the same key.

**A mark that is in the file stays,** in every row but the first. The editor writes one for each edit that the user gave up, because nobody waits for its answer any more. So one that the host has refused also comes back marked: the adapter cannot tell this mark from that of an earlier edit with the same text.

**`unknown` does not mean "never".** A write of the killed client can still wait in the host's queue, and it is done, although the client is gone ([P6](2-p6.md)). The host was seen to answer `unknown` to the new client and to commit the edit after that ([record](#record-the-reviews-of-2026-12-25)). So the entry that can have been sent last is marked too, although mostly it was not sent. There is only one: an edit leaves when the one before it has ended, and an edit that was given up has its mark in the file, wherever it stands there. That matters, because one write can bring several edits to the disk, and a draft stands behind the newer queue (`a_text_that_was_given_up_keeps_its_mark_behind_a_newer_one`). **So a kill marks at most one text by itself that was never sent.** What the user gave up while the adapter still held it back comes on top. The rest of a long queue comes back as surely not in the document.

The requests are not sent again, since their bytes are gone. Without backups nothing is written. A request that reached the host is still done, but one that did not is lost with the queue.

**A journal beside the backup was not taken.** It would hold each request on the disk before it is sent, so that nothing comes back marked. It costs one write for each edit. It can be added without a change of the interface.

**`merge: true`.** With `merge: false` the host refuses an edit when someone else changed the text beside it ([S2](2-s2.md) §2.2), so two people typing at the end of one paragraph would keep refusing each other. That rule protects against a stale command from a tool, which cannot see what it overwrites. A person sees the merged text one round trip later. S2 allows `merge` "for a person, on `doc.edit` only", and D3 says that the sync layer merges and review handles conflicts. The receipt lists the overlaps (D50). The adapter leaves them to the review surface and does not pass them to the editor. This is decided (D126 (1)).

**Missing in the protocol:** nothing that stops the adapter in this mode. Two gaps are worth a word when the protocol is next opened:

- No push tells a client that its grant was revoked. It learns it from the refusal of the next edit, whose text becomes a draft. `identity.grants` answers only when asked.
- A document that goes to the trash shows only on the `tree` scope. A client that watches one document must subscribe to the tree as well.

### Device-signed mode is open

In ADR 0024's remote mode the device builds and signs the ops itself and sends them with `entry.submit`. **This document does not specify that adapter, and nothing in it rests on that mode.** The item that writes the adapter has to settle:

1. **An edit that waits for days.** A signed entry can be `waiting` for a missing dependency ([S2](2-s2.md) §1.5, row 9). Holding others' changes for that long is not possible, so the interface needs one more event, `Waiting { edit, code }`, and one more state, in which the edit stays on screen and others' changes show. The event was in the first two versions of this document and is left out, because host-signed mode never needs it. It can be added without breaking a host that only makes events. It must come with one more duty: the first report that has anything of the edit carries its answer. Without that the text is on screen twice for a while. **That duty and duty 4 contradict each other here.** Another device can deliver one op of the entry while another op still waits. Then a report has a part of the edit, and there is no whole answer yet. So that item must also say how a part of an edit is reported.
2. **How the device builds the ops.** (A3) needs the exact `parents` of the document's DAG at the base, for example `{e1, tX}` and not `{e1}` (S2 §2.1). The wire's `Version` gives the heads of the version. It is not checked here that a client can get the others.
3. **The overlay.** ADR 0024 shows the outbox's ops per op, by inclusion and by visibility on the viewed branch. Here one edit is in flight, and an earlier process's outbox would have to end before the document opens, or be shown another way.
4. **Revocation.** Entries are then delivered in a delivery-only call that reads nothing. The answer may come without any text to put it in.
5. **Several edits in a row.** The device knows its `OpId`s, so it could build on its own unanswered edit. The rule here does not.

## Commands (`E2`)

What a key or a menu does to the text and the selection, as far as it needs no layout and no parser. A command reads the view, makes one change of it, and hands that to `E1`. It has no way of its own to the host.

| Command | Computed by | Call |
|---|---|---|
| Move, select, delete by a unit; a line break; paste; delete lines | this crate, from the text and the selection | the calls below |
| Tick a task, convert delimiters, continue or leave a list, and whatever else must know the syntax | `deve-render` (its R7), with comrak: ADR 0022, "Consequences" | `apply` |
| Backspace at a formula (D66), the pointer, and movement by visual lines | `E3`, which asks the renderer first | — |

So this crate still parses no Markdown. The parts table names the Enter rules and the syntax commands here; of those that need the parse, the way in is here and the computing in R7. Which key calls which command is the keymap's business (ADR 0023).

### Lines

A line ends at LF, CR or CRLF, and at nothing else (ADR 0022 §2). `ropey` also counts U+2028, U+2029, NEL, VT and FF if any crate of the build turns its feature `unicode_lines` on, and its default does. An outside host could do that without knowing. So the crate finds line breaks itself and calls no function of `ropey` that counts lines.

### Units

`go`, `extend` and `erase` take a unit and a direction. `extend` moves the head and leaves the anchor.

| Unit | `go` and `extend` reach | `erase` deletes to |
|---|---|---|
| `Cluster` | the next edge of a grapheme cluster | the same |
| `Word` | forward the end of a word, back its start (`E0`) | the same, but not over a line break |
| `Line` | the end or the start of the source line | the same |
| `Document` | the end or the start of the text | the same |

**A word** is a UAX #29 segment with at least one alphanumeric scalar. The editor looks at the part around the query and visits further parts as needed. Each line break is a part of its own (WB3, WB3a, WB3b). Within a line it can cut between two ASCII characters when exactly one is a space. Of the ASCII pairs involving a space, only two spaces stay together (WB3d). These cuts preserve the segments on both sides. A fixed margin would lose the only letter in `a` followed by a long run of underscores, or the context of an apostrophe after many combining marks.

- **`Text::reach`** takes the same starting caret that `Editor::select` would set at the given position. This includes a position inside a CRLF, inside another cluster or beyond the text.
- **`go` by a cluster with something selected** goes to the edge of the selection in that direction. By any other unit it starts at the head.
- **`erase` with something selected** deletes that, whatever the unit.
- **`erase` by a word or a line at the edge of a line** deletes the line break there, and nothing else. So no key deletes a word that is on another line than the caret.
- **A target inside a cluster** is moved on in the direction of the movement, so every call gets on until the end of the text.
- **`erase` is typing:** neighbouring deletions are one batch and one step, as in `E1`.
- **`select_lines`** makes the selection as large as the lines it touches, with their line breaks. A selection that ends at the start of a line does not touch that line. `select_all` takes the whole text. A selection by words comes with the pointer in `E3`: which word is meant at the edge of two is the renderer's to say.

### A line break

`break_line` is the primitive of ADR 0022 §2, for a caret and for a selection. It needs nothing but the characters beside the place, and the first line break of the text, which is read before the selection goes.

- **The bytes and the caret** are the ADR's: the first of the preferred break, CRLF and LF that makes exactly one line more, and the caret behind the break that the new characters are in.
- **It ends the step and begins the next one,** and what is typed after it goes on with it. The two usually share an edit. In `\rX\n` with `X` selected, Enter inserts a CR that joins the surviving LF. The next letter goes after that LF, so it needs another edit in the same step.
- **A caret that the user sets between a CR and its LF** goes before the CR, as the ADR says, and not behind the cluster like any other. `select` did not do that in `E1` and does now. An end of a selection there grows to the whole line break, as before. A caret that a change by others leaves there still goes forward (["Positions"](#positions)), and so does the one behind a new break: the ADR's own example ends there.
- **A structural Enter is `apply`.** The shell first asks the renderer whether Enter has a structure to continue or to leave. If not, it calls `break_line`.

### Paste, and whole lines

- **`paste`** puts a text over the selection with the bytes it has (ADR 0022 §2). It is a command, so it is one step, and the keys before and after it are others. `insert` is for keys.
- **`delete_lines`** deletes the lines that the selection touches, each with one line break. The caret goes to the start of the line that follows, or to the end of the text if there is none.
  - **In a text with mixed line endings, a line cannot always go with its own break.** Take `a` CR `b` LF LF `c`. Without `b` and its LF it is `a` CRLF `c`, and the empty line is gone too. So the command takes the first of these that makes the right number of lines fewer: the lines with the break behind the last one; the lines without that break; the lines with the break before the first one and without the last. One of them always does.

### `apply`: the way in for syntax commands

ADR 0022 §6: such a command is an intent for a state, and it changes only what the state needs. The renderer computes that. `apply` takes the version of the view that it was computed for, the replacements as ranges of UTF-8 bytes in that text, and where the caret goes.

With a pane attached, pass R7's plan directly to `Editor::apply_plan`. The editor asks the plan for its replacements against the attached document before advancing time. The document identity matters even at equal text and version. A new sheet arrangement leaves a plan valid. A text change, detaching or reattaching invalidates it. Both forms of the command borrow their strings and share the same conversion to scalar splices. `Plan::skipped` stays with the caller. The caller chooses an explicit list action and caret policy. No key binding is implied.

**Integration check, 2026-12-25.** A delayed raw `apply` for an old version returned `Stale` but still sent a newer open batch. The regression `stale_syntax_cannot_flush_a_new_batch` failed at the outgoing requests. Both paths now reject stale input before the clock or pointer can change. The public-interface tests also check repagination, repeated target states, a reversed selection after multi-byte text, foreign and detached plans, a remote change and a checked list item split before a suffix with CRLF. The 16 pane tests passed. The editor suite passed with and without the layout, as did Clippy for both, the Linux lint, wasm32 and iOS checks, rustdoc with denied warnings and the dependency check. These are library checks (D86). The adapter's process rows still require a phase plan.

- **Another version is refused as `Stale`,** and nothing changes. The shell gives the renderer the new text and asks again. `Editor::version` is the number to give the renderer as its `TextRevision`. The version and the places are looked at first, so a document that cannot be written may answer `Stale` too.
- **The text stays borrowed** while the editor checks the ranges, access and both byte limits. Two insertions in the same gap keep their order. One change set updates the view, and the selection is computed against that view.
- **It is one edit and one step.** If there is nothing to replace, there is no edit and no step, and the open batch goes on. So an intent that is repeated does nothing, and a conversion that is rejected as a whole leaves nothing to undo.
- **The caret** is either carried over the change like over one by others (`CaretTo::Carried`: ticking a task, converting), or it stays where it is, but behind what comes in there, and nothing is selected any more (`CaretTo::Behind`: Enter in a list). It is not "behind the last text that came in": when an empty item leaves its list, what changes is the indent before the caret, and the caret belongs behind the marker. R7's `Plan` does not say which. The shell knows the command it asked for, so it can say it.

### What the user sees, and no accepted text says

**Built as follows,** for the owner to confirm:

| | Built | Where it comes from |
|---|---|---|
| 1 | Forward by a word goes to its end, on every platform | macOS; VS Code by default. Notepad and Word go to the start of the next word. |
| 2 | Deleting a word stops at the edge of the line | VS Code, CodeMirror |
| 3 | A line break ends the step, and goes with what follows | CodeMirror |
| 4 | A paste is a step of its own | ["Batches"](#batches): any command ends the step |

**Two accepted texts say different things.** ADR 0022 §2: a caret between CR and LF "snaps to before the CR". ["Positions"](#positions): after a change by others, a caret inside a cluster goes forward, so that it stays behind what the user typed. *Proposed:* both hold as built, the ADR for a caret that is set, "Positions" for one that is carried. Otherwise a LF that somebody puts behind the user's CR would move the caret before the user's own text. Neither text speaks of the third case: the user's own change joins a CR and a LF, as when X is deleted from CR X LF. As built, the caret goes behind both, so what was before it stays before it, and the next Backspace deletes that line break. *Proposed:* keep it.

**Not built, since each is a choice.** All but the last would be computed in R7:

1. **What Enter does in a list.** ADR 0022 names the command and leaves its rules open. *Proposed:*
   - In an item with content it begins a new item with the same indent and marker, a task as `- [ ] `. What was behind the caret goes along. An ordered item counts one up. The items below keep their numbers: the page shows them right anyway, since CommonMark takes only the first number, and other people may be typing in them.
   - In an empty item it leaves the list by one level. An empty item that is the first of its list is continued instead. Then the bytes of RENDER-RICH-003 come out without the state that the old version kept beside the text. In the old version, only a task from the toolbar was continued like this.
   - In a quote it continues `> `, and in an empty quoted line it leaves the quote.
   - Before the end of the marker it is a plain line break.
2. **Tab.** *Proposed:* in a list item, Tab makes it a child of the item before it, and Shift+Tab takes it back out. In a table, D82 has the cells. Elsewhere Tab types one tab character, and Shift+Tab does nothing. At the start of a paragraph that makes it code, which the live view shows at once.
3. **Bold, italic and the like** are in the keymap (⌘B, ⌘I) and in ADR 0027, but not in R7's list. Whether a text is bold already, and whether `**` would mean anything at a place, only the parser knows. *Proposed:* R7 gets `set_strong(bool)` and `set_emphasis(bool)`, and the key asks for the opposite of what the selection is. **If it is bold in part, all of it becomes bold.**
4. **Moving lines up and down.** The ledger has no move, so the text that moves is deleted and written anew. It gets another author, and what others are typing in it stays behind. The question is the same as for dragging blocks (D80), which is open. *Proposed:* neither until that is decided. Then the lines that the user selected are the ones that are written anew, never a neighbour's.

### Tests of `E2`

- **The line break,** as ADR 0022 asks: all 6,652 cases over `a`, CR and LF up to length 5, against a line counter written in the test. 142 of them lie inside a CRLF, where no caret can be, so the primitive is a function that the test calls. Beside that, all carets and selections of the same texts through the `Editor`, with exact bytes and caret; the named example.
- **Deleting lines:** every text over the same letters up to length 7, with every range of lines. The lines that are left are the others, in order. The caret is at the start of the next one, or at the end. Every place of a text is in exactly one line, also a place inside a CRLF.
- **Movement:** on random texts of difficult pieces, every target is the edge of a cluster, every call gets on until the end, lines end where the counter in the test finds a break, and `extend` never moves the anchor.
- **Lines are not `ropey`'s:** U+2028, U+2029, NEL, VT and FF end none.
- **`apply`:** a stale version, bytes inside a character, characters of four bytes before and in the range, both places of the caret, and the edit and the step that come out. With nothing to replace, the open batch and the undo list stay as they were.
- **Random sessions of their own,** on the world of `E1`, in which the user also moves, erases, breaks lines, pastes, deletes lines and applies, and almost half of the letters are line breaks. Everything that is checked there holds here too. The sessions of `E1` stay as they are, since their controls were measured on them.

## Composition (open)

Nothing here is decided, and nothing above depends on it. The interface to input methods waits for the probes on real devices (D68, D112). An outside host sees no difference: a composition reaches it as an ordinary edit when it is committed.

**What the probes must answer:**

1. Which calls does each input method really send, and in which order: composing text, commit, cancel, focus loss? The evidence already collected on the desktop shows that the order after Escape differs between input methods ([desktop probe](../research/2026-12-17-desktop-probe/step1-stickymd-evidence.md)).
2. Does it replace ranges outside the composing range (`replacementRange`, `deleteSurroundingText`, `setComposingRegion`), and in which unit: UTF-16, code points, bytes?
3. How much text around the caret does it read, how often, and does it notice when that text changes under it?
4. What happens to the composition when the application changes the text before it, after it, or inside it?
5. Which calls still arrive after a cancel, a focus change or a lost connection?
6. Does it start a composition over a selection or over existing text, and does it expect that text back after a cancel?

**Parts that will depend on the answers:**

- whether remote changes are shown during a composition or held until it ends;
- what the view shows for the selected text that a composition replaces;
- how surrounding text is handed out;
- the one commit that ADR 0024 lets an open composition make after the connection is lost. Its place is in the text at the start of the composition, so that text may have to be kept until it ends;
- whether a composition closes the open batch when it starts, or joins it when it commits.

**What is left room for.** [`may_change()`](#one-gate) is the answer for what begins. The commit of an open composition gets a call of its own, which goes by the composition: once, at its place, also under `Paused`, but not under `ReadOnly` or `Closed`, where its text becomes a draft. Until that call exists, a text that a shell composes in a field of its own comes in through `insert`, and a pause refuses it like any other. What becomes of that text in a pause, and when the document is left in one, is for the item 6b to say. It may not be lost.

## Layout commands (E3)

The host owns one `View` per pane. It borrows a `Frame` from the editor to get the document, selection in bytes and button state for `View::update`. It passes the view and the exact returned stamp to each visual command. Layout questions precede any change of the session. On `Stale` update and ask again, on `NotLaidOut` prepare the need. Release or cancel the pointer even if a final drag failed, and then look at `next_call`: what others changed since the press [has waited](#while-the-pointer-is-down) and shows in the next `tick`. A link gesture belongs to the host. An ordinary click uses the position of the hit.

**A pane in `Preview` is not editable** (D141), and neither is the preview half of the split mode. There the caret moves, text is selected and copied, and links open. The editor does not know the mode, so this is the shell's duty: from such a pane it calls nothing that changes the text. That is input, a deletion, paste, cut, a syntax command, a tick of a task box, undo and redo.

The two places that advance the view in E1 publish the same change to the attached document. Its revision is the editor's version, independent of acknowledgements. The previous rope root converts a change's old scalar endpoints to bytes while the insertions are borrowed. Failure to represent a new document detaches it. The text and requests still belong to the editor. A new attachment has a new identity, so an old place cannot be carried across it.

Horizontal steps and line ends ask the layout. Word steps go by the displayed text, which `Layout::passage` lends with a way back to places of the source. A word is what the reader sees as one, by the rule of E2: a hidden address is none, `fo**o**bar` is one, and an entity is what it stands for. An object is a word too, also an image in whose place a text without a letter is shown, but a task box is none, as `[ ]` is none in the source. A letter directly beside the text that is shown for a blocked image counts as the same word with it, so a step over that letter towards the image goes over both. A diagram that cannot be drawn is shown as its source, and that is text like any other. A text that a step enters is searched from its near end, wherever the step came into it. If a step needs a block that is not laid out, the retry goes on there with the same stamp, head and direction, and does not look again at what has no word. Where all the source is displayed, the steps are those of E2. `Next`, `Previous` and the word steps never move the head against their direction, also from hidden source. Out of a selection, a step by a cluster goes to its edge, as in E2. For `Left` and `Right` the row of the head decides, as it runs on screen from its first stop to its last, and not the paragraph, which can run the other way after a soft wrap. Vertical steps keep one x. Extending keeps the anchor, and the head stays if the key would only bring it to another name of the place where it is drawn. If the key or the pointer brings it to where the anchor is drawn, it goes to the anchor, and nothing is selected. The two sides of a wrap, or of a change of direction, are drawn in different places. So from inside of an entity no hidden half of it is selected, also if the selection is turned round. Moving to the other side of a wrap or a bidirectional run ends typing even at the same scalar offset. A second click on a word selects the segment on the hit's side of the boundary. Dragging from it selects whole segments, keeping the original one even when direction changes. Remote changes carry that segment like the selection. Backspace from a caret next to a displayed formula first enters its source. Backspace with a selection, or with no preceding formula, is E2's deletion.

**Checks on 2026-12-25.** The new joint tests run against the public renderer with its built-in fonts. A repeated identical update can keep its generation. Changing the mode makes a genuinely old one. The tests include other views and documents, `follow`, an offscreen query prepared and retried, a step and hit inside a source cluster, mixed direction, an edit on both sides of a four-byte character, vertical movement across another author's insertion, dragging in both directions, held reveal, formula Backspace and a selection beside a formula. An initial bidi example moved on screen but left the previous batch open. It now checks that the edit leaves immediately. The existing randomized host replay checks the attached document and both selection offsets after each event.

The 11 joint tests caught 11 individual changes to document identity, stamp, edits, word carry, affinity, x, button state, batch ending, formula detection and snapping in either direction. All passed again after restoring the exact source. Package checks passed with layout (175 tests) and without (164). So did fmt, host Clippy with both configurations, Linux Clippy, rustdoc, the normal dependency checks on all targets and builds for Wasm and iOS. These are library checks. The input method probes, shells, real-device checks and matrix registration at 6a remain separate.

**Independent review, 2026-12-25.** Qwen4-Max read `791708b07`. It identified a detached document reported as `NoLayout`. A view from a dropped attachment now gets `Stale::Document` even before reattachment. Only a view of the same document can need its layout prepared again. A vertical command can ask two questions, first about the current x and then the destination. Each can return its own need and the host retries with the same stamp after preparing it.

The review also proposed changing a visual affinity when the head passes the anchor. The two meanings differ. Click just before the `e` of `abcdefgh`, extend right, then back over the anchor to select `d`. When another author adds `X` just before `e`, the hit still names `e` at byte 5. The backward selection still ends after `d` at byte 4. The shell uses the new frame's selection, never the map of two old hits. Both pointer and key tests exercise this case. The view follows a line separately with `View::bring`. Keeping the original side until an edit preserves the correct line at a wrap. Undo and redo already end a vertical movement on input, and a later user move clears the pending caret placement. Formula entry is a caret move under D126.

After the review the integration branch passed the same checks with 12 joint tests (176 total) and 164 without layout. The new crossing test covers both ways of moving the head. Before the fix the detach assertion got `NoLayout` instead of `Document`.

**Claude's review, 2026-12-26.** It read what `33f94b6b0` adds to this crate after `0288e6fbc`. The revision and the plans are sound: a plan cannot reach another text. Three faults were in the movements. The tests of the first two failed before the fix. The third was found by a probe over random texts, and the second test now holds it.

| Fault | Before | Test |
|---|---|---|
| `Left` and `Right` out of a selection took a step from its head | `aa bbb cccc` with 3..6 selected: 5 and 7, not 3 and 6 | `a_step_out_of_a_selection_goes_to_its_edge`, in both directions of writing |
| A word that a preview hides stopped the key for good | `x`, `[a](foo)` and `next` as three paragraphs: forward stayed at 5 | `a_key_gets_on_in_its_direction_until_nothing_is_displayed_there`, also with 400 random texts in every mode |
| From hidden source a step could go the wrong way | A preview of `$x$אב` with a space behind it: `Next` from 6 went to 5 | the same |

Two rules of the backup became simpler. A skipped edit hurries the backup, without a look at what the last file had. A closed session counts what waits as due. The tests of `f15950ee8` and `9086edcda` pass unchanged. `a_deletion_that_others_did_takes_no_mark_from_the_text_behind_it` also kills the client at every moment around such a skip.

**Codex's review of these fixes, 2026-12-26,** read `8783c1a0f` and `501c0dd90`. Both findings were right, and tests showed them on that version.

| Finding | Before | Test |
|---|---|---|
| A word step stopped at the other name of the caret's own place | A preview of `[a](foo) b`: forward from 2 went to 8, which looks the same. With the shift key only hidden source was selected. | `a_word_step_does_not_stop_at_the_other_name_of_its_place`, `a_word_step_takes_the_word_that_touches_hidden_source`, and the random texts |
| One key looked at the hidden source once for each word in it | An address of 100,000 letters in 50,000 words: not done after 20 seconds | `what_a_word_step_allocates_does_not_grow_with_a_hidden_address` counts the bytes that one key allocates. In a line of 4,009 bytes with 2,000 words these were 8,308,540. Now they are under 1,024, and also with 50,000 words. |

Codex also asked which direction counts after a soft wrap. The rule is stated above, and `the_row_of_the_head_decides_which_edge_is_left` holds it. And the crash test now also begins before the first write. In both cases the backup must be asked for with the report, before the submission.

**The next round found a third fault of the same kind.** In a preview, `a [!](foo) c` shows `a ! c`. A word step back from 11 stopped at 4, where the hidden `foo` ends, and not at 0. All three came from looking for words in the source and then for their places on screen. Now the words are those of the displayed text. The renderer lends that text, the rule stays here, and the search with its three tries is gone. `a_word_step_goes_by_what_is_displayed` also has markup inside a word, entities, objects and a caret inside an entity at both ends of a document. `in_the_source_a_word_step_is_the_one_without_a_layout` compares with E2 from every position of 400 random texts. A step cuts the displayed line or paragraph into segments from its start, so its time grows with that text, and no longer with what is hidden. 13 single changes to the step were tried, and each failed a test.

**Negative controls.** 15 single changes to all these fixes, each caught by a test. A sixteenth, which wrote at every skip, was caught by nothing. It is the simpler rule above and is no control any more.

**Codex's review of the step by displayed words, 2026-12-26,** read `ecf264e71`. All seven findings were right. The first three rows failed on that version. The next was a count that nothing held, and the last two were gaps in tests of code that was right.

| Finding | Before | Test |
|---|---|---|
| A word beside a displayed formula of its own was passed over | A preview of `a $$x$$ b`: forward from 1 went to 9, not 7. The formula and the text before it meet in one place, so the step came in at its far end. | `a_word_step_goes_by_what_is_displayed` |
| An image shown as `!` was no word | `a ![!](#) b`: forward from 1 went to 11, not 9 | the same |
| With the shift key a hidden half of an entity was selected | `&eacute; x`: back from 3 selected `&ea`, with the caret drawn at the start before and after | `a_key_that_moves_nothing_on_screen_selects_nothing`, `a_key_with_shift_goes_where_the_caret_would_be_seen_to_go` |
| Each retry searched everything again | 300 paragraphs without a word beyond the screen | `a_word_step_that_waits_for_a_layout_goes_on_where_it_was` counts the texts that all tries together look at: 302. `another_word_step_does_not_go_on_where_the_last_one_was` |
| The anchor of a second step with the shift key had no test | | `a_word_step_with_the_shift_key_keeps_the_first_anchor` |
| The crash test did not look at what came back | | `a_deletion_that_others_did_takes_no_mark_from_the_text_behind_it` compares all of it, also if the edit never arrives |

The seventh was the promise about edits that are answered within a second. "What a crash can lose" now says what holds.

The start of the search in the next text had been in the code. It was taken out because no test failed without it, and no test had a formula of its own beside a word. `a_word_step_leads_to_the_nearest_of_all_displayed_words` now collects all displayed words of 300 random texts and compares each step with that list. It fails on the first two rows as well. The comparison of all keys with and without the shift key found a fault in the first repair: between two blank lines the head stayed, as both show nothing. The rectangles of the carets then showed a second one: in a preview of `אב[t](u)אב` the head did not get over the change of direction, where one place in the text is two on screen. 19 single changes to these fixes were tried, and each failed a test.

**Others' changes wait for the pointer, 2026-12-27** (D146). The rule is in ["While the pointer is down"](#while-the-pointer-is-down). `tick` now returns a step, and nothing else in the interface is new. An answer is now taken in two steps for every edit: the edit goes into `S`, and then `H` shows if nothing holds it. That changes one case without a pointer. A draft and the user's edit in flight delete the same character, and the answer comes in one report with its return. Before, the draft put back deleted it again. Now it does not, as always when the host tells of the two one after the other. The tests of the older rules pass unchanged but for two, which had others' text appear under a pressed pointer. They now wait for it.

| What | Test |
|---|---|
| The release, the drag that goes on in the same pane, and the selection | `what_others_do_waits_for_the_release` |
| The 10 seconds, with the button still down after them | `it_waits_ten_seconds_from_the_press`, `another_press_does_not_make_it_wait_longer` |
| A key while something waits, also after the 10 seconds | `a_key_means_the_text_on_screen` |
| An answer, with the backups before and after it | `an_answer_counts_during_a_press`, `an_undo_that_is_answered_shows_at_the_release` |
| An edit that leaves | `an_edit_that_leaves_shows_what_waits`, `a_batch_ends_during_a_press`, `an_edit_waits_for_the_host_only` |
| A refusal, no answer, and `ReadOnly` | `a_text_that_leaves_the_view_does_not_wait` |
| A lost connection, a gap and its snapshot, with and without the answer | `a_snapshot_waits_too` |
| Reports that do not fit | `a_wrong_report_is_found_as_behind_an_edit` |
| The layout goes, or the document closes | `it_ends_with_the_layout`, `a_closed_document_shows_nothing_more` |
| The client is killed | `a_deletion_that_others_did_takes_no_mark_from_the_text_behind_it` also with the pointer down, and the two random runs below |

The random sessions now press, drag, release and hold on past the 10 seconds, and `any_order_during_a_press` does little else. After every event they check what they always did, a crash included. They also check that the view moves during a press only for the user's own edits.

**Negative controls.** 24 single changes to the rule were tried. Two were caught by nothing at first, and `a_batch_ends_during_a_press` and `an_answered_edit_leaves_the_backup_while_another_waits` hold them now. One is still caught by nothing: a report without room is refused only when it shows. A snapshot like that would be asked for without end. A test of it needs a text of nearly 2^32 scalars.

A press ends a jump that has not arrived yet (D146 (3)). That is the renderer's and the shell's. Nothing in this crate, its tests or this document relies on a jump that goes on after a press.

The crate has 216 tests with layout and 167 without. Host clippy with warnings denied passed both ways. **Not run on this version:** the portable builds, the host tests and the workspace gates.

**Codex's joint review of the editor and the renderer, 2026-12-27.** It read `c5f1abab4` and ran nothing. All six findings about this crate were right. Two of them were sentences here: what a backup promises to an edit that is answered soon, and what bounds `H`. The other rows failed on that version, but for the last, which was a gap in the tests of code that was right.

| Finding | Before | Test |
|---|---|---|
| The second part of a draft went in front of its first part, if that had come and waited for the pointer | `ab`, `hel` without an answer, `lo` behind it: `ablohel` on screen, and `lo` submitted at 2. Now `abhello`, and at 5. | `a_text_goes_back_behind_its_first_part_that_waits` |
| The same without a pointer, found here: something waits for an edit in flight, or for a snapshot, or the user discards the first part before they put the second one back | `xablohel` | `it_is_the_same_to_put_the_rest_back_now_or_later`, `the_rest_goes_behind_a_first_part_that_does_not_show_yet` with an edit in flight, `the_rest_goes_behind_the_last_text_of_the_first_part`. `the_rest_goes_behind_a_first_part_from_a_snapshot`, `the_rest_of_two_drafts_goes_behind_the_first_part_of_both`, `a_text_behind_a_replaced_first_part_stays_behind_what_came`. The rule ends when all shows: `the_rest_lets_others_in_front_of_it_only_until_all_shows`, `a_draft_lets_others_in_front_of_it_only_until_all_shows` |
| Another press during a flight began the 10 seconds again | Pressed at 0 and at 9 s, shown at 19 s | `another_press_during_a_flight_does_not_make_it_wait_longer` |
| A selection that is turned round had a hidden half of an entity | A preview of `&eacute; x`: from 3 forward and back selected `&ea` | `a_selection_that_is_turned_round_selects_nothing_hidden`, `two_keys_with_shift_select_nothing_that_looks_like_nothing`, `a_far_anchor_does_not_stop_the_key` |
| The clock of the press had no test | | `a_press_counts_from_the_time_of_the_editor` |

The random sessions now compare the order of the two parts whenever they get apart, and they know the rule for another press. On the version before, `any_order_of_events`, `any_order_of_commands`, `any_order_during_a_press` and `the_cases_are_not_empty` failed. While the fix was made, they also found that a text that had to wait for two first parts forgot one of them.

**Now or later.** One test puts the second part back while the first one waits, and a moment later, and compares the two. It has every pair of edits on a text of seven letters, and nine documents that others can have made meanwhile, 22,716 cases. Before the fix the user's own texts were in another order in 5,000 of them, and now in none. In 12 a letter of others is between two texts of the user's in only one of the two ways. The first version of the fix (`210699a07`) made the order worse in 476 cases: an edit that had replaced the letter before the first part and some of it went behind it, if others had deleted that letter. The test did not have these cases then.

**Controls.** 28 faults were planted one at a time, and a test finds each. In earlier runs none found five of them: a mark that forgets the text it had waited for, a mark without anything that waits, a mark that stays in a draft, a first part whose end moves with the text behind it, and another way to follow its beginning. The first four have a test now. The fifth was better than the code, which let others' text come between two texts of the user's, `byeQ!` for `bye!Q`. The code now does it that way. A mark for only the edits that touch the first part was tried too. The random sessions refused it: if others delete the letters between, `lo` is in front of `hel` again.

The crate has 232 tests with layout and 177 without. Host clippy with warnings denied passed both ways. **Not run on this version:** the portable builds, the host tests and the workspace gates.

## What the editor needs from `deve-render`

For `6a-render.md`, "Interface".

1. **Input.** It reads the view through an O(1) clone of the rope, or by chunks, and gets for each step the version before, the version after, and the changed ranges. No whole text per frame.
2. **Positions** as UTF-8 byte offsets of one version, with an affinity. The editor converts from scalars in O(log n). The renderer never returns an offset inside a cluster of what is displayed.
3. **Vertical movement:** the next and previous visual line for a position and a wanted x, and the caret's own x to begin with, in a measure that scrolling and zoom do not change. The editor keeps the wanted x between keys.
4. **Visual line** start and end for a position, and left and right in mixed-direction text, or a clear statement that movement is logical at first.
5. **Position at a point,** also outside the text and between lines, and whether the point is on something that is not source text: a formula, a checkbox, an image.
6. **Caret rectangle** for a position and affinity, also when it is not visible, for scrolling and for the input method's window.
7. **Hidden source.** Whether a position is next to a rendered element whose source is hidden, and that element's range, so that Backspace on a formula first shows its source (D66).
8. **Stability while dragging.** Active ranges follow the selection. If revealing source moves the layout under the pointer, the same point gives another position. Who freezes the layout until the button is released must be settled there.
9. **Questions about an old version** are refused as such, not converted silently.

**Checked against the interface** in `6a-render.md` at `9cc1380ea`, which is accepted (D127): all nine are met. The new field `unread` in `Report` and `Progress` counts formulas whose equation numbers are still missing. The editor does not need it. What follows for `E3`:

- **For 3:** `caret` gives `x`, counted from the left edge of the text area and without zoom. The editor keeps the one from before the first key and gives it unchanged to each `Up { x }` and `Down { x }`, until another command, a click or an edit of the user's own. A change by others does not end it.
- **For 5:** a preview that waits or is dimmed shows an older text. A click in it still gives a place in the text of now, but no object and no link. So there is nothing to open or to tick there, only a caret to set.
- **For 6:** a place outside the laid-out part needs `prepare` first.
- **For 8:** `pointer_down` holds what is revealed until the button is released.
- **For 9:** every answer belongs to a `Stamp`, and an old one is refused as `Stale`. `NoLayout` is one of the reasons: the view has had no `update` yet, or none since `follow`. The editor's positions stay good, since it carries them itself. The shell calls `update`, and then the editor asks again. A place that comes from an old layout goes through `Document::map`.
- **The view does not move a selection to a stop.** What is revealed follows from the offsets as the editor gives them. So the editor gives its selection as it is, after its own rule for clusters (["Positions"](#positions)).
- **The affinity is the editor's to keep.** `E0`'s `Selection` has none. `E3` keeps the one that `hit` or `step` gave until the next change of the text. After that it is `Before` for a caret, as in "Positions": what others insert there comes behind it.

**One point is new: a stop can lie inside a cluster of the source.** The renderer's stops are boundaries of the displayed text. In `*`, U+0301, `b`, `*` at the start of a line, the first `*` is hidden and the accent is displayed. Between the two is a stop, `{1, After}`. In the source they are one cluster, and there the editor allows no caret. (comrak 1.4.0 reads it as emphasis, and UAX #29 as one cluster: both were run. No view exists yet to ask for the stop.) The editor moves such a place to the edge of the cluster: in the direction of the movement, so that a key always gets on, and to the start for a click. The renderer needs no change for it.

**Of the four points about the first version,** three are settled there: its label is now called `TextRevision`, every character boundary is a valid position, and a `Plan` names its document and revision. The fourth stays as it is: the text exists twice in a client, as the editor's rope, whose two versions share nodes, and as the renderer's one string, which comrak needs.

## Tests

Each behaviour has a test and a negative control: a named change to the code that makes it fail. The controls are recorded with the part that lands.

- **The algebra:** property tests against a plain model in which every character has an identity and each operation is a list walk. Letters repeat, so that equal letters are not the same character. Checked: both orders of two concurrent changes give one text; composing equals applying in turn; the position map is monotone; an answer keeps every character that stays, by identity.
- **Wrong names:** an oracle written apart from the code says when a snapshot contradicts what the editor has: a name twice, another order, another letter. The report is taken in exactly when the oracle finds nothing. When it is refused, nothing has changed. Each kind of defect also has an example.
- **The rule:** the crate's `Editor`, through its interface, against a small definitional FugueMax written in the test from [1a-semantics](1a-semantics.md), with several writers, undo and redo, commits that wake others, answers that include later commits, lost answers, gaps, reports that do not fit, slow answers, refusals, loss of access, and edits the user gives up. The world keeps the identity of every character and hands the editor only what a host would. Checked after every event: the view is `S∘P∘Q`; Claims 1, 3 and 4, also for characters that were hidden for a while; every typed character is in the document, on screen, or in a draft, and in the right part of it; what a draft deletes and is still on screen, it finds there; an undo and a redo name the step that the world expects, and none gets lost in silence. It ends in four ways: everything arrives, `Closed`, a snapshot that does not fit, or none in time. Now and then a word of the host comes when something else is due. A second set of sessions is mostly undos and redos, since the first one hardly ever has one that got lost and was tried again behind another.
- **A crash:** in the same sessions, after every event, the document and the last backup together have every typed character once, except those of the last second. A second test has a disk that takes time for each write, the host's records, and requests that are still on their way. The client is killed at every moment, and so is the session that starts from its disk. It asks for the status of each entry, both before and after late requests arrive. Answers come fast, late or never, edits are refused, and drafts are put back. Nothing without a mark is in the document, and at most one text for each kill is marked without having been sent, beside what had the mark before.
- **The life of an edit:** the table, cell by cell, and a named case for the findings of the three reviews that concern the session, the stated limits included.
- **What the editor does by itself:** when a batch and a step end, both limits, `next_call`, when a backup is written and when not, and the lists of steps, each as an example.
- **Two in-memory hosts replay one input stream,** and one of them refuses a write (ADR 0026, proof 1). A third case has a host with a plain text and another program that writes it.
- **Allocations** by count, at two document sizes, the memory of the names, and the looks at chunks of names.

The author of the editor writes the reference too, so both can share one misreading. The test ledger was compared with the real engines once ([record](#record-e0)). `E5`'s test against the real host closes the gap for good.

**R7 conversion check.** The 17th pane test, `delimiter_conversion_preserves_inner_characters_and_is_atomic_at_the_limit`, uses two inline formulas after multi-byte text. A three-byte allowance refuses four bytes of new delimiters without changing the selection, creating a step or sending a request. At four it changes only four delimiter ranges in one command. The inner reversed selection still spans the same letter and emoji. Recomputing on the result makes no further edit.

## Acceptance commands

```bash
cargo fmt --all --check
cargo clippy --locked -p deve-editor --all-targets -- -D warnings
cargo test --locked -p deve-editor
cargo check --locked -p deve-editor --target wasm32-unknown-unknown
cargo check --locked -p deve-editor --target aarch64-apple-ios
cargo tree --locked -p deve-editor -e normal --target all --prefix none
```

The last command lists `deve-editor` and `deve-render` as the only crates
whose names start with `deve-`, and no `redb`.

### An outside render host (ADR 0026)

Run `python3 scripts/check-render-host.py --controls` at the repository
root with Python 3.11 or newer and the dependencies cached. A temporary
Cargo package is needed to select the two libraries without features or
test dependencies from the rest of the workspace. Its two direct dependencies
are the public editor with layout and the renderer. It uses the repository's
lock as a seed, rejects new pins, and builds offline with its own lock.
There is no additional product dependency.

The [check](../../scripts/check-render-host.py) prints the all-target
tree, including build and test dependencies, and refuses `deve-core`,
`deve-ledger` and `redb`. It runs the public pane tests and the two
in-memory hosts in the same test binary on the native platform. The controls
add an actual Windows-only dependency and run with layout disabled. The
latter can return success with just the four host tests. The check requires
named cases from both groups. With both groups, 22 passed on macOS arm64
on 2026-12-25. A tree for all targets does not run their native input
methods. This is a library check. The joint matrix row belongs to 6a.

## Planned rows

They are not in `docs/acceptance/flows.toml` yet: they come with `docs/work/6a.md`, which is the orchestrator's (["What others must decide"](#what-others-must-decide)).

Only promises at an outward surface, build boundaries and the roadmap's own gate get a row (D86). The behaviour of the editor itself is held by plain tests. The replay row is on the surface `library` because ADR 0026 and the roadmap name that proof as a gate.

All have phase `6a`, due `6a-editor`, state `planned` and mode `automated`.

| Row | Surface, lane | Outcome |
|---|---|---|
| `editor_dependency_boundary` | `external`, `pr` | The normal dependency tree of deve-editor, on all targets, names no deve-core, deve-ledger, deve-crdt, deve-protocol or redb. |
| `editor_portable_builds` | `external`, `macos` | deve-editor builds for wasm32-unknown-unknown and aarch64-apple-ios. |
| `editor_two_hosts_replay` | `library`, `pr` | Two in-memory hosts replay one recorded input stream through the public host interface. The accepting host ends with the typed text, and the refusing host keeps its text while the refused text is returned as a draft. |
| `editor_adapter_concurrent_typing` | `ipc`, `pr` | Two editors type into the same paragraph through a real host at the same time, one of them undoing and redoing. Both end with the text of view.get, every typed character is there once, and no visible character ever changed its order on either screen. |
| `editor_adapter_lost_answer` | `ipc`, `pr` | The connection is cut after a request is sent and before its answer, once before and once after the host commits it. After reconnecting to a host whose ledger was not restored meanwhile, the edit is in the document once, and it never left the screen. |
| `editor_adapter_refused_keeps_text` | `ipc`, `pr` | The host refuses an edit because its grant was revoked, and another because the document went to the trash. Each time the refused text and everything typed after it come back as one draft with the code, and the document is unchanged. |
| `editor_adapter_killed_client` | `ipc`, `pr` | A client is killed while its host answers slowly and the user types on and puts a draft back. The ledger is never restored. After the next start, everything typed more than the backup interval and two local writes before the kill is in the document or in a draft. No draft that is offered as not in the document is there. |

## Docs this item updates

| Document | When | Change |
|---|---|---|
| This file | every part | the part's record: commits, tests, negative controls |
| `docs/acceptance/flows.toml` | with `6a.md` | the rows above |
| `docs/architecture.md` §5 | now, by the orchestrator | the crate `deve-editor` and its interface. §5 allows a dependency on `deve-model`; this item does not use it. |

## What others must decide

Outside this item's files:

1. **`docs/work/6a.md`,** the phase plan that the acceptance lint needs, and the `due` entry.
2. **Where Deve's adapter lives.** It needs `deve-editor` and `deve-protocol`, and the desktop, Android and iOS clients share it (ADR 0024, decision 2). Neither crate may depend on the other, so it is either a new small crate or a module of the first shared client crate. A new crate needs a reason in a work item. `E5` can start in the tests of whichever is chosen.
3. **The outside host fixture** of ADR 0026's gate links the renderer too. Its [library check](#an-outside-render-host-adr-0026) is built. Registration belongs to 6a as a whole.
4. **The device-signed adapter** (["Device-signed mode is open"](#device-signed-mode-is-open)) needs an item of its own in Phase 5 or 6, and with it `Waiting`.

The request lifetime is settled. [P7 part 0a](2-p7.md#part-0a-editor-retry-erratum-d126-5-d131-2026-12-26)
aligned S2 §1.7 rule 2 with ADR 0024 decision 6.

## What the owner decided

D126, 2026-12-25, every point as recommended. The reasons are at the places named.

| | Decision | Where |
|---|---|---|
| 1 | Every edit that a person types goes with `merge: true` | ["Deve's adapter"](#deves-adapter) |
| 2 | While an edit is in flight, others' changes wait for its answer | ["Why wait"](#the-rule-for-concurrent-changes) |
| 3 | A refused edit leaves the text with everything typed after it, as a draft, in two parts where nobody can say whether it is in the document | ["Drafts"](#drafts) |
| 4 | When a batch closes, and that its age counts only when nothing is in flight. An undo step ends at all of it but the age. The numbers are a start. `E1` goes a little further ([below](#record-e1)). | ["Batches"](#batches) |
| 5 | A kill loses at most about the last second of typing, by a backup file alone. Requests are kept only while the editor runs. Text of about that second can come back marked. | ["What a crash can lose"](#what-a-crash-can-lose), "After a crash" |
| 6 | Undo shows nothing before the ledger answers | ["Undo and redo"](#undo-and-redo) |
| 7 | The tests do not depend on `deve-crdt`; `E5` tests against the whole host | ["Tests"](#tests) |
| 8 | Every host gives every character a name, always | ["Which character is which"](#which-character-is-which) |
| 9 | The interface is for host-signed mode only | ["Device-signed mode is open"](#device-signed-mode-is-open) |
| 10 | An edit that is refused without a record stays in flight, and the document is read-only until the host succeeds or the user gives the edit up | ["Two ends"](#two-ends-two-owners) |
| 11 | The third review was the last | [record](#record-the-reviews-of-2026-12-25) |

**Point 5, clarified by the owner on 2026-12-25.** The text that a kill leaves in doubt can be older than the interval. On its own a kill marks at most one text that was never sent. A text the user gave up retains its own mark.

**Late answers.** The owner confirmed the rule on the same day. After the user gives an edit up, the adapter may still learn its outcome. The editor ignores that answer and takes a later change as anyone's. The draft keeps its mark.

## Open, not blocking

- **Words in Han text.** UAX #29 without a dictionary makes every Han character its own word. The systems' own editors segment with a dictionary. A shell could hand its segmentation in later. `E0` follows UAX #29.
- **Showing a remote change early.** One that is not in a gap next to the edit in flight could be shown at once without a guess. It is left out until the delay is found to matter. It would also help in a long `Paused`.

## Record: `E0`

**Commits:** `5234e6e85`, `f66404498`, `438ad0bd0` (first version), `bd3e0eaa7` and `0f2e2ccba` (after the first review), `1a4801c92` and `072dbf693` (after the second), `e7232d091` (after the third; test code and two comments).

**What there is.** `Text`, `Pos` and `Byte`, `Selection`, movement by clusters and words, the names of characters (`Name`, `NameRun`, `Names`), `Changes` with its `Builder`, and two operations on them: `Confirmed::take` (the step to whatever the host reports) and `rebase` (carry the queue over a step). The session of the replay was test code. `E1` has taken its place.

**Tests, all with fixed seeds:** 75 passed at `ad8ad3c9e`: 7 unit tests, 27 of the algebra, 37 of the replay and 4 of the allocations. The current ones are under [`E1`](#record-e1).

**The test ledger against the real engines, run once, not a standing test** (2026-12-24, seeds `0x6ae0050000` and up, with `deve-crdt` as in `4341751f6`): 4,000 random histories with 43,036 ops (30,458 inserts, 8,171 deletes, 2,918 undos, 1,489 redos). The texts of all 47,036 versions are equal to those of `ReferenceText` and of `EgWalkerText`, and 29,751 of them have hidden characters. Four wrong ledgers were each found: ties the other way, no right origins, an undo that hits what it had not seen, a redo that does nothing. The ledger's rules have not changed since. It is not a standing test because the crate may not depend on `deve-crdt`, not even for tests (D126 (7)).

**Ran:** the six [acceptance commands](#acceptance-commands), all without findings. The dependency tree names no other Deve crate and no `redb`.

**Not run:** the workspace gates (the orchestrator's) with their Linux clippy, the tests on Linux, wasm or iOS (the last two were only checked by the compiler), and anything against a real host except the engine checks below.

## Record: `E1`

**Commits:** `07d794a0b`, `1293bbd2c`, `44e22583e`, `396979784`.

**The owner accepted these six rules on 2026-12-25.** Each is written at its place above.

| Rule | Signed | Built |
|---|---|---|
| The age of a batch (D126 (4)) | counts when nothing is in flight | also not behind a queued edit, and not inside a gap. The reason is the same: it could only wait. |
| What else closes a batch | a pause, the caret, a command, the other kind | `Paused` too. A deletion continues only where the caret is. |
| The limit for pending text | no more input at the limit | It counts inserted text, and a deletion always fits. |
| An undo or a redo that is refused | the undo leaves the list | the same for a redo |
| An undo or a redo without an answer | not said | It can be tried again. After a lost redo and a new text, the step is one to undo. |
| Two cells of the table of states | "refused, again" and "time for a backup" waited in the queue | The edit leaves in the same call. Nothing keeps it. |

**What there is.** `Editor` with its shell's side, `src/host.rs` with the messages, and one module each for the user's input, the host's events, drafts, undo steps and backups. The rules are the ones that the model session had, moved into the crate. What is new are batches, the two limits, codes and reasons, and the lists of undos and redos. The crate has no new dependency, and depends on no other Deve crate.

**Tests, all with fixed seeds:** 108 pass.

| Suite | Tests | Content |
|---|---|---|
| Unit tests | 7 | conversion of positions; clusters and words against the same rules on one string; the looks at chunks of names |
| `tests/algebra.rs` | 27 | 11 properties, 16 examples |
| `tests/replay` | 69 | 3,000 random sessions of up to 70 events; 1,200 more of 100 events, with a count that each case of the rule occurs at least 20 times; the life table and 28 named cases; 32 cases of batches, limits, the clock, backups and undo; two hosts, four tests; the client killed at every moment, two tests |
| `tests/allocations.rs` | 5 | a key, an answer and the movements, in documents of 2,000 and 2,000,000 scalars; the same for a key and an answer in the `Editor`; the memory of the names |

60,000 more random sessions of up to 140 events with another seed ran once on this version, without a finding.

**Faults of the editor that were found on the way,** each with a case that failed first:

- A step of which others had done everything stayed in the list, and an open batch of such a step took more text that no undo could reach. The random sessions found it in three places.
- Giving up after the end replaced the last screen. Found by reading.
- If the user typed on behind an undo, and the undo then got lost, no undo reached its step any more. A redo that got lost could not be tried again, and it hid an undo that was asked for behind it. An internal look at the finished code found these. The random sessions could not, because their reference made the same mistake. It now follows the history of what was asked, and no longer the editor's way of keeping it.
- A deletion away from the caret went on with the step.
- A batch closed for its age behind a queued edit, where it could only wait. A negative control that survived led to it. Four other controls survived too, each for a case that no test had, and these cases are tests now.
- With that change the check went that a batch is still open. A refused batch that waits again inside a gap then took the next key. A second look at the change found it, and it has a case and a control.

The longer sessions also found three faults of the reference itself: what the edit in flight deletes, the step of an edit that others had done, and the numbers of steps.

**Ran:** the six [acceptance commands](#acceptance-commands), all without findings.

**Not run then:** a cross-model review of this code (it came [later](#the-review-of-the-code)), the workspace gates (the orchestrator's) with their Linux clippy, the tests on Linux, wasm or iOS (the last two were only checked by the compiler), and anything against a real host.

**Negative controls,** each a change in a throwaway copy, 2026-12-25, against the crate at `44e22583e`. B is the first review, S a lesser finding of it, C the second review, D the third, E1 what this part adds.

| Finding | Change | Caught by |
|---|---|---|
| B2 | Names are not looked at | algebra, allocations, unit tests, replay, and 13 more |
| B2 | The names do not follow the text | algebra, replay, `a_batch_behind_a_queued_edit_goes_on_growing`, `a_crash_loses_only_the_last_moment`, and 8 more |
| B5 | The rest is lost with the edit | replay, the life table, `a_crash_loses_only_the_last_moment`, `a_late_edit_is_there_once_with_its_rest`, and 8 more |
| B5 | Both parts change places | replay, the life table, `a_crash_loses_only_the_last_moment`, `a_draft_joins_the_edit_it_was_typed_on`, and 18 more |
| B5 | The rest goes before its own late text | `a_late_edit_is_there_once_with_its_rest`, `nobody_says_whose_text_came_late` |
| B6 | A call for a snapshot does not name the edit | replay, the life table, `a_gap_can_swallow_the_answer`, `a_place_outside_the_text_does_not_fit` |
| B6 | A change counts inside a gap | replay |
| B6 | Edits go out inside a gap | replay, the life table, `a_snapshot_has_its_time`, `nothing_goes_out_inside_a_gap` |
| B7 | A refused edit goes again under its old number | replay, `a_refused_edit_goes_again_as_a_new_one` |
| B7 | A refused edit leaves no draft | replay, the life table, `a_crash_loses_only_the_last_moment`, `a_draft_joins_the_edit_it_was_typed_on`, and 19 more |
| B8 | No backup after a time | replay, the life table, `a_backup_goes_when_its_text_is_done`, `a_backup_has_only_what_is_left_to_delete`, and 7 more |
| B8 | A new draft waits for its backup | replay, the life table, `a_crash_loses_only_the_last_moment` |
| B9 | An answer without a change does not count | replay, the life table, `a_lost_redo_can_be_tried_again`, `a_lost_undo_can_be_tried_again_behind_new_text`, and 2 more |
| B12 | An undo places the caret after later input | replay, `only_an_undo_moves_the_caret_to_its_text` |
| B12 | An undo does not place the caret | replay, `only_an_undo_moves_the_caret_to_its_text` |
| B13 | A run of names can pass the last number | algebra |
| B14 | The caret is not moved out of a cluster | algebra, replay |
| B14 | Text inserted at an edge gets selected | algebra, `typing_replaces_what_was_selected` |
| S1 | Others' text goes first in a shared gap | algebra, the life table, `a_put_back_ends_the_typing`, `both_parts_of_a_draft_go_back`, and 1 more |
| S1 | A queued replacement goes before others' text | algebra, two hosts |
| S2 | Half a step cannot be undone | replay, `a_lost_redo_can_be_tried_again`, `a_lost_undo_can_be_tried_again_behind_new_text`, `a_lost_undo_can_be_tried_again`, and 3 more |
| S2 | A step that may be there cannot be undone | replay |
| S2 | A refused undo takes the queue along | replay, `a_lost_undo_can_be_tried_again`, `a_refused_undo_takes_nothing_along` |
| C2 | A name can come twice in one report | algebra, replay |
| C2 | A name can go twice in one report | algebra |
| C2 | A whole text can have a name twice | algebra |
| C2 | What moved counts as new | algebra, replay, `a_held_report_can_be_wrong` |
| C2 | One name can have two letters | algebra, the life table |
| C3, C4 | An answer can name too much | algebra, replay |
| C3, C4 | A character without a name is taken in | algebra |
| C6 | A snapshot that does not fit is dropped | replay, the life table, `a_text_and_its_names_must_fit` |
| C6 | A snapshot is not looked at while an edit is in flight | replay, the life table |
| C6 | A change that does not fit is dropped | replay, the life table, `a_clock_that_goes_back_ends_nothing`, `a_gap_can_swallow_the_answer`, and 5 more |
| C6 | What was held is dropped if it does not fit | replay, `a_held_report_can_be_wrong` |
| C6 | A caret's place outside the text is taken in | replay, `a_place_outside_the_text_does_not_fit` |
| C6 | A snapshot has no time limit | replay, the life table, `a_clock_that_goes_back_ends_nothing`, `a_snapshot_has_its_time_without_access_too`, and 2 more |
| C6 | A pause counts as time for the snapshot | replay, `a_snapshot_has_its_time`, `the_next_call_is_enough` |
| C6 | A clock can go back | `a_clock_that_goes_back_ends_nothing` |
| C7 | A pause makes a new edit of an old one | replay, the life table, `a_pause_makes_no_new_edit` |
| C7 | An edit without an answer goes again by itself | replay, the life table, `a_late_edit_is_there_once_with_its_rest`, `a_lost_redo_can_be_tried_again`, and 3 more |
| C10 | Drafts are carried over the raw report | replay, `a_snapshot_leaves_a_draft_its_place` |
| C11 | An edit does not wait for the backup before it | `a_crash_loses_only_the_last_moment` |
| C11 | A refused edit waits for its backup | replay, the life table |
| C11 | The first backup after a crash forgets what came back | `a_crash_loses_only_the_last_moment`, `an_earlier_text_has_no_number` |
| C11 | A used draft waits for its backup | replay, `a_crash_loses_only_the_last_moment` |
| C11 | A backup leaves out the edit in flight | replay, the life table, `a_batch_behind_a_queued_edit_goes_on_growing`, `a_batch_behind_an_edit_that_is_done_leaves`, and 5 more |
| C11 | A backup does not say which edit has a text | replay, `a_crash_loses_only_the_last_moment` |
| C11 | Text that may be in the document loses its number | replay, `a_crash_loses_only_the_last_moment` |
| C11 | Text from an earlier session waits for its backup | `a_crash_loses_only_the_last_moment` |
| C12 | Names are read from the start for each change | unit tests |
| C12 | A step copies all names | allocations |
| C12 | Small chunks stay small | algebra, replay, the life table, `a_batch_behind_a_queued_edit_goes_on_growing`, and 19 more |
| D2 | Each pause gives the snapshot new time | replay, `a_snapshot_has_its_time`, `the_next_call_is_enough` |
| D2 | Without access there is no time limit | replay, `a_snapshot_has_its_time_without_access_too` |
| D5 | A draft is made flat, on the host's text | replay, the life table, `a_draft_joins_the_edit_it_was_typed_on`, `a_draft_waits_for_the_edit_it_was_typed_on` |
| D5 | A draft on the edit in flight is on the host's text | replay, the life table, `a_draft_joins_the_edit_it_was_typed_on`, `a_draft_waits_for_the_edit_it_was_typed_on` |
| D5 | A draft does not follow the answer to its edit | replay |
| D5 | A draft loses its edit when that gets another number | replay, the life table, `a_draft_joins_the_edit_it_was_typed_on`, `a_text_that_may_be_there_keeps_its_mark`, and 1 more |
| D5 | A draft loses its edit when others have done that | replay |
| D5 | A draft does not join the edit that leaves | replay, the life table, `a_draft_joins_the_edit_it_was_typed_on`, `both_parts_of_a_draft_go_back` |
| D5 | A draft that joins stays where it was | replay, `a_text_that_may_be_there_keeps_its_mark` |
| D5 | The rest is not on the first part that went back | replay, `a_crash_loses_only_the_last_moment`, `a_put_back_ends_the_typing`, `a_text_that_may_be_there_keeps_its_mark`, and 1 more |
| D5 | The rest goes back as if the first part were there | replay, `a_crash_loses_only_the_last_moment`, `a_late_edit_is_there_once_with_its_rest`, `both_parts_of_a_draft_go_back`, and 1 more |
| D5 | The rest stays where the first part was discarded | replay, `a_part_can_be_discarded` |
| D5 | Typing goes on in its step over a put-back | replay, `a_put_back_ends_the_typing` |
| D5 | What goes back goes behind what was typed since | `a_put_back_ends_the_typing`, `both_parts_of_a_draft_go_back` |
| D8 | A backup waits until the edit before it has its answer | `a_crash_loses_only_the_last_moment`, `a_mark_survives_a_refusal_and_a_crash` |
| D8 | Every backup that waits is written | `a_crash_loses_only_the_last_moment` |
| D9 | A text that goes back loses its mark | replay, `a_mark_survives_a_refusal_and_a_crash`, `a_text_that_may_be_there_keeps_its_mark`, `both_parts_of_a_draft_go_back` |
| D9 | Only the last edit gives the mark | replay, `a_text_that_may_be_there_keeps_its_mark` |
| D9 | A backup does not have the mark | replay, `a_mark_survives_a_refusal_and_a_crash`, `a_text_that_may_be_there_keeps_its_mark` |
| D9 | A backup of text on screen does not have the mark | replay |
| D9 | Text from an earlier session loses its mark | `a_text_that_may_be_there_keeps_its_mark` |
| D10 | A request that the host does not know was never sent | `a_crash_loses_only_the_last_moment` |
| D10 | Every text with a number may be in the document | `a_crash_loses_only_the_last_moment` |
| D10 | A record under another digest says nothing | `a_crash_loses_only_the_last_moment` |
| D10 | The digest never comes to the disk by itself | `a_crash_loses_only_the_last_moment` |
| E1 | A batch that is over still grows | `a_refused_batch_does_not_grow` |
| E1 | A batch closes for its age behind a queued edit | `a_batch_behind_a_queued_edit_goes_on_growing` |
| E1 | What others have done is dropped after the look at the batch | `a_batch_behind_an_edit_that_is_done_leaves` |
| E1 | A pause does not end a batch | replay, `a_batch_behind_a_queued_edit_goes_on_growing`, `a_pause_ends_the_batch_and_the_step` |
| E1 | A pause ends the batch and not the step | replay, `a_batch_behind_a_queued_edit_goes_on_growing`, `a_pause_ends_the_batch_and_the_step` |
| E1 | An old batch does not leave | `a_batch_behind_a_queued_edit_goes_on_growing`, `a_batch_behind_an_edit_that_is_done_leaves`, `a_batch_that_cannot_leave_goes_on_growing`, `a_late_key_is_in_the_next_batch`, and 3 more |
| E1 | An old batch ends the step | `a_late_key_is_in_the_next_batch`, `an_edit_that_was_given_up_is_not_undone_with_its_step`, `an_old_batch_leaves_and_the_step_goes_on`, `half_a_step_can_be_undone` |
| E1 | The age closes a batch that cannot leave | replay, `a_batch_behind_a_queued_edit_goes_on_growing`, `a_batch_behind_an_edit_that_is_done_leaves`, `a_batch_that_cannot_leave_goes_on_growing` |
| E1 | Backspace joins what was typed | `a_batch_behind_an_edit_that_is_done_leaves`, `other_kinds_and_places_are_other_edits` |
| E1 | A batch passes the limit of the host | `a_long_text_is_refused_as_a_whole`, `the_size_does_not_end_a_step` |
| E1 | The size ends the step | `the_size_does_not_end_a_step` |
| E1 | A paste over the limit is taken | `a_long_text_is_refused_as_a_whole` |
| E1 | There is no limit for what is pending | `a_deletion_fits_above_the_limit`, `a_long_text_is_refused_as_a_whole` |
| E1 | Drafts do not count for the limit | `a_long_text_is_refused_as_a_whole` |
| E1 | A deletion is refused at the limit | `a_deletion_fits_above_the_limit` |
| E1 | The caret moves and the batch goes on | `other_kinds_and_places_are_other_edits` |
| E1 | A selection that stays ends the batch | the life table, `other_kinds_and_places_are_other_edits` |
| E1 | A loss of access leaves the batch open | `a_batch_ends_when_nothing_can_be_typed` |
| E1 | The text goes on under a step that is forgotten | `a_batch_that_others_have_done_ends_its_step` |
| E1 | A new text leaves the redos | replay, `a_lost_redo_can_be_tried_again`, `a_lost_undo_can_be_tried_again_behind_new_text`, `undos_go_back_and_redos_come_forward` |
| E1 | An undo takes the first step | replay, `a_lost_redo_can_be_tried_again`, `a_lost_undo_can_be_tried_again_behind_new_text`, `undos_go_back_and_redos_come_forward` |
| E1 | A redo takes the first undo of all | replay, `undos_go_back_and_redos_come_forward` |
| E1 | A refused undo can be tried again | replay, `a_lost_undo_can_be_tried_again` |
| E1 | A lost undo is used up | replay, `a_lost_redo_can_be_tried_again`, `a_lost_undo_can_be_tried_again_behind_new_text`, `a_lost_undo_can_be_tried_again` |
| E1 | Undos that leave with the queue are used up | replay, `a_lost_redo_can_be_tried_again`, `a_lost_undo_can_be_tried_again_behind_new_text`, `a_put_back_of_what_is_on_its_way_does_nothing`, and 1 more |
| E1 | Nobody is told about a lost undo | replay, `a_lost_redo_can_be_tried_again`, `a_lost_undo_can_be_tried_again_behind_new_text` |
| E1 | A step of which nothing is left can be undone | replay, `a_batch_that_others_have_done_ends_its_step` |
| E1 | A put-back with nothing to do can be undone | replay |
| E1 | A text behind an undo makes it final | replay, `a_lost_redo_can_be_tried_again`, `a_lost_undo_can_be_tried_again_behind_new_text` |
| E1 | An undo that is done is forgotten | replay, `a_lost_redo_can_be_tried_again`, `a_lost_undo_can_be_tried_again_behind_new_text`, `the_last_undo_or_redo_counts`, and 1 more |
| E1 | A redo that got lost was done | replay, `a_lost_redo_can_be_tried_again` |
| E1 | A redo that got lost was not done | replay, `a_lost_redo_can_be_tried_again` |
| E1 | A lost redo hides the undo behind it | replay |
| E1 | A deletion at another place goes on with the step | `a_deletion_at_another_place_is_another_step` |
| E1 | Giving up after the end changes the screen | `nothing_changes_the_last_screen` |
| E1 | The next call forgets the snapshot | `the_next_call_is_enough` |
| E1 | The next call counts a pause | `the_next_call_is_enough` |
| E1 | The next call forgets the backup | `a_batch_ends_when_nothing_can_be_typed`, `the_next_call_is_enough` |
| E1 | A backup is written though its text is done | `a_quick_answer_needs_no_backup` |
| E1 | A backup stays when its text is done | `a_backup_goes_when_its_text_is_done` |
| E1 | A deletion that others have done stays in the backup | `a_backup_has_only_what_is_left_to_delete` |
| E1 | A host that keeps no backups is asked for one | `a_host_without_backups_is_not_asked_for_any` |
| E1 | An earlier text keeps its number | `an_earlier_text_has_no_number` |
| E1 | A key copies all of the batch | allocations |
| E1 | A selection grows by half a cluster | `a_selection_has_whole_clusters` |
| none | An emptied selection grows to a cluster | algebra |
| none | A caret behind a replaced word jumps before it | algebra |
| none | The second host takes every write | two hosts |
| none | The ledger breaks sibling ties the other way | **not caught, as expected:** the rule holds for any one order. The comparison with the engines finds it. |
| none | A key copies the whole text | allocations |
| none | A word is looked up in the whole text | allocations |
| none | A word window trusts its cut | unit tests |

127 of 128 are caught at `44e22583e`. After `396979784`, the controls for batches ran again, and one more for its change. All of them are caught, so it is 128 of 129.

**Findings without a control:** C1, D1, D4, D6, D7 and D13 are limits, and D7 has a test. C5 is gone, and D11 needed no change. C8, C9, D3 and D12 are rules for the adapter, which is `E5`. Until then the engine checks stand in for C8 and C9. The controls for D8 and D10 and one for C11 change the adapter of the crash test, which is test code. `E5` has to repeat them against the real adapter.

### The review of the code

A cross-model review read `1bb05d683` on 2026-12-25 and named 15 blockers and three smaller findings. It ran nothing. The orchestrator ruled on each. The answer sits on top of `E2`, which was built while the review ran. **Commits:** `7af654730` (B14) and `54f775caa` (the rest); B7 was found again on the way to `E2` and is `d35ab6778`.

| Finding | What it is | Answer |
|---|---|---|
| B1 | One write can bring an edit that was given up to the disk behind a newer one, before either was sent. After a kill only the newer one had the mark. | Fixed: in a backup, an edit that was given up has the mark by itself. The price: it keeps the mark even if the host has refused it. |
| B2 | A draft whose edits cancel out is not kept | Stays, and is [stated](#drafts) |
| B3 | A replacement that comes late lands behind what was typed on it: `lohel` | Fixed, and the reference in `tests/algebra.rs` with it |
| B4 | An earlier text that only deleted was used up without a word | Fixed: `InputError::OnlyDeleted`, and it stays |
| B5 | "One second" is not a bound, since the interval can be set | The text says so now |
| B6 | A batch that was due left before the editor looked at `Closed`, `ReadOnly`, `Paused`, a gap or the user who gives up | Fixed: the word counts first |
| B7 | A deletion that is refused or changes nothing ended the batch, and nobody called again | Fixed before, with `E2` |
| B8 | An undo went out for a step that was not there, and a redo for an undo that was not there | Fixed: they are dropped with a notice (`Reason::NothingLeft` is new) |
| B9 | A redo took the first undone step, not the last undo | Fixed, and the reference in `tests/replay/world.rs` with it |
| B10 | An edit that was given up and is below the undo is taken back too | The hand-built replies exercise both orders. The [socket check](#the-editor-and-the-unix-host) now exercises three orders against the ledger. |
| B11 | A selection that lies behind the text selected the last letter | Fixed |
| B12 | A name that comes back with another letter is not always found | [Stated](#which-character-is-which). A check would be a second pass over every report, and would still not see a name that went with an earlier one. |
| B13 | Near 2^32 scalars an answer can be refused although it fits | [Stated](#drafts) |
| B14 | The costs were wrong | The [table](#cost) is corrected. Edits are joined two neighbours at a time, and the steps that wait are a set. |
| B15 | A backup also has what was deleted | The [bound](#what-a-crash-can-lose) is corrected |
| Smaller | An undo that is refused hurries no backup | The text says so now |
| Smaller | The margin of a word near the longest text overflows | Fixed |
| Smaller | A clock at the end of `u64` gives one time for ever | No change |

**The answer to B3 is wider than the finding.** The finding is about a replacement that has lost all it replaced. The same fault is there for text that replaced nothing itself, when others replaced what was around it. And a rule for replacements alone would tear one marked text apart: with `P` inserted and `d → X` in one edit, and all of `abcde` replaced by `R`, it gives `PRX`. So everything of a marked edit that lies in a stretch that others replaced goes behind it: `RPX`. No text is lost either way.

**Tests:** each fix of a behaviour has one that failed first. Two of the 12 new ones passed at once: the other order of B10, and a word that finds the session over by the clock. Others have more cases. The crate has 148 now. The random sessions changed: a word of the host now also comes at a time when something else is due, and there are 2,400 sessions that are mostly undos and redos. The corrected reference refused the old code. 40,000 longer sessions and 30,000 more of undos ran once with other seeds at `54f775caa`, without a finding.

**A row that was wrong, found on the way:** a pending replacement keeps its place as long as the *first* character that it replaces is left, not any of them ([table](#positions)). The code and its reference agree on this. Only the text was wrong, here and in a comment of `src/rebase.rs`.

**Controls,** against `54f775caa`. "Sessions" are the random ones. The last nine are controls of `E1` whose lines are others now. A tenth, "a redo takes the first undo of all", is the first of B9 here.

| Finding | Change | Caught by |
|---|---|---|
| B1 | A given-up edit has no mark in the file | the sessions, the undo sessions, the command sessions, `a_text_that_was_given_up_keeps_its_mark_behind_a_newer_one` |
| B1 | Every draft has the mark | the sessions, the undo sessions, the command sessions, `a_crash_loses_only_the_last_moment`, and 2 more |
| B1 | The edit in flight has the mark too | the sessions, the undo sessions, the command sessions |
| B1, adapter | A mark in the file does not count | `a_text_that_was_given_up_keeps_its_mark_behind_a_newer_one` |
| B3 | A late text is put behind the rest | algebra, `the_rest_stays_behind_a_replacement_that_came_late`, `the_rest_stays_behind_a_text_that_came_with_a_replacement` |
| B3 | The queue goes behind a replacement as well | algebra, `two_replacements_of_one_word` |
| B4 | A deletion is used up | `an_earlier_deletion_stays_until_it_is_discarded` |
| B4 | A deletion is put in without a word | `an_earlier_deletion_stays_until_it_is_discarded` |
| B6 | What is due counts before the host's word | the sessions, the undo sessions, the command sessions, `a_word_of_the_host_comes_before_what_is_due` |
| B6 | What is due counts before giving up | the sessions, the undo sessions, the command sessions, `a_word_of_the_host_comes_before_what_is_due` |
| B6 | A word to a closed session saves nothing | `a_late_word_finds_the_session_over` |
| B6 | Giving up a closed session saves nothing | `a_late_word_finds_the_session_over` |
| B6 | A key joins a batch that is over | the sessions, the undo sessions, the command sessions, `an_edit_that_was_given_up_is_not_undone_with_its_step`, and 15 more |
| B7 | A deletion of nothing ends the batch | `a_command_with_nothing_to_do_does_nothing`, `a_refused_deletion_leaves_the_batch_open` |
| B8 | A redo outlives its undo | the sessions, the undo sessions, the command sessions, `a_redo_does_not_outlive_its_undo` |
| B8 | Nothing leaves the queue | the sessions, the undo sessions, the command sessions, `a_redo_does_not_outlive_its_undo`, `an_undo_does_not_outlive_its_step` |
| B8 | All undos leave the queue | the sessions, the undo sessions, the command sessions |
| B8 | The user is not told | the sessions, the undo sessions, the command sessions, `a_redo_does_not_outlive_its_undo`, `an_undo_does_not_outlive_its_step` |
| B8 | A refused undo leaves its redo | the sessions, the undo sessions, the command sessions, `a_redo_does_not_outlive_its_undo` |
| B8 | What others have done has another reason | `an_undo_does_not_outlive_its_step` |
| B8 | A lost undo gives its redo another reason | `a_redo_does_not_outlive_its_undo` |
| B9 | A redo takes the first undone step | the undo sessions, `a_redo_takes_back_the_last_undo` |
| B9 | A redo takes the last undone step | the sessions, the undo sessions, the command sessions, `undos_go_back_and_redos_come_forward` |
| B9 | A redo goes over a new text | the sessions, the undo sessions, the command sessions, `a_lost_undo_can_be_tried_again_behind_new_text` |
| B11 | A selection can be behind the text | `a_selection_has_whole_clusters` |
| B14 | An odd edit is lost | the sessions, the undo sessions, the command sessions, `a_crash_loses_only_the_last_moment` |
| Margin | The end is added | `the_margin_ends_where_positions_end` |
| Margin | One too few at the end | `the_margin_ends_where_positions_end` |
| Margin | One too few at the start | `the_margin_ends_where_positions_end` |
| `E1`, again | Others' text goes first in a shared gap | algebra, `a_caret_stays_with_queued_text`, `both_parts_of_a_draft_go_back`, `every_state_meets_every_event`, and 4 more |
| `E1`, again | A queued replacement goes before others' text | algebra, `a_queued_replacement_keeps_its_place`, `a_draft_goes_back_where_it_was` |
| `E1`, again | A backup does not have the mark | the sessions, the undo sessions, the command sessions, `a_mark_survives_a_refusal_and_a_crash`, and 2 more |
| `E1`, again | Undos that leave with the queue are used up | the sessions, the undo sessions, the command sessions, `half_a_step_can_be_undone`, and 3 more |
| `E1`, again | A step of which nothing is left can be undone | the sessions, the undo sessions, the command sessions, `a_batch_that_others_have_done_ends_its_step`, `an_undo_does_not_outlive_its_step` |
| `E1`, again | A put-back with nothing to do can be undone | the sessions, the undo sessions, the command sessions |
| `E1`, again | A lost redo hides the undo behind it | the sessions, the undo sessions, the command sessions, `a_redo_does_not_outlive_its_undo`, `an_undo_does_not_outlive_its_step` |
| `E1`, again | A refused undo can be tried again | the sessions, the undo sessions, the command sessions, `a_lost_undo_can_be_tried_again`, `a_redo_does_not_outlive_its_undo` |
| `E1`, again | Giving up after the end changes the screen | `nothing_changes_the_last_screen` |

All 38 are caught. Two more were tried for B11, which left out one end each. They change nothing: with one end in the text, the other is moved to a cluster's edge and so to the end. Five controls of `E1` that only the random sessions had caught ran again, since the sessions changed: all are caught. The other controls of `E1` did not run again.

**Ran:** the six [acceptance commands](#acceptance-commands) at `54f775caa`, all without findings.

**Not run:** a review of these fixes, the workspace gates, the tests on Linux, and anything against a real host.

### Independent check of the E1 fixes, 2026-12-25

Codex reviewed the repairs through `0288e6fbc`. Four controls failed on that revision and passed with the corrections.

| Control | What it demonstrated |
|---|---|
| `a_skipped_deletion_cannot_hide_the_next_submission_after_a_crash` | With `p` in flight and a deletion and `b` in the file, the answer for `p` includes someone else's deletion. The backup drops the skipped request before `b` can go. Without backups the submission still goes. |
| `cancelled_edits_leave_the_backup_while_an_answer_waits` | On becoming read-only, a queued insertion and its deletion cancel. A paused client with a request still in flight gets a deadline to remove both entries. |
| `retrying_an_undo_does_not_bring_the_backup_forward` | Retrying a refused undo no longer forces a write of unrelated text. |
| `putting_back_a_long_draft_joins_neighbours` | Restoring 1 MiB in 16 and 256 edits allocated 26,016,296 and 403,708,200 bytes. Pairing neighbours and applying the result once brought these totals to 9,660,152 and 16,107,128 on macOS arm64. These are cumulative allocation requests. |

On this editor branch the 152 crate tests and host clippy passed. Both portable targets compiled. The dependency check found only the permitted crates. B10's hand-built replies were later checked through the Unix host. Workspace gates and the integration of E2's fixes are separate.

**Follow-up on `f15950ee8`.** The read-only Qwen4-Max review through Qoder found no blocking issue in the changes. It pointed out that a queue can cancel on the last call, after which there is no timer to clear the file. `closing_clears_cancelled_edits_without_a_timer` failed before the fix. The editor now asks for a final backup if the last one still held text of the view. Explicit close and snapshot timeout both clear the cancelled edits, once. All 153 crate tests and host clippy passed. This review did not exercise a host or a disk.

## Record: `E2`

**Commits:** `7c8623480` (the section above), `d35ab6778` (a fault of `E1`), `c7d309175` (the commands), `cd6a46cc2` (the caret that is set between CR and LF), `e68e77579` and `610fecd22` (two tests that the controls showed to be missing; the second also takes a check out of `apply`), and `e065ec5e4` (two more tests).

**What there is.** `src/lines.rs` finds the lines of a text and the line break to put in, `src/units.rs` says how far a key goes, and `src/editor/commands.rs` has the calls. Each command is one change that goes the way of `E1`. No new dependency. In `E1`'s `src/editor/input.rs` four things changed:

- `write` is visible to the commands.
- There is a kind of input that begins a step and lets the next key go on with it (`How::Begins`).
- `select` puts a caret between a CR and its LF before both.
- `InputError` has two more cases, `Stale` and `Place`, for `apply`.

**A fault of `E1` that was found on the way.** A deletion away from the caret that was refused, or had nothing to delete, still ended the open batch, and nothing told the shell to call. So the batch left later than it should have: with the next call, whenever that came. `a_refused_deletion_leaves_the_batch_open` failed before the repair.

**Tests, all with fixed seeds:** 136 pass, and 28 of them are new.

| Suite | New | Content |
|---|---|---|
| Unit tests | 4 | the line break in all 6,652 cases; the lines that go, for every range in every text up to length 7; every place of every text up to length 6 is in one line; what ends no line |
| `tests/replay/commands.rs` | 23 | Enter for every caret and every selection in every text up to length 5; three properties of movement and deletion on 3,000 random texts each; `apply`; steps; refusals; 3,000 random sessions of up to 70 events, and 400 of 100 events with a count for each of the five commands that write |
| `tests/replay/typing.rs` | 1 | the fault above |

The random sessions of `E1` get the same events as before, so its controls still say what they said.

30,000 more sessions with commands, of up to 140 events and with another seed, ran once at `610fecd22`, without a finding.

**Negative controls,** each a change in a throwaway copy, 2026-12-25, against the crate between `cd6a46cc2` and `e065ec5e4`. The ones that the later commits touch ran again at the end.

| Of | Change | Caught by |
|---|---|---|
| Lines | The start of a line does not know a place inside a CRLF | `a_place_is_in_one_line` |
| Lines | The end of a line does not know a place inside a CRLF | `a_place_is_in_one_line` |
| Lines | NEL and LS end a line | `other_signs_end_no_line`, `a_deletion_stays_in_its_line`, `a_movement_gets_on` |
| Lines | A CR alone ends no line | `enter_makes_one_line_more`, `enter_over_a_letter_between_a_cr_and_an_lf`, `exactly_the_touched_lines_go`, random sessions, and 6 more |
| Line break | The text's own line break does not count | `enter_makes_one_line_more`, `enter_over_a_letter_between_a_cr_and_an_lf`, random sessions, `a_caret_that_is_set_inside_a_line_break_goes_before_it`, and 1 more |
| Line break | The text's own line break is taken without a look at how many lines it makes | `enter_makes_one_line_more`, random sessions, `a_line_break_makes_one_line_more` |
| Line break | LF is tried before CRLF | `enter_makes_one_line_more`, random sessions, `a_line_break_makes_one_line_more` |
| Line break | The caret right behind the new text | `a_line_break_makes_one_line_more` |
| Whole lines | A selection up to the start of a line touches that line | `exactly_the_touched_lines_go`, `lines_are_selected_with_their_breaks` |
| Whole lines | Lines are selected without their last break | `exactly_the_touched_lines_go`, `lines_are_selected_with_their_breaks` |
| Whole lines | A deletion can join two breaks | `exactly_the_touched_lines_go`, random sessions, `a_deleted_line_is_one_step` |
| Whole lines | The break before the last line stays | `exactly_the_touched_lines_go`, random sessions, `a_deleted_line_is_one_step` |
| Whole lines | The function gives the start of what went for the caret | `exactly_the_touched_lines_go` |
| Whole lines | The command puts the caret at the start of what went | `a_deleted_line_is_one_step` |
| Units | A word back is a cluster | `deletions_side_by_side_are_one_step`, `a_word_goes_without_the_line_break` |
| Units | A word that ends inside a cluster ends before it | `a_deletion_stays_in_its_line` |
| Units | A word back can end inside a cluster | `a_movement_gets_on`, `a_target_is_the_edge_of_a_cluster` |
| Units | A word forward can end inside a cluster | `a_movement_gets_on`, `a_target_is_the_edge_of_a_cluster` |
| Units | The end of a line is the end of the text | `a_deletion_stays_in_its_line`, `a_movement_gets_on`, `a_word_goes_without_the_line_break` |
| Units | Deleting back goes over the start of the line | `a_deletion_stays_in_its_line`, `a_word_goes_without_the_line_break` |
| Units | Deleting forward goes over the end of the line | `a_deletion_stays_in_its_line`, `a_word_goes_without_the_line_break` |
| Units | At the edge of a line nothing is deleted | random sessions, `a_deletion_stays_in_its_line`, `a_word_goes_without_the_line_break` |
| Movement | A cluster back out of a selection starts at its head | `a_movement_gets_on`, `a_selection_is_left_at_its_edge_and_deleted_whole` |
| Movement | Every unit goes to the edge of a selection | `a_movement_gets_on`, `a_selection_is_left_at_its_edge_and_deleted_whole` |
| Movement | Extending moves the anchor | `a_document_that_cannot_be_written_can_be_read`, `a_movement_gets_on` |
| Movement | Selecting all leaves the last cluster out | `lines_are_selected_with_their_breaks` |
| Deletion | Of a selection only the first cluster is deleted | `a_selection_is_left_at_its_edge_and_deleted_whole` |
| Enter | Enter goes on with the step | `a_line_is_a_step` |
| Enter | Enter is a step alone | `a_line_is_a_step` |
| Enter | The caret before the break | `enter_makes_one_line_more`, `enter_over_a_letter_between_a_cr_and_an_lf`, `a_caret_that_is_set_inside_a_line_break_goes_before_it`, `a_line_is_a_step` |
| Paste | A paste goes on with the step | `a_paste_keeps_its_bytes_and_is_a_step` |
| Paste | A paste makes line breaks equal | random sessions, `a_paste_keeps_its_bytes_and_is_a_step` |
| Deletion | A refused deletion ends the batch | `a_refused_deletion_leaves_the_batch_open` |
| Deletion | A deletion at another place goes on with the step | `a_deletion_at_another_place_is_another_step` |
| `apply` | An older version is taken | `a_command_that_does_not_fit_changes_nothing` |
| `apply` | Bytes are taken for scalars | `the_caret_goes_where_the_command_says`, random sessions, `a_command_that_does_not_fit_changes_nothing`, `a_task_is_ticked` |
| `apply` | A range that ends before it starts | `a_command_that_does_not_fit_changes_nothing` |
| `apply` | The caret is not carried | `the_caret_goes_where_the_command_says` |
| `apply` | The caret stays before what comes in | `the_caret_goes_where_the_command_says`, `an_item_is_continued_and_left` |
| `apply` | The caret goes to the start of the selection | `the_caret_goes_where_the_command_says` |
| `apply` | Nothing to do ends the batch | `a_command_that_does_not_fit_changes_nothing`, `a_command_with_nothing_to_do_does_nothing` |
| Selection | A caret that is set between CR and LF goes behind both | `a_caret_that_is_set_inside_a_line_break_goes_before_it` |
| Selection | Every caret inside a cluster goes before it | `a_deletion_stays_in_its_line`, `a_selection_has_whole_clusters` |

All 43 are caught. Four were not at first. For three of them there was no test: where a place inside a CRLF belongs (two), and the caret after a deleted line. The fourth took away a check in `apply` whether the host can write. `write` makes it anyway, only later, so the check is gone.

The 19 controls of `E1` that change `src/editor/input.rs` ran again at `610fecd22`, since `E2` changed that file: all are caught. A twentieth, a deletion at another place, no longer fits the code and is in the table in its new form.

**Ran:** the six [acceptance commands](#acceptance-commands), all without findings.

**Not run:** a cross-model review of this code, the other 109 controls of `E1` on this version, the workspace gates (the orchestrator's) with their Linux clippy, the tests on Linux, wasm or iOS (the last two were only checked by the compiler), and anything against a real host or a real renderer.

### The editor and the Unix host

On 2026-12-25 the E1 fixes at `f15950ee8` were exercised with P6 at `fa7983ca9`. The host's existing [IPC suite](../../apps/deve/tests/ipc_flows/editor.rs) links `deve-editor` only as a dev-dependency. This lets it run the editor and the real host without adding an engine dependency to the editor. The product host carries no editor code or new allocation. The fixture uses a store in its own directory, the Unix socket, real commands and receipts, and a second connection for `view.get`. Every displayed snapshot gets its names and heads from this read. The four E1 cases issue single-op requests.

- **B10.** Start with `ab`. Under a one-byte limit, typing `cd` makes two edits of one intent. The user gives up on the second. If the editor sees `d` before asking for undo, the read after undo is `ab`. Otherwise it is `abd`, both when the second edit has committed already and when it commits after undo. All three redos restore `abcd`. Undo follows its base (S2 §2.4).
- **Restoring the suffix.** The host accepts `hel` after the user gives it up. Putting back the other part `lo` yields `hello`. The first part keeps its mark. After stopping the host and reopening the same store, the text, runs, authors and heads all agree.
- **Retry.** Withhold an undo answer. A resend over a fresh connection returns the same Undo ID. Redo targets that ID and restores the same character runs, including a scalar outside the BMP.
- **A write can outlive its client.** Another connection deletes the `a` while `p` is in flight. The editor removes its own redundant deletion from the backup before submitting `b`. Hold the engine on the submitting connection and queue the real command on it. Disconnect. A recovery connection gets `unknown` before the engine takes the command. The next status is committed, and the read is `pb` with the receipt's ID on the last run. The test controls dispatch order through two hooks without sleeping for an assumed duration.
- **One E3/R7 command over IPC.** Another author supplies two formulas including a non-BMP scalar. Convert all four delimiters while the first body has a backward selection. A second connection inserts a prefix before the host receives the edit. The editor sends one intent of four replacements. The original fixture failed here because it assumed one op per receipt and this one has eight. The test now derives the four insert names from the entire small receipt using S2 §2.2 (last splice first, delete then insert). An independent read checks each name in document order. The selection follows the original body, one undo restores both formulas with the prefix intact, and redo plus a host restart preserve the runs, authors and heads. This case joins `ipc_edit_round_trip`. Enabling the existing editor layout feature for the test compiles the renderer and its font dependencies for host tests. Under the workspace's Cargo resolver 3, `cargo tree --locked -p deve -e normal,build` has no editor, renderer or cosmic-text. Including `dev` in the same query finds all three.
- **An empty command and time.** Reapplying an already satisfied checkbox plan before a pending batch is due sends nothing. At a later time the editor sends the same request as a tick without changing the text, selection or version. This is an internal editor timer check, independent of the IPC row.

**Controls.** An undo always based on the first batch left `abd` when the test expected `ab`. Restoring the suffix at zero gave `lohel`. Giving the retry a new edit number left the view behind the report. Omitting the backup barrier exposed a submission without a preceding backup. Each change failed the corresponding test. Restoring the sources gave all ten `ipc_flows` tests on macOS arm64 and a clean targeted clippy. The disconnect case passed 50 additional runs in fresh test processes. The four cases are bound under `ipc_edit_round_trip` and `ipc_resend`.

**Formula and timer controls (2026-12-25).** With the receipt names in build order instead of document order the editor stayed at revision 1 when the two sides should have reached 2. Targeting an unrelated intent returned `EmptyUndo`. Holding the second empty plan just before the deadline left the request list empty when a tick submitted the batch. All three controls failed their intended tests. Restoring the exact sources, the 11 IPC flow tests, 182 editor tests, package formatting and targeted clippy on both macOS and the Linux target passed. The formula case uses a prefix committed before the command reaches the host. It checks selection positions on that update, and text and identity on reopening. It makes no claim about persisting the selection.

At `39e691bb9`, `check --no-reuse --row ipc_edit_round_trip` passed on
macOS and Linux arm64. On each OS a separate read of the matrix, the four
bindings, their pass record and its JUnit report found the same four
successful test names in `deve::ipc_flows`, including the formula round
trip. The row has no command artifacts. The first Linux copy of the
evidence tried to collect such a directory too. Collecting only what
the row binds succeeded.

**A task check across host loss (2026-12-26).**
`editor::a_lost_task_check_recovers_once_on_the_renamed_document`
takes the checkbox plan from a real frame. The editor replaces the
space in `- [ ] 竹🌱`. Another connection removes that same space
and forwards a prefix signed by a second author's device. The
prefix contains a non-BMP scalar. Kill the host
before commit or after publication, in both cases before any reply
byte. The paused editor still shows the check, with one pending
scalar and the original confirmed text.

After restart, rename the document and create a different one with
the old name. Read the first document before recovery. For the
pre-commit stop, the original request is unknown and gets sent again.
For the later stop, status alone returns the receipt. Check both
included ops (including the overlapping Delete), the original text
runs and the new character's identity at the installed frontier.
Check the scalar caret, empty queue and a second, inert check at the
new byte offset. Reopen again and query the original request ID and
digest. Require the same receipt, exactly one two-op edit, the same
document and text runs, and an empty namesake.

The receipt must report the dirty gap at 3 followed by the broken
run at 3..4. At the screen boundary the only change is the prefix.
After the final reopen, undo the other connection's erase. The
check remains. Undo the check next. The original space returns as
part of the original eight-scalar run, with the prefix intact
and still attributed to the second author.

On macOS the two stops and all twelve parent tests in `ipc_flows`
passed. The ignored test starts the host for this case in its own
process. The fixture keeps the original call alive in memory and
supplies the snapshot and answer together. The check uses the host
key. Recovery with a different creating key has its own tests in
[`ipc_rebind`](../../apps/deve/tests/ipc_rebind.rs).

**Controls on macOS.** The first test missed a misnamed character
at both stops. Giving the editor the Delete's ID instead of the
Insert's kept the displayed text but replaced `x` with `x`. Checking
the reported splices caught it. After adding the second author,
each of six changes failed at both stops. They disabled merge,
misnamed the new character, followed the old filename, changed the
request ID, undid the check first or attributed the prefix to the
host's author. The original test passed before and after.

Qwen4-Max via Qoder, with xhigh requested, reviewed the fixture and
then the change to two authors. Neither review found a blocker. The
final test also checks the host key and default author in each new
hello. It does not enumerate all grants.

This fixture checks the editor's requests and their order. It does not write an E5 backup file, exercise a production adapter, kill the client OS process, or check Phase 3 publication. Those checks stay with their owning items.

### First code review of `E2`

Codex reviewed Claude's `0288e6fbc` on 2026-12-25. The review was read-only. Codex then reproduced the findings in tests before changing the code. The old implementation served as the negative control.

| Case | Before | Check after repair |
|---|---|---|
| `a`, 65 underscores, ` b`, forward from 65 | Reached 68 and would delete `_ b` | `a_word_can_have_its_only_letter_at_either_end` reaches 66 and deletes just `_`. It checks both directions and selection too. |
| A long run before a letter or an apostrophe | Back from 3 reached 0 instead of 2. In `a` with 256 accents followed by `'b`, the apostrophe stood alone. | `word_motion_and_segments_see_past_long_runs` compares both directions and the segment with the whole string. The fixed window and its margin test are gone. |
| A raw position inside `a\r\nb` | `reach` forward by word from 2 returned 1 | `a_deletion_reaches_from_the_caret_the_editor_would_set` gets 3 and checks every unit in both directions. |
| Delete the only dot on a line beside two million dots | The search copied the other line. | `erasing_a_word_reads_only_its_line` bounds allocations on both sides. `word_motion_between_spaces_does_not_copy_the_line` preserves the short read on a long ASCII line. |
| Refuse 32 insertions borrowing one 8 KiB string, or refuse a paste | `apply` allocated 1,078,560 bytes before `TooLarge`. Paste copied all 8 KiB. | `a_refused_command_does_not_copy_its_replacements` and `a_refused_paste_does_not_copy_the_clipboard` each require less than one copy. |
| Enter near `u32::MAX` | The caret addition panicked with overflow checks on. | `enter_near_the_last_position_does_not_overflow` checks the last position and `TooLong` for LF, CRLF and CR joining LF. It tests the arithmetic without a 4 GiB document. |
| Random command counts | `extend` had no counter. | `the_commands_are_not_empty` now checks all nine E2 commands, undo and two host-event cases. The four selection counts were 2,546 for `go`, 2,485 for `extend`, 960 for `select_lines` and 314 for `select_all`. |

**Local checks.** `cargo test --locked -p deve-editor` passed 158 tests. The package's formatting check and host Clippy with all targets and warnings denied passed. No dependency or public signature changed.

### The integrated editor

Qwen4-Max through Qoder, requested at xhigh, independently read the repairs on `f15950ee8`, `9086edcda` and `6fc4034b7`. The first review led to the closing test above. No blocker remained in these deltas. These were static reviews. The Unicode differential also compares every scalar position in 200 fixed-seed strings of arbitrary scalars mixed with marks, punctuation, Han characters and line breaks. The reference segments the whole string. It derives the caret, line limits and adjacent break separately and checks movement, selection segments and deletion reach in both directions. The largest position is covered by arithmetic tests. The old mutation suites have not all been repeated. The socket checks above cover a subset of E5. The integrated editor passed 164 crate tests, host clippy, Wasm and iOS compilation and the dependency check. Renderer integration and workspace gates are separate steps.

## Record: the reviews of 2026-12-25

**The first review** read `0a74fabc6` and found 14 blockers. Its answer, with a table and controls, is in this file at `0bc201781`. The second review calls ten of the fourteen closed. It calls B6 and B7 open, and B8 and B9 closed by a false sentence. These four are part of the table below.

**The second review** read `0bc201781` and found 12 blockers. Each was looked at before it was answered: 2 to 6 and 10 to 12 by a test that failed on that version, 8 and 9 by a run of the real engine, 1 by a test that shows the case, and 7 by the signed text. None was refuted. For 1 and 9 there is a limit that no code can remove, and it is stated.

| Finding | What was wrong | What became of it |
|---|---|---|
| 1 | A host that renames a character loses a queued deletion in silence, and 16 bytes of an `OpId` prove no identity | **Limit stated:** duty 5 in both directions, and why it cannot be checked. Names have the whole 32 bytes. `another_name_is_another_character`, `a_renamed_letter_is_another_letter` |
| 2 | A second copy of a name that was kept was not seen, and a deletion hit it | Every name that goes and comes is compared, also in the first snapshot. `a_name_is_there_once`, `names_that_contradict_are_refused`. **Limit stated:** a second copy of a name in a part of the text that the report does not touch is found only by the next snapshot (["Which character is which"](#which-character-is-which)). |
| 3 | An answer that named only a part of its text lost a deletion | An answer names everything or is refused. `every_character_has_a_name`, `a_deletion_follows_the_users_own_letter` |
| 4 | The guess at unnamed text changed what typing deletes | There is no guess any more. `typing_replaces_what_was_selected` |
| 5 | `Waiting` could show an edit twice | `Waiting` is gone. What must come with it is under ["Device-signed mode is open"](#device-signed-mode-is-open). |
| 6 | A snapshot that never comes stopped the session for ever, and a change of a wrong length made the model panic | A time for the snapshot, and an end (["A gap"](#a-gap)). What does not fit is a gap or an end, never a panic. `a_snapshot_has_its_time`, `a_held_report_can_be_wrong`. A last look found two more values of the host that made the model panic, a caret's place behind the text and a clock that goes back: `a_place_outside_the_text_does_not_fit`, `a_clock_that_goes_back_ends_nothing` |
| 7 | An edit ended for a missing clock, and its text went again under a new number, against S2 §1.7 | Two ends, two owners. `Then::Wait` and the unsent state are gone. `a_pause_makes_no_new_edit`, `a_refused_edit_goes_again_as_a_new_one`, and the adapter's table |
| 8 | One op of a duplicate edit was taken for all | The adapter asks for all ops (["Deve's adapter"](#deves-adapter)). The engine shows the case. |
| 9 | "The same op is built again" is false after a restore | **Limit stated:** exactly once within the history that the ledger still has. The engine shows both sides. |
| 10 | A draft was carried over the raw snapshot and lost what it deletes | Drafts are carried over what really changed. `a_snapshot_leaves_a_draft_its_place`, and the random sessions check every draft's deletion after every event |
| 11 | A draft that was put back and committed was offered again after a crash. The bound left out the disk. | A backup says which edit has a text, and is on the disk before the edit leaves. The bound has the writes in it. `a_crash_loses_only_the_last_moment` |
| 12 | A snapshot looked for its place in the names from the start for each run | One reader that never goes back. `a_report_reads_each_chunk_a_few_times`. Before, 8 times as many runs took 69 times as long. The same fault was in the names' own update. |
| Controls | Two tests checked less than they said | `names_that_contradict_are_refused` compares with an oracle in both directions. The crash test restarts from a disk. |
| Claim 2 | It left out the start and the end of the text | Two characters that are always there |

**What was removed instead of repaired.** Names that may be missing, with the guess, the "unsure" stretches and the weaker half of Claims 3 and 4. `Waiting`. `Then::Wait` with the unsent state and the retry. The life table has 57 cells instead of 95.

**The engine check, run once** (2026-12-25, `main` at `9cb72b8e1`, six tests in a copy of `deve-core`): the cases in the table under ["Deve's adapter"](#deves-adapter), an edit whose long text was cut into several inserts, and a resend after a restore.

**The third review** read `467a12580` and found 13 blockers and three lesser findings. There is no fourth. Each finding was looked at before it was answered: B1, B2, B5, B6 and B9 by seven tests that failed on that version, B10 by a run of the real host, B7 by a test of the case, and the rest by reading. All of them hold but B11, where the text was right and D126 was too short; the owner's record is corrected.

| Finding | What was wrong | What became of it |
|---|---|---|
| B1 | A name that is there already misleads the editor when the first character has gone and comes back | **Limit stated:** a host that breaks duty 5. `a_letter_under_a_name_that_is_there_misleads` |
| B2 | Each pause gave the snapshot its full time again, so a gap could last for ever | The time runs on over all pauses and resets. `a_snapshot_has_its_time`, `a_snapshot_has_its_time_without_access_too` |
| B3 | A request that is not valid ended the edit with `Unknown`, against D126 (10) | No exception: `Paused` until the user gives it up. The promise to resend is qualified. |
| B4 | After a restore, a refusal can call a text absent that is there | **Limit stated** under "Exactly once" |
| B5 | A draft was made flat, on the host's text, and lost what it deletes in the edit it was typed on: `catu`, not `cut` | A draft is the chain itself (["Drafts"](#drafts)). `a_draft_waits_for_the_edit_it_was_typed_on`, `a_draft_joins_the_edit_it_was_typed_on`, `both_parts_of_a_draft_go_back`. The random sessions check that a draft finds what it deletes. **Limit stated:** `nobody_says_whose_text_came_late` |
| B6 | A caret in a text that was reported without its answer jumps when the user gives the edit up | **Limit stated** at Claim 4. `a_caret_in_a_text_that_was_given_up_goes_before_it` |
| B7 | An undo of a step missed an edit that was given up and committed after all | **Limit stated** under ["Undo and redo"](#undo-and-redo). `an_edit_that_was_given_up_is_not_undone_with_its_step` |
| B8 | A host could let a backup wait behind a slow submission | Duty 6 says what waits for what, and that only the newest backup is written |
| B9 | A text without an answer lost its mark when it was put back and refused | The mark sticks. `a_text_that_may_be_there_keeps_its_mark`, `a_mark_survives_a_refusal_and_a_crash` |
| B10 | After a crash nobody could tell which text of a long queue had been sent | The status of every entry is asked for, in order. Undos and redos that were not sent are lost, and this is said. |
| B11 | The age of a batch behind an edit in flight | The text here was right. D126 (4) is corrected. `E1` added that a queued edit before the batch counts like one in flight. |
| B12 | A commit that names an edit's op was taken for the edit's own | It is evidence of inclusion only. The names of the text do not rest on it. |
| B13 | In device-signed mode the first-report duty contradicts duty 4 | Said under ["Device-signed mode is open"](#device-signed-mode-is-open) |
| F1 | A plain host that decides badly moves a selection | Said under ["Which character is which"](#which-character-is-which) |
| F2 | The table had no conditions and no row for the backup | Four more rows and the conditions |
| F3 | Two windows on one backup, the base of a composition, and matches that break | One backup for one window; the text a composition may need; what is not `#[non_exhaustive]` stays so on purpose |
| To be verified | The logs of the engine runs were not there | They are kept outside the repository, with the rerun below |

**The engine checks again** (2026-12-25, `main` at `b8da0602c`): the same six tests with the same results. **And one of the host for B10:** a client sends an edit and is gone while the edit waits in the engine's queue behind another write. A new client asks for its status three times and hears `unknown`, then a receipt, then a receipt. Under another digest it hears `RequestConflict`.

**Negative controls.** Each round had its own, against the model session of that time. For this one 82 of 83 were caught, and one test was too weak for its control (a clock that goes back) and is stricter now. They were made again for the crate: the table is under [`E1`](#record-e1).
