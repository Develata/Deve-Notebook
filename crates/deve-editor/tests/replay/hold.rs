//! What others do while the user holds the pointer down waits for the release,
//! but no longer than 10 seconds after the press (D146). Nothing of the user's
//! own waits with it.

use crate::life::{answer, changed, name, refused, report, run, snapshot, text, unknown};
use crate::pane::Pane;
use crate::session::{BACKUP_AFTER, Life, PAUSE, Session, paused, read_only, read_write};
use crate::world::HOLD;
use deve_editor::{
    Action, Answer, Editor, Half, HostEvent, Kept, Pointer, Pos, Request, Revision, Selection,
    Splice, Then, VisualError,
};
use deve_render::{Mode, Point, Stamp};

/// A session with a pane.
struct Desk {
    session: Session,
    pane: Pane,
    stamp: Stamp,
}

impl Desk {
    fn new(mut session: Session) -> Self {
        let mut pane = Pane::new(&mut session.editor, Mode::Source);
        let stamp = pane.update(&mut session.editor);
        Self {
            session,
            pane,
            stamp,
        }
    }

    /// The document has `ab`.
    fn open() -> Self {
        Self::new(Session::open(&text(&[(1, "ab")]), 0))
    }

    /// At the start or behind the end of the first line.
    fn pointer(&mut self, now: u64, x: f32, action: Pointer) -> Result<(), VisualError> {
        self.session.now = now;
        self.session.held_back = true;
        let point = Point::new(x, 20.0).unwrap();
        let (view, stamp) = (&self.pane.view, &self.stamp);
        let act = |editor: &mut Editor, now| editor.pointer(now, view, stamp, point, action);
        self.session.call(act)
    }

    /// Behind the end.
    fn press(&mut self, now: u64) {
        self.press_at(now, 400.0);
    }

    fn press_at(&mut self, now: u64, x: f32) {
        self.stamp = self.pane.update(&mut self.session.editor);
        self.pointer(now, x, Pointer::Press).unwrap();
        assert!(self.is_down());
    }

    fn release(&mut self) {
        self.session.editor.release_pointer();
        assert!(!self.is_down());
    }

    fn is_down(&mut self) -> bool {
        self.session.editor.frame().unwrap().pointer_down
    }

    /// The host says something, and nothing moves.
    #[track_caller]
    fn hears(&mut self, event: HostEvent) {
        let before = (self.session.view(), self.session.editor.version());
        assert!(self.session.take(event).is_identity());
        let after = (self.session.view(), self.session.editor.version());
        assert_eq!(after, before);
        self.session.check();
    }

    /// Time passes, and nothing moves.
    #[track_caller]
    fn waits(&mut self, now: u64) {
        let before = self.session.view();
        assert!(self.session.tick(now).is_identity());
        assert_eq!(self.session.view(), before);
        self.session.check();
    }

    /// Time passes, and this shows.
    #[track_caller]
    fn shows(&mut self, now: u64, view: &str) {
        assert!(!self.session.tick(now).is_identity());
        self.session.held_back = false;
        assert_eq!(self.session.view(), view);
        self.session.check();
    }

    fn next_call(&self) -> Option<u64> {
        self.session.editor.next_call()
    }

    fn revisions(&self) -> (u64, u64) {
        let (revision, head) = self.session.editor.revisions();
        (revision.0, head.0)
    }

    /// The host's report `from` a text of `len`: somebody else writes `X` in
    /// front.
    fn others(from: u64, len: u32) -> HostEvent {
        changed(from, report(len, 0, 0, "X", name(2, 0)), None)
    }

    /// The user's `hel` behind the end, and the `X` of somebody else in front.
    fn mine_and_others(from: u64) -> HostEvent {
        let mine = report(2, 2, 0, "hel", name(3, 0));
        let all = mine.then(&report(5, 0, 0, "X", name(2, 0))).unwrap();
        changed(from, all, answer(crate::life::FIRST, &[run(3, 0, 3)]))
    }

    /// The user types `hel` behind the end, and presses at the start. So it goes
    /// out.
    fn sends(now: u64) -> Self {
        let mut desk = Self::open();
        desk.session.now = now;
        desk.session.select(Selection::caret(Pos(2)));
        desk.session.replace("hel", false);
        desk.press_at(now, 0.0);
        assert_eq!(desk.session.life(), Life::InFlight);
        assert_eq!(desk.session.sent.pop_front().unwrap().base, Revision(0));
        desk
    }
}

#[test]
fn what_others_do_waits_for_the_release() {
    let mut desk = Desk::open();
    desk.press(1);
    desk.hears(Desk::others(0, 2));
    assert_eq!(
        (desk.revisions(), desk.next_call()),
        ((0, 1), Some(1 + HOLD))
    );
    // The pane is still right, so the drag goes on in it.
    desk.pointer(5, 0.0, Pointer::Drag).unwrap();
    let all = Selection {
        anchor: Pos(2),
        head: Pos(0),
    };
    assert_eq!(desk.session.editor.selection(), all);
    desk.hears(changed(1, report(3, 0, 0, "Y", name(4, 0)), None));
    desk.waits(9);

    desk.release();
    assert_eq!(
        (desk.session.view().as_str(), desk.next_call()),
        ("ab", Some(9))
    );
    desk.shows(9, "YXab");
    assert_eq!((desk.revisions(), desk.next_call()), ((2, 2), None));
    // The user still has selected what they had selected.
    let all = Selection {
        anchor: Pos(4),
        head: Pos(2),
    };
    assert_eq!(desk.session.editor.selection(), all);
    // Nothing waits without a press.
    let step = desk.session.take(Desk::others(2, 4));
    assert!(!step.is_identity());
}

#[test]
fn it_waits_ten_seconds_from_the_press() {
    let mut desk = Desk::open();
    desk.press(3);
    desk.hears(Desk::others(0, 2));
    // To move the pointer is no new press.
    desk.pointer(HOLD - 1, 0.0, Pointer::Drag).unwrap();
    assert_eq!(desk.next_call(), Some(3 + HOLD));
    desk.waits(2 + HOLD);
    desk.shows(3 + HOLD, "Xab");
    // The user goes on, and from now on everything shows at once.
    assert!(desk.is_down());
    let step = desk
        .session
        .take(changed(1, report(3, 0, 0, "Y", name(4, 0)), None));
    assert!(!step.is_identity());
    assert_eq!(desk.session.view(), "YXab");
    let old = desk.pointer(4 + HOLD, 400.0, Pointer::Drag);
    assert!(matches!(old, Err(VisualError::Stale(_))));
    desk.stamp = desk.pane.update(&mut desk.session.editor);
    desk.pointer(4 + HOLD, 400.0, Pointer::Drag).unwrap();
    assert!(!desk.session.take(Desk::others(2, 4)).is_identity());
    desk.release();
    // The next press has its own time.
    desk.press(5 + HOLD);
    desk.hears(changed(3, report(5, 0, 1, "", name(9, 0)), None));
    assert_eq!(desk.next_call(), Some(5 + 2 * HOLD));
}

/// Whoever clicks again and again still sees what others do.
#[test]
fn another_press_does_not_make_it_wait_longer() {
    for action in [Pointer::Press, Pointer::Extend, Pointer::Word] {
        for releases in [false, true] {
            let mut desk = Desk::open();
            desk.press(1);
            desk.hears(Desk::others(0, 2));
            if releases {
                desk.release();
            }
            desk.pointer(HOLD - 1, 0.0, action).unwrap();
            assert_eq!(desk.next_call(), Some(1 + HOLD));
            desk.shows(1 + HOLD, "Xab");
        }
    }
}

/// Also if an edit is in flight and nothing could show anyway (joint review of
/// 6a). What waits for the edit alone waits for the first press from then on.
#[test]
fn another_press_during_a_flight_does_not_make_it_wait_longer() {
    let answer = |desk: &mut Desk, now| {
        desk.session.now = now;
        let mine = report(3, 3, 0, "hel", name(3, 0));
        desk.hears(changed(
            1,
            mine,
            answer(crate::life::FIRST, &[run(3, 0, 3)]),
        ));
        assert_eq!(desk.session.life(), Life::Idle);
    };
    for releases in [false, true] {
        let mut desk = Desk::sends(0);
        desk.session.now = 1;
        desk.hears(Desk::others(0, 2));
        if releases {
            desk.release();
        }
        desk.press_at(HOLD - 1000, 0.0);
        answer(&mut desk, HOLD - 999);
        desk.waits(HOLD - 1);
        assert_eq!(desk.next_call(), Some(HOLD));
        desk.shows(HOLD, "Xabhel");
    }
    // The press before is over, by the release or by the clock.
    for (releases, now) in [(true, 1), (false, HOLD)] {
        let mut desk = Desk::sends(0);
        if releases {
            desk.release();
        }
        desk.session.now = now;
        desk.hears(Desk::others(0, 2));
        desk.press_at(now + 4, 0.0);
        answer(&mut desk, now + 5);
        desk.waits(now + 3 + HOLD);
        assert_eq!(desk.next_call(), Some(now + 4 + HOLD));
        desk.shows(now + 4 + HOLD, "Xabhel");
    }
}

/// A clock that goes back does not count, for a press as for all other calls.
#[test]
fn a_press_counts_from_the_time_of_the_editor() {
    let mut desk = Desk::open();
    desk.waits(2 * HOLD);
    desk.press(0);
    desk.session.now = 2 * HOLD + 1;
    desk.hears(Desk::others(0, 2));
    assert_eq!(desk.next_call(), Some(3 * HOLD));
    desk.waits(3 * HOLD - 1);
    desk.shows(3 * HOLD, "Xab");
}

/// A key ends the drag. It means the place that the user saw, also if the time
/// is over and nobody has called the editor yet.
#[test]
fn a_key_means_the_text_on_screen() {
    for now in [5, 1 + HOLD, 10 * HOLD] {
        let mut desk = Desk::open();
        desk.press(1);
        desk.hears(Desk::others(0, 2));
        desk.session.now = now;
        let delete = |editor: &mut Editor, now| editor.delete(now, Pos(1), Pos(2));
        assert_eq!(desk.session.call(delete).unwrap().len_before(), 2);
        assert_eq!(desk.session.view(), "a");
        assert!(!desk.is_down());
        assert_eq!(desk.next_call(), Some(now));
        desk.shows(now, "Xa");
    }
}

/// The edit went out at the press. Its answer counts at once, and the text of
/// the others that came with it waits.
#[test]
fn an_answer_counts_during_a_press() {
    let mut desk = Desk::sends(0);
    // The host is slow, so there is a backup. It does not wait either.
    assert_eq!(desk.next_call(), Some(BACKUP_AFTER));
    desk.waits(BACKUP_AFTER);
    let backup = |desk: &mut Desk| match desk.session.requests.pop() {
        Some(Request::Backup(kept)) => kept,
        other => panic!("{other:?}"),
    };
    let has_hel = |kept: &[Kept]| matches!(kept, [one] if one.words[0].come == "hel");
    assert!(has_hel(&backup(&mut desk)));

    desk.session.now = BACKUP_AFTER + 1;
    desk.hears(Desk::mine_and_others(0));
    assert_eq!(desk.session.life(), Life::Idle);
    assert!(desk.session.editor.pending_text().is_empty());
    assert!(desk.session.editor.can_undo());
    assert_eq!(desk.session.editor.confirmed().text().to_string(), "abhel");
    assert_eq!(desk.revisions(), (0, 1));
    assert_eq!(desk.session.editor.backup(), []);
    // So the last backup is out of date, and the next one comes in its time.
    desk.waits(2 * BACKUP_AFTER + 1);
    assert_eq!(backup(&mut desk), []);
    desk.waits(HOLD - 1);
    desk.shows(HOLD, "Xabhel");
    assert_eq!(desk.revisions(), (1, 1));
}

/// The host does an undo and somebody else's change in one report. Nobody can
/// take them apart, so the undo shows at the release too. It counts at once, and
/// the caret stays where the user has put it.
#[test]
fn an_undo_that_is_answered_shows_at_the_release() {
    let mut desk = Desk::open();
    desk.session.select(Selection::caret(Pos(2)));
    desk.session.replace("hel", false);
    desk.session.submit().unwrap();
    let mine = report(2, 2, 0, "hel", name(3, 0));
    let names = answer(crate::life::FIRST, &[run(3, 0, 3)]);
    desk.session.take(changed(0, mine, names));
    assert!(desk.session.undo());
    let undo = desk.session.sent.pop_front().unwrap().edit;
    desk.press_at(1, 0.0);
    let all = report(5, 2, 3, "", name(9, 0)).then(&report(2, 0, 0, "X", name(2, 0)));
    let done = Answer {
        edit: undo,
        names: Vec::new(),
        place: Some(Pos(3)),
    };
    desk.hears(changed(1, all.unwrap(), Some(done)));
    assert_eq!(
        (desk.session.life(), desk.session.view()),
        (Life::Idle, "abhel".into())
    );
    assert!(desk.session.editor.can_redo() && !desk.session.editor.can_undo());
    desk.release();
    desk.shows(1, "Xab");
    // Before the `a`, where the press was.
    assert_eq!(desk.session.editor.selection(), Selection::caret(Pos(0)));
}

/// Two edits wait when the user presses. The second one goes out with the
/// answer to the first. It has to be made on a text of the host, so that text
/// shows first.
#[test]
fn an_edit_that_leaves_shows_what_waits() {
    let mut desk = Desk::open();
    desk.session.select(Selection::caret(Pos(2)));
    desk.session.replace("hel", false);
    desk.session.submit().unwrap();
    desk.session.replace("lo", false);
    desk.press_at(1, 0.0);
    assert!(desk.session.sent.is_empty());
    let step = desk.session.take(Desk::mine_and_others(0));
    assert!(!step.is_identity());
    assert_eq!(desk.session.view(), "Xabhello");
    let next = desk.session.sent.pop_front().expect("it leaves at once");
    assert_eq!((next.base, desk.revisions()), (Revision(1), (1, 1)));
    desk.session.check();
    // The user still holds on, and what comes now waits again.
    assert!(desk.is_down());
    desk.hears(changed(1, report(6, 0, 1, "", name(9, 0)), None));
}

/// A press where the caret is ends no batch. It ends in its time, though the
/// user holds on, and leaves in the same call.
#[test]
fn a_batch_ends_during_a_press() {
    let mut desk = Desk::open();
    desk.session.select(Selection::caret(Pos(2)));
    desk.session.replace("hel", false);
    desk.press(0);
    assert_eq!(desk.session.life(), Life::Queued);
    desk.hears(Desk::others(0, 2));
    assert_eq!(desk.next_call(), Some(PAUSE));
    desk.waits(PAUSE - 1);
    desk.shows(PAUSE, "Xabhel");
    assert_eq!(desk.session.sent.pop_front().unwrap().base, Revision(1));
    assert!(desk.is_down());
}

/// An edit that has to wait for the host leaves as soon as that takes it.
#[test]
fn an_edit_waits_for_the_host_only() {
    let mut desk = Desk::open();
    desk.session.select(Selection::caret(Pos(2)));
    desk.session.replace("hel", false);
    desk.session.take(paused());
    desk.press(1);
    desk.hears(Desk::others(0, 2));
    desk.waits(BACKUP_AFTER);
    let backup = desk.session.requests.pop();
    assert!(matches!(backup, Some(Request::Backup(kept)) if kept.len() == 1));
    let step = desk.session.take(read_write());
    assert!(!step.is_identity());
    let next = desk.session.sent.pop_front().expect("it leaves at once");
    assert_eq!(
        (next.base, desk.session.view()),
        (Revision(1), "Xabhel".into())
    );
}

/// The user's text leaves the view at once. What others did waits.
#[test]
fn a_text_that_leaves_the_view_does_not_wait() {
    let first = crate::life::FIRST;
    for event in [refused(first, Then::Draft), unknown()] {
        let mut desk = Desk::sends(0);
        desk.hears(Desk::others(0, 2));
        let step = desk.session.take(event);
        assert!(!step.is_identity());
        desk.session.check();
        assert_eq!(desk.session.view(), "ab");
        assert_eq!(desk.session.drafts().len(), 1);
        let backup = desk.session.requests.pop();
        assert!(matches!(backup, Some(Request::Backup(kept)) if kept.len() == 1));
        desk.waits(HOLD - 1);
        desk.shows(HOLD, "Xab");
    }
    let mut desk = Desk::open();
    desk.session.replace("hel", false);
    desk.session.take(paused());
    desk.press(0);
    desk.hears(Desk::others(0, 2));
    desk.session.take(read_only());
    assert_eq!(desk.session.view(), "ab");
    assert_eq!(desk.session.drafts().len(), 1);
    desk.shows(HOLD, "Xab");
}

/// The first part of a draft comes after all and waits for the pointer. The user
/// puts the second one back, which ends the drag, or did not want the first one.
/// The second goes behind the first, on screen and in the document (joint review
/// of 6a).
#[test]
fn a_text_goes_back_behind_its_first_part_that_waits() {
    for discards in [false, true] {
        let mut desk = Desk::open();
        desk.session.select(Selection::caret(Pos(2)));
        desk.session.replace("hel", false);
        desk.session.submit().unwrap();
        desk.session.replace("lo", false);
        desk.session.take(unknown());
        assert_eq!(desk.session.view(), "ab");
        desk.press(1);
        desk.hears(changed(0, report(2, 2, 0, "hel", name(3, 0)), None));
        if discards {
            desk.session.discard(0, Half::Perhaps);
        }
        assert!(!desk.session.put_back(0, Half::Rest).is_identity());
        assert_eq!(desk.session.view(), "ablo");
        assert_eq!((desk.next_call(), desk.session.sent.len()), (Some(1), 0));
        desk.shows(1, "abhello");
        let sent = desk.session.sent.pop_front().expect("it leaves at once");
        let lo = Splice {
            at: Pos(5),
            len: 0,
            text: "lo".into(),
        };
        assert_eq!(sent.base, Revision(1));
        assert_eq!(sent.action, Action::Splices(vec![lo]));
        assert_eq!(desk.session.drafts().len(), usize::from(!discards));
    }
}

/// The connection is lost, something is missed, and the snapshot waits like any
/// other text. The editor asks for it at once, and its time ends when it comes.
#[test]
fn a_snapshot_waits_too() {
    for with_answer in [false, true] {
        let mut desk = Desk::sends(0);
        desk.hears(paused());
        desk.waits(1);
        desk.hears(read_write());
        desk.hears(Desk::others(7, 2));
        let asked = desk.session.requests.pop();
        assert!(matches!(asked, Some(Request::Resync { edit: Some(_) })));
        let (later, with) = match with_answer {
            true => (
                text(&[(2, "X"), (1, "ab"), (3, "hel")]),
                answer(crate::life::FIRST, &[run(3, 0, 3)]),
            ),
            false => (text(&[(2, "X"), (1, "ab")]), None),
        };
        desk.hears(snapshot(9, &later, with));
        assert!(!desk.session.editor.waits_for_snapshot());
        assert_eq!(desk.revisions(), (0, 9));
        if with_answer {
            assert_eq!(desk.session.life(), Life::Idle);
            desk.waits(HOLD - 1);
        } else {
            // The edit still waits for its answer, and that comes alone.
            desk.release();
            desk.waits(2);
            let mine = report(3, 3, 0, "hel", name(3, 0));
            let answer = answer(crate::life::FIRST, &[run(3, 0, 3)]);
            desk.session.held_back = false;
            assert!(!desk.session.take(changed(9, mine, answer)).is_identity());
            assert_eq!(desk.session.view(), "Xabhel");
            continue;
        }
        desk.shows(HOLD, "Xabhel");
        assert_eq!(desk.revisions(), (9, 9));
    }
}

/// What was held and cannot be right is found when it is to show. An answer that
/// cannot be right is found at once.
#[test]
fn a_wrong_report_is_found_as_behind_an_edit() {
    let mut desk = Desk::open();
    desk.press(0);
    let another_letter = report(2, 0, 1, "c", name(1, 0));
    desk.hears(changed(0, another_letter, None));
    assert!(!desk.session.editor.waits_for_snapshot());
    desk.release();
    desk.waits(1);
    assert!(desk.session.editor.waits_for_snapshot());

    let mut desk = Desk::sends(0);
    let few = Answer {
        edit: crate::life::FIRST,
        names: vec![run(3, 0, 2)],
        place: None,
    };
    let mine = report(2, 2, 0, "hel", name(3, 0));
    desk.hears(changed(0, mine, Some(few)));
    assert!(desk.session.editor.waits_for_snapshot());
    assert_eq!(desk.session.life(), Life::InFlight);
}

/// Without a layout nobody holds anything.
#[test]
fn it_ends_with_the_layout() {
    let mut desk = Desk::open();
    desk.press(0);
    desk.hears(Desk::others(0, 2));
    desk.session.editor.detach_layout();
    assert_eq!(desk.next_call(), Some(0));
    desk.shows(0, "Xab");
}

/// The document closes, and the last screen stays, without what waited.
#[test]
fn a_closed_document_shows_nothing_more() {
    let mut desk = Desk::sends(0);
    desk.hears(Desk::mine_and_others(0));
    desk.hears(crate::life::closed());
    assert_eq!(desk.next_call(), None);
    desk.release();
    desk.waits(2 * HOLD);
    assert_eq!(desk.session.view(), "abhel");
}
