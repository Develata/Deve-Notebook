//! Batches, steps, limits and the clock: what the editor does by itself.

use crate::life::snapshot;
use crate::session::{
    AGE, BACKUP_AFTER, Life, PAUSE, SNAPSHOT_WITHIN, Session, paused, read_only, read_write, start,
};
use crate::two_hosts::Memory;
use deve_editor::{
    Action, Answer, ChangeError, Changes, Code, Confirmed, Editor, Half, HostEvent, InputError,
    Kept, Names, Pos, Reason, Request, Revision, Selection, Splice, Start, StepId, Swap, Then,
};

/// An editor and a host that answers when it is told to.
pub struct Pair {
    pub session: Session,
    pub host: Memory,
}

impl Pair {
    pub fn new(text: &str) -> Self {
        Self::with(text, |_| {})
    }

    pub fn with(text: &str, change: impl FnOnce(&mut Start)) -> Self {
        let host = Memory::new(text, None);
        let mut start = start(&host.file, 0);
        change(&mut start);
        let session = Session::try_open(start, 0).unwrap();
        Self { session, host }
    }

    pub fn type_at(&mut self, now: u64, text: &str) {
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
    pub fn answer(&mut self) -> Vec<(StepId, String)> {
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

/// A batch is over at its time, also if the next key is the first call after
/// it.
#[test]
fn a_late_key_is_in_the_next_batch() {
    let mut pair = Pair::new("");
    for now in [0, 4, 8, AGE] {
        pair.session.now = now;
        pair.session.replace("x", true);
        pair.session.check();
    }
    pair.session.call(Editor::end_step);
    let (steps, texts): (Vec<_>, Vec<_>) = pair.answer().into_iter().unzip();
    assert_eq!(texts, ["xxx", "x"]);
    assert_eq!(steps[0], steps[1]);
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

/// An answer comes, and the next edit leaves. The open batch behind it still
/// has to wait. If it closed for its age, each answer would find a new edit
/// behind the old ones, and a slow link would never catch up.
#[test]
fn a_batch_behind_a_queued_edit_goes_on_growing() {
    let mut pair = Pair::new("");
    pair.type_at(0, "a");
    pair.type_at(PAUSE, "b");
    pair.type_at(2 * PAUSE, "c");
    for now in 2 * PAUSE..2 * PAUSE + 2 * AGE {
        pair.type_at(now, "x");
    }
    assert_eq!(pair.session.editor.pending().count(), 3);
    assert_eq!(pair.answer_one().unwrap().1, "a");
    pair.type_at(pair.session.now, "y");
    assert_eq!(pair.session.editor.pending().count(), 2);
    assert_eq!(pair.answer_one().unwrap().1, "b");
    let last = pair.answer_one().unwrap().1;
    assert!(last.starts_with('c') && last.ends_with('y'), "{last}");
}

/// The same, but others have done the queued edit. So the batch is the next one
/// after all, and old enough to leave at once.
#[test]
fn a_batch_behind_an_edit_that_is_done_leaves() {
    let mut pair = Pair::new("z");
    select(&mut pair.session, 0, 0);
    pair.type_at(0, "a");
    pair.session.call(Editor::end_step);
    let delete = |editor: &mut Editor, now| editor.delete(now, Pos(1), Pos(2));
    pair.session.call(delete).unwrap();
    for now in 0..=AGE {
        pair.type_at(now, "x");
    }
    assert_eq!(pair.session.editor.pending().count(), 3);
    let others = pair.host.file("");
    pair.session.take(others);
    // The host carries the edit over their change.
    let mut submission = pair.session.sent.pop_front().unwrap();
    submission.base = Revision(pair.host.revision);
    let answer = pair.host.write(&submission);
    pair.session.take(answer);
    pair.session.check();
    assert_eq!(pair.session.life(), Life::InFlight);
    assert_eq!(pair.session.editor.pending().count(), 1);
    assert_eq!(pair.session.view(), format!("a{}", "x".repeat(11)));
}

/// The old batch is refused inside a gap, so it waits in the queue again while
/// the user types on. The next key does not go into it.
#[test]
fn a_refused_batch_does_not_grow() {
    let mut pair = Pair::new("");
    for now in 0..AGE {
        pair.type_at(now, "x");
    }
    pair.session.tick(AGE);
    let edit = pair.session.in_flight().unwrap();
    let step = pair.session.sent[0].step;
    pair.session.take(HostEvent::Changed {
        from: Revision(7),
        to: Revision(8),
        changes: Changes::identity(0),
        answer: None,
    });
    assert!(pair.session.editor.waits_for_snapshot());
    let (code, then) = (Code::from("no"), Then::Again);
    pair.session.take(HostEvent::Refused { edit, code, then });
    assert_eq!(pair.session.life(), Life::Queued);
    pair.type_at(AGE + 1, "y");
    let pending = pair.session.editor.pending();
    let pending = pending.map(|edit| (edit.step, edit.changes.unwrap().inserted_len()));
    let old = AGE as u32;
    assert_eq!(pending.collect::<Vec<_>>(), [(step, old), (step, 1)]);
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

/// A deletion goes on with the last one only where the caret is.
#[test]
fn a_deletion_at_another_place_is_another_step() {
    let mut pair = Pair::new("abcdefgh");
    select(&mut pair.session, 5, 5);
    // Backspace, the other key, and a place where the caret is not.
    for (from, to) in [(4, 5), (4, 5), (0, 1)] {
        let delete = |editor: &mut Editor, now| editor.delete(now, Pos(from), Pos(to));
        pair.session.call(delete).unwrap();
        pair.session.check();
    }
    pair.session.call(Editor::end_step);
    let (steps, texts): (Vec<_>, Vec<_>) = pair.answer().into_iter().unzip();
    assert_eq!(texts, ["-2", "-1"]);
    assert_ne!(steps[0], steps[1]);
    assert_eq!(pair.host.text(), "bcdgh");
}

/// A deletion that is not in the text changes nothing. So the open batch goes
/// on, and the editor still says when it has to be called for it.
#[test]
fn a_refused_deletion_leaves_the_batch_open() {
    // Without backups nothing else would call the editor again.
    let mut pair = Pair::with("abc", |start| start.backups = false);
    select(&mut pair.session, 3, 3);
    pair.type_at(0, "x");
    let calls = pair.session.editor.next_call();
    assert_eq!(calls, Some(PAUSE));
    let delete = |editor: &mut Editor, now| editor.delete(now, Pos(8), Pos(9));
    let refused = pair.session.call(delete);
    assert_eq!(refused, Err(ChangeError::OutOfRange.into()));
    assert_eq!(pair.session.editor.next_call(), calls);
    // Nor does one of nothing.
    let nothing = |editor: &mut Editor, now| editor.delete(now, Pos(1), Pos(1));
    assert!(pair.session.call(nothing).unwrap().is_identity());
    assert_eq!(pair.session.editor.next_call(), calls);
    pair.type_at(1, "y");
    pair.session.tick(1 + PAUSE);
    assert_eq!(pair.answer()[0].1, "xy");
}

/// A draft goes back while the user types. Its edit does not grow, since the
/// rest of the draft is on it, and the next key is a later step.
#[test]
fn a_put_back_ends_the_typing() {
    let mut pair = Pair::new("");
    pair.session.replace("a", true);
    pair.session.call(Editor::end_step);
    pair.session.replace("b", true);
    pair.session.give_up();
    pair.session.replace("c", true);
    pair.session.put_back(0, Half::Perhaps);
    pair.session.replace("d", true);
    pair.session.check();
    assert_eq!(pair.session.view(), "acd");
    let pending: Vec<_> = pair.session.editor.pending().collect();
    let steps: Vec<_> = pending.iter().map(|edit| edit.step).collect();
    assert!(steps.is_sorted_by(|a, b| a < b), "{steps:?}");
    assert_eq!(steps.len(), 3);
    assert_eq!(pair.session.drafts()[0].on(), Some(pending[1].edit));
}

/// Others have done all of the open batch. So its step is not there, and what
/// the user deletes next is a step that can be undone.
#[test]
fn a_batch_that_others_have_done_ends_its_step() {
    let mut pair = Pair::new("abcd");
    select(&mut pair.session, 4, 4);
    let delete = |pair: &mut Pair, from, to| {
        let delete = |editor: &mut Editor, now| editor.delete(now, Pos(from), Pos(to));
        pair.session.call(delete).unwrap();
        pair.session.check();
        let last = pair.session.editor.pending().last();
        last.map(|edit| edit.step).unwrap()
    };
    let step = delete(&mut pair, 3, 4);
    let others = pair.host.file("abc");
    pair.session.take(others);
    pair.session.check();
    assert_eq!(pair.session.life(), Life::Idle);
    assert!(!pair.session.editor.can_undo());
    assert_ne!(delete(&mut pair, 2, 3), step);
    assert!(pair.session.editor.can_undo());
}

/// The edit in flight already deletes what a draft deletes. So nothing of the
/// draft is left to submit when it goes back, and there is no step to undo.
#[test]
fn a_put_back_of_what_is_on_its_way_does_nothing() {
    let mut pair = Pair::new("ab");
    let delete = |editor: &mut Editor, now| editor.delete(now, Pos(1), Pos(2));
    pair.session.call(delete).unwrap();
    pair.session.take(paused());
    pair.session.give_up();
    pair.session.take(read_write());
    assert_eq!(pair.session.view(), "ab");
    pair.session.call(delete).unwrap();
    pair.session.call(Editor::end_step);
    let edit = pair.session.in_flight().unwrap();
    pair.session.put_back(0, Half::Rest);
    pair.session.check();
    assert!(pair.session.drafts().is_empty());
    let pending: Vec<_> = pair
        .session
        .editor
        .pending()
        .map(|edit| edit.edit)
        .collect();
    assert_eq!(pending, [edit]);
    // If the edit in flight does not come, its draft has the deletion.
    let (code, then) = (Code::from("no"), Then::Draft);
    pair.session.take(HostEvent::Refused { edit, code, then });
    assert!(!pair.session.editor.can_undo());
    pair.session.put_back(0, Half::Rest);
    pair.answer();
    assert_eq!(
        (pair.session.view(), pair.host.text()),
        ("a".into(), "a".into())
    );
}

#[test]
fn a_batch_ends_when_nothing_can_be_typed() {
    let mut pair = Pair::new("");
    pair.type_at(0, "a");
    pair.session.take(paused());
    assert_eq!(pair.session.editor.next_call(), Some(BACKUP_AFTER));
    pair.session.take(read_write());
    assert_eq!(pair.session.life(), Life::InFlight, "the pause closed it");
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

/// An earlier session can leave more than the limit. A deletion fits also then.
#[test]
fn a_deletion_fits_above_the_limit() {
    let come = "more".to_owned();
    let gone = String::new();
    let mut pair = Pair::with("ab", |start| {
        start.max_pending = 2;
        start.earlier = vec![Kept {
            edit: None,
            perhaps: false,
            words: vec![Swap { gone, come }],
        }];
    });
    let insert = |editor: &mut Editor, now| editor.insert(now, "x");
    assert_eq!(pair.session.call(insert), Err(InputError::Full));
    let delete = |editor: &mut Editor, now| editor.delete(now, Pos(0), Pos(1));
    pair.session.call(delete).unwrap();
    assert_eq!(pair.session.view(), "b");
}

/// The host's word and the end of the batch come in one call. The word counts
/// first: what never left has no mark, and nothing goes out behind the end (code
/// review of `E1`, B6).
#[test]
fn a_word_of_the_host_comes_before_what_is_due() {
    let gap = || HostEvent::Changed {
        from: Revision(7),
        to: Revision(8),
        changes: Changes::identity(2),
        answer: None,
    };
    let code = || Code::from("gone");
    let events: [(&str, Option<HostEvent>, usize); 5] = [
        ("closed", Some(HostEvent::Closed { code: code() }), 1),
        ("read only", Some(read_only()), 1),
        ("given up", None, 1),
        ("paused", Some(paused()), 0),
        ("gap", Some(gap()), 0),
    ];
    for (what, event, drafts) in events {
        let mut pair = Pair::new("ab");
        pair.type_at(0, "x");
        // The shell comes back only now, and with the event.
        pair.session.now = 3 * BACKUP_AFTER;
        match event {
            Some(event) => drop(pair.session.take(event)),
            None => drop(pair.session.give_up()),
        }
        pair.session.check();
        assert!(pair.session.sent.is_empty(), "{what}");
        let session = &pair.session;
        let abandons = |request: &Request| matches!(request, Request::Abandon { .. });
        assert!(!session.requests.iter().any(abandons), "{what}");
        assert_eq!(session.drafts().len(), drafts, "{what}");
        assert!(
            session
                .drafts()
                .iter()
                .all(|draft| draft.perhaps().is_none())
        );
        assert!(session.editor.backup().iter().all(|kept| !kept.perhaps));
        // The text is safe, and it is said once.
        assert_eq!(backups(&mut pair.session), [1], "{what}");
    }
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
pub fn backups(session: &mut Session) -> Vec<usize> {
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

/// Others do a part of a deletion that waits. The next backup does not have
/// that part.
#[test]
fn a_backup_has_only_what_is_left_to_delete() {
    let mut pair = Pair::new("abcd");
    let delete = |editor: &mut Editor, now| editor.delete(now, Pos(1), Pos(3));
    pair.session.call(delete).unwrap();
    pair.session.take(paused());
    pair.session.tick(BACKUP_AFTER);
    let others = pair.host.file("acd");
    pair.session.take(others);
    pair.session.tick(3 * BACKUP_AFTER);
    let requests = pair.session.requests.iter();
    let gone = requests.filter_map(|request| match request {
        Request::Backup(kept) => Some(kept[0].words[0].gone.as_str()),
        _ => None,
    });
    assert_eq!(gone.collect::<Vec<_>>(), ["bc", "c"]);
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

/// A text that only deleted has nothing to type. It stays until the user
/// discards it (code review of `E1`, B4).
#[test]
fn an_earlier_deletion_stays_until_it_is_discarded() {
    let host = Memory::new("", None);
    let mut start = start(&host.file, 0);
    start.earlier = vec![Kept {
        edit: None,
        perhaps: false,
        words: vec![Swap {
            gone: "abc".into(),
            come: String::new(),
        }],
    }];
    let mut session = Session::try_open(start, 0).unwrap();
    let put_in = |editor: &mut Editor, now| editor.put_in(now, 0);
    assert_eq!(session.call(put_in), Err(InputError::OnlyDeleted));
    assert_eq!(session.editor.earlier().len(), 1);
    assert_eq!(session.requests, []);
    let discard = |editor: &mut Editor, now| editor.discard_earlier(now, 0);
    session.call(discard).unwrap();
    assert_eq!(backups(&mut session), [0]);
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

/// Three ways to get lost.
fn lose(pair: &mut Pair, how: usize) {
    let edit = pair.session.in_flight().unwrap();
    let code = Code::from("lost");
    match how {
        0 => {
            pair.session.take(HostEvent::Unknown { edit, code });
        }
        1 => {
            pair.session.give_up();
        }
        _ => {
            let then = Then::Again;
            pair.session.take(paused());
            pair.session.take(HostEvent::Refused { edit, code, then });
            pair.session.take(read_only());
            pair.session.take(read_write());
        }
    }
    pair.session.sent.clear();
    assert!(!pair.session.editor.lost_undos().is_empty());
}

/// What the user typed before an undo got lost does not take the step out of
/// the list.
#[test]
fn a_lost_undo_can_be_tried_again_behind_new_text() {
    for how in 0..3 {
        let mut pair = Pair::new("");
        pair.type_at(0, "a");
        pair.session.call(Editor::end_step);
        let step = pair.answer()[0].0;
        assert!(pair.session.undo());
        pair.type_at(0, "b");
        assert!(!pair.session.editor.can_redo(), "a new text ends the redos");
        lose(&mut pair, how);
        if pair.session.life() != Life::Idle {
            // The new text is the last step.
            assert!(pair.session.undo());
        }
        assert!(pair.session.undo());
        let undone = pair.answer().pop().unwrap().1;
        assert_eq!(undone, format!("undo {}", step.0));
        assert!(!pair.session.editor.can_undo());
    }
}

/// A redo that got lost was perhaps done. It can be tried again, and a new text
/// ends that. Then the step counts as one of the document.
#[test]
fn a_lost_redo_can_be_tried_again() {
    for (how, types) in [(0, false), (1, false), (2, false), (0, true), (1, true)] {
        let mut pair = Pair::new("");
        pair.type_at(0, "a");
        pair.session.call(Editor::end_step);
        let step = pair.answer()[0].0;
        assert!(pair.session.undo());
        let undo = pair.answer()[0].0;
        assert!(pair.session.redo());
        lose(&mut pair, how);
        if types {
            pair.session.replace("b", false);
            assert!(!pair.session.editor.can_redo());
            pair.session.undo();
            assert!(pair.session.undo());
            assert_eq!(pair.answer().pop().unwrap().1, format!("undo {}", step.0));
        } else {
            assert!(!pair.session.editor.can_undo());
            assert!(pair.session.redo());
            assert_eq!(pair.answer()[0].1, format!("redo {}", undo.0));
            assert!(!pair.session.editor.can_redo() && pair.session.editor.can_undo());
        }
    }
}

/// What gets lost says nothing about an undo or a redo that was asked for
/// after it.
#[test]
fn the_last_undo_or_redo_counts() {
    let mut pair = Pair::new("");
    pair.type_at(0, "a");
    pair.session.call(Editor::end_step);
    pair.answer();
    assert!(pair.session.undo());
    pair.answer();
    assert!(pair.session.redo() && pair.session.undo());
    lose(&mut pair, 0);
    let editor = &pair.session.editor;
    assert!(editor.can_redo() && !editor.can_undo());
}

/// A redo names the undo that it takes back. If that is not there, the redo does
/// not go out, and the user is told about both (code review of `E1`, B8).
#[test]
fn a_redo_does_not_outlive_its_undo() {
    for how in 0..4 {
        let mut pair = Pair::new("");
        pair.type_at(0, "a");
        pair.session.call(Editor::end_step);
        let step = pair.answer()[0].0;
        assert!(pair.session.undo() && pair.session.redo());
        if how < 3 {
            pair.session.sent.clear();
            let edit = pair.session.in_flight().unwrap();
            let code = Code::from("lost");
            match how {
                0 => drop(pair.session.take(HostEvent::Unknown { edit, code })),
                1 => drop(pair.session.give_up()),
                _ => {
                    let then = Then::Draft;
                    let refused = HostEvent::Refused { edit, code, then };
                    pair.session.take(refused);
                }
            }
            pair.session.check();
            let lost = pair.session.editor.lost_undos();
            assert_eq!(lost.len(), 2);
            assert_eq!(lost[0], lost[1]);
            assert_eq!(pair.answer(), [], "nothing goes out");
        } else {
            assert_eq!(pair.answer().len(), 2, "both are done");
        }
        // The text is in the document. Only an undo that was refused is used
        // up.
        let editor = &pair.session.editor;
        assert!(!editor.can_redo());
        assert_eq!(editor.can_undo(), how != 2);
        if how != 2 {
            assert!(pair.session.undo());
            assert_eq!(pair.answer()[0].1, format!("undo {}", step.0));
        }
    }
}

/// Others do all of a step that waits, and its undo waits behind it. Then there
/// is nothing to undo, and the user is told.
#[test]
fn an_undo_does_not_outlive_its_step() {
    let mut pair = Pair::new("ab");
    // Nothing leaves inside a gap.
    pair.session.take(HostEvent::Changed {
        from: Revision(7),
        to: Revision(8),
        changes: Changes::identity(2),
        answer: None,
    });
    let delete = |editor: &mut Editor, now| editor.delete(now, Pos(0), Pos(1));
    pair.session.call(delete).unwrap();
    assert!(pair.session.undo() && pair.session.redo() && pair.session.undo());
    pair.host.file("b");
    let others = snapshot(pair.host.revision, &pair.host.file, None);
    pair.session.take(others);
    pair.session.check();
    assert_eq!(pair.session.life(), Life::Idle);
    let lost = pair.session.editor.lost_undos();
    assert_eq!(lost, vec![Reason::NothingLeft; 3]);
    assert_eq!(pair.answer(), []);
    assert!(!pair.session.editor.can_undo() && !pair.session.editor.can_redo());
}

/// An undo that got lost was tried again behind another one. A redo takes back
/// the undo that was asked for last, whatever step it is for (code review of
/// `E1`, B9).
#[test]
fn a_redo_takes_back_the_last_undo() {
    let mut pair = Pair::new("");
    for text in ["a", "b"] {
        pair.type_at(0, text);
        pair.session.call(Editor::end_step);
    }
    pair.answer();
    assert!(pair.session.undo() && pair.session.undo());
    // The undo of the second text gets lost, that of the first one is done.
    lose(&mut pair, 0);
    let first = pair.session.editor.pending().next().unwrap().step;
    let done = nothing(&pair.session);
    pair.session.take(done);
    pair.session.sent.clear();
    assert!(pair.session.undo());
    let again = pair.answer()[0].0;
    assert!(pair.session.redo() && pair.session.redo());
    let redone: Vec<_> = pair.answer().into_iter().map(|sent| sent.1).collect();
    let wanted = [again, first].map(|undo| format!("redo {}", undo.0));
    assert_eq!(redone, wanted);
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
    // Behind the text there is nothing to select.
    assert_eq!(ends(5, 9), (4, 4));
    assert_eq!(ends(9, 5), (4, 4));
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
