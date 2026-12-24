# Phase 6a: `deve-editor`, the model of editing one document

- **Status:** the interface is for review, `E0` is built ([record](#record-e0)). The host interface below is a public contract (ADR 0026): it goes to a cross-model review, then to the owner. Nothing is built on it before that.
- **Phase:** 6a ([roadmap](../roadmap.md)). The sibling item for layout and rendering is `6a-render.md`.
- **Base:** `main` at `4341751f6`.

## Goal

`crates/deve-editor` holds everything about editing one open document that does not depend on a platform, a layout or a store: the text on screen, the caret and selection, the commands, and the edits the host has not answered yet. A host drives it with events and carries out its requests. Deve's own clients are one such host. An outside application may be another (ADR 0026).

## Scope and parts

| Part | Content | Waits for |
|---|---|---|
| `E0` | Text and positions, grapheme and word movement, the algebra of changes, the correction after an answer, and a model of the replay test with two in-memory hosts. No public host interface. | — |
| `E1` | The host interface of this document: session states, batches, drafts, access, undo and redo | the owner's signature |
| `E2` | Selection and source commands: insert, delete, move, line commands, the Enter rules, syntax commands as target-state intents (ADR 0022 §6) | `E1` |
| `E3` | Everything that needs a layout: visual lines, hit testing, reveal, pointer selection | `6a-render.md`, "Interface" |
| `E4` | Composition | the probes on real devices (D68, D112) |
| `E5` | Deve's adapter over `deve-protocol`, outside this crate, and its tests against the real host | `E1`, and a place for it (["What others must decide"](#what-others-must-decide)) |

**Not here:** layout, drawing and hit testing (`deve-render`), windows and input method bridges (6b, 7, 8), Markdown parsing, the outbox and signing (ADR 0024), several carets, an author gutter, and any network, file, thread, clock or random source.

## Boundaries

- It depends on no other Deve crate. It needs no type of `deve-model`: a host that is not Deve should not have to know an `OpId`. Later it may depend on `deve-render`, never the reverse.
- It never depends on `deve-core`, `deve-ledger`, `deve-protocol`, `deve-crdt` or `redb`.
- It builds for `wasm32-unknown-unknown` and `aarch64-apple-ios`.
- Events in, requests out. The caller passes the time in. The same events at the same times give the same requests, so a session can be replayed.

### Dependencies

| Crate | Why | Memory |
|---|---|---|
| `ropey` 1.6.1, already in the workspace | Text with O(log n) edits, indexed by Unicode scalar, the ledger's frozen unit (F1). `clone` is O(1) and shares nodes, which the correction below relies on. | The text once, plus the tree's overhead. A clone adds only the nodes that differ. |
| `unicode-segmentation` 1, new | Grapheme and word boundaries (UAX #29) on the chunks of a rope, without joining them. Written by hand it would be the same tables. It has no dependencies of its own. | Static tables in the binary, no heap |
| `thiserror` 2, already in the workspace | Library errors | — |
| `proptest`, development only | Property tests | — |

## What was taken from elsewhere

- **CodeMirror 6, [collaborative editing](https://codemirror.net/examples/collab/):** one central authority. A client keeps its unconfirmed changes apart, has one push in flight, recognises its own changes when they come back, and maps the rest over what others did. It warns that an authority which only refuses can starve a slow client. Not taken: it shows a remote change at once, over unconfirmed text (["The rule"](#the-rule-for-concurrent-changes)).
- **Xi, [CRDT details](https://xi-editor.io/docs/crdt-details.html):** a change as "copy this range, insert this text" over a base of known length. Its CRDT was in the editor. Here the ledger has that role.
- **Zed, [CRDTs](https://zed.dev/blog/crdts) and [coordinate systems](https://zed.dev/blog/zed-decoded-text-coordinate-systems):** a position has a side, and coordinate systems are separate types. Only the published articles were read, not the source.
- **Android, [`InputConnection`](https://developer.android.com/reference/android/view/inputmethod/InputConnection):** a caret is an empty selection, the composing range is independent of the selection, and calls come in batches. It shapes the questions in ["Composition"](#composition-open).
- **The strong list specification:** Attiya, Burckhardt, Gotsman, Morrison, Yang, Zawirski, *Specification and complexity of collaborative text editing* (PODC 2016; TCS 855 (2021) 141–160), Definition 7; Weidner and Kleppmann, *The Art of the Fugue* ([arXiv 2305.00583](https://arxiv.org/abs/2305.00583)), Theorem 1 and the remark that its proof holds for FugueMax.

## Words

- **Scalar:** a Unicode scalar value. Positions and lengths towards the host are `u32` counts of scalars, as in the ledger (F1–F3).
- **Revision:** the host's name for one text of the document. An opaque number. The editor compares revisions for equality only.
- **Edit:** one request to change the document, named by an `EditId` that the editor draws from a counter and never reuses in a session.
- **Step:** one user action, the unit of undo, named by a `StepId`. One step can span several edits.
- **Confirmed text `S`:** the host's text at the revision `r` that the editor last took in.
- **In flight `P`:** the one edit that was submitted and has no answer yet.
- **Queue `Q`:** edits made on screen and not submitted yet. The last one may still be open, that is, growing.
- **View:** what is on screen, always `S∘P∘Q`: `S` with `P` applied, then `Q`.
- **Held changes `H`:** what the host reported after `r` while `P` was in flight.

# The host interface

## Authority

The host owns the document's text and its versions. The editor owns the caret, the selection, the composition and the text that has no answer yet, and nothing else.

| Copy | Who keeps it | How it is known to be current |
|---|---|---|
| The document and its history | The host (for Deve, the ledger) | It is the authority |
| `S` at `r` | The editor | It starts from a snapshot that names its revision. A change set is applied only if its `from` is the editor's head and the lengths before and after match. Anything else is a gap. |
| The view | The editor | After every host event it is made again as `S∘P∘Q` from `S`, sharing its nodes |
| The bytes of a request | The adapter | Encoded once per `EditId`, kept until the edit ends, resent unchanged |
| Layout and glyphs | `deve-render` | By the number of the view's version, which every step increases |

The length check finds a lost or repeated change set. It does not find one with the right length and wrong letters. Deve's adapter has the stronger check: a cursor and the version's fingerprint, compared by the host at `stream.resume` (`StateMismatch`). Its tests compare the editor's text with `view.get`.

## The messages

The names below are the contract. The exact Rust shapes may change in `E1`'s review as long as the meaning stays.

**From the host to the editor:**

```rust
pub enum HostEvent {
    /// The whole text at one revision: at the start, and after a gap.
    Snapshot { revision: Revision, text: Text, in_flight: InFlight },
    /// Everything that changed between two consecutive revisions.
    Changed { from: Revision, to: Revision, changes: Changes, answers: Option<EditId> },
    /// The edit is not in the document and never will be.
    Refused { edit: EditId, code: Code, then: Then },
    /// The host cannot say whether the edit is in the document, and has stopped trying.
    Unknown { edit: EditId, code: Code },
    /// The host learned the fate of an edit that it had called unknown.
    Settled { edit: EditId, committed: bool },
    Access(Access),
    /// The session is over: the document is gone, or the host stopped.
    Closed { code: Code },
}

/// What a snapshot says about the edit in flight.
pub enum InFlight { None, NotIncluded, Included { edit: EditId, own: Vec<OwnRun> } }

pub enum Then { Rebase, Draft }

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
    /// The editor's text cannot be continued. Send a snapshot.
    Resync,
}

pub enum Action {
    /// Ordered, pos + len <= next pos, positions in the base's text.
    Splices(Vec<Splice>),
    /// Undo everything this user did in one earlier step.
    Undo(StepId),
    /// Take back one earlier undo.
    Redo(EditId),
}
```

- **`Text`** is built from pieces, so a snapshot that arrives in parts is never joined first.
- **`Changes`** is built from a list of inserts and deletes applied one after another, as the wire has them. An inserted piece can say **`own`: which scalars of the edit in flight it is**, counted over that edit's inserted texts in their order. `OwnRun` says the same for a snapshot: a place in its text, the offset in the edit, a length.
- **`Code`** is a string the editor does not interpret. It only hands it on to be shown (ADR 0023: errors stay codes).
- **Limits** come when the session opens: the most bytes one edit may insert.
- **Time** is a number of milliseconds that never goes back, passed with every call. The editor says when it next needs to be called, or never. It has no clock.

**What a host must do:**

1. **Order.** `Changed` events are consecutive: each `from` is the previous `to`. They need not wait for an answer.
2. **One end.** Every submitted edit ends exactly once: in a `Changed` or `Snapshot` that includes it, in `Refused`, or in `Unknown`, unless `Closed` comes first. The host sets the deadline for this, because the editor has none and holds remote changes back until then (["Liveness"](#liveness)).
3. **One identity.** One `EditId` is one request for ever. The editor sends `Submit` for an `EditId` once. Only the host resends, and it resends the same bytes.
4. **Whole answers.** The change set that answers an edit contains it completely, and may contain more: other people's changes in the same commit, or later ones. Later changes may also have deleted part of the edit's text already.
5. **Honest labels.** `own` marks only what this edit inserted. A host that cannot tell leaves it out. The text is then still right, and only the caret can end at the other edge of the inserted text.

## Local edits

An edit shows at once. It goes through these states:

| State | In the view | Next |
|---|---|---|
| Open: still growing | yes | queued, when the batch closes |
| Queued | yes | in flight, when nothing else is |
| In flight | yes | one of the four below |
| Accepted: part of `S` | yes | — |
| Refused, `Then::Rebase` | yes: carried over the held changes, first in the queue, sent under a **new** `EditId` | in flight |
| Refused, `Then::Draft` | no | a draft |
| Unknown | no | a draft, marked as perhaps in the document |

**A draft never disappears by itself.** It holds the inserted text, what was to be deleted, and the place. The place is carried over later changes like that of a pending edit. The user can put it back (a new step with a new `EditId`), copy it, or discard it.

**When one edit is refused, everything queued behind it goes into the same draft.** The queue was typed on top of it. If "hel" were refused and "lo" kept, the text would say "lo". A queued undo or redo is dropped, with a notice.

**Unknown is not refused.** The user is told that the text may already be in the document before putting it back. If the host later finds out, `Settled` removes the draft (committed: the text is in the document) or turns it into an ordinary refused one.

**A resend is never a second edit,** because only the host resends, with the same ID and bytes. `Then::Rebase` is no resend: the first request ended, refused, and the new one has its own ID.

**`Then::Rebase` is for hosts that accept an edit only against their latest text.** Such a host can starve a slow client, as CodeMirror's documentation warns. Nothing is lost meanwhile, since the text stays in the view. Deve's host merges instead (["Deve's adapter"](#deves-adapter)).

**Too large.** The editor refuses a paste over the limit before it shows, and nothing changes. It does not split it: that would be several commits, and half a paste after a refusal.

## The rule for concurrent changes

**The rule.**

1. At most one edit is in flight.
2. Changes that arrive while it is in flight are composed into `H` and **not shown**.
3. When it ends, everything known is applied at once. If it was accepted, the text becomes the host's text `T`, which includes it. If it was refused or unknown, the text becomes `S∘H`.
4. The queue is carried over that step, and the next edit is submitted against the new revision.
5. Where the queue and a foreign insertion meet in the same gap, **the queue's text goes first**. A replacement keeps the place of what it replaces, on both sides: what others inserted directly before a word that the queue replaces stays before it, as in the ledger ([S2](2-s2.md) §2.2: `bc → Z` in `LXbcYR` gives `LXZYR`). Text the queue deletes stays deleted, except for what others inserted inside it, which survives.
6. With nothing in flight, a change is shown when it arrives, by the same steps 4 and 5.

**Why wait.** Suppose the text is `ab`, the user inserts `X` between the two, and someone else inserts `Y` in the same place. The ledger orders `X` and `Y` by its CRDT, and for concurrent inserts in one gap that can depend on their `OpId`s. In host-signed mode the client learns its own `OpId` only from the receipt. So nobody on the client can know whether `aXYb` or `aYXb` is right. An editor that shows `Y` at once must guess, and after a wrong guess the text moves under the caret. Waiting costs one round trip of delay for other people's changes, and only while the user is typing.

### Why nothing moves

Assumptions, for Deve's host:

- **(A1)** `S` is the visible text of the version `B` that the edit was submitted against.
- **(A2)** The ledger's text satisfies the strong list specification: there is one total order `<` on all characters ever inserted, the same for every version, and each version's text is its visible characters in that order. This is Definition 7 of Attiya et al., and Theorem 1 of the Fugue paper for FugueMax, the ledger's algorithm ([1a-semantics](1a-semantics.md)). Those theorems have inserts and deletes only. Undo and redo do not disturb it here: they change visibility, and "undo never moves a character", because the tree "depends only on the inserts and their origins" ([1b-undo](1b-undo.md) §3.1).
- **(A3)** The edit's ops have the heads of `B` as parents, whatever else the host has admitted by then ([S2](2-s2.md) §2.2, which keeps "positions read in `B`" under `--merge` too). So the version `B ∪ E`, with `E` the edit's ops, has exactly the text `S∘P` that is on screen.

**Claim 1.** Let `T` be the text of any later version `C ⊇ B ∪ E`. Then the step from `S∘P` to `T` only deletes characters and inserts characters. No two characters that are visible before and after change their order.

*Proof.* By (A3), `S∘P` is the text of the version `B ∪ E`. By (A2), both texts list their visible characters in the same order `<`. So the characters visible in both appear in the same order in both. The step deletes those visible only before, and inserts those visible only after. ∎

Three consequences:

- It holds for **any** later version, not only the edit's own commit. So the answer may include foreign ops that the commit woke, and later commits, even ones that delete part of the user's text.
- A character can come back when someone undoes a deletion. The step then inserts it, in its old place.
- It needs the identity of the user's own characters in `T`, which is what `own` gives. Without labels, equal text could be matched wrongly.

**Claim 2.** The queue needs no correction later. *Proof.* When the queue is carried over the step, no version contains it, so any placement is consistent with the ledger. Rule 5 picks one. The queue is then submitted against the new revision with exactly the positions shown, and Claim 1 applies to it in turn. ∎

**Claim 3 (the caret).** Let the caret split the view into the characters `L` before it and `R` after it. After a step, every surviving character of `L` is before the caret and every surviving character of `R` after it. *Proof.* The step keeps the order of the survivors, and the position map below puts the caret between the last survivor of `L` and the first survivor of `R`. ∎ The one exception is the move to a grapheme boundary below. "The caret does not jump" means this claim.

**What is not covered.** A host without (A2), such as one that transforms positions itself, may reorder text. The correction is still total: the text becomes the host's text, and an own character found out of order is treated as foreign.

### How the step is computed

Both `S∘P` and `T` are written as lists of pieces over `S`: "keep this range of `S`", "own scalars `[i, j)`", "foreign text". The step is one walk along both lists: what is common stays, the rest is deleted or inserted. The cost is linear in the number of pieces, never in the length of the document.

An own piece is treated as foreign when its label is missing, out of range, repeated, out of order, or names other text than the edit inserted. All but the first are defects of the host and are reported as such. These cases are **not** defects, and tests hold them: a commit that wakes foreign ops, later commits included in the answer, own text partly deleted, and text restored by an undo.

### Positions

A gap is the place between two kept characters. In a step, a gap can lose a deleted run `[a, b)` and receive inserted text. A position `p` with `a ≤ p ≤ b` goes to one of the two sides of the inserted text:

| Position | Side |
|---|---|
| The caret (an empty selection), and a pending plain insertion | before it; but after it when `a < b` and `p = b`, so a caret behind a replaced word stays behind the new word |
| A pending replacement, by the start of what it replaces | after it (rule 5) |
| The start of a selection | after it |
| The end of a selection | before it |

So **text that someone inserts at the edge of a selection stays outside it**, and typing over a selection never deletes foreign text that arrived at its edge. If the start then lies behind the end, the selection collapses to the caret's place.

**Grapheme boundaries.** Positions are scalars, so a foreign change can leave a position inside a cluster: the caret is behind `e`, and someone inserts a combining accent there. After every step a caret inside a cluster moves **forward** to its end, so that it stays behind what the user typed. A selection's start moves back and its end forward, so that it never covers half a cluster. Local commands move and delete by clusters and never create such a position.

### Liveness

While an edit is in flight, other people's changes wait. A host that never answers would freeze them on screen, so the host must bound the time (duty 2). For Deve's adapter the bound is the connection: a command never waits in the host ([S2](2-s2.md) §1.5), and a lost connection makes the document read-only and brings no changes to hold. All three ends release the held changes. `H` is one composed change set, and its size is that of the text it inserts.

On a slow link, other people's changes show once per round trip while the user types without pause.

## Batches

**One request per batch, not per key.** A batch is one adjacent insertion, or one adjacent deletion, or the splices of one command. An insertion and a deletion are never joined, so that the history keeps every character that was typed (D2). The open batch closes:

- when the next edit does not continue it, or is of the other kind;
- when the caret moves, on any command, on undo and redo, and when the window loses the focus;
- after a pause of 500 ms;
- when it would pass the host's limit;
- when it is one second old and nothing is in flight. While something is in flight it can only wait, so it keeps growing.

**One step per action.** A new step begins for each of these reasons except age and size. So a sentence typed without a pause is one step and may be several edits.

**What a crash can lose** is the open batch and the queue: about one second of typing plus one round trip. In remote mode this text has not reached the outbox, so D26 as narrowed by D30 does not protect it (owner question 5).

The two numbers are a proposal. 500 ms is CodeMirror's default for the same decision ([`newGroupDelay`](https://github.com/codemirror/commands/blob/main/src/history.ts)). They are configuration, not part of the contract.

## Undo and redo

They are ledger operations (D30): an undo is an op by its author, and takes back one intent of that author, wherever others have edited since. So the editor does not compute the result.

- **Undo** closes the open batch and queues `Undo(step)` behind it. Everything typed is submitted first, so the undo's base contains every edit of its step.
- **Nothing changes on screen until the answer.** The answer is an ordinary change set. If the user typed on meanwhile, that text is carried over it.
- **The editor keeps two lists,** of steps to undo and of undos to redo. A new edit clears the second. After a redo, its step can be undone again. An answer that changed nothing is accepted: the entry is used up, and the shell may say so.
- **A step that became a draft** leaves the list. So does a step whose undo was refused.
- **After its own undo or redo, the caret goes to the end of the last change,** unless the user has typed or moved it since.
- **The lists begin empty** when a document is opened. Undoing older work belongs to the history view, which can name intents.

## Everything that can go wrong

| Event | What the editor does | What the user sees |
|---|---|---|
| **A gap:** `from` is not the head, a length does not match, a position is out of range | Emits `Resync` once, ignores changes until a snapshot, submits nothing. Typing goes on into the queue. An answer it ignored is repeated by the snapshot's `in_flight`. | Nothing, or a short delay for others' changes |
| **A snapshot after a gap, a reset or a reconnect** | Compares it with `S`: the common beginning and end are kept, the middle is replaced. An own run is never matched with old text. The result is treated like any change set, and held like one when the edit in flight is `NotIncluded`. | Others' changes at once. A caret inside the replaced middle goes to its edge. |
| **The connection is lost:** `Paused` | Refuses new input. The open batch closes. The edit in flight and the queue stay in the view, marked as unsent. | Read-only, with the unsent text in place (ADR 0024) |
| **It comes back:** `ReadWrite` | The host first settles the edit in flight, then sends changes or a snapshot. The queue goes on. | The mark disappears |
| **Permission revoked, document in the trash, an old version:** `ReadOnly` | Refuses new input. The queue becomes a draft. An edit in flight still waits for its own end. | Read-only, with the draft |
| **The document is gone or the host stopped for good:** `Closed` | Everything pending becomes a draft. An edit in flight is marked as perhaps committed. The text stays readable. No more requests. | The text, the drafts, the reason |
| **An answer for an edit that is not in flight,** or labels that make no sense | Never panics. Reports a defect, takes the text, and asks for a snapshot if the revisions do not fit. | Nothing |

Whether to ask before closing a window with pending text or a draft is the shell's business (ADR 0024). The editor says whether there is any.

## Cost

With `n` the length of the document, `k` the pieces of a change set, `q` the pieces pending:

| Event | Work | Allocations |
|---|---|---|
| A key | O(log n) in the rope | the nodes on one path, and now and then the batch's text growing |
| A submission | O(q) | the splices and their text |
| A change set | O(k + q) for the algebra, O((k + q) log n) in the rope | proportional to the same |
| A snapshot | O(n), once | the text |
| A frame | nothing: the renderer reads the chunks it shows from the view | — |

No call takes or returns the whole text except a snapshot. Tests count allocations at two document sizes. No time is measured before acceptance (D68).

`S` and the view are two ropes that share nodes. After an answer the view is made again from a clone of `S`, so copies do not pile up.

## Deve's adapter

It lives outside this crate and maps the interface to `deve-protocol`. This section checks that today's methods are enough ([wire document](2-p6-wire.md)). One adapter serves one open document.

| Interface | Protocol |
|---|---|
| `Revision` | A counter. The adapter keeps the version's heads and cursor for the editor's head and for the base in flight. |
| `Snapshot` | `stream.open` on the document: `snapshot.begin`, `.part`, `.end`. For a version of more than 64 heads, `frontier.heads` first, as the wire already requires before installing. |
| `Changed` | `stream.part` and `commit.end`: one per commit. The wire's changes are already sequential and in scalars. |
| `Submit` with splices | `doc.edit` with `input: splices` and **`merge: true`**; with a wide base, as a multipart write |
| `Submit` with `Undo` | `undo.intent` with the session's author and the step's `IntentId` |
| `Submit` with `Redo` | `redo.ops` with the undo's `OpId`s from its receipt |
| `StepId` | One random `IntentId` per step, drawn by the adapter |
| `EditId` | One `RequestId`, drawn by the adapter. The encoded request is kept until the edit ends. |
| `Refused` | A receipt with `rejected`, always `Then::Draft` |
| `Paused`, `Closed` | The connection's state. The outbox and its retries are ADR 0024's. |

**Finding its own commit.** A write's answer and the pushes of its commit come "in no fixed order", and before the receipt a client in host-signed mode cannot tell its own commit from another. So, from sending a request until its receipt, the adapter keeps arriving commits staged. After the receipt it passes them on in order. Its own commit is the first one whose version has one of the receipt's ops among its heads: nothing can have been built on them before. The heads are always known when a commit is installed. This also finds an edit that only deletes, for which the wire's `delete` names no op. The receipt needs no stream credit, so staging cannot block it.

**Labels.** An `insert` change names its op and offset. The host builds the splices last to first, a deletion before its insertion and long texts in chunks ([S2](2-s2.md) §2.2), and the receipt lists the ops in the order they were built. So the adapter can compute each op's place in the edit's text. For typing it is one op.

**Resend.** After a lost connection the adapter sends the same bytes again, or asks `request.status`. `unknown` there means that the host has no record: the adapter sends the same bytes again, and does not report `Unknown`. It reports `Unknown` only when it must give up, for example on `RequestConflict`, or when the user abandons the edit.

**After a reset.** The adapter settles the edit in flight by a resend, opens a new stream, and asks `view.inclusion` for the receipt's ops at the snapshot's version. Included: it labels them from the snapshot's runs. Committed after: `NotIncluded`, and the commit follows in the stream.

**An earlier process's outbox** is settled before the document opens, so the editor never overlays it.

**`merge: true`.** With `merge: false` the host refuses an edit when someone else changed the text beside it ([S2](2-s2.md) §2.2), so two people typing at the end of one paragraph would keep refusing each other. That rule protects against a stale command from a tool, which cannot see what it overwrites. A person sees the merged text one round trip later. S2 allows `merge` "for a person, on `doc.edit` only", and D3 says that the sync layer merges and review handles conflicts. In remote mode the device signs the ops itself, and a signed entry has no overlap check at all, so `merge: true` makes the two modes behave the same. The receipt lists the overlaps (D50). The adapter leaves them to the review surface and does not pass them to the editor. If the owner decides against it, the adapter answers `RunBroken` and `GapBroken` with `Then::Rebase`, and the interface stays as it is.

**Device-signed mode** knows its `OpId`s before it sends, so it need not stage. The editor holds the changes either way.

**Missing in the protocol:** nothing that stops the adapter. Two gaps are worth a word when the protocol is next opened:

- No push tells a client that its grant was revoked. It learns it from the refusal of the next edit, whose text becomes a draft. `identity.grants` answers only when asked.
- A document that goes to the trash shows only on the `tree` scope. A client that watches one document must subscribe to the tree as well.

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

- **Two things are called `Revision`.** There it is a label of the text on screen, which the editor counts up at every step. Here it is the host's name for a confirmed text. One of them should get another name, for example `ViewRevision` there.
- **`caret` and `Input.selections` must accept every scalar boundary,** not only legal stops. A foreign change can leave the caret on a place that hidden syntax merges with another, and the editor does not know that. It asks `step` only when the user moves.
- **The text exists twice in a client:** as the editor's rope, whose two versions share nodes, and as the renderer's one string, which comrak needs. Neither can drop its copy: the rope is what makes a key and an answer cheap.
- **`Plan`** (its R7) names the revision it was computed for. If the view has moved on since, the editor asks again and does not carry the plan over.

## Tests

Each behaviour has a test and a negative control: a named change to the code that makes it fail. The controls are recorded with the part that lands.

- **The algebra:** property tests against a plain model in which every character has an identity and each operation is a list walk. Generated text mixes ASCII, Han, emoji sequences, combining marks and CR LF. Checked: both orders of two concurrent changes give one text; composing equals applying in turn; the position map is monotone; no kept character changes order.
- **The rule:** a session against a small definitional FugueMax written in the test from [1a-semantics](1a-semantics.md), with several writers, undo and redo, commits that wake others, answers that include later commits, and lost answers. Checked after every event: the view is `S∘P∘Q`; Claims 1 and 3; the caret is at a grapheme boundary; at the end the text is the model's, and no typed character is missing or doubled. The author of the editor writes this reference too, so both can share one misreading. It was compared with the real engines once ([record](#record-e0)). `E5`'s test against the real host closes the gap for good.
- **Two in-memory hosts replay one input stream,** and one of them refuses a write (ADR 0026, proof 1).
- **Allocations** by count, at two document sizes.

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

The rows are written and pass the lint in a copy of the repository that has the two things missing here. They are not in `docs/acceptance/flows.toml` yet: the lint reads work items only from `docs/work/<phase>.md`, so it needs a `docs/work/6a.md` with a heading or table row that begins with `6a`, and `"6a-editor"` in the shared `due` list. Both are the orchestrator's (["What others must decide"](#what-others-must-decide)).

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

## Questions for the owner

Each has a recommendation. The interface is the same whichever way 1, 4, 5 and 7 are decided.

1. **May the editor send `merge: true` with every edit a person types?** *Recommended: yes.* S2 allows it for a person on `doc.edit`, but the CLI guards it with a typed confirmation, so using it for every keystroke is a new use. The reasons are under ["Deve's adapter"](#deves-adapter). Otherwise the adapter answers an overlap with "rebase and send again".
2. **Other people's changes wait while an edit of yours is in flight.** *Recommended: yes.* It costs one round trip of delay while typing, and in return no visible text ever changes its order.
3. **A refused edit takes everything typed after it into one draft.** *Recommended: yes.* The other way leaves fragments of sentences.
4. **The typing batch:** closed by a pause of 500 ms, a caret move, a change between inserting and deleting, any command, or an age of one second. An undo step ends at all of these except the age. *Recommended as a start*, to be revised once it can be tried.
5. **Remote mode: text typed while an answer is outstanding is only in memory** until the next request is signed, so killing the app can lose about a second of typing plus one round trip. *Recommended: accept it for the first version, and decide again with the remote mode's gates.* The way out is known: in device-signed mode an edit can be built on the previous one without waiting, since its `OpId`s are known. Several edits could then be in flight in a row. Claim 1 covers them, but refusals and held changes become more complex.
6. **Undo shows nothing until the ledger answers.** *Recommended: yes.* On a local host the answer takes one commit. A guess could be wrong whenever others edited the same place.
7. **May the tests of `deve-editor` depend on `deve-crdt`?** *Recommended: no, leave it to `E5`.* The brief allows `deve-model` at most. The comparison with the real engines ran once ([record](#record-e0)), and `E5` tests the editor against the whole host, which covers more.

## Open, not blocking

- **Words in Han text.** UAX #29 without a dictionary makes every Han character its own word. The systems' own editors segment with a dictionary. A shell could hand its segmentation in later. `E0` follows UAX #29.
- **Reset without a path.** The comparison of a snapshot with the old text finds one replaced middle. A caret inside it loses its place. The adapter could do better from the snapshot's runs, which name every character.
- **Showing a remote change early.** One that is not in a gap next to the edit in flight could be shown at once without a guess. It is left out until the delay is found to matter.

## Record: `E0`

**Commits:** `5234e6e85`, `f66404498`, `438ad0bd0`.

**What there is.** `Text`, `Pos` and `Byte`, `Selection`, movement by clusters and words, `Changes` with its `Builder`, and three functions on them: `rebase` (carry the queue over a step), `correct` (the step after an answer), `replaced_middle` (the step to a snapshot). The crate offers no session and no host interface. The session of the replay is test code (`tests/replay/session.rs`), so that `E1` starts from the signed text and not from this model.

**What the model leaves to `E1`:** batches (it joins the edits of a step more freely than ["Batches"](#batches) allows), `Settled`, `Access`, `Closed`, the size limit, the refusal of a gap, and the lists of undos and redos.

**Tests, all with fixed seeds:** 32 pass.

| Suite | Tests | Content |
|---|---|---|
| Unit tests | 6 | conversion of positions; clusters and words against the same rules on one string |
| `tests/algebra.rs` | 18 | 10 properties with 3,000 cases each, 8 examples |
| `tests/replay` | 5 | 1,500 random sessions of up to 70 events; 500 more, with a count that each case of the rule occurs at least 20 times; two hosts and one input stream, three tests |
| `tests/allocations.rs` | 3 | a key, the algebra and the movements, in documents of 2,000 and 2,000,000 scalars |

A key in the large document takes at most 12 allocations more than in the small one, and less than 64 KiB. `correct`, `rebase` and `then` allocate exactly the same in both.

**Found by the tests while building:** a selection whose text was all deleted grew to cover foreign text; a queued replacement landed before foreign text that the ledger puts before it. Both are fixed and have an example.

**Negative controls,** each a change in a throwaway copy, 2026-12-24:

| Change | Caught by |
|---|---|
| Others' text first in a shared gap | algebra, two hosts |
| A queued replacement before others' text | algebra, two hosts |
| Own labels ignored | algebra, two hosts, and replay by the assertion of Claim 1 |
| A wrong label not reported | algebra |
| An emptied selection grows to a cluster | algebra |
| The caret stays inside a cluster | algebra, replay |
| Text at the edge of a selection gets selected | algebra |
| A caret behind a replaced word jumps before it | algebra |
| The caret is carried over the host's change and not over the step; the caret keeps its number | replay, by the assertions of Claim 3 |
| The caret goes behind text inserted at it | algebra. Not by the replay: Claim 3 allows both sides. |
| A snapshot without labels | replay |
| A snapshot replaces the whole text | algebra |
| A refused edit leaves no draft | replay, two hosts |
| An unanswered edit is sent again as a new one | replay |
| Held changes stay hidden after a refusal | replay |
| The queue is not carried over a change | replay |
| The second host takes every write | two hosts |
| A key copies the whole text; the correction reads it; a word is looked up in all of it | allocations |
| A cluster ends with its chunk; a word window trusts its cut | unit tests |
| The test ledger breaks sibling ties the other way | **not** by the replay, as expected: the rule holds for any one order. By the comparison below. |

**The test ledger against the real engines, run once, not a standing test** (2026-12-24, seeds `0x6ae0050000` and up, with `deve-crdt` as in this branch's base `4341751f6`): 4,000 random histories with 43,036 ops (30,458 inserts, 8,171 deletes, 2,918 undos, 1,489 redos). The texts of all 47,036 versions are equal to those of `ReferenceText` and of `EgWalkerText`, and 29,751 of them have hidden characters. Four wrong ledgers were each found: ties the other way, no right origins, an undo that hits what it had not seen, a redo that does nothing. It is not a standing test because the crate may not depend on `deve-crdt`, not even for tests, without a decision (owner question 7).

**Ran:** the six [acceptance commands](#acceptance-commands), all without findings. The dependency tree names no other Deve crate and no `redb`.

**Not run:** the workspace gates (the orchestrator's) with their Linux clippy, the tests on Linux, wasm or iOS (the last two were only checked by the compiler), and anything against a real host.
