//! Whether the user may change the text now: every state of the session against
//! every call that would change it, and against those that change nothing.

use crate::life::{FIRST, answer, changed, closed, report, run, snapshot, text};
use crate::session::{BACKUP_AFTER, Life, SNAPSHOT_WITHIN, Session, paused, read_only, read_write};
use crate::typing::{Pair, backups};
use deve_editor::{
    Action, Byte, CaretTo, Changes, Code, Direction, Editor, Half, HostEvent, InputError, Kept,
    Locked, Pos, Reason, Request, Revision, Selection, Splice, Swap, Unit,
};

type Input = fn(&mut Editor, u64) -> Result<(), InputError>;

/// All that a key, an input method, the clipboard, a menu, the pointer, a kept
/// text or accessibility can ask for. Each of them would do something in
/// [`ready`].
const INPUTS: &[(&str, Input)] = &[
    ("a text", |e, now| e.insert(now, "x").map(drop)),
    ("a deletion", |e, now| {
        e.delete(now, Pos(0), Pos(1)).map(drop)
    }),
    ("a command", |e, now| {
        let splice = Splice {
            at: Pos(0),
            len: 1,
            text: "x".into(),
        };
        e.edit(now, &[splice], Selection::default()).map(drop)
    }),
    ("a key that deletes", |e, now| {
        e.erase(now, Unit::Word, Direction::Back).map(drop)
    }),
    ("a line break", |e, now| e.break_line(now).map(drop)),
    ("a paste", |e, now| e.paste(now, "x\ny").map(drop)),
    ("whole lines", |e, now| e.delete_lines(now).map(drop)),
    ("a command of somebody else", |e, now| {
        let edits = [(Byte(0)..Byte(0), "# ")];
        e.apply(now, e.version(), &edits, CaretTo::Carried)
            .map(drop)
    }),
    ("undo", |e, now| e.undo(now).map(|done| assert!(done))),
    ("redo", |e, now| e.redo(now).map(|done| assert!(done))),
    ("a draft", |e, now| {
        let id = e.drafts()[0].id();
        e.put_back(now, id, Half::Rest).map(drop)
    }),
    ("a text of an earlier session", |e, now| {
        e.put_in(now, 0).map(drop)
    }),
    #[cfg(feature = "layout")]
    ("a plan of the renderer", |e, now| {
        let document = e.frame().unwrap().document;
        let plan = document.set_checked(2..5, true).unwrap();
        in_layout(e.apply_plan(now, &plan, CaretTo::Carried))
    }),
    #[cfg(feature = "layout")]
    ("Backspace in a layout", |e, now| {
        let mut pane = crate::pane::Pane::new(e, deve_render::Mode::Source);
        let stamp = pane.update(e);
        in_layout(e.backspace_visual(now, &pane.view, &stamp))
    }),
];

#[cfg(feature = "layout")]
fn in_layout(result: Result<Changes, deve_editor::VisualError>) -> Result<(), InputError> {
    match result {
        Ok(_) => Ok(()),
        Err(deve_editor::VisualError::Input(refused)) => Err(refused),
        Err(other) => panic!("{other}"),
    }
}

/// Two letters are selected. There is a step to undo and one to redo, a text
/// that has left the view, and one of an earlier session. Nothing is pending.
fn ready() -> Session {
    let mut pair = Pair::with("- [ ] ab\ncd", |start| {
        start.earlier = vec![Kept {
            edit: None,
            perhaps: false,
            words: vec![Swap {
                gone: String::new(),
                come: "earlier".into(),
            }],
        }];
    });
    pair.session.select(Selection::caret(Pos(11)));
    pair.type_at(0, "draft");
    pair.session.give_up();
    for text in ["1", "2"] {
        pair.session.replace(text, false);
        pair.session.call(Editor::end_step);
    }
    assert!(pair.session.undo());
    pair.answer();
    let mut session = pair.session;
    session.select(Selection {
        anchor: Pos(6),
        head: Pos(8),
    });
    session.tick(5 * BACKUP_AFTER);
    session.requests.clear();
    assert_eq!(session.life(), Life::Idle);
    assert!(session.editor.can_undo() && session.editor.can_redo());
    session
}

fn gap() -> HostEvent {
    let from = Revision(77);
    HostEvent::Changed {
        from,
        to: from,
        changes: Changes::identity(0),
        answer: None,
    }
}

/// What a refused input may not touch.
fn all(session: &Session) -> impl PartialEq + std::fmt::Debug + use<> {
    let editor = &session.editor;
    let pending = editor.pending().count();
    let kept = (editor.drafts().len(), editor.earlier().to_vec());
    let place = (editor.selection(), editor.version(), editor.next_call());
    (session.view(), place, pending, kept, editor.backup())
}

/// The one answer is what every call goes by, with the same reason.
#[test]
fn every_state_against_every_input() {
    let (offline, revoked) = (Code::from("offline"), Code::from("revoked"));
    let gone = Reason::Closed("gone".into());
    let is_paused = Err(Locked::Paused(&offline));
    let is_read_only = Err(Locked::ReadOnly(&revoked));
    let is_closed = Err(Locked::Closed(&gone));
    type Way = fn(&mut Session);
    let states: [(&str, Way, Result<(), Locked<'_>>); 9] = [
        ("read and write", |_| {}, Ok(())),
        ("a gap", |s| drop(s.take(gap())), Ok(())),
        ("paused", |s| drop(s.take(paused())), is_paused),
        (
            "paused in a gap",
            |s| {
                s.take(gap());
                s.take(paused());
            },
            is_paused,
        ),
        (
            "back again",
            |s| {
                s.take(paused());
                s.take(read_write());
            },
            Ok(()),
        ),
        ("read only", |s| drop(s.take(read_only())), is_read_only),
        ("closed", |s| drop(s.take(closed())), is_closed),
        (
            "closed in a pause",
            |s| {
                s.take(paused());
                s.take(closed());
            },
            is_closed,
        ),
        (
            "no snapshot in time",
            |s| {
                s.take(gap());
                s.tick(s.now + SNAPSHOT_WITHIN);
            },
            Err(Locked::Closed(&Reason::NoSnapshot)),
        ),
    ];
    for (state, way, expected) in states {
        for (what, input) in INPUTS {
            let mut session = ready();
            way(&mut session);
            session.requests.clear();
            assert_eq!(session.editor.may_change(), expected, "{state}");
            let (before, view) = (all(&session), session.view());
            let done = session.call(input);
            match expected {
                Ok(()) => {
                    assert_eq!(done, Ok(()), "{what}, {state}");
                    // Only an undo and a redo wait for the host to show.
                    let shows = !matches!(*what, "undo" | "redo");
                    assert_eq!(session.view() != view, shows, "{what}, {state}");
                    assert_eq!(session.editor.pending().count(), 1, "{what}, {state}");
                }
                Err(locked) => {
                    assert_eq!(done, Err(locked.into()), "{what}, {state}");
                    assert_eq!(all(&session), before, "{what}, {state}");
                    assert_eq!(session.requests, [], "{what}, {state}");
                }
            }
        }
        let mut session = ready();
        way(&mut session);
        let may = expected.is_ok();
        assert_eq!(session.editor.can_undo(), may, "{state}");
        assert_eq!(session.editor.can_redo(), may, "{state}");
    }
}

/// The user can still look, select, copy, stop waiting and throw away.
#[test]
fn a_pause_refuses_nothing_that_changes_no_text() {
    let mut session = ready();
    session.replace("typed", false);
    session.take(paused());
    session.call(|e, now| e.go(now, Unit::Document, Direction::Back));
    session.call(Editor::select_lines);
    assert_eq!(session.editor.selection().end(), Pos(12));
    session.call(Editor::end_step);
    session.give_up();
    assert_eq!(session.drafts().len(), 2);
    session.discard(1, Half::Rest);
    session.discard(0, Half::Rest);
    session
        .call(|e, now| e.discard_earlier(now, 0))
        .expect("nothing changes in the text");
    assert!(session.drafts().is_empty() && session.editor.earlier().is_empty());
    assert!(session.sent.is_empty());
}

/// What was typed before a pause stays on screen and in the backup, takes
/// nothing more, and leaves after it: whole, once and at once. The shell can
/// also come back so late that the batch is due when it hears of the pause.
#[test]
fn a_held_batch_leaves_after_the_pause() {
    for late in [1, 3 * BACKUP_AFTER] {
        let mut pair = Pair::new("");
        pair.type_at(0, "hel");
        pair.type_at(0, "lo");
        let session = &mut pair.session;
        session.now = late;
        session.take(paused());
        assert_eq!(session.call(|e, now| e.insert(now, "!")), {
            Err(InputError::Paused)
        });
        session.tick(late + 9 * BACKUP_AFTER);
        assert_eq!((session.life(), session.view()), {
            (Life::Queued, "hello".into())
        });
        assert!(session.sent.is_empty());
        assert_eq!(backups(session), [1]);
        session.take(read_write());
        let [Request::Submit { action, .. }] = &session.requests[..] else {
            panic!("one edit and nothing else: {:?}", session.requests)
        };
        let hello = Splice {
            at: Pos(0),
            len: 0,
            text: "hello".into(),
        };
        assert_eq!(*action, Action::Splices(vec![hello]));
        pair.type_at(late + 9 * BACKUP_AFTER, "!");
        assert_eq!(pair.session.editor.pending().count(), 2);
        pair.session.call(Editor::end_step);
        pair.answer();
        assert_eq!(pair.host.text(), "hello!");
    }
}

/// The answer to the edit in flight comes during the pause. What was typed
/// behind it still waits for the end of it.
#[test]
fn an_answer_in_a_pause_lets_nothing_leave() {
    let mut session = crate::life::state(Life::InFlight);
    session.take(paused());
    let mine = report(2, 2, 0, "hel", crate::life::name(3, 0));
    session.take(changed(0, mine, answer(FIRST, &[run(3, 0, 3)])));
    assert!(session.submit().is_none());
    assert_eq!((session.life(), session.view()), {
        (Life::Queued, "abhello".into())
    });
    // A snapshot after a reconnect comes before the word that it can write.
    session.take(snapshot(2, &text(&[(2, "X"), (1, "ab"), (3, "hel")]), None));
    assert!(session.sent.is_empty());
    session.take(read_write());
    let sent = session.sent.pop_front().expect("it leaves at once");
    let lo = Splice {
        at: Pos(6),
        len: 0,
        text: "lo".into(),
    };
    assert_eq!(sent.base, Revision(2));
    assert_eq!(sent.action, Action::Splices(vec![lo]));
}
