//! Batches, steps, limits and the clock: what the editor does by itself.

use crate::session::{
    AGE, BACKUP_AFTER, Life, PAUSE, SNAPSHOT_WITHIN, Session, paused, read_only, read_write, start,
};
use crate::two_hosts::Memory;
use deve_editor::{
    Action, Answer, Changes, Code, Confirmed, Editor, Half, HostEvent, InputError, Kept, Names,
    Pos, Reason, Request, Revision, Selection, Splice, Start, StepId, Swap, Then,
};

/// An editor and a host that answers when it is told to.
struct Pair {
    session: Session,
    host: Memory,
}

impl Pair {
    fn new(text: &str) -> Self {
        Self::with(text, |_| {})
    }

    fn with(text: &str, change: impl FnOnce(&mut Start)) -> Self {
        let host = Memory::new(text, None);
        let mut start = start(&host.file, 0);
        change(&mut start);
        let session = Session::try_open(start, 0).unwrap();
        Self { session, host }
    }

    fn type_at(&mut self, now: u64, text: &str) {
        self.session.tick(now);
        self.session.replace(text, true);
        self.session.check();
    }

    /// The host does what is in flight. Undos do nothing here.
    fn answer_one(&mut self) -> Option<(StepId, String)> {
        let submission = self.session.sent.pop_front()?;
        let (event, text) = match &submission.action {
            Action::Splices(splices) => {
                let texts = splices.iter().map(|splice| match splice.len {
                    0 => splice.text.clone(),
                    gone => format!("-{gone}{}", splice.text),
                });
                let texts: Vec<_> = texts.collect();
                (self.host.write(&submission), texts.join(","))
            }
            Action::Undo(step) => (nothing(&self.session), format!("undo {}", step.0)),
            Action::Redo(step) => (nothing(&self.session), format!("redo {}", step.0)),
        };
        self.session.take(event);
        self.session.check();
        Some((submission.step, text))
    }

    /// Until nothing leaves any more: the step of each edit, and what it does.
    fn answer(&mut self) -> Vec<(StepId, String)> {
        std::iter::from_fn(|| self.answer_one()).collect()
    }
}

/// The edit in flight changed nothing.
fn nothing(session: &Session) -> HostEvent {
    let revision = session.editor.revisions().1;
    let answer = Answer {
        edit: session.in_flight().unwrap(),
        names: Vec::new(),
        place: None,
    };
    HostEvent::Changed {
        from: revision,
        to: revision,
        changes: Changes::identity(session.editor.confirmed().text().len()),
        answer: Some(answer),
    }
}

fn select(session: &mut Session, from: u32, to: u32) {
    session.select(Selection {
        anchor: Pos(from),
        head: Pos(to),
    });
}

// Batches and steps.

#[test]
fn a_pause_ends_the_batch_and_the_step() {
    let mut pair = Pair::new("");
    pair.type_at(0, "a");
    pair.type_at(PAUSE - 1, "b");
    assert_eq!(pair.session.editor.next_call(), Some(2 * PAUSE - 1));
    pair.session.tick(2 * PAUSE - 2);
    assert_eq!(pair.session.life(), Life::Queued);
    pair.session.tick(2 * PAUSE - 1);
    let first = pair.answer();
    assert_eq!(first[0].1, "ab");
    pair.type_at(2 * PAUSE, "c");
    let step = pair.session.editor.pending().last().unwrap().step;
    assert_ne!(step, first[0].0, "a new step");
}

/// Typing without a pause leaves every `AGE`, all of it in one step.
#[test]
fn an_old_batch_leaves_and_the_step_goes_on() {
    let mut pair = Pair::new("");
    let mut sent = Vec::new();
    for now in 0..3 * AGE {
        pair.type_at(now, "x");
        sent.extend(pair.session.sent.iter().map(|sent| (now, sent.step)));
        pair.answer();
    }
    let step = sent[0].1;
    assert_eq!(sent, [(AGE, step), (2 * AGE, step)]);
}

/// Behind an edit in flight, and while nothing can leave, a batch goes on
/// growing however old it is.
#[test]
fn a_batch_that_cannot_leave_goes_on_growing() {
    let mut pair = Pair::new("");
    pair.type_at(0, "a");
    for now in PAUSE..PAUSE + 5 * AGE {
        pair.type_at(now, "x");
    }
    assert_eq!(pair.session.editor.pending().count(), 2);
    assert_eq!(pair.answer_one().unwrap().1, "a");
    // As soon as it can leave, it is old enough.
    assert_eq!(pair.session.life(), Life::InFlight);
    pair.type_at(pair.session.now, "y");
    assert_eq!(pair.session.editor.pending().count(), 2);
}

#[test]
fn other_kinds_and_places_are_other_edits() {
    let mut pair = Pair::new("one two");
    select(&mut pair.session, 7, 7);
    pair.type_at(0, "a");
    pair.type_at(0, "b");
    // Backspace is another kind.
    pair.session
        .call(|editor, now| editor.delete(now, Pos(8), Pos(9)))
        .unwrap();
    pair.session
        .call(|editor, now| editor.delete(now, Pos(7), Pos(8)))
        .unwrap();
    // The caret moves, and a selection that stays the same does not.
    pair.type_at(0, "c");
    select(&mut pair.session, 8, 8);
    pair.type_at(0, "d");
    select(&mut pair.session, 0, 0);
    pair.type_at(0, "e");
    // A command, with two places.
    let at = |at, text: &str| Splice {
        at: Pos(at),
        len: 0,
        text: text.into(),
    };
    let splices = [at(0, "("), at(4, ")")];
    let caret = Selection::caret(Pos(5));
    pair.session
        .call(|editor, now| editor.edit(now, &splices, caret))
        .unwrap();
    pair.type_at(0, "f");
    pair.session.call(Editor::end_step);
    let (mut steps, texts): (Vec<_>, Vec<_>) = pair.answer().into_iter().unzip();
    assert_eq!(texts, ["ab", "-2", "cd", "e", "(,)", "f"]);
    let count = steps.len();
    steps.dedup();
    assert_eq!(steps.len(), count, "each is a step");
    assert_eq!(pair.session.view(), pair.host.text());
}

#[test]
fn a_batch_ends_when_nothing_can_be_typed() {
    let mut pair = Pair::new("");
    pair.type_at(0, "a");
    pair.session.take(paused());
    assert_eq!(pair.session.editor.next_call(), Some(BACKUP_AFTER));
    pair.type_at(1, "b");
    let closed = pair.session.editor.pending().count();
    assert_eq!(closed, 2, "the pause closed the batch");
    pair.session.take(read_write());
    assert_eq!(pair.session.life(), Life::InFlight);
}

// Limits.

#[test]
fn a_long_text_is_refused_as_a_whole() {
    let mut pair = Pair::with("ab", |start| {
        start.max_edit = 6;
        start.max_pending = 10;
    });
    let insert = |pair: &mut Pair, text: &str| {
        let insert = |editor: &mut Editor, now| editor.insert(now, text);
        pair.session.call(insert).map(|_| ())
    };
    assert_eq!(insert(&mut pair, "1234567"), Err(InputError::TooLarge));
    assert_eq!(pair.session.view(), "ab");
    // Three bytes a letter. The third does not fit into the batch.
    for letter in ["字", "字"] {
        assert_eq!(insert(&mut pair, letter), Ok(()));
    }
    assert_eq!(pair.session.editor.pending().count(), 1);
    assert_eq!(insert(&mut pair, "字"), Ok(()));
    assert_eq!(pair.session.editor.pending().count(), 2);
    assert_eq!(pair.session.sent.len(), 1, "the full batch leaves");
    assert_eq!(insert(&mut pair, "字"), Err(InputError::Full));
    assert_eq!(insert(&mut pair, "1"), Ok(()));
    // A deletion always fits. It is what helps.
    let delete = |editor: &mut Editor, now| editor.delete(now, Pos(0), Pos(1));
    assert!(pair.session.call(delete).is_ok());
    // Text in a draft counts too.
    pair.session.give_up();
    assert_eq!(insert(&mut pair, "字"), Err(InputError::Full));
    pair.session.discard(0, Half::Perhaps);
    assert_eq!(insert(&mut pair, "字"), Ok(()));
}

/// The parts of one step that the size cut are still one step.
#[test]
fn the_size_does_not_end_a_step() {
    let mut pair = Pair::with("", |start| start.max_edit = 2);
    for _ in 0..3 {
        pair.type_at(0, "xy");
    }
    let pending = pair.session.editor.pending();
    let steps: Vec<_> = pending.map(|edit| edit.step).collect();
    assert_eq!(steps, [steps[0]; 3]);
}

#[test]
fn input_is_refused_and_nothing_changes() {
    let mut pair = Pair::new("ab");
    let text = |text: &str| Splice {
        at: Pos(1),
        len: 0,
        text: text.into(),
    };
    let caret = Selection::caret(Pos(0));
    let session = &mut pair.session;
    let mut outside = text("x");
    outside.at = Pos(3);
    let edit = |editor: &mut Editor, now| editor.edit(now, &[outside.clone()], caret);
    assert!(matches!(session.call(edit), Err(InputError::Change(_))));
    let backwards = |editor: &mut Editor, now| editor.delete(now, Pos(2), Pos(1));
    assert!(matches!(
        session.call(backwards),
        Err(InputError::Change(_))
    ));
    let put_in = |editor: &mut Editor, now| editor.put_in(now, 0);
    assert_eq!(session.call(put_in), Err(InputError::NoDraft));

    session.take(read_only());
    let insert = |editor: &mut Editor, now| editor.insert(now, "x");
    assert_eq!(session.call(insert), Err(InputError::ReadOnly));
    assert_eq!(session.call(Editor::undo), Err(InputError::ReadOnly));
    let code = Code::from("gone");
    session.take(HostEvent::Closed { code: code.clone() });
    assert_eq!(session.call(insert), Err(InputError::Closed));
    assert_eq!(session.editor.closed(), Some(&Reason::Closed(code)));
    assert_eq!(session.view(), "ab");
    assert_eq!(session.requests, []);
    assert_eq!(session.editor.version(), 0);
}

// The clock.

/// The editor says when it must be called, and needs no other call.
#[test]
fn the_next_call_is_enough() {
    let mut pair = Pair::new("");
    assert_eq!(pair.session.editor.next_call(), None);
    pair.type_at(0, "a");
    assert_eq!(pair.session.editor.next_call(), Some(PAUSE));
    pair.session.tick(PAUSE);
    assert_eq!(pair.session.life(), Life::InFlight);
    // Only the backup is left.
    assert_eq!(pair.session.editor.next_call(), Some(BACKUP_AFTER));
    pair.session.tick(BACKUP_AFTER);
    assert_eq!(backups(&mut pair.session), [1]);
    assert_eq!(pair.session.editor.next_call(), None);
    // A gap, and a pause in it.
    let from = Revision(9);
    pair.session.take(HostEvent::Changed {
        from,
        to: from,
        changes: Changes::identity(0),
        answer: None,
    });
    let end = BACKUP_AFTER + SNAPSHOT_WITHIN;
    assert_eq!(pair.session.editor.next_call(), Some(end));
    pair.session.tick(end - 1);
    pair.session.take(paused());
    assert_eq!(pair.session.editor.next_call(), None);
    pair.session.tick(10 * end);
    pair.session.take(read_write());
    assert_eq!(pair.session.editor.next_call(), Some(10 * end + 1));
    pair.session.tick(10 * end + 1);
    assert_eq!(pair.session.editor.closed(), Some(&Reason::NoSnapshot));
    assert_eq!(pair.session.editor.next_call(), None);
}

// Backups.

/// How many texts each backup since the last call has.
fn backups(session: &mut Session) -> Vec<usize> {
    let requests = std::mem::take(&mut session.requests).into_iter();
    let backups = requests.filter_map(|request| match request {
        Request::Backup(kept) => Some(kept.len()),
        _ => None,
    });
    backups.collect()
}

/// An edit that is typed and answered at once is never written.
#[test]
fn a_quick_answer_needs_no_backup() {
    let mut pair = Pair::new("");
    for now in (0..5 * BACKUP_AFTER).step_by(PAUSE as usize + 1) {
        pair.type_at(now, "a");
        pair.session.tick(now + PAUSE);
        pair.answer();
        assert_eq!(pair.session.life(), Life::Idle);
    }
    assert_eq!(backups(&mut pair.session), [0; 0]);
}

/// A slow answer: the text is written once, and once more when it is done.
#[test]
fn a_backup_goes_when_its_text_is_done() {
    let mut pair = Pair::new("");
    pair.type_at(0, "a");
    pair.session.tick(BACKUP_AFTER);
    pair.session.tick(5 * BACKUP_AFTER);
    assert_eq!(backups(&mut pair.session), [1]);
    pair.answer();
    pair.session.tick(6 * BACKUP_AFTER);
    pair.session.tick(9 * BACKUP_AFTER);
    assert_eq!(backups(&mut pair.session), [0]);
}

#[test]
fn a_host_without_backups_is_not_asked_for_any() {
    let mut pair = Pair::with("", |start| start.backups = false);
    pair.type_at(0, "a");
    pair.session.tick(9 * BACKUP_AFTER);
    pair.session.give_up();
    pair.session.put_back(0, Half::Perhaps);
    pair.session.tick(20 * BACKUP_AFTER);
    assert_eq!(backups(&mut pair.session), [0; 0]);
    assert_eq!(pair.session.editor.next_call(), None);
    // The shell can still ask before it closes the window.
    assert_eq!(pair.session.editor.backup().len(), 1);
}

/// The numbers of another session mean nothing here.
#[test]
fn an_earlier_text_has_no_number() {
    let host = Memory::new("", None);
    let kept = |edit, come: &str| Kept {
        edit,
        perhaps: false,
        words: vec![Swap {
            gone: String::new(),
            come: come.into(),
        }],
    };
    let mut start = start(&host.file, 0);
    start.earlier = vec![kept(Some(deve_editor::EditId(1)), "a"), kept(None, "b")];
    let mut session = Session::try_open(start, 0).unwrap();
    assert!(session.editor.earlier().iter().all(|k| k.edit.is_none()));
    let discard = |editor: &mut Editor, now| editor.discard_earlier(now, 0);
    session.call(discard).unwrap();
    assert_eq!(backups(&mut session), [1]);
    session.put_in(0);
    assert_eq!(session.view(), "b");
    assert!(session.editor.earlier().is_empty());
}

// Undo and redo.

#[test]
fn undos_go_back_and_redos_come_forward() {
    let mut pair = Pair::new("");
    for text in ["a", "b", "c"] {
        pair.type_at(0, text);
        pair.session.call(Editor::end_step);
    }
    let steps: Vec<_> = pair.answer();
    assert_eq!(steps.len(), 3);
    // Two undos, one redo, one undo.
    assert!(pair.session.undo() && pair.session.undo());
    assert!(pair.session.redo());
    assert!(pair.session.undo());
    let texts: Vec<_> = pair.answer();
    let [_, second, third] = [steps[0].0, steps[1].0, steps[2].0].map(|step| step.0);
    let redone = texts[1].0.0;
    assert_eq!(
        texts.iter().map(|sent| sent.1.clone()).collect::<Vec<_>>(),
        [
            format!("undo {third}"),
            format!("undo {second}"),
            format!("redo {redone}"),
            format!("undo {second}"),
        ]
    );
    // A new text ends the redos.
    assert!(pair.session.editor.can_redo());
    pair.session.replace("d", false);
    assert!(!pair.session.editor.can_redo() && !pair.session.redo());
    assert!(pair.session.editor.lost_undos().is_empty());
}

/// An undo that the host refuses is used up. One that got lost can be tried
/// again.
#[test]
fn a_lost_undo_can_be_tried_again() {
    let mut pair = Pair::new("");
    pair.type_at(0, "a");
    pair.session.call(Editor::end_step);
    pair.answer();
    pair.session.undo();
    let (edit, code) = (pair.session.in_flight().unwrap(), Code::from("lost"));
    let unknown = HostEvent::Unknown {
        edit,
        code: code.clone(),
    };
    pair.session.take(unknown);
    let lost = pair.session.editor.lost_undos();
    assert_eq!(lost, [Reason::Unknown(code.clone())]);
    assert!(pair.session.editor.can_undo());
    pair.session.undo();
    let (edit, then) = (pair.session.in_flight().unwrap(), Then::Draft);
    let refused = HostEvent::Refused {
        edit,
        code: code.clone(),
        then,
    };
    pair.session.take(refused);
    assert_eq!(pair.session.editor.lost_undos(), [Reason::Refused(code)]);
    assert!(!pair.session.editor.can_undo());
    assert!(pair.session.drafts().is_empty());
}

// The rest of the interface.

/// After the end the user can still select, copy and discard. Nothing else
/// happens, and the last screen stays.
#[test]
fn nothing_changes_the_last_screen() {
    let mut pair = Pair::new("ab");
    pair.type_at(0, "x");
    pair.session.call(Editor::end_step);
    pair.type_at(0, "y");
    let code = Code::from("gone");
    pair.session.take(HostEvent::Closed { code });
    pair.session.requests.clear();
    let version = pair.session.editor.version();
    pair.session.give_up();
    pair.session.take(read_only());
    pair.session.take(pair.host.other(0, "z"));
    pair.session.tick(100 * SNAPSHOT_WITHIN);
    select(&mut pair.session, 0, 2);
    assert_eq!(pair.session.view(), "xyab");
    assert_eq!(pair.session.editor.version(), version);
    assert_eq!(pair.session.requests, []);
    let id = pair.session.drafts()[0].id();
    let put_back = |editor: &mut Editor, now| editor.put_back(now, id, Half::Rest);
    assert_eq!(pair.session.call(put_back), Err(InputError::Closed));
    pair.session.discard(0, Half::Rest);
    pair.session.discard(0, Half::Perhaps);
    assert_eq!(pair.session.view(), "xyab");
    assert_eq!(backups(&mut pair.session), [1, 0]);
}

/// Where the shell marks the text that is not in the document.
#[test]
fn pending_text_has_its_places() {
    let mut pair = Pair::new("one two three");
    select(&mut pair.session, 4, 7);
    pair.type_at(0, "2!");
    select(&mut pair.session, 0, 0);
    pair.type_at(0, "«");
    let ranges = pair.session.editor.pending_text();
    assert_eq!(ranges, [Pos(0)..Pos(1), Pos(5)..Pos(7)]);
    assert_eq!(pair.session.view(), "«one 2! three");
}

/// No end of the selection is ever inside a cluster.
#[test]
fn a_selection_has_whole_clusters() {
    // `e` with an accent is one cluster of two scalars.
    let text = "ae\u{301}b";
    let mut pair = Pair::new(text);
    let mut ends = |anchor, head| {
        select(&mut pair.session, anchor, head);
        let selection = pair.session.editor.selection();
        (selection.anchor.0, selection.head.0)
    };
    assert_eq!(ends(2, 2), (3, 3));
    assert_eq!(ends(2, 4), (1, 4));
    assert_eq!(ends(4, 2), (4, 1));
    assert_eq!(ends(0, 9), (0, 4));
}

#[test]
fn a_text_and_its_names_must_fit() {
    let text = "ab".try_into().unwrap();
    let names = Names::new([]).unwrap();
    let start = Start::new(Revision(0), text, names);
    assert!(Editor::open(start, 0).is_err());
    // A snapshot too, and that is the end.
    let mut pair = Pair::new("ab");
    pair.type_at(0, "x");
    let file: &Confirmed = &pair.host.file;
    let event = HostEvent::Snapshot {
        revision: Revision(1),
        text: file.text().clone(),
        names: Names::new([]).unwrap(),
        answer: None,
    };
    pair.session.take(event);
    pair.session.check();
    let closed = pair.session.editor.closed();
    assert!(matches!(closed, Some(Reason::BadSnapshot(_))));
    assert_eq!(pair.session.view(), "xab");
    assert_eq!(pair.session.drafts().len(), 1);
}
