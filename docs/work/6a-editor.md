# Phase 6a: `deve-editor`, the model of editing one document

- **Status:** `E0` is built ([record](#record-e0)). Two cross-model reviews of the interface found 14 and 12 blockers, and this version answers both ([record](#record-the-reviews-of-2026-12-25)). The host interface below is a public contract (ADR 0026), so it goes to the owner. The owner also decides whether there is a third review. Nothing is built on it before that.
- **Phase:** 6a ([roadmap](../roadmap.md)). The sibling item for layout and rendering is `6a-render.md`.
- **Base:** `main` at `4341751f6`.

## Goal

`crates/deve-editor` holds everything about editing one open document that does not depend on a platform, a layout or a store: the text on screen, the caret and selection, the commands, and the text that is not in the document yet. A host drives it with events and carries out its requests. Deve's own clients are one such host. An outside application may be another (ADR 0026).

## Scope and parts

| Part | Content | Waits for |
|---|---|---|
| `E0` | Text and positions, grapheme and word movement, the algebra of changes, the names of characters and the step after a host's report, and a model of the replay test with two in-memory hosts. No public host interface. | — |
| `E1` | The host interface of this document: session states, batches, drafts, backups, access, undo and redo | the owner's signature |
| `E2` | Selection and source commands: insert, delete, move, line commands, the Enter rules, syntax commands as target-state intents (ADR 0022 §6) | `E1` |
| `E3` | Everything that needs a layout: visual lines, hit testing, reveal, pointer selection | `6a-render.md`, "Interface" |
| `E4` | Composition | the probes on real devices (D68, D112) |
| `E5` | Deve's adapter over `deve-protocol` for host-signed mode, outside this crate, and its tests against the real host | `E1`, and a place for it (["What others must decide"](#what-others-must-decide)) |

**Not here:** layout, drawing and hit testing (`deve-render`), windows and input method bridges (6b, 7, 8), Markdown parsing, the outbox and signing (ADR 0024) with the adapter for device-signed mode and what the interface still needs for it ([open](#device-signed-mode-is-open)), several carets, an author gutter, and any network, file, thread, clock or random source.

## Boundaries

- It depends on no other Deve crate. It needs no type of `deve-model`: a host that is not Deve should not have to know an `OpId`. Later it may depend on `deve-render`, never the reverse.
- It never depends on `deve-core`, `deve-ledger`, `deve-protocol`, `deve-crdt` or `redb`.
- It builds for `wasm32-unknown-unknown` and `aarch64-apple-ios`.
- Events in, requests out. The caller passes the time in. The same events at the same times give the same requests, so a session can be replayed.

### Dependencies

| Crate | Why | Memory |
|---|---|---|
| `ropey` 1.6.1, already in the workspace | Text with O(log n) edits, indexed by Unicode scalar, the ledger's frozen unit (F1). `clone` is O(1) and shares nodes, which the step after an answer relies on. | The text once, plus the tree's overhead. A clone adds only the nodes that differ. |
| `unicode-segmentation` 1, new | Grapheme and word boundaries (UAX #29) on the chunks of a rope, without joining them. Written by hand it would be the same tables. It has no dependencies of its own. | Static tables in the binary, no heap |
| `thiserror` 2, already in the workspace | Library errors | — |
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
- **Confirmed text `S`:** the host's text at the revision `r` that the editor last took in.
- **In flight `P`:** the one edit that was submitted and has not ended.
- **Queue `Q`:** edits made on screen and not submitted yet. The last one may still be open, that is, growing.
- **View:** what is on screen, always `S∘P∘Q`: `S` with `P` applied, then `Q`.
- **Held changes `H`:** what the host reported after `r` and the view does not show yet.
- **Draft:** text that left the view, kept for the user.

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

The names below are the contract. The exact Rust shapes may change in `E1`'s review as long as the meaning stays.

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
    /// backup, and is on the disk before a later request goes out.
    Backup(Vec<Kept>),
}

pub struct Kept {
    /// The edit that the text is or was submitted with, or will be. If that is
    /// in the document, the text is. None for text that no edit has.
    pub edit: Option<EditId>,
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
- **At the start** the host gives a snapshot, the access, the `Kept` that an earlier session left, whether it keeps backups, how long it may take for a snapshot, and two limits: the most bytes one edit may insert, and the most bytes that may be pending. At the second one the editor takes no more input and says so. It never drops text.
- **Time** is a number of milliseconds that never goes back, passed with every call. If it does go back, the editor keeps the last one. The editor says when it next needs to be called, or never. It has no clock.
- **Adding to it later.** A new `HostEvent`, or a new start value with a default, breaks no host, because hosts only make events. The states that a shell reads are `#[non_exhaustive]`. `Request` is not, on purpose: a host that does not know a request must find that out from the compiler.

**What a host must do:**

1. **Order.** `Changed` events are consecutive: each `from` is the previous `to`. They need not wait for an answer.
2. **An end for every edit, and no silence.** An edit ends once: with an answer, with `Refused`, with `Unknown`, or with `Closed`. Within a time that the host sets it ends, or the host says `Paused` and goes on trying. After `Resync` a snapshot comes within the time given at the start.
3. **One identity.** One `EditId` is one request for ever. The editor sends `Submit` for an `EditId` once. Only the host resends, and it resends the same bytes. It keeps them until the request is settled, whatever has become of the edit in the editor.
4. **Whole answers.** The text after an answering event includes the edit completely, and may include more: other people's changes in the same commit, or later ones, which may already have deleted part of the edit's text. The answer names all the text that the edit inserted, also what was deleted since. If the edit changed nothing, or its change has been reported before, `to` can be `from`, with no changes.
5. **Honest names,** in both directions: one name is one character, with one letter, at one place in the order of the text, and one character has one name. For ever, so also after a deletion, an undo, a restart and a restore, and in every snapshot, change and answer alike.
6. **Safe keeping, if it keeps backups.** A host may say at the start that it does not. Then the editor sends no `Backup`, and this duty falls away. Otherwise it carries out requests in order, and a `Submit` leaves only when every `Backup` before it is on the disk. Of several backups that wait, it needs to write only the last, at the place of the first. If it cannot write, it says `Paused`. After a crash it gives back every `Kept` of the last backup except those whose edit it knows to be in the document. It takes the number away where it knows that the edit is not there and never will be. Its file holds exactly what it gives back before the new session begins.

### Which character is which

Three cases need to know whether two characters are the same one: the user's own text in an answer, a character that was deleted and restored while the change was held, and a snapshot. **They are one case here.** The editor keeps the names of `S` beside its text. A step first takes the user's edit back and then applies the host's report. What goes and comes under the same name has stayed. A snapshot is the report "everything goes, everything comes".

So letters are never compared to find out which character is which. Two equal letters of two writers are never confused, and the editor never guesses.

**Every character has a name, always.** This is an assumption about the host (duty 5), and the editor cannot check it in full. Suppose a host gives a character another name. That says "it went, and an equal one came", which is also what happens when someone deletes a letter and types it again. The two cases give the same events, so nothing can tell them apart. A deletion of the old character that waits in the queue then has nothing left to do. A test holds this limit (`a_renamed_letter_is_another_letter`).

**What can be found is found,** in every report and before anything is taken in:

- a name that goes twice or comes twice, also in the first snapshot;
- a name that comes at another place in the order than it went, or with another letter;
- a character without a name, and an answer that names more or less than the edit inserted;
- a length that does not match, and a run of names past the last number.

One thing is found late. If a report brings a name that is already in a part of the text that it does not touch, the next snapshot finds it. It misleads nothing before that, because names are compared only within one report.

**What this costs a host with a plain text** (ADR 0026). It has an adapter that gives the names:

- **A number for each write,** as the run. The offset counts the characters that the write inserted. If the number can come again, for example when an older file is restored, the run also holds a random number drawn at each start. There is room for both.
- **The names beside its text,** only if it may have to send a second snapshot. The crate's `Confirmed` keeps both and takes the change sets that the host reports anyway.
- **A decision when another program changes the file.** The host sees two texts and must say what stayed, for example what is equal at both ends, or the result of a better comparison. An editor without names would have to make the same guess, and knows less.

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

An edit is **done** when an answer includes it, or when others have already done all of it, so that nothing of it is left to submit. Then it is dropped without a request.

**Every state against every event.** The document is `ab`. The user typed `hel`, whose edit has the number 1, and then `lo`. The host speaks of the edit 1. The cell gives the new state and the view, then the draft, then what the editor asks for. `{hel?}` is text that may be in the document, `{lo}` is text that is not. The dash means that nothing changes. A test holds this table cell by cell.

| Event | Idle | Queued | In flight |
|---|---|---|---|
| others change the text | Idle `Xab` | Queued `Xabhello` | — |
| a change with the edit | Idle `abhel` | Queued `abhellohel` | Queued `abhello` |
| the edit, and nothing is left of it | — | — | Queued `ablo` |
| a snapshot without it | Idle `Xab` | Queued `Xabhello` | — |
| a snapshot with it | Idle `Xabhel` | Queued `Xabhellohel` | Queued `Xabhello` |
| refused, again | — | — | Queued `abhello` +Backup |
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
| the user gives up | — | Idle `ab` {hello} +Backup | Idle `ab` {hel?} {lo} +Abandon +Backup |

- **An event about an edit that is not in flight** changes nothing but the text. So a late answer after `Unknown` is anyone's change, and a second end is no end.
- **Typing goes on in every state** except under `ReadOnly` and after `Closed`. Under `Paused` the shell takes no input either (ADR 0024). The editor's queue would allow it.

### Two ends, two owners

**An edit ends in the editor. Its request is settled by the host.** Mostly that is one event. But the editor can stop waiting when nobody knows the outcome: after `Unknown`, after `Closed`, and when the user gives up. Then the text leaves the view as a draft that says "may be in the document", and nothing else happens. The host keeps the request's bytes, resends them, and settles it under its own rules, as if the edit were still on screen.

**The editor never gives an old text a new number by itself.** It does so only after `Refused` with `Again`, by which the host says that the old request is settled and did nothing. When a user puts back a text that may be in the document, that is a new action of theirs, after a warning.

**While the host cannot get a request done, the edit stays in flight.** Take a clock that is not available for an hour. The host says `Paused` with the code, keeps the bytes and tries again. The text stays on screen, marked with the code. The document is read-only, and others' changes are held. If the user does not want to wait, they give the edit up: it becomes a draft, and the held changes show. This is what ADR 0024 asks for unsent text: it stays on screen, with retry, copy and abandon.

### A gap

It begins when a `Changed` does not start at the editor's head, or does not fit in its length, its names or the place it gives the caret. The editor sends `Resync` once, naming the edit in flight, forgets what it held, ignores every `Changed` until the snapshot, and submits nothing. What was held can also turn out not to fit when it is about to show. That is a gap too.

- **The snapshot says everything again,** also an answer that was in an ignored event: with an `answer`, the edit is in that text. Without one it is not, and its end is still to come. `Refused` and `Unknown` count as always. A snapshot can also come unasked, after a reset or a reconnect, with the same meaning.
- **A gap ends.** If no snapshot comes within the time that the host gave, the session is over as after `Closed`: everything pending is in drafts, and the last screen can still be read. Time under `Paused` does not count, and the full time begins again after it.
- **A snapshot that does not fit ends the session** in the same way. The host's word contradicts itself, and asking again would not help. The user can open the document again.

### Drafts

**A draft has two parts,** because two different things are true of them:

| How it came | Perhaps in the document | Not in the document |
|---|---|---|
| `Refused` with `Draft` | — | the edit and the queue behind it, as one text |
| `Unknown`, `Closed`, a gap that ends without a snapshot that fits, or the user gives up an edit that the host has | the edit | the queue |
| `ReadOnly`, or the user gives up an edit that the host does not have | — | the queue |

- **Each part is put back, copied or discarded on its own.** Putting back is a new step with a new `EditId`. Before the first part is put back, the user is told that the text may already be there. The second part needs no such warning, so the end of a sentence is not lost or doubled with its beginning.
- **A draft never disappears by itself.** If the edit turns up in the document after all, the user sees both and decides.
- **The place** is carried over later changes, as the best the editor knows. It is carried over what really changed, not over the raw report: a snapshot that brings the same characters again leaves a draft where it is. Where the draft's own first part comes in late, the second goes behind it. The words stay as the user typed them.
- **When an edit leaves the view, everything queued behind it leaves too.** It was typed on top of it. If `hel` were refused and `lo` kept, the text would say `lo`.
- **An undo has nothing on screen,** so nothing depends on it. An undo that is refused or unknown is gone alone, with a notice, and the queue stays. Undos queued behind an edit that becomes a draft are dropped, with a notice.
- **What an earlier session left** has words and no place. The user copies it, or types it in at the caret. With an `EditId` it may be in the document, without one it is not.

**`Then::Again` is for hosts that accept an edit only against their latest text.** Such a host can starve a slow client, as CodeMirror's documentation warns. Nothing is lost meanwhile, since the text stays in the view. Deve's host merges instead (["Deve's adapter"](#deves-adapter)).

**Too large.** The editor refuses a paste over the limit before it shows, and nothing changes. It does not split it: that would be several commits, and half a paste after a refusal.

## The rule for concurrent changes

**The rule.**

1. At most one edit is with the host.
2. Changes that arrive while it is in flight are composed into `H` and **not shown**.
3. When it ends, everything known is applied at once. If an answer includes it, the text becomes the host's text `T`. If not, the text becomes `S∘H`.
4. The queue is carried over that step, and the next edit is submitted against the new revision.
5. Where the queue and a foreign insertion meet in the same gap, **the queue's text goes first**. A replacement keeps the place of what it replaces, on both sides: what others inserted directly before a word that the queue replaces stays before it, as in the ledger ([S2](2-s2.md) §2.2: `bc → Z` in `LXbcYR` gives `LXZYR`). Text the queue deletes stays deleted, except for what others inserted inside it, which survives.
6. With nothing in flight, a change is shown when it arrives, by the same steps 4 and 5.

**Three cases of rule 5 that are easy to get wrong:**

- **Both replace the same word.** The queue has `a → Q`, and the host reports `a → R`. Nothing is left that `Q` could replace, so `Q` has lost its place and is a plain insertion. It goes first: `QR`. Both texts are there, as in the ledger.
- **Splices that touch are one replacement.** `a → x` and `b → y` on `ab` are `ab → xy`: one splice, deleted as a whole and inserted as a whole. What someone else puts between `a` and `b` meanwhile is before or behind `xy`, never between. So the contract has `pos + len < next pos`.
- **A deletion that is already done is done.** If a character that the queue deletes is gone at a revision that the editor takes in, the deletion has nothing left to do. If someone restores the character later, it is on screen again. If it was gone only within one held stretch, it never went, and the queue still deletes it.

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

**Claim 2 (names are enough).** Under duty 5, the step that the editor computes keeps exactly the characters that are visible before and after. *Proof.* Add to every text a first and a last character that are always there. The editor writes the way from the view to `T` as "take `P` back, then `H`". This keeps some characters, among them the two that were added. Between two neighbouring kept ones it deletes some and inserts some. Let `c` be visible before and after and not kept. Before, it is between two neighbouring kept characters `k < c < k'`. By Claim 1 it is between the same two after. So it is deleted and inserted in the same stretch. In each stretch, the characters that are on both sides are in the same order on both sides, so one pass finds them all by their names. Conversely, what it keeps has one name on both sides, so it is one character. ∎

**Claim 3 (the queue).** After the step the queue deletes exactly the characters it deleted before, as far as they are still there, and its insertions are between the same surviving neighbours. *Proof.* By Claim 2 the step deletes a character of the view only if it is gone. Carrying the queue over the step drops the deletion of a character that the step deletes, and no other, and moves an insertion past no character that the step keeps. ∎ The queue is then submitted against the new revision with the positions shown, and Claim 1 applies to it in turn.

**Claim 4 (the caret).** Let the caret split the view into the characters `L` before it and `R` after it. After a step, every surviving character of `L` is before the caret and every surviving character of `R` after it, **except** in two cases: the caret moves forward to the end of a grapheme cluster ("Positions"), and it goes to the restored or removed text after the user's own undo or redo ("Undo and redo"). *Proof.* The step keeps the order of the survivors, and the position map below puts the caret between the last survivor of `L` and the first survivor of `R`. ∎ "The caret does not jump" means this claim with its two exceptions.

**What is not covered:** a host without (A2), in which a character can move and keep its name. A command that moves a paragraph must delete it and insert it with new names. Otherwise the report does not fit. The editor asks for a snapshot, and if that does not fit either, the session ends.

### How the step is computed

The way "take `P` back, then `H`" is one list over the view: keep, delete, insert. The names that go are sorted, and the new pieces are looked up in them. The cost is that of the report, plus a few looks at each chunk of names. For a snapshot the report is the whole text.

These are not contradictions, and tests hold them: a commit that wakes foreign ops, later commits included in the answer, own text partly deleted, and text restored by an undo.

### Positions

A gap is the place between two kept characters. In a step, a gap can lose a deleted run `[a, b)` and receive inserted text. A position `p` with `a ≤ p ≤ b` goes to one of the two sides of the inserted text:

| Position | Side |
|---|---|
| The caret (an empty selection), and a pending plain insertion | before it; but after it when `a < b` and `p = b`, so a caret behind a replaced word stays behind the new word |
| A pending replacement, as long as something of what it replaces is left | where that is, so behind text inserted before it (rule 5) |
| The start of a selection | after it |
| The end of a selection | before it |

**Text that someone inserts at the edge of a selection stays outside it, and typing over the selection does not delete it, unless it joins a grapheme cluster that is selected.** An accent that someone puts on the last selected letter is selected with that letter, and typing deletes both: half a cluster cannot be selected, shown or typed over. If the start then lies behind the end, the selection collapses to the caret's place.

**Grapheme boundaries.** Positions are scalars, so a foreign change can leave a position inside a cluster: the caret is behind `e`, and someone inserts a combining accent there. After every step a caret inside a cluster moves **forward** to its end, so that it stays behind what the user typed. A selection's start moves back and its end forward. Local commands move and delete by clusters and never create such a position.

### Liveness

While an edit is in flight, other people's changes wait. So the time must be bounded, and one end is not enough: a host can be unable to give one. The table lists what can delay an answer from Deve's host and what ends the wait.

| Delay | What ends it |
|---|---|
| The network or the host is silent | The adapter has a deadline for every call and for opening a stream. After it, the adapter drops the connection and says `Paused`. After reconnecting it sends the same bytes again. |
| The host answers with an error and records nothing: no clock, no key, no session ([S2](2-s2.md) §1.5, rows 2, 3a, 5, 8a). A request that is not valid is a defect and ends at once (["Deve's adapter"](#deves-adapter)). | `Paused` with the code. The adapter sends the same bytes again: when the user says so, after a reconnect, and by itself with growing pauses. If this never succeeds, the user gives the edit up. |
| The event with the answer is lost in a gap | `Resync` names the edit, and the snapshot answers for it. |
| The snapshot does not come: the stream is reset again and again, for example with `SnapshotTooLarge` | The time for a snapshot. Then the session ends, with drafts. |
| The answer changes nothing, so no commit comes | The adapter answers at the editor's own revision ("Finding its own commit"). |

Under `Paused` the held changes stay held, and the document is read-only, with a banner. `H` is one composed change set, and its size is that of the text it inserts.

On a slow link, other people's changes show once per round trip while the user types without pause.

## Batches

**One request per batch, not per key.** A batch is one adjacent insertion, or one adjacent deletion, or the splices of one command. An insertion and a deletion are never joined, so that the history keeps every character that was typed (D2). The open batch closes:

- when the next edit does not continue it, or is of the other kind;
- when the caret moves, on any command, on undo and redo, and when the window loses the focus;
- after a pause of 500 ms;
- when it would pass the host's limit;
- when it is one second old and nothing is in flight. While something is in flight it can only wait, so it keeps growing.

**One step per action.** A new step begins for each of these reasons except age and size. So a sentence typed without a pause is one step and may be several edits.

The two numbers are a proposal. 500 ms is CodeMirror's default for the same decision ([`newGroupDelay`](https://github.com/codemirror/commands/blob/main/src/history.ts)). They are configuration, not part of the contract.

### What a crash can lose

**Without backups there is no bound.** One edit leaves per round trip. If an answer takes `t` seconds and the user closes a batch every `c < t` seconds, then after `τ` seconds about `τ/c − τ/t` edits are only in memory. With a second per answer and nine short edits a second, that is 80 edits after ten seconds, and it grows as long as the user types. If no answer comes at all, it is everything since the last submission.

**With backups the bound is one second and two local writes,** however slow the answers are: the write that may be under way, and the next one. What was typed longer ago than that is in the document or in the backup. There are two conditions. The editor must be called when it asked to be, and the disk must take the write. If a write fails, the host says `Paused`, and the user cannot type into the void.

**A backup is every text that is not known to be in the document, as a whole:** the edit in flight, the queue and the drafts, each with the number of its edit if it has one, and what an earlier session left. It is as large as that text, and the pending limit bounds it. The editor sends it

- one second after the content first differed from the last backup. If it is the same again by then, there is nothing to send, so an edit that is typed and answered within a second is never written;
- at once when a draft is made, put back or discarded, and when an edit is refused.

**Why nothing comes back twice.** The number says whose a text is. If the edit is in the document, so is its text, and the host leaves the entry out. A draft that is put back changes from "no edit" to the new edit's number, and that backup is on the disk before the edit leaves (duty 6). So at no moment does the disk offer as "not in the document" a text that is on its way there. New edits get numbers above all that the host gave back.

**What the user sees after a crash.** The text comes back as drafts without a place. An entry with a number that the host does not find in the document is marked "may be in the document". How often that happens depends on what the adapter writes (["Deve's adapter"](#deves-adapter), "After a crash", and owner question 5).

A backup may be a second old. So a draft can contain a deletion that others have done since. Nothing is lost by it.

A host that keeps no backups says so at the start. Everything else in this interface stays the same, and there is no bound.

## Undo and redo

They are ledger operations (D30): an undo is an op by its author, and takes back one intent of that author, wherever others have edited since. So the editor does not compute the result.

- **Undo** closes the open batch and queues `Undo(step)` behind it. Everything typed is submitted first, so the undo's base contains every edit of its step that was accepted.
- **Nothing changes on screen until the answer.** The answer is an ordinary change set. If the user typed on meanwhile, that text is carried over it.
- **The editor keeps two lists,** of steps to undo and of undos to redo. A new edit clears the second. After a redo, its step can be undone again. An answer that changed nothing is accepted: the entry is used up, and the shell may say so.
- **A step stays in the list as long as something of it is in the document, or may be.** A step can be half accepted: its first batch is in, the second was refused. Undo then takes back the first. A step leaves the list when all of it became a draft that is not in the document, when nothing of it was left to submit, or when its undo was refused.
- **After its own undo or redo, the caret goes to the end of the last change,** which the answer gives as `place`, unless the user has typed, selected or undone something since. Without a `place` it stays.
- **The lists begin empty** when a document is opened. Undoing older work belongs to the history view, which can name intents.

## Everything that can go wrong

| Event | What the editor does | What the user sees |
|---|---|---|
| **A gap:** `from` is not the head, a length does not match, a position or the caret's place is out of range, names contradict each other | `Resync`, and waits for the snapshot. Typing goes on into the queue. | Nothing, or a short delay for others' changes |
| **A snapshot after a gap, a reset or a reconnect** | A report like any other, held like one while an edit is in flight. It keeps every character that stays. | Others' changes at once |
| **No snapshot in time, or one that does not fit** | The session ends: everything pending becomes a draft. | The last screen, the draft, the reason, and a way to open the document again |
| **The connection is lost, or the host cannot write now:** `Paused` | The open batch closes. What is pending stays in the view, marked. Nothing is submitted. | Read-only, with the text in place (ADR 0024) |
| **It comes back:** `ReadWrite` | The host settles the edit in flight first, by a resend. Then the queue goes on. | The mark disappears |
| **Permission revoked, document in the trash, an old version:** `ReadOnly` | The queue becomes a draft. An edit in flight waits for its own end. If that is a refusal of any kind, it becomes a draft too. | Read-only, with the draft |
| **The document is gone or the host stopped for good:** `Closed` | Everything pending becomes a draft. The last screen stays readable. No more requests, except the backup of that draft. | The text, the draft, the reason |
| **An answer for an edit that is not in flight** | Takes the text as anyone's change | Nothing |
| **The app is killed** | — | At the next start, all but the last moment as drafts, if the host writes backups |

Nothing that a host sends makes the editor panic. Whether to ask before closing a window with pending text or a draft is the shell's business (ADR 0024). The editor says whether there is any.

## Cost

With `n` the length of the document, `k` the pieces of a change set, `q` the pieces pending, and `m` the runs of names:

| Event | Work | Allocations |
|---|---|---|
| A key | O(log n) in the rope | the nodes on one path, and now and then the batch's text growing |
| A submission | O(q) | the splices and their text |
| A change set | O((k + q) log(k + q)) for the algebra, O((k + q) log n) in the rope, and a few looks at each chunk of names | proportional to `k + q`, and two new lists of chunks, 24 bytes for each chunk |
| A snapshot | O(n + m log m), once | the text and its names |
| A backup | O(pending text), at most once a second and once for each draft or refusal | the same |
| A frame | nothing: the renderer reads the chunks it shows from the view | — |

No call takes or returns the whole text except a snapshot. Tests count allocations at two document sizes, and the looks at chunks of names for a snapshot and for a change set with many pieces. No time is measured before acceptance (D68).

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
| `Submit` with `Redo` | `redo.ops` with the `OpId`s from the receipt of that undo |
| `StepId` | One random `IntentId` per step and session, drawn by the adapter |
| `EditId` | One `RequestId`, drawn by the adapter when it first hears of the edit, in a `Backup` or a `Submit` |
| `Backup` | No protocol. A file in the client's private storage, replaced as a whole (owner question 5). |

**What an answer of the host means for the edit.** The adapter keeps the request's bytes until S2 calls the request settled ([S2](2-s2.md) §1.7, rules 2 and 3), and tells the editor:

| Answer | To the editor | The request |
|---|---|---|
| A receipt with `committed` | the answer, as soon as the edit's text is there (next paragraph) | settled |
| A receipt with `rejected` | first the rejected record on the disk, then `Refused` with `Draft` | settled. The record is S2's duty, with or without backups. |
| `RequestConflict`, `DigestMismatch`, or the request is not valid (`InvalidParams`, `SplicesOutOfOrder`, `RequestTooLarge`) | `Unknown`. The user sees it as a defect. | open, and not sent again, since the same bytes would fail again (rule 5). For a conflict the user can discard it, with a rejected record (S2 §1.8, D51). |
| The host signs with another key now | `Unknown`, unless `request.status` under the old key gives a receipt | given up, as `request abandon` does it: D51 if the old key is gone, D116 (8) if the host does not know the request |
| Any other error: `ClockUnavailable`, `SignRefused`, `DeviceKeyUnavailable`, `CommandNeedsHostSession`, `AuthorNotBound`, a transfer in parts that broke off | `Paused` with the code. The edit stays in flight. | open. The same bytes go again. |
| No answer, or a lost connection | `Paused` | open. After reconnecting, `request.status`, and on `unknown` the same bytes. |
| The host is gone for good, or the stream ends with an error that a new one repeats | `Closed` | open |

The user can give up at any time (`Abandon`). For the adapter that changes nothing: it goes on with the request.

**What stays open for ever.** `request abandon` gives up a request whose key is gone (D51), and since D116 (8) also one that the host does not know and that was made under another key than the host's now. (The text is S2 §1.8 at `9b103d637` on `claude/p7-part5`, not in `main` yet.) If the key is the same, `unknown` stays `NotAbandonable`, because a resend settles once. In two cases it does not:

1. **The host's key has lost the author.** An edit is sent, the connection is lost before the host has it, and then the key's only grant is revoked. The host derives a session's author from the key's grants when the session opens (S2 §1.2). So every later session has no author, and each resend gets `AuthorNotBound`, without a record (row 5). The same happens when the key gets a grant for another author, beside the old one or in its place; then the device may go on working for that author. A resend succeeds only if the owner's grants give the key this one author again. (`only_grant_revoked`, `second_grant_names_another_author` and `author_replaced` in `deve-core` show the refusals. That `abandon` keeps such an entry was read in the code and not run.)
2. **The request is not valid** (rows 1 and 3). That is a defect of the client.

**The editor needs nothing for them.** The text is a draft as soon as the user gives the edit up, or at once in case 2. With (b) of question 5 the bytes are gone when the client closes. Only a journal keeps them, as the CLI's does today. So the gap is S2's (["What others must decide"](#what-others-must-decide)).

**Finding its own commit.** A write's answer and the pushes of its commit come "in no fixed order", and before the receipt the client cannot tell its own commit from another. The adapter need not hold anything back: it passes every commit on, and the editor holds it. After a receipt with `committed`:

1. **No ops** (`op_count` is 0): the request had nothing to do, and no commit will come. The answer goes out at the editor's head, with no changes.
2. **Otherwise it reads all pages of the receipt's ops.** Page 0 has at most 1,024 (`request.detail` has the rest).
3. **All of them are `new`:** they are in one commit. A commit that inserts text of one of them, or has one of them as a head, is that commit. If no commit shows one, that proves nothing (the parked child below), and `view.inclusion` decides.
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

**Names of the edit's text.** The host builds the splices last to first, for each the deletion and then the insertion, and the receipt lists the ops in that order. If the count of ops is the count of deletions and insertions in the request, each insertion is one op, and its length is that of the splice's text. If there are more, a long text was cut into chunks ([S2](2-s2.md) §2.2, D50), and **the receipt does not say where.** The adapter then takes the lengths from the `insert` changes of its own commit. The engine check has a commit with six ops whose lengths add up. If they do not add up, because the commit also deletes some of the text, or if the text came as a snapshot, `history.list` at that version gives each op's text. An answer never goes out without its names. If the connection fails before they are known, the adapter says `Paused` and asks again. If the host refuses the question for good, the edit ends with `Unknown`.

**After a reset.** The adapter settles the edit in flight by a resend, opens a new stream, and asks `view.inclusion` for the receipt's ops at the snapshot's version. All `included`: the snapshot has an answer. Otherwise it has none, and the commits follow in the stream. If the stream is reset again before a snapshot is complete, it tries again until the time for a snapshot is over.

**Exactly once has a limit: the history that the ledger still has.** The host's record of a request makes a resend harmless. If the ledger is restored to a point before the request, the record is gone, and the resend is carried out on the text as it is now. Then it can build other ops than the first time. The engine shows it: `ab → xb` is lost to a restore, then someone inserts `Y` before the `a`, and the resend gives `Yxb` with other `OpId`s. If a third device still has the first ops and delivers them, the text is `xYxb`. The CLI's journal has the same limit (D101), and this document adds no mechanism against it. Nothing is lost, and the user sees both.

**After a crash** (question 5). Two ways to keep backups, with one interface:

- **(a) A journal and the backup file.** The adapter writes each request to private storage before it sends it, as the CLI does ([S2](2-s2.md) §1.8). It removes the entry when the request is settled and the backup no longer names its edit. At the next start it settles what it finds by a resend, before it opens the document. So a committed edit is in the text, a refused one is a draft, and a draft says "may be" only if the host cannot settle its edit.
- **(b) The backup file alone.** Beside each `Kept` with a number stands the `RequestId`, and the digest once the request was sent. If the editor asks for no new backup within a second of the sending, the adapter writes the file again for the digest. At the next start `request.status` finds the committed and the rejected ones. The others come back marked "may be in the document": an edit whose digest had not reached the disk, about the last second, or one that the host does not know. Their requests are not sent again, since their bytes are gone.

Without backups neither is written. A request that reached the host is still done, but one that did not is lost with the queue.

**`merge: true`.** With `merge: false` the host refuses an edit when someone else changed the text beside it ([S2](2-s2.md) §2.2), so two people typing at the end of one paragraph would keep refusing each other. That rule protects against a stale command from a tool, which cannot see what it overwrites. A person sees the merged text one round trip later. S2 allows `merge` "for a person, on `doc.edit` only", and D3 says that the sync layer merges and review handles conflicts. The receipt lists the overlaps (D50). The adapter leaves them to the review surface and does not pass them to the editor. If the owner decides against it, the adapter answers `RunBroken` and `GapBroken` with `Then::Again`, and the interface stays as it is.

**Missing in the protocol:** nothing that stops the adapter in this mode. Two gaps are worth a word when the protocol is next opened:

- No push tells a client that its grant was revoked. It learns it from the refusal of the next edit, whose text becomes a draft. `identity.grants` answers only when asked.
- A document that goes to the trash shows only on the `tree` scope. A client that watches one document must subscribe to the tree as well.

### Device-signed mode is open

In ADR 0024's remote mode the device builds and signs the ops itself and sends them with `entry.submit`. **This document does not specify that adapter, and nothing in it rests on that mode.** The item that writes the adapter has to settle:

1. **An edit that waits for days.** A signed entry can be `waiting` for a missing dependency ([S2](2-s2.md) §1.5, row 9). Holding others' changes for that long is not possible, so the interface needs one more event, `Waiting { edit, code }`, and one more state, in which the edit stays on screen and others' changes show. The event was in the first two versions of this document and is left out, because host-signed mode never needs it. It can be added without breaking a host: old hosts do not send it, and the states are `#[non_exhaustive]`. It must come with one more duty: the first report that has anything of the edit carries its answer. Without that the text is on screen twice for a while. The second review found that.
2. **How the device builds the ops.** (A3) needs the exact `parents` of the document's DAG at the base, for example `{e1, tX}` and not `{e1}` (S2 §2.1). The wire's `Version` gives the heads of the version. It is not checked here that a client can get the others.
3. **The overlay.** ADR 0024 shows the outbox's ops per op, by inclusion and by visibility on the viewed branch. Here one edit is in flight, and an earlier process's outbox would have to end before the document opens, or be shown another way.
4. **Revocation.** Entries are then delivered in a delivery-only call that reads nothing. The answer may come without any text to put it in.
5. **Several edits in a row.** The device knows its `OpId`s, so it could build on its own unanswered edit. The rule here does not.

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
- the one commit that ADR 0024 lets an open composition make after the connection is lost;
- whether a composition closes the open batch when it starts, or joins it when it commits.

## What the editor needs from `deve-render`

For `6a-render.md`, "Interface". Until that is accepted, nothing is built on it.

1. **Input.** It reads the view through an O(1) clone of the rope, or by chunks, and gets for each step the version before, the version after, and the changed ranges. No whole text per frame.
2. **Positions** as UTF-8 byte offsets of one version, with an affinity. The editor converts from scalars in O(log n). The renderer never returns an offset inside a cluster of what is displayed.
3. **Vertical movement:** the next and previous visual line for a position and a wanted x, and the caret's own x to begin with, in a measure that scrolling and zoom do not change. The editor keeps the wanted x between keys.
4. **Visual line** start and end for a position, and left and right in mixed-direction text, or a clear statement that movement is logical at first.
5. **Position at a point,** also outside the text and between lines, and whether the point is on something that is not source text: a formula, a checkbox, an image.
6. **Caret rectangle** for a position and affinity, also when it is not visible, for scrolling and for the input method's window.
7. **Hidden source.** Whether a position is next to a rendered element whose source is hidden, and that element's range, so that Backspace on a formula first shows its source (D66).
8. **Stability while dragging.** Active ranges follow the selection. If revealing source moves the layout under the pointer, the same point gives another position. Who freezes the layout until the button is released must be settled there.
9. **Questions about an old version** are refused as such, not converted silently.

**Checked against the interface** in `6a-render.md` at `64fbc6d2f`, which the owner has not signed yet: all nine are met. What follows for `E3`:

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
- **The rule:** a session against a small definitional FugueMax written in the test from [1a-semantics](1a-semantics.md), with several writers, undo and redo, commits that wake others, answers that include later commits, lost answers, gaps, reports that do not fit, slow answers, refusals, loss of access, and edits the user gives up. The world keeps the identity of every character and hands the session only what a host would. Checked after every event: the view is `S∘P∘Q`; Claims 1, 3 and 4, also for characters that were hidden for a while; every typed character is in the document, on screen, or in a draft, and in the right part of it. It ends in four ways: everything arrives, `Closed`, a snapshot that does not fit, or none in time.
- **A crash:** in the same sessions, after every event, the document and the last backup together have every typed character once, except those of the last second. A second test has a disk that takes time for each write and carries requests out in order. The client is killed at every moment, and so is the session that starts from its disk. Answers come fast, late or never, edits are refused, drafts are put back, and an edit can still arrive after the kill.
- **The life of an edit:** the table, cell by cell, and a named case for the findings of both reviews.
- **Two in-memory hosts replay one input stream,** and one of them refuses a write (ADR 0026, proof 1). A third case has a host with a plain text and another program that writes it.
- **Allocations** by count, at two document sizes, the memory of the names, and the looks at chunks of names.

The author of the editor writes the reference too, so both can share one misreading. The test ledger was compared with the real engines once ([record](#record-e0)). `E5`'s test against the real host closes the gap for good.

## Acceptance commands

```bash
cargo fmt --all --check
cargo clippy --locked -p deve-editor --all-targets -- -D warnings
cargo test --locked -p deve-editor
cargo check --locked -p deve-editor --target wasm32-unknown-unknown
cargo check --locked -p deve-editor --target aarch64-apple-ios
cargo tree --locked -p deve-editor -e normal --target all --prefix none
```

The last one lists no crate whose name begins with `deve-` other than `deve-editor` (and later `deve-render`), and no `redb`.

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
| `editor_adapter_killed_client` | `ipc`, `pr` | A client is killed while its host answers slowly and the user types on and puts a draft back. After the next start, everything typed more than one second and two local writes before the kill is in the document or in a draft. No draft that is offered as not in the document is there. |

The last row is due only if the owner chooses backups in question 5.

## Docs this item updates

| Document | When | Change |
|---|---|---|
| This file | every part | the part's record: commits, tests, negative controls |
| `docs/acceptance/flows.toml` | with `6a.md` | the rows above |
| `docs/architecture.md` §5 | `E1`, by the orchestrator | the crate `deve-editor` and its interface. §5 allows a dependency on `deve-model`; this item does not use it. |

## What others must decide

Outside this item's files:

1. **`docs/work/6a.md`,** the phase plan that the acceptance lint needs, and the `due` entry.
2. **Where Deve's adapter lives.** It needs `deve-editor` and `deve-protocol`, and the desktop, Android and iOS clients share it (ADR 0024, decision 2). Neither crate may depend on the other, so it is either a new small crate or a module of the first shared client crate. A new crate needs a reason in a work item. `E5` can start in the tests of whichever is chosen.
3. **The outside host fixture** of ADR 0026's gate links the renderer too, so it belongs to 6a as a whole.
4. **The device-signed adapter** (["Device-signed mode is open"](#device-signed-mode-is-open)) needs an item of its own in Phase 5 or 6, and with it `Waiting`.
5. **Signed texts that questions 5 and 8 touch:** ADR 0024 decision 6 and S2 §1.7. Nothing here changes them.
6. **S2 §1.8, `request abandon`:** the two requests that stay open for ever under an unchanged key (["Deve's adapter"](#deves-adapter)). It concerns the CLI's journal, and the editor only with (a) of question 5. *Proposed:* `abandon` also takes an `unknown` command whose author is not the author of a session under the host's key now, which `hello` says.

## Questions for the owner

Each has a recommendation. The interface is the same whichever way 1, 4, 5, 7 and 8 are decided. Questions 5 and 8 touch signed text. Question 9 is answered and keeps its number. Questions 10 to 12 are the three simplifications of this version. The text above is written as if the answer to them were yes.

1. **May the editor send `merge: true` with every edit a person types?** *Recommended: yes.* S2 allows it for a person on `doc.edit`, but the CLI guards it with a typed confirmation, so using it for every keystroke is a new use. The reasons are under ["Deve's adapter"](#deves-adapter). Otherwise the adapter answers an overlap with "rebase and send again".
2. **Other people's changes wait while an edit of yours is in flight.** *Recommended: yes.* It costs one round trip of delay while typing, and in return no visible text ever changes its order. If the host cannot write for an hour, they wait for an hour, unless you give the edit up.
3. **When an edit is refused, everything typed after it leaves the text with it, as a draft.** *Recommended: yes.* The other way leaves fragments of sentences. When nobody can say whether the edit is in the document, the draft has two parts, so that putting the rest back does not double the beginning.
4. **The typing batch:** closed by a pause of 500 ms, a caret move, a change between inserting and deleting, any command, or an age of one second. An undo step ends at all of these except the age. *Recommended as a start*, to be revised once it can be tried.
5. **What may be lost when the app is killed while the host answers slowly?** Edits go one at a time, so without more, everything typed since the last submission is lost, and that has no limit: on a slow link it can be a paragraph.
   - **(a) A journal and a backup file.** The loss is about one second. After a kill everything is settled by sending it again, so no draft says "may be in the document". The cost: each edit is written to the device's disk before it is sent, also on a local host, and the writes of (b) come on top. A request that stays open for ever would be sent again at every start, until S2 lets the user give it up.
   - **(b) The backup file alone.** *Recommended.* The loss is the same. The cost: about one write a second at most while you type, and none for a short edit that the host answers within the second. After a kill, text of about the last second can come back marked "may be in the document", and you decide. **It does not meet S2 §1.7 rule 2 as that is written:** a client keeps a request's bytes until a terminal receipt, and here it keeps them only while it runs. So S2 needs a sentence for an editor's requests. (a) can come later, without a change to the interface.
   - **(c) Accept the loss.** ADR 0024 would then have to say so, and S2 needs the same sentence as for (b).
   - In (a) and (b), text that is not signed yet lies on the device's disk, under the outbox's limits.
6. **Undo shows nothing until the ledger answers.** *Recommended: yes.* On a local host the answer takes one commit. A guess could be wrong whenever others edited the same place.
7. **May the tests of `deve-editor` depend on `deve-crdt`?** *Recommended: no, leave it to `E5`.* The brief allows `deve-model` at most. The comparison with the real engines ran once ([record](#record-e0)), and `E5` tests the editor against the whole host, which covers more.
8. **ADR 0024 decision 6 says that a crash loses "only that window's last edit".** With one edit in flight and several short edits a second, the last second can be several edits. *Recommended: change it to "at most about the last second of typing"*, for (a) and (b) alike.
9. *Dropped:* whether the user may discard a request that can never be settled. D51 and D116 (8) answer it for a key that is lost or replaced. What is left concerns the CLI's journal (["What others must decide"](#what-others-must-decide), 6).
10. **Must every host give every character a name, always?** *Recommended: yes.* The editor then never guesses which character is which, and two blockers of the second review are gone with the guess. The cost falls on a host with a plain text. It needs an adapter that numbers its writes, and it can no longer say "I do not know". When another program changes its file, the adapter must decide what stayed, and if it decides badly, what the user typed last stays on screen beside text it does not belong to. The other way: names may be missing, and then the editor takes the unsent text out as a draft (["Which character is which"](#which-character-is-which)).
11. **Is this interface for host-signed mode only, for now?** *Recommended: yes.* That mode never has an edit that waits for days, so `Waiting` is left out. The cost: the item for device-signed mode must add one event, one state and one duty, that the first report with anything of the edit carries its answer. Hosts written before that go on working. The other way: `Waiting` is signed now, before any host can try it (["Device-signed mode is open"](#device-signed-mode-is-open)).
12. **Does an edit stay in flight when the host refuses it without a record,** for example because its clock is not available? *Recommended: yes.* The request is still open then, and S2 §1.7 does not let the same text go again under a new number. The cost: the document takes no input and others' changes wait, until the host succeeds or the user gives the edit up. `CommandNeedsHostSession` goes away only with another session, and `AuthorNotBound` only when the owner changes the device's grants. Until then only giving up helps. The other way: the text leaves at once as a draft marked "may be in the document", also when the clock is back a second later.

## Open, not blocking

- **Words in Han text.** UAX #29 without a dictionary makes every Han character its own word. The systems' own editors segment with a dictionary. A shell could hand its segmentation in later. `E0` follows UAX #29.
- **Showing a remote change early.** One that is not in a gap next to the edit in flight could be shown at once without a guess. It is left out until the delay is found to matter. It would also help in a long `Paused`.

## Record: `E0`

**Commits:** `5234e6e85`, `f66404498`, `438ad0bd0` (first version), `bd3e0eaa7` and `0f2e2ccba` (after the first review), `1a4801c92` and `072dbf693` (after the second).

**What there is.** `Text`, `Pos` and `Byte`, `Selection`, movement by clusters and words, the names of characters (`Name`, `NameRun`, `Names`), `Changes` with its `Builder`, and two operations on them: `Confirmed::take` (the step to whatever the host reports) and `rebase` (carry the queue over a step). The crate offers no session and no host interface. The session of the replay is test code (`tests/replay/session.rs`), so that `E1` starts from the signed text and not from this model.

**What the model leaves to `E1`:** batches (it joins the edits of a step more freely than ["Batches"](#batches) allows), the two limits, codes, and the lists of undos and redos.

**Tests, all with fixed seeds:** 64 pass.

| Suite | Tests | Content |
|---|---|---|
| Unit tests | 7 | conversion of positions; clusters and words against the same rules on one string; the looks at chunks of names |
| `tests/algebra.rs` | 27 | 11 properties, 16 examples |
| `tests/replay` | 26 | 3,000 random sessions of up to 70 events; 1,200 more of 100 events, with a count that each case of the rule occurs at least 20 times; the life table and 18 named cases; two hosts, four tests; the client killed at every moment |
| `tests/allocations.rs` | 4 | a key, an answer and the movements, in documents of 2,000 and 2,000,000 scalars; the memory of the names |

60,000 more random sessions with another seed ran once, without a finding.

**The test ledger against the real engines, run once, not a standing test** (2026-12-24, seeds `0x6ae0050000` and up, with `deve-crdt` as in `4341751f6`): 4,000 random histories with 43,036 ops (30,458 inserts, 8,171 deletes, 2,918 undos, 1,489 redos). The texts of all 47,036 versions are equal to those of `ReferenceText` and of `EgWalkerText`, and 29,751 of them have hidden characters. Four wrong ledgers were each found: ties the other way, no right origins, an undo that hits what it had not seen, a redo that does nothing. The ledger's rules have not changed since. It is not a standing test because the crate may not depend on `deve-crdt`, not even for tests, without a decision (owner question 7).

**Ran:** the six [acceptance commands](#acceptance-commands), all without findings. The dependency tree names no other Deve crate and no `redb`.

**Not run:** the workspace gates (the orchestrator's) with their Linux clippy, the tests on Linux, wasm or iOS (the last two were only checked by the compiler), and anything against a real host except the engine checks below.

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

**Negative controls,** each a change in a throwaway copy, 2026-12-25. B is the first review, S a lesser finding of it, C the second review.

| Finding | Change | Caught by |
|---|---|---|
| B2 | Names are not looked at | algebra, unit tests, replay, the life table, and 7 more |
| B2 | The names do not follow the text | algebra, replay, `a_crash_loses_only_the_last_moment`, two hosts |
| B5 | The rest is lost with the edit | replay, the life table, `a_crash_loses_only_the_last_moment`, `a_late_edit_is_there_once_with_its_rest`, and 1 more |
| B5 | Both parts change places | replay, the life table, `a_crash_loses_only_the_last_moment`, `a_held_report_can_be_wrong`, and 5 more |
| B5 | The rest goes before its own late text | `a_late_edit_is_there_once_with_its_rest` |
| B6 | A call for a snapshot does not name the edit | replay, the life table, `a_gap_can_swallow_the_answer` |
| B6 | A change counts inside a gap | replay |
| B6 | Edits go out inside a gap | `nothing_goes_out_inside_a_gap` |
| B7 | A refused edit goes again under its old number | replay, `a_refused_edit_goes_again_as_a_new_one` |
| B7 | A refused edit leaves no draft | replay, the life table, `a_crash_loses_only_the_last_moment`, `a_held_report_can_be_wrong`, and 5 more |
| B8 | No backup after a time | replay, `a_crash_loses_only_the_last_moment` |
| B8 | A new draft waits for its backup | the life table |
| B9 | An answer without a change does not count | replay, the life table |
| B12 | An undo places the caret after later input | replay, `only_an_undo_moves_the_caret_to_its_text` |
| B12 | An undo does not place the caret | replay, `only_an_undo_moves_the_caret_to_its_text` |
| B13 | A run of names can pass the last number | algebra |
| B14 | The caret is not moved out of a cluster | algebra, replay |
| B14 | Text inserted at an edge gets selected | algebra, `typing_replaces_what_was_selected` |
| S1 | Others' text goes first in a shared gap | algebra, the life table, two hosts |
| S1 | A queued replacement goes before others' text | algebra |
| S2 | Half a step cannot be undone | replay |
| S2 | A refused undo takes the queue along | replay, `a_refused_undo_takes_nothing_along` |
| C2 | A name can come twice in one report | algebra, replay |
| C2 | A name can go twice in one report | algebra |
| C2 | A whole text can have a name twice | algebra |
| C2 | What moved counts as new | algebra, replay, `a_held_report_can_be_wrong` |
| C2 | One name can have two letters | algebra, the life table |
| C3, C4 | An answer can name too much | algebra, replay |
| C3, C4 | A character without a name is taken in | algebra |
| C6 | A snapshot that does not fit is dropped | replay, the life table |
| C6 | A snapshot is not looked at while an edit is in flight | replay, the life table |
| C6 | A change that does not fit is dropped | replay, the life table, `a_gap_can_swallow_the_answer`, `a_snapshot_has_its_time`, and 1 more |
| C6 | What was held is dropped if it does not fit | replay, `a_held_report_can_be_wrong` |
| C6 | A snapshot has no time limit | replay, the life table, `a_snapshot_has_its_time` |
| C6 | A pause counts as time for the snapshot | replay, `a_snapshot_has_its_time` |
| C6 | The time goes on after a pause | replay, `a_snapshot_has_its_time` |
| C6 | A caret's place outside the text is taken in | replay, `a_place_outside_the_text_does_not_fit` |
| C6 | A clock can go back | `a_clock_that_goes_back_ends_nothing` |
| C7 | A pause makes a new edit of an old one | replay, the life table, `a_pause_makes_no_new_edit` |
| C7 | An edit without an answer goes again by itself | replay, the life table, `a_late_edit_is_there_once_with_its_rest` |
| C10 | Drafts are carried over the raw report | replay, `a_snapshot_leaves_a_draft_its_place` |
| C11 | A used draft waits for its backup | replay, `a_crash_loses_only_the_last_moment` |
| C11 | A refused edit waits for its backup | replay, the life table |
| C11 | An edit does not wait for the backup before it | `a_crash_loses_only_the_last_moment` |
| C11 | A backup leaves out the edit in flight | replay, `a_crash_loses_only_the_last_moment` |
| C11 | A backup does not say which edit has a text | replay, `a_crash_loses_only_the_last_moment` |
| C11 | Text that may be in the document loses its number | replay, `a_crash_loses_only_the_last_moment` |
| C11 | The first backup after a crash forgets what came back | `a_crash_loses_only_the_last_moment` |
| C11 | The numbers begin again after a crash | `a_crash_loses_only_the_last_moment` |
| C11 | Text from an earlier session waits for its backup | `a_crash_loses_only_the_last_moment` |
| C12 | Names are read from the start for each change | unit tests |
| C12 | A step copies all names | allocations |
| C12 | Small chunks stay small | algebra, replay, the life table, `a_crash_loses_only_the_last_moment`, and 8 more |
| none | An emptied selection grows to a cluster | algebra |
| none | A caret behind a replaced word jumps before it | algebra |
| none | The second host takes every write | two hosts |
| none | The ledger breaks sibling ties the other way | **not caught, as expected:** the rule holds for any one order. The comparison with the engines finds it. |
| none | A key copies the whole text | allocations |
| none | A word is looked up in the whole text | allocations |
| none | A word window trusts its cut | unit tests |

59 of 60 are caught. C1, C5, C8 and C9 have no control: the first is a limit, the second is gone, and the other two concern the adapter, where the engine checks stand in. The changes for B5 to B9, B12, S2, C6, C7, C10 and C11 break the model session, which is test code. `E1` has to repeat them against the real one.
