//! The life of an edit: every state against every event, and the cases of the
//! review of 2026-12-25 one by one.

use crate::session::{Access, Action, Answer, Event, Life, Request, Session, Then};
use deve_editor::{Builder, Changes, Confirmed, Name, NameRun, Names, Pos, RunId, Selection};

/// The name of a character of a run that is known by one byte.
fn name(run: u8, offset: u32) -> Option<Name> {
    let run = RunId([run; 16]);
    Some(Name { run, offset })
}

fn run(run: u8, offset: u32, len: u32) -> NameRun {
    NameRun::new(name(run, offset), len).unwrap()
}

/// A text that came as one run each.
fn text(runs: &[(u8, &str)]) -> Confirmed {
    let all: String = runs.iter().map(|run| run.1).collect();
    let runs = runs
        .iter()
        .map(|(id, text)| run(*id, 0, text.chars().count() as u32));
    let names = Names::new(runs).unwrap();
    Confirmed::new(all.as_str().try_into().unwrap(), names).unwrap()
}

fn unnamed(text: &str) -> Confirmed {
    let names = Names::unnamed(text.chars().count() as u32);
    Confirmed::new(text.try_into().unwrap(), names).unwrap()
}

/// A report: a place, how much goes, and what comes under which name.
fn report(len: u32, at: u32, deleted: u32, text: &str, name: Option<Name>) -> Changes {
    let mut report = Builder::new(len);
    report.delete(Pos(at), deleted).unwrap();
    report.insert(Pos(at), text, name).unwrap();
    report.finish().unwrap()
}

fn changed(from: u64, changes: Changes, answer: Option<Answer>) -> Event {
    let to = from + 1;
    Event::Changed {
        from,
        to,
        changes,
        answer,
    }
}

fn answer(edit: u64, names: &[NameRun]) -> Option<Answer> {
    Some(Answer {
        edit,
        names: names.to_vec(),
        place: None,
    })
}

/// Selects a stretch and types over it.
fn write(session: &mut Session, from: u32, to: u32, text: &str, same_step: bool) -> u64 {
    session.select(Selection {
        anchor: Pos(from),
        head: Pos(to),
    });
    session.replace(text, same_step).1
}

/// The texts of a draft: what may be in the document, and what is not.
fn drafts(session: &Session) -> Vec<(String, String)> {
    let drafts = session.drafts.iter().map(|draft| {
        [&draft.perhaps, &draft.rest].map(|part| {
            let words = part.iter().flat_map(|part| &part.words);
            let words = words.map(|(gone, come)| match gone.as_str() {
                "" => come.clone(),
                gone => format!("{gone}→{come}"),
            });
            words.collect::<Vec<_>>().join(",")
        })
    });
    drafts.map(|[perhaps, rest]| (perhaps, rest)).collect()
}

// The table.

/// `ab` is in the document. The user has typed `hel`, and then `lo`.
fn state(life: Life) -> Session {
    let mut session = Session::open(text(&[(1, "ab")]), 0);
    if life == Life::Idle {
        return session;
    }
    write(&mut session, 2, 2, "hel", false);
    if life != Life::Queued {
        session.submit().unwrap();
    }
    write(&mut session, 5, 5, "lo", false);
    let (edit, then) = (1, Then::Wait);
    match life {
        Life::Waiting => drop(session.take(Event::Waiting { edit })),
        Life::Unsent => drop(session.take(Event::Refused { edit, then })),
        _ => {}
    }
    session.requests.clear();
    assert_eq!(session.life(), life);
    session
}

type Act = fn(&mut Session);

/// Everything that can happen. The host speaks of the edit 1.
const EVENTS: &[(&str, Act)] = &[
    ("others change the text", |s| {
        s.take(changed(0, report(2, 0, 0, "X", name(2, 0)), None));
    }),
    ("a change with the edit", |s| {
        let changes = report(2, 2, 0, "hel", name(3, 0));
        s.take(changed(0, changes, answer(1, &[run(3, 0, 3)])));
    }),
    ("the edit, without a change", |s| {
        s.take(Event::Changed {
            from: 0,
            to: 0,
            changes: Changes::identity(2),
            answer: answer(1, &[]),
        });
    }),
    ("a snapshot without it", |s| {
        s.take(Event::Snapshot {
            revision: 1,
            text: text(&[(2, "X"), (1, "ab")]),
            answer: None,
        });
    }),
    ("a snapshot with it", |s| {
        s.take(Event::Snapshot {
            revision: 1,
            text: text(&[(2, "X"), (1, "ab"), (3, "hel")]),
            answer: answer(1, &[run(3, 0, 3)]),
        });
    }),
    ("refused, again", |s| {
        let (edit, then) = (1, Then::Again);
        s.take(Event::Refused { edit, then });
    }),
    ("refused, wait", |s| {
        let (edit, then) = (1, Then::Wait);
        s.take(Event::Refused { edit, then });
    }),
    ("refused, draft", |s| {
        let (edit, then) = (1, Then::Draft);
        s.take(Event::Refused { edit, then });
    }),
    ("waiting", |s| drop(s.take(Event::Waiting { edit: 1 }))),
    ("unknown", |s| drop(s.take(Event::Unknown { edit: 1 }))),
    ("a gap", |s| {
        s.take(changed(7, report(2, 0, 0, "X", name(2, 0)), None));
    }),
    ("paused", |s| {
        s.take(Event::Access(Access::Paused));
        assert!(s.submit().is_none());
    }),
    ("read only", |s| {
        drop(s.take(Event::Access(Access::ReadOnly)));
    }),
    ("read and write", |s| {
        drop(s.take(Event::Access(Access::ReadWrite)));
    }),
    ("closed", |s| drop(s.take(Event::Closed))),
    ("the user types", |s| {
        let end = s.view.len();
        write(s, end, end, "!", true);
    }),
    ("time to submit", |s| drop(s.submit())),
    ("the user tries again", Session::retry),
    ("the user gives up", |s| drop(s.abandon())),
];

const LIVES: [Life; 5] = [
    Life::Idle,
    Life::Queued,
    Life::InFlight,
    Life::Waiting,
    Life::Unsent,
];

/// The state after the event, the screen, the drafts and the requests.
fn cell(life: Life, act: Act) -> String {
    let mut session = state(life);
    let before = (session.life(), session.view.clone());
    act(&mut session);
    session.check();
    let mut cell = Vec::new();
    if session.closed || before != (session.life(), session.view.clone()) {
        let life = match session.closed {
            true => "Closed".into(),
            false => format!("{:?}", session.life()),
        };
        cell.push(format!("{life} `{}`", session.view));
    }
    for (perhaps, rest) in drafts(&session) {
        if !perhaps.is_empty() {
            cell.push(format!("{{{perhaps}?}}"));
        }
        if !rest.is_empty() {
            cell.push(format!("{{{rest}}}"));
        }
    }
    let requests = session.requests.iter().map(|request| match request {
        Request::Submit(_) => "+Submit",
        Request::Resync { edit: Some(_) } => "+Resync(edit)",
        Request::Resync { edit: None } => "+Resync",
        Request::Abandon { .. } => "+Abandon",
        Request::Backup(_) => "+Backup",
    });
    cell.extend(requests.map(String::from));
    match cell.is_empty() {
        true => "—".into(),
        false => cell.join(" "),
    }
}

/// The same table is in `docs/work/6a-editor.md`, "The life of an edit". In
/// braces are the parts of a draft, `{hel?}` for text that may be in the
/// document. The dash means that nothing changes.
const TABLE: &str = "\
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
| a gap | +Resync | +Resync | +Resync(edit) | +Resync(edit) | +Resync |
| paused | — | — | — | — | — |
| read only | — | Idle `ab` {hello} +Backup | InFlight `abhel` {lo} +Backup | Waiting `abhel` {lo} +Backup | Idle `ab` {hello} +Backup |
| read and write | — | — | — | — | Queued `abhello` |
| closed | Closed `ab` | Closed `abhello` {hello} +Backup | Closed `abhello` {hel?} {lo} +Backup | Closed `abhello` {hel?} {lo} +Backup | Closed `abhello` {hello} +Backup |
| the user types | Queued `ab!` | Queued `abhello!` | InFlight `abhello!` | Waiting `abhello!` | Unsent `abhello!` |
| time to submit | — | InFlight `abhello` +Submit | — | — | — |
| the user tries again | — | — | — | — | Queued `abhello` |
| the user gives up | — | Idle `ab` {hello} +Backup | Idle `ab` {hel?} {lo} +Abandon +Backup | Idle `ab` {hel?} {lo} +Abandon +Backup | Idle `ab` {hello} +Backup |
";

#[test]
fn every_state_meets_every_event() {
    let mut table = String::new();
    for (event, act) in EVENTS {
        let cells = LIVES.map(|life| cell(life, *act));
        table += &format!("| {event} | {} |\n", cells.join(" | "));
    }
    assert!(table == TABLE, "the table is now:\n{table}");
}

// What came back while it was held (B2).

/// `ab` is deleted and restored in one held stretch.
fn held_and_restored(queue: impl Fn(&mut Session)) -> String {
    let mut session = Session::open(text(&[(1, "ab")]), 0);
    write(&mut session, 2, 2, "!", false);
    let edit = session.submit().unwrap().edit;
    queue(&mut session);
    session.take(changed(0, report(2, 0, 2, "", None), None));
    session.take(changed(1, report(0, 0, 0, "ab", name(1, 0)), None));
    let mine = report(2, 2, 0, "!", name(3, 0));
    session.take(changed(2, mine, answer(edit, &[run(3, 0, 1)])));
    session.check();
    assert!(session.drafts.is_empty());
    session.view.to_string()
}

#[test]
fn text_that_came_back_is_the_same_text() {
    let typed = held_and_restored(|s| {
        write(s, 1, 1, "q", false);
    });
    assert_eq!(typed, "aqb!");
    let deleted = held_and_restored(|s| {
        write(s, 0, 1, "", false);
    });
    assert_eq!(deleted, "b!");
}

// A snapshot with another writer's equal letter (B3).

#[test]
fn a_snapshot_tells_equal_letters_apart() {
    let mut session = Session::open(text(&[(1, "a")]), 0);
    write(&mut session, 1, 1, "!", false);
    let edit = session.submit().unwrap().edit;
    write(&mut session, 0, 1, "", false);
    session.take(Event::Snapshot {
        revision: 1,
        text: text(&[(2, "a"), (1, "a"), (3, "!")]),
        answer: answer(edit, &[run(3, 0, 1)]),
    });
    session.check();
    let next = session.submit().expect("the deletion is still to do");
    let Action::Edit(changes) = next.action else {
        panic!("an edit");
    };
    assert_eq!(changes.splices()[0].at, Pos(1), "the user's own `a`");
}

// A host that names nothing (B4).

#[test]
fn a_deletion_that_has_no_place_is_a_draft() {
    let mut session = Session::open(unnamed(""), 0);
    write(&mut session, 0, 0, "ab", false);
    let edit = session.submit().unwrap().edit;
    write(&mut session, 1, 2, "", false);
    let mine = report(0, 0, 0, "ab", None);
    session.take(changed(0, mine, answer(edit, &[])));
    session.check();
    assert_eq!(session.view.to_string(), "ab");
    assert_eq!(drafts(&session), [("".into(), "b→".into())]);
}

/// The everyday case costs nothing: typing on, behind the text in flight.
#[test]
fn typing_on_needs_no_names() {
    let mut session = Session::open(unnamed("x"), 0);
    write(&mut session, 1, 1, "ab", false);
    let edit = session.submit().unwrap().edit;
    write(&mut session, 3, 3, "cd", false);
    let mine = report(1, 1, 0, "ab", None);
    session.take(changed(0, mine, answer(edit, &[])));
    session.check();
    assert_eq!(session.view.to_string(), "xabcd");
    assert!(session.drafts.is_empty());
    assert_eq!(session.selection, Selection::caret(Pos(5)));
}

// The end of an edit (B5, B6, B7).

/// The answer got lost, the user puts the rest back, and the edit comes late.
#[test]
fn a_late_edit_is_there_once_with_its_rest() {
    let mut session = state(Life::InFlight);
    session.take(Event::Unknown { edit: 1 });
    assert_eq!(drafts(&session), [("hel".into(), "lo".into())]);
    let late = report(2, 2, 0, "hel", name(3, 0));
    session.take(changed(0, late, None));
    session.put_back(0, false);
    session.check();
    assert_eq!(session.view.to_string(), "abhello");
    // What may be in the document is still a draft of its own.
    assert_eq!(drafts(&session), [("hel".into(), "".into())]);
}

/// The change with the answer is the one that got lost.
#[test]
fn a_gap_can_swallow_the_answer() {
    let mut session = state(Life::InFlight);
    session.take(changed(1, report(5, 0, 0, "X", name(2, 0)), None));
    let edit = Some(1);
    assert_eq!(session.requests, [Request::Resync { edit }]);
    // What comes before the snapshot does not count.
    session.take(changed(2, report(6, 0, 0, "Y", name(4, 0)), None));
    assert_eq!(session.view.to_string(), "abhello");
    assert!(session.submit().is_none());
    session.take(Event::Snapshot {
        revision: 3,
        text: text(&[(4, "Y"), (2, "X"), (1, "ab"), (3, "hel")]),
        answer: answer(1, &[run(3, 0, 3)]),
    });
    session.check();
    assert_eq!(session.view.to_string(), "YXabhello");
    assert_eq!(session.life(), Life::Queued);
}

/// The call for a snapshot named no edit, so the snapshot could not tell about
/// one that goes out after the call.
#[test]
fn nothing_goes_out_inside_a_gap() {
    let mut session = state(Life::Queued);
    session.take(changed(1, report(5, 0, 0, "X", name(2, 0)), None));
    assert_eq!(session.requests, [Request::Resync { edit: None }]);
    assert!(session.submit().is_none());
    session.take(Event::Snapshot {
        revision: 2,
        text: text(&[(2, "X"), (1, "ab")]),
        answer: None,
    });
    assert_eq!(session.submit().map(|sent| sent.base), Some(2));
}

/// Refused for now: the text stays, others go on, and it goes when it can.
#[test]
fn unsent_text_stays_on_screen() {
    let mut session = state(Life::Unsent);
    session.take(changed(0, report(2, 0, 0, "X", name(2, 0)), None));
    assert_eq!(session.view.to_string(), "Xabhello");
    assert!(session.submit().is_none(), "not by itself");
    session.take(Event::Access(Access::ReadWrite));
    let again = session.submit().expect("it goes again");
    assert!(again.edit > 2, "under a new number");
    assert_eq!(again.base, 1);
}

/// An undo has nothing on screen, so nothing goes with it.
#[test]
fn a_refused_undo_takes_nothing_along() {
    let mut session = Session::open(text(&[(1, "ab")]), 0);
    let step = write(&mut session, 2, 2, "c", false);
    let edit = session.submit().unwrap().edit;
    let mine = report(2, 2, 0, "c", name(3, 0));
    session.take(changed(0, mine, answer(edit, &[run(3, 0, 1)])));
    session.undo(step);
    let edit = session.submit().unwrap().edit;
    write(&mut session, 3, 3, "d", false);
    let then = Then::Draft;
    session.take(Event::Refused { edit, then });
    session.check();
    assert_eq!(session.view.to_string(), "abcd");
    assert!(session.drafts.is_empty());
}

/// The first batch of a step is in the document, the second is refused.
#[test]
fn half_a_step_can_be_undone() {
    let mut session = Session::open(text(&[(1, "ab")]), 0);
    let step = write(&mut session, 2, 2, "c", false);
    let edit = session.submit().unwrap().edit;
    assert_eq!(session.replace("d", true).1, step);
    let mine = report(2, 2, 0, "c", name(3, 0));
    session.take(changed(0, mine, answer(edit, &[run(3, 0, 1)])));
    let edit = session.submit().unwrap().edit;
    let then = Then::Draft;
    session.take(Event::Refused { edit, then });
    assert_eq!(session.view.to_string(), "abc");
    assert!(session.can_undo(step));

    // Nothing of this one ever was in the document.
    let step = write(&mut session, 3, 3, "e", false);
    let edit = session.submit().unwrap().edit;
    session.take(Event::Refused { edit, then });
    assert!(!session.can_undo(step));
}

// What a crash loses (B8).

/// Nine keys a second, and a host that answers once a second or not at all.
#[test]
fn slow_answers_do_not_make_a_crash_worse() {
    for answers in [true, false] {
        let mut session = Session::open(text(&[(1, "ab")]), 0);
        let mut saved = Vec::new();
        for now in 0..100 {
            session.tick(now);
            if now % 10 < 9 {
                let end = session.view.len();
                write(&mut session, end, end, "x", now % 10 > 0);
            }
            if now % 10 == 9 && answers && session.in_flight().is_some() {
                let edit = session.in_flight().unwrap();
                let len = session.base().len();
                let (_, sent) = session.pending().next().unwrap();
                let sent = sent.unwrap().splices()[0].text.clone();
                let run_id = edit as u8 + 10;
                let names = [run(run_id, 0, sent.len() as u32)];
                let mine = report(len, len, 0, &sent, name(run_id, 0));
                session.take(changed(session.head, mine, answer(edit, &names)));
            }
            session.submit();
            for request in session.requests.drain(..) {
                if let Request::Backup(backup) = request {
                    saved = backup.edits;
                }
            }
            // What the host has: the document, the edit in flight, and the
            // backup without the edits that it got since.
            let queued = session.backup().edits;
            let letters = |edits: &[(u64, crate::session::Words)], edit: u64| {
                let mine = edits.iter().filter(|other| other.0 == edit);
                mine.flat_map(|other| &other.1).map(|w| w.1.len()).sum()
            };
            let lost: usize = queued
                .iter()
                .map(|(edit, _)| {
                    let typed: usize = letters(&queued, *edit);
                    typed - letters(&saved, *edit)
                })
                .sum();
            assert!(lost <= 10, "{lost} keys at {now}");
        }
    }
}

// The caret (B12).

#[test]
fn only_an_undo_moves_the_caret_to_its_text() {
    let place = |session: &mut Session| {
        let edit = session.submit().unwrap().edit;
        let gone = report(3, 2, 1, "", None);
        session.take(Event::Changed {
            from: 1,
            to: 2,
            changes: gone,
            answer: Some(Answer {
                edit,
                names: Vec::new(),
                place: Some(Pos(2)),
            }),
        });
        session.selection.head
    };
    let undone = || {
        let mut session = Session::open(text(&[(1, "ab")]), 0);
        let step = write(&mut session, 2, 2, "c", false);
        let edit = session.submit().unwrap().edit;
        let mine = report(2, 2, 0, "c", name(3, 0));
        session.take(changed(0, mine, answer(edit, &[run(3, 0, 1)])));
        session.select(Selection::caret(Pos(0)));
        session.undo(step);
        session
    };
    assert_eq!(place(&mut undone()), Pos(2));
    // The user went on, so the caret stays.
    let mut session = undone();
    session.select(Selection::caret(Pos(1)));
    assert_eq!(place(&mut session), Pos(1));
}
