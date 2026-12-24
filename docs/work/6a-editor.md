# Phase 6a: `deve-editor`, the model of editing one document

- **Status:** `E0` is built ([record](#record-e0)). The first cross-model review of the interface found 14 blockers, and this version answers them ([record](#record-the-review-of-2026-12-25)). The host interface below is a public contract (ADR 0026): it goes to a second, narrow review, then to the owner. Nothing is built on it before that.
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

**Not here:** layout, drawing and hit testing (`deve-render`), windows and input method bridges (6b, 7, 8), Markdown parsing, the outbox and signing (ADR 0024) with the adapter for device-signed mode ([open](#device-signed-mode-is-open)), several carets, an author gutter, and any network, file, thread, clock or random source.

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
- **Name:** the host's name for one character: a run and an offset in it. A character keeps its name while it is deleted and when it comes back.
- **Edit:** one request to change the document. It gets an `EditId` from a counter when it is queued. An edit that goes again after a refusal gets a new one.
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
| `S` at `r`, with the names of its characters | The editor | It starts from a snapshot that names its revision. A change set is applied only if its `from` is the editor's head and the lengths before and after match. Anything else is a gap. |
| The view | The editor | After every host event it is made again as `S∘P∘Q` from `S`, sharing its nodes |
| A submitted edit, from `Submit` until it ends | The host | Encoded once per `EditId`, resent unchanged |
| Everything else the user typed | The editor, and the host's last backup if it keeps any | Every backup is whole and replaces the one before |
| Layout and glyphs | `deve-render` | By the number of the view's version, which every step increases |

The length check finds a lost or repeated change set. It does not find one with the right length and wrong letters. Deve's adapter has the stronger check: a cursor and the version's fingerprint, compared by the host at `stream.resume` (`StateMismatch`). Its tests compare the editor's text with `view.get`.

## The messages

The names below are the contract. The exact Rust shapes may change in `E1`'s review as long as the meaning stays.

**From the host to the editor:**

```rust
pub enum HostEvent {
    /// The whole text at one revision: at the start, and after `Resync`.
    Snapshot { revision: Revision, text: Text, names: Names, answer: Option<Answer> },
    /// Everything that changed from one revision to a later one.
    Changed { from: Revision, to: Revision, changes: Changes, answer: Option<Answer> },
    /// The edit is not in the document and never will be.
    Refused { edit: EditId, code: Code, then: Then },
    /// The host has the edit, and cannot say when it will end.
    Waiting { edit: EditId, code: Code },
    /// The host will never say more about the edit. It may be in the document.
    Unknown { edit: EditId, code: Code },
    Access(Access),
    /// The session is over: the document is gone, or the host stopped.
    Closed { code: Code },
}

/// The text after the event includes the edit.
pub struct Answer {
    pub edit: EditId,
    /// The names of the text it inserted, in its order. Empty if the host cannot tell.
    pub names: Vec<NameRun>,
    /// For an undo or a redo: the end of its last change, in the text after the event.
    pub place: Option<Pos>,
}

pub enum Then {
    /// Send it again at once, on the new text.
    Again,
    /// Keep it on screen, unsent, until the user or `ReadWrite` says to try again.
    Wait,
    /// Take it out of the text.
    Draft,
}

pub enum Access {
    ReadWrite,
    /// Writing will be possible again, for example when the connection is back.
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
    /// The user gave the edit up. The host need not try any more.
    Abandon { edit: EditId },
    /// All text that is neither in the document nor submitted. It replaces the
    /// last backup.
    Backup { edits: Vec<(EditId, Words)>, drafts: Vec<Draft> },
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
- **`Changes`** is built from a list of inserts and deletes applied one after another, as the wire has them. An inserted piece can carry the name of its first character. The others have the names behind it.
- **`Name { run: RunId, offset: u32 }`** is opaque: `RunId` is 16 bytes that the host draws and the editor only compares. A `NameRun` is the first name and a length. Its constructor refuses a run that would pass `u32::MAX`, and no name enters another way.
- **`Words`** is what a change took away and what it put there, piece by piece, in the letters of the text the user saw. It has no place: after a restart there is no revision to give it one.
- **`Code`** is a string the editor does not interpret. It only hands it on to be shown (ADR 0023: errors stay codes).
- **At the start** the host gives a snapshot, the access, what an earlier session left as drafts, whether it keeps backups, and two limits: the most bytes one edit may insert, and the most bytes that may be pending. At the second one the editor takes no more input and says so. It never drops text.
- **Time** is a number of milliseconds that never goes back, passed with every call. The editor says when it next needs to be called, or never. It has no clock.

**What a host must do:**

1. **Order.** `Changed` events are consecutive: each `from` is the previous `to`. They need not wait for an answer.
2. **No silence.** Within a time that the host sets, a submitted edit gets its answer, `Refused`, `Unknown` or `Waiting`, or the host says `Paused`. An edit ends once: with an answer, with `Refused`, with `Unknown`, or with `Closed`.
3. **One identity.** One `EditId` is one request for ever. The editor sends `Submit` for an `EditId` once. Only the host resends, and it resends the same bytes.
4. **Whole answers.** The text after an answering event includes the edit completely, and may include more: other people's changes in the same commit, or later ones, which may already have deleted part of the edit's text. If the edit changed nothing, or its change has been shown before, `to` can be `from`, with no changes.
5. **Honest names.** One name is one character, with one letter, at one place in the order of the text, for ever. A host that cannot tell leaves the name out.
6. **Safe keeping, if it keeps backups.** A host may say at the start that it does not. Then the editor sends no `Backup`, and this duty falls away. Otherwise: from `Submit` until the edit ends, the host can give its text back after a crash. It does the same for the last backup, without the edits that were submitted to it since. When an edit ends without being in the document, the host drops its text only after the next `Backup`, which the editor sends at once.

### Which character is which

Three cases need to know whether two characters are the same one: the user's own text in an answer, a character that was deleted and restored while the change was held, and a snapshot. **They are one case here.** The editor keeps the names of `S` beside its text. A step first takes the user's edit back and then applies the host's report. What goes and comes under the same name has stayed. A snapshot is the report "everything goes, everything comes", with names.

So there is no comparison of letters where names exist. Two equal letters of two writers are never confused.

**A host may name nothing, or a part.** Then the step cannot always tell, and it says so. A stretch of the view is **unsure**

- when something in it goes and something comes, and one of the two has no name;
- when it is the edit's own text, and the answer has no names for it;
- when a character in it turns up at another place or with another letter, which is a defect of the host.

If the queue deletes in an unsure stretch, or inserts between two of its characters, **the whole queue becomes a draft**, with its words. It is never applied to text that only looks the same, and never dropped without a word. Typing on behind the text in flight, the everyday case, touches no such stretch and needs no names. Inside an unsure stretch the step keeps what is equal at both ends, for the caret and for less to redraw. Nothing else rests on that guess.

A host that numbers its writes can name everything at no cost: the run is the number of the write, the offset counts the characters it inserted. Then nothing is ever unsure. The in-memory hosts of the tests do that.

**Memory.** Names are kept as runs in chunks of 64. A run takes 28 bytes. For a document of 100,000 characters, counted by the allocator:

| The document came as | Runs | Names |
|---|---|---|
| one import | 1 | 60 bytes |
| ten characters per operation | 10,000 | 285 KB |
| one character per operation, the worst case | 100,000 | 2.85 MB |

Only the names of `S` are kept. The view and the queue have none. An edit writes the chunks it touches, and reads one length for each chunk before them.

**Deve's names.** The run is the first 16 bytes of the inserting op's `OpId`, a SHA-256, and the offset is the one the wire gives. The adapter needs no table. Two ops with the same 16 bytes would have to be found on purpose, with about 2⁶⁴ hashes. The text would still be the host's. The harm would be a wrong place for the pending edits of the one client that shows both.

## The life of an edit

One edit at a time is with the host. Everything behind it waits in the queue. So the state of the session is the state of the first edit that is not done, and a queue:

| State | In the view | Others' changes | Can it leave by itself |
|---|---|---|---|
| **Idle:** there is none | — | shown at once | — |
| **Queued:** on screen, may still be growing | yes | shown at once, the edit is carried over them | it is submitted when its batch closes and access is `ReadWrite` |
| **In flight:** the host has it | yes | held until it ends | the host must speak in time (duty 2) |
| **Waiting:** the host has it and does not know when it ends | yes | shown, the edit is carried over them, as long as its own place is sure | the host's word, or the user gives it up |
| **Unsent:** refused for now. Nobody has it but the editor and the backup. | yes, marked | shown, the edit is carried over them | `ReadWrite`, or the user tries again or gives it up |

An edit is **done** when an answer includes it, or when others have already done all of it, so that nothing of it is left to submit. Then it is dropped without a request.

**Every state against every event.** The document is `ab`. The user typed `hel`, whose edit has the number 1, and then `lo`. The host speaks of the edit 1. The cell gives the new state and the view, then the draft, then what the editor asks for. `{hel?}` is text that may be in the document, `{lo}` is text that is not. The dash means that nothing changes. A test holds this table cell by cell.

| Event | Idle | Queued | In flight | Waiting | Unsent |
|---|---|---|---|---|---|
| others change the text | Idle `Xab` | Queued `Xabhello` | — | Waiting `Xabhello` | Unsent `Xabhello` |
| a change with the edit | Idle `abhel` | Queued `abhellohel` | Queued `abhello` | Queued `abhello` | Unsent `abhellohel` |
| the edit, without a change | — | — | Queued `ablo` | Queued `ablo` | — |
| a snapshot without it | Idle `Xab` | Queued `Xabhello` | — | Waiting `Xabhello` | Unsent `Xabhello` |
| a snapshot with it | Idle `Xabhel` | Queued `Xabhellohel` | Queued `Xabhello` | Queued `Xabhello` | Unsent `Xabhellohel` |
| refused, again | — | — | Queued `abhello` +Backup | Queued `abhello` +Backup | — |
| refused, wait | — | — | Unsent `abhello` +Backup | Unsent `abhello` +Backup | — |
| refused, draft | — | — | Idle `ab` {hello} +Backup | Idle `ab` {hello} +Backup | — |
| waiting | — | — | Waiting `abhello` | — | — |
| unknown | — | — | Idle `ab` {hel?} {lo} +Backup | Idle `ab` {hel?} {lo} +Backup | — |
| a gap | +Resync | +Resync | +Resync(1) | +Resync(1) | +Resync |
| paused | — | — | — | — | — |
| read only | — | Idle `ab` {hello} +Backup | In flight `abhel` {lo} +Backup | Waiting `abhel` {lo} +Backup | Idle `ab` {hello} +Backup |
| read and write | — | — | — | — | Queued `abhello` |
| closed | Closed `ab` | Closed `abhello` {hello} +Backup | Closed `abhello` {hel?} {lo} +Backup | Closed `abhello` {hel?} {lo} +Backup | Closed `abhello` {hello} +Backup |
| the user types | Queued `ab!` | Queued `abhello!` | In flight `abhello!` | Waiting `abhello!` | Unsent `abhello!` |
| time to submit | — | In flight `abhello` +Submit | — | — | — |
| the user tries again | — | — | — | — | Queued `abhello` |
| the user gives up | — | Idle `ab` {hello} +Backup | Idle `ab` {hel?} {lo} +Abandon +Backup | Idle `ab` {hel?} {lo} +Abandon +Backup | Idle `ab` {hello} +Backup |

- **An event about an edit that is not with the host** changes nothing but the text. So a late answer after `Unknown` is anyone's change, and a second end is no end.
- **Typing goes on in every state** except under `ReadOnly` and after `Closed`. Under `Paused` the shell takes no input either (ADR 0024). The editor's queue would allow it.
- **A backup may be a second old.** So after a crash a draft can contain a deletion that others have done since. Nothing is lost by it.
- **`Waiting` is not an end.** The edit stays where it is, and the end still comes. The view shows it at the place that rule 5 gives. When the answer comes, the user's own text can move once, to the place that the host gave it.

**A gap** is a state beside these. It begins when a `Changed` does not start at the editor's head or does not fit its length. The editor sends `Resync` once, naming the edit in flight, ignores every `Changed` until the snapshot, and submits nothing. The answer can be in one of the ignored events, so the snapshot says it again: with an `answer`, the edit is in that text. Without one it is not, and its end is still to come. `Refused`, `Waiting` and `Unknown` count as always. A snapshot can also come unasked, after a reset or a reconnect, with the same meaning.

### Drafts

**A draft has two parts,** because two different things are true of them:

| How it came | Perhaps in the document | Not in the document |
|---|---|---|
| `Refused` with `Draft` | — | the edit and the queue behind it, as one text |
| `Unknown`, `Closed`, or the user gives up an edit that the host has | the edit | the queue |
| `ReadOnly`, or the user gives up an edit that the host does not have | — | the queue |
| The queue cannot be placed (["Which character is which"](#which-character-is-which)) | — | the queue |

- **Each part is put back, copied or discarded on its own.** Putting back is a new step with a new `EditId`. Before the first part is put back, the user is told that the text may already be there. The second part needs no such warning, so the end of a sentence is not lost or doubled with its beginning.
- **A draft never disappears by itself.** If the edit turns up in the document after all, the user sees both and decides.
- **The place** is carried over later changes like that of a pending edit, but as the best the editor knows. Where the draft's own first part comes in late, the second goes behind it. The words stay as the user typed them.
- **When an edit leaves the view, everything queued behind it leaves too.** It was typed on top of it. If `hel` were refused and `lo` kept, the text would say `lo`.
- **An undo has nothing on screen,** so nothing depends on it. An undo that is refused or unknown is gone alone, with a notice, and the queue stays. Undos queued behind an edit that becomes a draft are dropped, with a notice.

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

**Claim 2 (names are enough).** If the host names every character, the step that the editor computes keeps every character that is visible before and after. *Proof.* The editor writes the way from the view to `T` as "take `P` back, then `H`". This keeps some characters and, between two neighbouring kept ones, deletes some and inserts some. Let `c` be visible before and after and not kept. Before, it is between two neighbouring kept characters `k < c < k'`, or beyond the last one. By Claim 1 it is between the same two after. So it is deleted and inserted in the same stretch. In each stretch, the characters that are on both sides are in the same order on both sides, so one pass finds them all by their names. ∎

**Claim 3 (the queue).** If the queue touches no unsure stretch, then after the step it deletes exactly the characters it deleted before, as far as they are still there, and its insertions are between the same surviving neighbours. *Proof.* A character that the way "take `P` back, then `H`" never touches is the same one. In a stretch where all have names, Claim 2 applies. In a stretch where characters only go, they are gone. Where they only come, nothing on screen can be confused with them. Every other stretch is unsure, and so is the edit's own text without names. An insertion at the edge of an unsure stretch stays at that edge, because the step never leaves a plain insertion at its end. ∎ The queue is then submitted against the new revision with the positions shown, and Claim 1 applies to it in turn.

**Claim 4 (the caret).** Let the caret split the view into the characters `L` before it and `R` after it. After a step, every surviving character of `L` is before the caret and every surviving character of `R` after it, **except** in two cases: the caret moves forward to the end of a grapheme cluster ("Positions"), and it goes to the restored or removed text after the user's own undo or redo ("Undo and redo"). *Proof.* The step keeps the order of the survivors, and the position map below puts the caret between the last survivor of `L` and the first survivor of `R`. ∎ "The caret does not jump" means this claim with its two exceptions.

**What is not covered:**

- the answer to an edit that was `Waiting`: the view had it at the place of rule 5, not at the ledger's. The user's own text can move once.
- a host without (A2), such as one that transforms positions itself. The text still becomes the host's text. A named character at another place counts as gone and come, and is reported as a defect.

### How the step is computed

The way "take `P` back, then `H`" is one list over the view: keep, delete, insert. Each stretch of deletions and insertions is looked up by name: the old names are sorted, and the new pieces are walked once. The cost is that of the stretch, never of the document, except for a snapshot.

The host's names are wrong if, in one step, a name comes in twice, is at another place, has another letter, or if an answer names more or less text than the edit inserted. These are reported as defects. These cases are **not** defects, and tests hold them: a commit that wakes foreign ops, later commits included in the answer, own text partly deleted, and text restored by an undo.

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
| The host answers with a refusal that it does not record ([S2](2-s2.md) §1.5, rows 5 and 8a) | It is an answer: nothing was done. For `ClockUnavailable` the adapter says `Refused` with `Wait`. The text stays, held changes show, and the user or the next `ReadWrite` sends it again as a new request. Row 5 is about the session, which then becomes `ReadOnly`. |
| The host keeps a signed entry as `waiting` for a missing dependency (row 9) | `Waiting`. Others' changes show from then on. This can last for days. The user can give the edit up. Only signed entries can wait, so this does not happen in host-signed mode. |
| The event with the answer is lost in a gap | `Resync` names the edit, and the snapshot answers for it. |
| The answer changes nothing, so no commit comes | The adapter answers at the editor's own revision ("Finding its own commit"). |

Under `Paused` the held changes stay held. The document is read-only then, with a banner, and no others arrive. `H` is one composed change set, and its size is that of the text it inserts.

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

**Without backups there is no bound.** One edit leaves per round trip. If an answer takes `t` seconds and the user closes a batch every `c < t` seconds, then after `τ` seconds about `τ/c − τ/t` edits are only in memory. With a second per answer and nine short edits a second, that is 80 edits after ten seconds, and it grows as long as the user types. If no answer comes at all, it is everything since the last submission. "One second plus one round trip", as this document said before, is wrong.

**With backups the bound is one second plus one local write,** however slow the answers are. It needs both halves of duty 6: the waiting text is in the backup, and a submitted edit is kept by the host. The editor sends `Backup`

- one second after the oldest change that no backup has and no request took;
- at once when a draft is made, and when an edit was refused.

A backup is everything the user typed that is neither in the document nor submitted, as a whole: the queue with the numbers of its edits, and the drafts. It is as large as that text, and the pending limit bounds it. The host writes it to private storage, for Deve beside the outbox and under the same rules (ADR 0024, decision 6). An edit that was submitted since is the host's by duty 6, so the host leaves it out when it gives the backup back. At the next start it comes back as a draft: its words, without a place.

A host that keeps no backups says so at the start. Everything else in this interface stays the same, and there is no bound. Owner question 5 is whether Deve keeps them.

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
| **A gap:** `from` is not the head, a length does not match, a position is out of range | `Resync`, and waits for the snapshot. Typing goes on into the queue. | Nothing, or a short delay for others' changes |
| **A snapshot after a gap, a reset or a reconnect** | A report like any other, held like one while an edit is in flight. With names it keeps every character that stays. | Others' changes at once. Without names, a caret inside the changed middle goes to its edge. |
| **The connection is lost:** `Paused` | The open batch closes. What is pending stays in the view, marked. Nothing is submitted. | Read-only, with the text in place (ADR 0024) |
| **It comes back:** `ReadWrite` | The host settles the edit in flight first, by a resend. The queue goes on, and an unsent edit goes again. | The mark disappears |
| **Permission revoked, document in the trash, an old version:** `ReadOnly` | The queue, or an unsent edit with it, becomes a draft. An edit in flight waits for its own end. If that is a refusal of any kind, it becomes a draft too. | Read-only, with the draft |
| **The document is gone or the host stopped for good:** `Closed` | Everything pending becomes a draft. The last screen stays readable. No more requests, except the backup of that draft. | The text, the draft, the reason |
| **Names that make no sense,** an answer for an edit that is not in flight | Never panics. Takes the text, reports the defect, and drafts the queue if it depends on them. | Nothing, or a draft |
| **The app is killed** | — | At the next start, all but the last second as drafts, if the host writes backups |

Whether to ask before closing a window with pending text or a draft is the shell's business (ADR 0024). The editor says whether there is any.

## Cost

With `n` the length of the document, `k` the pieces of a change set, `q` the pieces pending, and `m` the runs of names:

| Event | Work | Allocations |
|---|---|---|
| A key | O(log n) in the rope | the nodes on one path, and now and then the batch's text growing |
| A submission | O(q) | the splices and their text |
| A change set | O((k + q) log(k + q)) for the algebra, O((k + q) log n) in the rope, and reading one number per 64 runs of names | proportional to `k + q`; now and then the list of chunks grows |
| A snapshot | O(n + m log m), once | the text and its names |
| A backup | O(pending text), at most once a second | the same |
| A frame | nothing: the renderer reads the chunks it shows from the view | — |

No call takes or returns the whole text except a snapshot. Tests count allocations at two document sizes. No time is measured before acceptance (D68).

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
| `EditId` | One `RequestId`, drawn by the adapter. The encoded request is kept until the edit ends. |
| `Refused` with `Draft` | A receipt with `rejected` |
| `Refused` with `Wait` | `ClockUnavailable`: nothing was done, nothing is recorded, and it can pass |
| `ReadOnly`, then `Refused` | `AuthorNotBound`, `CommandNeedsHostSession`: nothing was done, and the session cannot write at all. So the text becomes a draft and is not sent again and again. |
| `Waiting` | Not in this mode |
| `Unknown` | `RequestConflict`, or the user gave the edit up |
| `Paused`, `Closed` | The connection's state |
| `Backup` | No protocol. A file in the client's private storage, replaced as a whole (owner question 5). |

**Finding its own commit.** A write's answer and the pushes of its commit come "in no fixed order", and before the receipt the client cannot tell its own commit from another. So, from sending a request until its receipt, the adapter keeps arriving commits staged. The editor would hold them anyway. After a receipt with `committed`:

1. **No ops** (`op_count` is 0): the request had nothing to do, and no commit will come. The adapter passes on what is staged, with the answer. If nothing is staged, `to` is `from`.
2. **Otherwise it reads all pages of the receipt's ops.** Page 0 has at most 1,024 (`request.detail` has the rest).
3. **It looks for the first version that includes the ops that the receipt calls `new`,** or all of them if none is. They commit together. A commit shows it when one of its `insert` changes names such an op, or one of its heads is one. If neither does, that proves nothing (the parked child below), and `view.inclusion` decides, at the last staged version, or at the editor's own if nothing is staged.
4. **Included:** everything staged goes to the editor as one `Changed`, with the answer. Claim 1 allows any later version. **Not yet:** it goes on staging and looks at each further commit in the same way.

Its own commit cannot be found by the heads alone. These cases were run against the real engine (`deve-core` over `deve-ledger`, [record](#record-the-review-of-2026-12-25)):

| Case | What the engine does |
|---|---|
| **A parked child.** The host was restored from a backup from before the edit. Another device has sent an op that builds on the edit's op, and it waits. The client sends the same request again. | The same op is built again, with the same `OpId`. One commit has both ops, and **the child is the only head.** For an edit that only deletes, nothing in the commit names the edit's op. |
| **A duplicate.** Another device delivered the edit's op before the request came again | The receipt says `new: false`. **There is no commit.** |
| **A deletion that came second.** Someone deleted the same text first | One op, and a commit without changes |
| **Nothing to do,** all splices empty | `op_count` is 0, and no commit |

**Names of the edit's text.** The host builds the splices last to first, for each the deletion and then the insertion, and the receipt lists the ops in that order. If the count of ops is the count of deletions and insertions in the request, each insertion is one op, and its length is that of the splice's text. If there are more, a long text was cut into chunks ([S2](2-s2.md) §2.2, D50), and **the receipt does not say where.** The adapter then takes the lengths from the `insert` changes of its own commit. The engine check has a commit with six ops whose lengths add up. If they do not add up, because the commit also deletes some of the text, or if the text came as a snapshot, `history.list` at that version gives each op's text. If that fails, the answer has no names, and at worst a queued edit becomes a draft.

**Resend.** After a lost connection the adapter sends the same bytes again, or asks `request.status`. `unknown` there means that the host has no record: the adapter sends the same bytes again, and does not report `Unknown`.

**After a reset.** The adapter settles the edit in flight by a resend, opens a new stream, and asks `view.inclusion` for the receipt's ops at the snapshot's version. `included`: the snapshot has an answer. `committed_after`: it has none, and the commit follows in the stream.

**After a crash,** if the owner chooses backups (question 5). Duty 6 asks that a submitted edit survives the client. So the adapter writes each request to private storage before it sends it, and removes it when the edit has ended, as the CLI does in its journal ([S2](2-s2.md) §1.8). At the next start it settles what it finds there by a resend, before it opens the document: a committed edit is in the text, a refused one is a draft. The last backup, without the edits whose requests were written, gives the other drafts. Without backups neither the requests nor the queue are written. A request that reached the host is still done, but one that did not is lost with the queue.

**`merge: true`.** With `merge: false` the host refuses an edit when someone else changed the text beside it ([S2](2-s2.md) §2.2), so two people typing at the end of one paragraph would keep refusing each other. That rule protects against a stale command from a tool, which cannot see what it overwrites. A person sees the merged text one round trip later. S2 allows `merge` "for a person, on `doc.edit` only", and D3 says that the sync layer merges and review handles conflicts. The receipt lists the overlaps (D50). The adapter leaves them to the review surface and does not pass them to the editor. If the owner decides against it, the adapter answers `RunBroken` and `GapBroken` with `Then::Again`, and the interface stays as it is.

**Missing in the protocol:** nothing that stops the adapter in this mode. Two gaps are worth a word when the protocol is next opened:

- No push tells a client that its grant was revoked. It learns it from the refusal of the next edit, whose text becomes a draft. `identity.grants` answers only when asked.
- A document that goes to the trash shows only on the `tree` scope. A client that watches one document must subscribe to the tree as well.

### Device-signed mode is open

In ADR 0024's remote mode the device builds and signs the ops itself and sends them with `entry.submit`. **This document does not specify that adapter, and nothing in it rests on that mode.** The interface has the states that ADR 0024 names, `Waiting` and unsent text among them, so it is expected to fit. Whether it does is for the item that writes the adapter. That item has to settle:

1. **How the device builds the ops.** (A3) needs the exact `parents` of the document's DAG at the base, for example `{e1, tX}` and not `{e1}` (S2 §2.1). The wire's `Version` gives the heads of the version. It is not checked here that a client can get the others.
2. **The overlay.** ADR 0024 shows the outbox's ops per op, by inclusion and by visibility on the viewed branch. Here one edit is in flight, and an earlier process's outbox would have to end before the document opens, or be shown another way.
3. **Refusals.** The rejected record must be durable before the entry goes (ADR 0024). That is stronger than duty 6 and must come before `Refused`.
4. **Revocation.** Entries are then delivered in a delivery-only call that reads nothing. The answer may come without any text to put it in.
5. **`Waiting`,** which can last for days, and what "give up" means for an entry that is already signed.
6. **Several edits in a row.** The device knows its `OpId`s, so it could build on its own unanswered edit. The rule here does not.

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
2. **Positions** as UTF-8 byte offsets of one version, with an affinity. The editor converts from scalars in O(log n). The renderer never returns an offset inside a cluster.
3. **Vertical movement:** the next and previous visual line for a position and a wanted x, and the x that was used. The editor keeps the wanted x between keys.
4. **Visual line** start and end for a position, and left and right in mixed-direction text, or a clear statement that movement is logical at first.
5. **Position at a point,** also outside the text and between lines, and whether the point is on something that is not source text: a formula, a checkbox, an image.
6. **Caret rectangle** for a position and affinity, also when it is not visible, for scrolling and for the input method's window.
7. **Hidden source.** Whether a position is next to a rendered element whose source is hidden, and that element's range, so that Backspace on a formula first shows its source (D66).
8. **Stability while dragging.** Active ranges follow the selection. If revealing source moves the layout under the pointer, the same point gives another position. Who freezes the layout until the button is released must be settled there.
9. **Questions about an old version** are refused as such, not converted silently.

**Checked against the proposal** in `6a-render.md` (its first version, commit `2b69b4289`): all nine are met. For 3, the wanted x of the first key comes from `caret`. For 6, a place outside the laid-out part needs `prepare` first. For 8, `pointer_down` freezes what is revealed. Four points for the acceptance of that interface:

- **Two things are called `Revision`.** There it is a label of the text on screen, which the editor counts up at every step. Here it is the host's name for a text of the document. One of them should get another name, for example `ViewRevision` there.
- **`caret` and `Input.selections` must accept every scalar boundary,** not only legal stops. A foreign change can leave the caret on a place that hidden syntax merges with another, and the editor does not know that. It asks `step` only when the user moves.
- **The text exists twice in a client:** as the editor's rope, whose two versions share nodes, and as the renderer's one string, which comrak needs. Neither can drop its copy: the rope is what makes a key and an answer cheap.
- **`Plan`** (its R7) names the revision it was computed for. If the view has moved on since, the editor asks again and does not carry the plan over.

## Tests

Each behaviour has a test and a negative control: a named change to the code that makes it fail. The controls are recorded with the part that lands.

- **The algebra:** property tests against a plain model in which every character has an identity and each operation is a list walk. Letters repeat, so that equal letters are not the same character. Checked: both orders of two concurrent changes give one text; composing equals applying in turn; the position map is monotone; an answer keeps every character that stays, by identity; outside the stretches that a step calls unsure it is right for every way of naming; wrong names never harm the text and never panic.
- **The rule:** a session against a small definitional FugueMax written in the test from [1a-semantics](1a-semantics.md), with several writers, undo and redo, commits that wake others, answers that include later commits, lost answers, gaps, slow answers, refusals of all kinds, loss of access, and edits the user gives up. The hosts name everything, everything but the answers, only the answers, or nothing. The world keeps the identity of every character and hands the session only what a host would. Checked after every event: the view is `S∘P∘Q`; Claims 1, 3 and 4, also for characters that were hidden for a while; every typed character is in the document, on screen, or in a draft, and in the right part of it; everything that waited longer than the time for a backup is in the last backup or was submitted.
- **The life of an edit:** the table, cell by cell, and a named case for each finding of the review.
- **Two in-memory hosts replay one input stream,** and one of them refuses a write (ADR 0026, proof 1).
- **Allocations** by count, at two document sizes, and the memory of the names.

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

They are not in `docs/acceptance/flows.toml` yet: the lint reads work items only from `docs/work/<phase>.md`, so it needs a `docs/work/6a.md` with a heading or table row that begins with `6a`, and `"6a-editor"` in the shared `due` list. Both are the orchestrator's (["What others must decide"](#what-others-must-decide)).

Only promises at an outward surface, build boundaries and the roadmap's own gate get a row (D86). The behaviour of the editor itself is held by plain tests. The replay row is on the surface `library` because ADR 0026 and the roadmap name that proof as a gate.

All have phase `6a`, due `6a-editor`, state `planned` and mode `automated`.

| Row | Surface, lane | Outcome |
|---|---|---|
| `editor_dependency_boundary` | `external`, `pr` | The normal dependency tree of deve-editor, on all targets, names no deve-core, deve-ledger, deve-crdt, deve-protocol or redb. |
| `editor_portable_builds` | `external`, `macos` | deve-editor builds for wasm32-unknown-unknown and aarch64-apple-ios. |
| `editor_two_hosts_replay` | `library`, `pr` | Two in-memory hosts replay one recorded input stream through the public host interface. The accepting host ends with the typed text, and the refusing host keeps its text while the refused text is returned as a draft. |
| `editor_adapter_concurrent_typing` | `ipc`, `pr` | Two editors type into the same paragraph through a real host at the same time, one of them undoing and redoing. Both end with the text of view.get, every typed character is there once, and no visible character ever changed its order on either screen. |
| `editor_adapter_lost_answer` | `ipc`, `pr` | The connection is cut after a request is sent and before its answer, once before and once after the host commits it. After reconnecting, the edit is in the document once, and it never left the screen. |
| `editor_adapter_refused_keeps_text` | `ipc`, `pr` | The host refuses an edit because its grant was revoked, and another because the document went to the trash. Each time the refused text and everything typed after it come back as one draft with the code, and the document is unchanged. |
| `editor_adapter_killed_client` | `ipc`, `pr` | A client is killed while its host answers slowly and the user types on. After the next start, everything typed up to one second before the kill is in the document or in a draft, and nothing is in the document twice. |

The last row is due only if the owner says yes to question 5.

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
4. **The device-signed adapter** (["Device-signed mode is open"](#device-signed-mode-is-open)) needs an item of its own in Phase 5 or 6.
5. **If the owner chooses backups** (question 5), ADR 0024's decision 6 needs a sentence: text that is not signed yet, and requests in host-signed mode, are also kept in the client's private storage, under the outbox's limits, in full mode too.

## Questions for the owner

Each has a recommendation. The interface is the same whichever way 1, 4, 5 and 7 are decided.

1. **May the editor send `merge: true` with every edit a person types?** *Recommended: yes.* S2 allows it for a person on `doc.edit`, but the CLI guards it with a typed confirmation, so using it for every keystroke is a new use. The reasons are under ["Deve's adapter"](#deves-adapter). Otherwise the adapter answers an overlap with "rebase and send again".
2. **Other people's changes wait while an edit of yours is in flight.** *Recommended: yes.* It costs one round trip of delay while typing, and in return no visible text ever changes its order.
3. **When an edit is refused, everything typed after it leaves the text with it, as a draft.** *Recommended: yes.* The other way leaves fragments of sentences. When nobody can say whether the edit is in the document, the draft has two parts, so that putting the rest back does not double the beginning.
4. **The typing batch:** closed by a pause of 500 ms, a caret move, a change between inserting and deleting, any command, or an age of one second. An undo step ends at all of these except the age. *Recommended as a start*, to be revised once it can be tried.
5. **What may be lost when the app is killed while the host answers slowly?** ADR 0024 promises that only the last edit is. Edits go one at a time, so without more, everything typed since the last submission is lost, and that has no limit: on a slow link it can be a paragraph.
   - **(a) Back up what is waiting.** *Recommended.* The client writes the waiting text to its private storage at most one second after it was typed. After a kill it comes back as a draft. The loss is at most about one second of typing. The cost: each edit is written to the device's disk before it is sent, about one write per second of typing, also on a local host; while text is waiting, one more write per second; and text that is not signed yet lies on that disk.
   - **(b) Accept the loss.** The promise in ADR 0024 would then have to say so.
   - Sending several edits in a row would shorten the queue in device-signed mode, but it does not bound it, and it makes refusals more complex. It is no way out by itself.
6. **Undo shows nothing until the ledger answers.** *Recommended: yes.* On a local host the answer takes one commit. A guess could be wrong whenever others edited the same place.
7. **May the tests of `deve-editor` depend on `deve-crdt`?** *Recommended: no, leave it to `E5`.* The brief allows `deve-model` at most. The comparison with the real engines ran once ([record](#record-e0)), and `E5` tests the editor against the whole host, which covers more.

## Open, not blocking

- **Words in Han text.** UAX #29 without a dictionary makes every Han character its own word. The systems' own editors segment with a dictionary. A shell could hand its segmentation in later. `E0` follows UAX #29.
- **Showing a remote change early.** One that is not in a gap next to the edit in flight could be shown at once without a guess. It is left out until the delay is found to matter.

## Record: `E0`

**Commits:** `5234e6e85`, `f66404498`, `438ad0bd0` (first version), `bd3e0eaa7` and `0f2e2ccba` (after the review).

**What there is.** `Text`, `Pos` and `Byte`, `Selection`, movement by clusters and words, the names of characters (`Name`, `NameRun`, `Names`), `Changes` with its `Builder`, and two functions on them: `Confirmed::take` (the step to whatever the host reports) and `rebase` (carry the queue over a step). The crate offers no session and no host interface. The session of the replay is test code (`tests/replay/session.rs`), so that `E1` starts from the signed text and not from this model.

**What the model leaves to `E1`:** batches (it joins the edits of a step more freely than ["Batches"](#batches) allows), the two limits, codes, and the lists of undos and redos.

**Tests, all with fixed seeds:** 55 pass.

| Suite | Tests | Content |
|---|---|---|
| Unit tests | 6 | conversion of positions; clusters and words against the same rules on one string |
| `tests/algebra.rs` | 27 | 12 properties, 15 examples |
| `tests/replay` | 18 | 3,000 random sessions of up to 70 events; 1,200 more of 100 events, with a count that each case of the rule occurs at least 20 times; the life table and 12 named cases; two hosts and one input stream, three tests |
| `tests/allocations.rs` | 4 | a key, an answer and the movements, in documents of 2,000 and 2,000,000 scalars; the memory of the names |

60,000 more random sessions ran once, without a finding.

**The test ledger against the real engines, run once, not a standing test** (2026-12-24, seeds `0x6ae0050000` and up, with `deve-crdt` as in `4341751f6`): 4,000 random histories with 43,036 ops (30,458 inserts, 8,171 deletes, 2,918 undos, 1,489 redos). The texts of all 47,036 versions are equal to those of `ReferenceText` and of `EgWalkerText`, and 29,751 of them have hidden characters. Four wrong ledgers were each found: ties the other way, no right origins, an undo that hits what it had not seen, a redo that does nothing. The ledger's rules have not changed since. It is not a standing test because the crate may not depend on `deve-crdt`, not even for tests, without a decision (owner question 7).

**Ran:** the six [acceptance commands](#acceptance-commands), all without findings. The dependency tree names no other Deve crate and no `redb`.

**Not run:** the workspace gates (the orchestrator's) with their Linux clippy, the tests on Linux, wasm or iOS (the last two were only checked by the compiler), and anything against a real host except the engine check below.

**The first round's negative controls** are in this file at `0a74fabc6`. Those of functions that are gone went with them. Those that still apply ran again and are in the table below.

## Record: the review of 2026-12-25

The first version (`0a74fabc6`) went to a cross-model review, which found 14 blockers, two lesser faults and one open question. Each was reproduced on that version before it was answered: B2, B3, B4, B5, B13, B14 and the replacement rules by a failing test, the open question by a run of the real engine, the others by a sequence written from the texts they cite. None was refuted.

| Finding | What was wrong | What became of it |
|---|---|---|
| B1 | The proof used `B ∪ E` as a version of the ledger, which it need not be | Claims 1 to 3 rest on the document's own DAG, and on splices only (["Why nothing moves"](#why-nothing-moves)) |
| B2 | Text deleted and restored while held lost its identity: `aqb!` became `qab!` | Names. `text_that_came_back_is_the_same_text` |
| B3 | A snapshot was matched by letters, and a queued deletion hit someone else's | Names. `a_snapshot_tells_equal_letters_apart` |
| B4 | Without labels a queued deletion was lost in silence | The step says what is unsure, and the queue becomes a draft. `a_deletion_that_has_no_place_is_a_draft`, `typing_on_needs_no_names` |
| B5 | One draft for text that may be in the document and text that is not | Two parts. `Settled` is gone. `a_late_edit_is_there_once_with_its_rest` |
| B6 | "One end" does not end every wait | `Waiting`, `Resync` with the edit, a duty to speak in time, and the table under ["Liveness"](#liveness). `a_gap_can_swallow_the_answer`, `nothing_goes_out_inside_a_gap` |
| B7 | No state for text that is not sent and still visible | `Unsent`, by `Refused` with `Wait`. `unsent_text_stays_on_screen` |
| B8 | The bound on what a crash loses was wrong | The real bound, `Backup`, and owner question 5. `slow_answers_do_not_make_a_crash_worse` |
| B9 | A receipt without a commit froze the editor | An answer needs no change. The rows "the edit, without a change" of the table; the engine check |
| B10 | The receipt does not give the lengths of chunks | They come from the commit's changes or `history.list` |
| B11 | The device-signed adapter was claimed and not specified | Declared open, with what it must settle. Nothing rests on it. |
| B12 | The caret's claim contradicted the caret after an undo | An exception in Claim 4, and `place` says where. `only_an_undo_moves_the_caret_to_its_text` |
| B13 | Crossed labels went unnoticed, and a label at the last number overflowed | Both are found, the second where names enter. `a_host_that_reorders_is_followed`, `a_name_has_one_letter`, `a_run_of_names_ends_with_the_numbers` |
| B14 | The promise about selections was too strong | The exception for clusters is in the same sentence (["Positions"](#positions)) |
| Replacements | Two rules contradicted each other | One rule and its three hard cases (["The rule"](#the-rule-for-concurrent-changes)). `two_replacements_of_one_word`, `replacements_that_touch_are_one` |
| Partial steps | A half-refused step could not be undone | It stays in the list. `half_a_step_can_be_undone` |
| A parked child | Open: are the heads enough to find the own commit? | No. The engine shows the case, and the adapter looks at the inserts and asks `view.inclusion` |

**Found by the new tests while building:** closing with an undo in flight left the queue behind; the caret followed an older undo; the guess at unnamed text could put queued text between two equal letters; a queued deletion was lost when an unnamed edit moved while it waited.

**The engine check, run once** (2026-12-25, `main` at `9cb72b8e1`, four tests in a copy of `deve-core`): the four cases in the table under ["Deve's adapter"](#deves-adapter), and an edit whose long text was cut into several inserts.

**Negative controls,** each a change in a throwaway copy, 2026-12-25:

| Finding | Change | Caught by |
|---|---|---|
| B2 | Names are not looked at | algebra, allocations, replay, the life table, `a_snapshot_tells_equal_letters_apart`, `text_that_came_back_is_the_same_text`, two hosts |
| B2 | The names do not follow the text | algebra, replay |
| B3 | A snapshot comes without its names | algebra, replay, the life table, `a_snapshot_tells_equal_letters_apart` |
| B3 | Equal letters count as the same | algebra |
| B4 | A guess is not reported | algebra, replay |
| B4 | The edit's own text without names counts as known | replay |
| B4 | The queue stays on text that has no place | replay, `a_deletion_that_has_no_place_is_a_draft` |
| B4 | An insertion inside unsure text counts as placed | algebra, replay |
| B4 | The guess leaves an insertion at the end of the stretch | replay |
| B5 | The rest is lost with the edit | replay, the life table, `a_late_edit_is_there_once_with_its_rest` |
| B5 | Both parts change places | replay, the life table, `a_late_edit_is_there_once_with_its_rest` |
| B5 | The rest goes before its own late text | `a_late_edit_is_there_once_with_its_rest` |
| B6 | A call for a snapshot does not name the edit | replay, the life table, `a_gap_can_swallow_the_answer` |
| B6 | A change counts inside a gap | replay |
| B6 | Edits go out inside a gap | `nothing_goes_out_inside_a_gap` |
| B6 | Waiting hides others' changes | replay, the life table |
| B6 | A waiting edit is shown at a guessed place | replay |
| B7 | An unsent edit goes again by itself | the life table, `unsent_text_stays_on_screen` |
| B7 | An unsent edit leaves the screen | replay, the life table, `unsent_text_stays_on_screen` |
| B7 | A refused edit goes again under its old number | replay, `unsent_text_stays_on_screen` |
| B7 | A refused edit leaves no draft | replay, the life table, `a_deletion_that_has_no_place_is_a_draft`, `a_late_edit_is_there_once_with_its_rest`, two hosts |
| B8 | No backup after a time | replay, `slow_answers_do_not_make_a_crash_worse` |
| B8 | A new draft waits for its backup | replay, the life table |
| B9 | An answer without a change does not count | replay, the life table |
| B12 | An undo does not place the caret | replay, `only_an_undo_moves_the_caret_to_its_text` |
| B12 | An undo places the caret after later input | replay, `only_an_undo_moves_the_caret_to_its_text` |
| B13 | A crossing is not a defect | algebra |
| B13 | What crossed counts as known | algebra, replay |
| B13 | A run of names can pass the last number | algebra |
| B13 | One name can have two letters | algebra |
| B14 | The caret is not moved out of a cluster | algebra, replay |
| B14 | Text inserted at an edge gets selected | algebra |
| Replacements | Others' text goes first in a shared gap | algebra, the life table, two hosts |
| Replacements | A queued replacement goes before others' text | algebra |
| Partial steps | Half a step cannot be undone | replay, `half_a_step_can_be_undone` |
| Partial steps | A refused undo takes the queue along | `a_refused_undo_takes_nothing_along` |
| none | An emptied selection grows to a cluster | algebra |
| none | A caret behind a replaced word jumps before it | algebra |
| none | The second host takes every write | two hosts |
| none | The ledger breaks sibling ties the other way | **not caught, as expected:** the rule holds for any one order. The comparison with the engines finds it. |
| none | A key copies the whole text | allocations |
| none | A step copies all names | allocations |
| none | A word is looked up in the whole text | allocations |
| none | A word window trusts its cut | unit tests |

43 of 44 are caught. Two were not at first: that nothing goes out inside a gap, and that two names are never one character even next to unnamed text. Each has its own test now. B1, B10 and B11 have no control here, because they concern the proof and the adapter and no code of this crate. For B10 the engine check stands in. The changes for B5 to B9, B12 and the partial steps break the model session, which is test code. `E1` has to repeat them against the real one.
