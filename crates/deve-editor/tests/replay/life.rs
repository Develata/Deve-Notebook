//! The life of an edit: every state against every event, and the cases of the
//! three reviews of 2026-12-25 one by one.

use crate::session::{
    Access, Action, Answer, BACKUP_AFTER, Event, Life, Request, SNAPSHOT_WITHIN, Session, Then,
};
use deve_editor::{
    Builder, Changes, Confirmed, Name, NameRun, Names, Pos, RunId, Selection, Splice,
};

/// The name of a character of a run that is known by one byte.
fn name(run: u8, offset: u32) -> Name {
    let run = RunId([run; 32]);
    Name { run, offset }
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

/// A report: a place, how much goes, and what comes under which name.
fn report(len: u32, at: u32, deleted: u32, text: &str, name: Name) -> Changes {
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

/// What the next edit asks of the host.
fn submitted(session: &mut Session) -> Vec<Splice> {
    let next = session.submit().expect("something is left to do");
    let Action::Edit(changes) = next.action else {
        panic!("an edit");
    };
    changes.splices()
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
    ("the edit, and nothing is left of it", |s| {
        s.take(Event::Changed {
            from: 0,
            to: 0,
            changes: Changes::identity(2),
            answer: answer(1, &[run(3, 0, 3)]),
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
    ("refused, again, while read only", |s| {
        s.take(Event::Access(Access::ReadOnly));
        s.requests.clear();
        let (edit, then) = (1, Then::Again);
        s.take(Event::Refused { edit, then });
    }),
    ("refused, draft", |s| {
        let (edit, then) = (1, Then::Draft);
        s.take(Event::Refused { edit, then });
    }),
    ("unknown", |s| drop(s.take(Event::Unknown { edit: 1 }))),
    ("a change that does not follow", |s| {
        s.take(changed(7, report(2, 0, 0, "X", name(2, 0)), None));
    }),
    ("a change that does not fit", |s| {
        s.take(changed(0, report(9, 0, 0, "X", name(2, 0)), None));
    }),
    ("a snapshot that does not fit", |s| {
        s.take(Event::Snapshot {
            revision: 1,
            text: text(&[(1, "ba")]),
            answer: None,
        });
    }),
    ("no snapshot in time", |s| {
        s.take(changed(7, report(2, 0, 0, "X", name(2, 0)), None));
        s.requests.clear();
        s.tick(SNAPSHOT_WITHIN);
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
    ("time to submit, while paused", |s| {
        s.take(Event::Access(Access::Paused));
        s.submit();
    }),
    ("time to submit, inside a gap", |s| {
        s.take(changed(7, report(2, 0, 0, "X", name(2, 0)), None));
        s.requests.clear();
        s.submit();
    }),
    ("time for a backup", |s| s.tick(BACKUP_AFTER)),
    ("the user gives up", |s| drop(s.abandon())),
];

const LIVES: [Life; 3] = [Life::Idle, Life::Queued, Life::InFlight];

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
| others change the text | Idle `Xab` | Queued `Xabhello` | — |
| a change with the edit | Idle `abhel` | Queued `abhellohel` | Queued `abhello` |
| the edit, and nothing is left of it | — | — | Queued `ablo` |
| a snapshot without it | Idle `Xab` | Queued `Xabhello` | — |
| a snapshot with it | Idle `Xabhel` | Queued `Xabhellohel` | Queued `Xabhello` |
| refused, again | — | — | Queued `abhello` +Backup |
| refused, again, while read only | — | Idle `ab` {hello} | Idle `ab` {hello} +Backup |
| refused, draft | — | — | Idle `ab` {hello} +Backup |
| unknown | — | — | Idle `ab` {hel?} {lo} +Backup |
| a change that does not follow | +Resync | +Resync | +Resync(edit) |
| a change that does not fit | +Resync | +Resync | +Resync(edit) |
| a snapshot that does not fit | Closed `ab` | Closed `abhello` {hello} +Backup | Closed `abhello` {hel?} {lo} +Backup |
| no snapshot in time | Closed `ab` | Closed `abhello` {hello} +Backup | Closed `abhello` {hel?} {lo} +Backup |
| paused | — | — | — |
| read only | — | Idle `ab` {hello} +Backup | InFlight `abhel` {lo} +Backup |
| read and write | — | — | — |
| closed | Closed `ab` | Closed `abhello` {hello} +Backup | Closed `abhello` {hel?} {lo} +Backup |
| the user types | Queued `ab!` | Queued `abhello!` | InFlight `abhello!` |
| time to submit | — | InFlight `abhello` +Submit | — |
| time to submit, while paused | — | — | — |
| time to submit, inside a gap | — | — | — |
| time for a backup | — | +Backup | +Backup |
| the user gives up | — | Idle `ab` {hello} +Backup | Idle `ab` {hel?} {lo} +Abandon +Backup |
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

// What came back while it was held (first review, B2).

/// `ab` is deleted and restored in one held stretch.
fn held_and_restored(queue: impl Fn(&mut Session)) -> String {
    let mut session = Session::open(text(&[(1, "ab")]), 0);
    write(&mut session, 2, 2, "!", false);
    let edit = session.submit().unwrap().edit;
    queue(&mut session);
    session.take(changed(0, report(2, 0, 2, "", name(1, 0)), None));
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

// A snapshot with another writer's equal letter (first review, B3).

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
    assert_eq!(submitted(&mut session)[0].at, Pos(1), "the user's own `a`");
}

// What the two hardest cases of the second review have become.

/// Letters that others typed go before the user's own, and the queue still
/// deletes its own. No answer can leave its text without a name (second
/// review, 3 and 5).
#[test]
fn a_deletion_follows_the_users_own_letter() {
    let mut session = Session::open(text(&[(1, "a")]), 0);
    write(&mut session, 0, 0, "x", false);
    write(&mut session, 2, 2, "z", true);
    let edit = session.submit().unwrap().edit;
    session.take(changed(0, report(1, 0, 0, "x", name(2, 0)), None));
    assert_eq!(session.view.to_string(), "xaz", "nothing shows yet");
    write(&mut session, 0, 1, "", false);
    let mut mine = Builder::new(2);
    mine.insert(Pos(2), "z", name(3, 1)).unwrap();
    mine.insert(Pos(1), "x", name(3, 0)).unwrap();
    let names = answer(edit, &[run(3, 0, 2)]);
    session.take(changed(1, mine.finish().unwrap(), names));
    session.check();
    assert_eq!(session.base().to_string(), "xxaz");
    assert_eq!(submitted(&mut session)[0].at, Pos(1), "the second `x`");
}

/// Someone types an equal letter before a selected one. What is typed over the
/// selection replaces the selected letter (second review, 4).
#[test]
fn typing_replaces_what_was_selected() {
    let mut session = Session::open(text(&[(1, "ab")]), 0);
    session.select(Selection {
        anchor: Pos(0),
        head: Pos(1),
    });
    session.take(Event::Snapshot {
        revision: 1,
        text: text(&[(2, "a"), (1, "ab")]),
        answer: None,
    });
    session.replace("X", false);
    let splices = submitted(&mut session);
    assert_eq!((splices[0].at, splices[0].len), (Pos(1), 1));
}

/// The limit of what the editor can find: a host that gives a letter another
/// name says that it is gone, and the queued deletion with it (second review,
/// 1).
#[test]
fn a_renamed_letter_is_another_letter() {
    let mut session = Session::open(text(&[(1, "a")]), 0);
    write(&mut session, 0, 1, "", false);
    session.take(Event::Snapshot {
        revision: 1,
        text: text(&[(2, "a")]),
        answer: None,
    });
    assert_eq!(session.view.to_string(), "a");
    assert!(session.submit().is_none(), "nothing is left to delete");
}

/// The limit of what the editor looks for: a host gives a letter the name of
/// another one that is there. When that one goes and comes back, a queued
/// deletion follows the name (third review, B1).
#[test]
fn a_letter_under_a_name_that_is_there_misleads() {
    let mut session = Session::open(text(&[(1, "a")]), 0);
    session.take(changed(0, report(1, 1, 0, "a", name(1, 0)), None));
    write(&mut session, 1, 2, "", false);
    session.take(changed(1, report(2, 0, 1, "", name(1, 0)), None));
    session.take(Event::Snapshot {
        revision: 3,
        text: text(&[(1, "a"), (2, "a")]),
        answer: None,
    });
    session.check();
    assert_eq!(submitted(&mut session)[0].at, Pos(0));
}

// Drafts (second review, 10).

#[test]
fn a_snapshot_leaves_a_draft_its_place() {
    let mut session = Session::open(text(&[(1, "abc")]), 0);
    write(&mut session, 1, 2, "", false);
    session.abandon();
    assert_eq!(drafts(&session), [("".into(), "b→".into())]);
    session.take(Event::Snapshot {
        revision: 1,
        text: text(&[(2, "b"), (1, "abc")]),
        answer: None,
    });
    session.put_back(0, false);
    assert_eq!(session.view.to_string(), "bac");
    assert_eq!(submitted(&mut session)[0].at, Pos(2));
}

/// `cat` is in flight, and the user has typed `u` over its `a`.
fn cat_and_u() -> Session {
    let mut session = Session::open(text(&[]), 0);
    write(&mut session, 0, 0, "cat", false);
    session.submit().unwrap();
    write(&mut session, 1, 2, "u", false);
    session
}

/// The host has done the edit `cat`.
fn cat_is_there(session: &mut Session) {
    let mine = report(0, 0, 0, "cat", name(3, 0));
    let edit = session.in_flight().unwrap();
    session.take(changed(0, mine, answer(edit, &[run(3, 0, 3)])));
}

/// The queue leaves without the edit it was typed on, and that edit gets its
/// answer. The queue still deletes its letter (third review, B5).
#[test]
fn a_draft_waits_for_the_edit_it_was_typed_on() {
    let mut session = cat_and_u();
    session.take(Event::Access(Access::ReadOnly));
    assert_eq!(drafts(&session), [("".into(), "a→u".into())]);
    cat_is_there(&mut session);
    session.take(Event::Access(Access::ReadWrite));
    session.put_back(0, false);
    session.check();
    assert_eq!(session.view.to_string(), "cut");
}

/// The host refuses that edit instead. Then both are one draft (B5, F2).
#[test]
fn a_draft_joins_the_edit_it_was_typed_on() {
    let refused = |then| {
        let mut session = cat_and_u();
        session.take(Event::Access(Access::ReadOnly));
        if then == Then::Again {
            session.take(Event::Access(Access::ReadWrite));
        }
        let edit = 1;
        session.take(Event::Refused { edit, then });
        session
    };
    let mut session = refused(Then::Draft);
    assert_eq!(drafts(&session), [("".into(), "cut".into())]);
    session.take(Event::Access(Access::ReadWrite));
    session.put_back(0, false);
    assert_eq!(session.view.to_string(), "cut");

    // It goes again under another number, and the draft stays on it.
    let mut session = refused(Then::Again);
    assert_eq!(drafts(&session), [("".into(), "a→u".into())]);
    session.submit().unwrap();
    cat_is_there(&mut session);
    session.put_back(0, false);
    session.check();
    assert_eq!(session.view.to_string(), "cut");
}

/// Nobody knows about the edit, and the user puts back both parts.
#[test]
fn both_parts_of_a_draft_go_back() {
    let given_up = || {
        let mut session = cat_and_u();
        session.abandon();
        assert_eq!(drafts(&session), [("cat".into(), "a→u".into())]);
        session.put_back(0, true);
        assert_eq!(session.view.to_string(), "cat");
        session
    };
    let mut session = given_up();
    session.put_back(0, false);
    assert_eq!(session.view.to_string(), "cut");

    // The first part is in the document before the second goes back.
    let mut session = given_up();
    session.submit().unwrap();
    cat_is_there(&mut session);
    session.put_back(0, false);
    assert_eq!(session.view.to_string(), "cut");

    // The first part leaves again, and the second goes with it.
    let mut session = given_up();
    let (edit, then) = (session.submit().unwrap().edit, Then::Draft);
    session.take(Event::Refused { edit, then });
    assert_eq!(drafts(&session), [("cat".into(), "a→u".into())]);

    // The second goes back first, and they are still in their order.
    let mut session = state(Life::InFlight);
    session.abandon();
    session.put_back(0, false);
    session.put_back(0, true);
    assert_eq!(session.view.to_string(), "abhello");
}

/// The limit: the user gives up, the edit comes after all, and nobody says that
/// it is the one of the draft. What the second part deleted there stays.
#[test]
fn nobody_says_whose_text_came_late() {
    let mut session = cat_and_u();
    session.abandon();
    session.take(changed(0, report(0, 0, 0, "cat", name(3, 0)), None));
    session.put_back(0, false);
    session.check();
    assert_eq!(session.view.to_string(), "catu");
    assert_eq!(drafts(&session), [("cat".into(), "".into())]);
}

/// A text without an answer goes back, and its new edit is refused. Nobody
/// knows yet about the first one (third review, B9).
#[test]
fn a_text_that_may_be_there_keeps_its_mark() {
    let mut session = state(Life::InFlight);
    session.abandon();
    for _ in 0..3 {
        session.put_back(0, true);
        let edit = session.submit().unwrap().edit;
        let end = session.view.len();
        write(&mut session, end, end, "!", false);
        let then = Then::Draft;
        session.take(Event::Refused { edit, then });
        // What was typed behind it was never sent.
        let backup = session.backup();
        let marks: Vec<_> = backup
            .iter()
            .map(|kept| (kept.edit, kept.perhaps))
            .collect();
        assert_eq!(marks[..2], [(None, true), (None, false)]);
        assert_eq!(session.drafts.len(), 1);
        assert_eq!(drafts(&session)[0].0, "hel");
    }
    // Also in the next session.
    let (confirmed, earlier) = (text(&[(1, "ab")]), session.backup());
    let mut session = Session::resume(confirmed, 0, earlier);
    session.put_in(0);
    let edit = session.submit().unwrap().edit;
    let then = Then::Draft;
    session.take(Event::Refused { edit, then });
    assert_eq!(drafts(&session), [("hel".into(), "".into())]);
}

/// The user does not want the first part. The second keeps its place.
#[test]
fn a_part_can_be_discarded() {
    let mut session = state(Life::InFlight);
    session.abandon();
    session.discard(0, true);
    assert_eq!(drafts(&session), [("".into(), "lo".into())]);
    session.put_back(0, false);
    session.check();
    assert_eq!(session.view.to_string(), "ablo");
}

// The end of an edit.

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

/// The host cannot sign now. Its adapter keeps the request, so the edit stays
/// what it is: no other number, and the same place on screen (second review,
/// 7).
#[test]
fn a_pause_makes_no_new_edit() {
    let mut session = state(Life::InFlight);
    session.take(Event::Access(Access::Paused));
    session.take(changed(0, report(2, 0, 0, "X", name(2, 0)), None));
    session.take(Event::Access(Access::ReadWrite));
    assert_eq!(session.in_flight(), Some(1));
    assert_eq!(session.view.to_string(), "abhello");
    assert!(session.submit().is_none(), "the host has the edit");
    assert_eq!(session.requests, []);
    // The user need not wait for it.
    session.abandon();
    assert_eq!(session.view.to_string(), "Xab");
    assert_eq!(drafts(&session), [("hel".into(), "lo".into())]);
}

/// Only the host's word that an edit is not there and never will be gives its
/// text another number.
#[test]
fn a_refused_edit_goes_again_as_a_new_one() {
    let mut session = state(Life::InFlight);
    session.take(changed(0, report(2, 0, 0, "X", name(2, 0)), None));
    let (edit, then) = (1, Then::Again);
    session.take(Event::Refused { edit, then });
    assert_eq!(session.view.to_string(), "Xabhello");
    let again = session.submit().expect("it goes again");
    assert!(again.edit > 2, "under a new number");
    assert_eq!(again.base, 1);
}

/// While an edit is in flight, nobody looks at what is held. What does not fit
/// is found when it shows, and the edit still ends.
#[test]
fn a_held_report_can_be_wrong() {
    let mut session = state(Life::InFlight);
    // The `a` goes behind the `b`.
    let mut moved = Builder::new(2);
    moved.delete(Pos(0), 1).unwrap();
    moved.insert(Pos(1), "a", name(1, 0)).unwrap();
    session.take(changed(0, moved.finish().unwrap(), None));
    assert_eq!(session.gap, None);
    let (edit, then) = (1, Then::Draft);
    session.take(Event::Refused { edit, then });
    session.check();
    assert!(session.requests.contains(&Request::Resync { edit: None }));
    assert_eq!(session.view.to_string(), "ab");
    assert_eq!(drafts(&session), [("".into(), "hello".into())]);
}

/// An undo's answer can name a place that is not in the text.
#[test]
fn a_place_outside_the_text_does_not_fit() {
    let mut session = Session::open(text(&[(1, "ab")]), 0);
    session.undo(7);
    let edit = session.submit().unwrap().edit;
    let place = Some(Pos(3));
    let mut outside = answer(edit, &[]).unwrap();
    outside.place = place;
    session.take(changed(0, Changes::identity(2), Some(outside)));
    session.check();
    let edit = Some(edit);
    assert!(session.requests.contains(&Request::Resync { edit }));
}

/// A clock that goes back stands still.
#[test]
fn a_clock_that_goes_back_ends_nothing() {
    let mut session = state(Life::Queued);
    session.tick(5);
    session.take(changed(7, report(2, 0, 0, "X", name(2, 0)), None));
    session.tick(1);
    assert!(!session.closed);
    session.tick(4 + SNAPSHOT_WITHIN);
    assert!(!session.closed, "it does not count twice");
    session.tick(5 + SNAPSHOT_WITHIN);
    assert!(session.closed);
}

/// A call for a snapshot always ends. The time runs on over all pauses, and
/// does not begin again (third review, B2).
#[test]
fn a_snapshot_has_its_time() {
    let mut session = state(Life::Queued);
    session.take(changed(7, report(2, 0, 0, "X", name(2, 0)), None));
    let mut now = 0;
    for taken in 1..=SNAPSHOT_WITHIN {
        assert!(!session.closed);
        now += 1;
        session.tick(now);
        assert_eq!(session.closed, taken == SNAPSHOT_WITHIN);
        // A pause, however long, does not count.
        session.take(Event::Access(Access::Paused));
        now += 5 * SNAPSHOT_WITHIN;
        session.tick(now);
        session.take(Event::Access(Access::ReadWrite));
    }
    assert_eq!(session.view.to_string(), "abhello", "the last screen stays");
    assert_eq!(drafts(&session), [("".into(), "hello".into())]);
}

/// Loss of access does not stop the clock, only a pause does.
#[test]
fn a_snapshot_has_its_time_without_access_too() {
    let mut session = state(Life::InFlight);
    session.take(changed(7, report(2, 0, 0, "X", name(2, 0)), None));
    session.take(Event::Access(Access::ReadOnly));
    session.tick(SNAPSHOT_WITHIN);
    assert!(session.closed);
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

/// Two batches of one step. The second is given up, and is in the document
/// after all. An undo of the step has nothing of it below, so it takes back the
/// first alone (third review, B7).
#[test]
fn an_edit_that_was_given_up_is_not_undone_with_its_step() {
    let mut session = Session::open(text(&[(1, "ab")]), 0);
    let step = write(&mut session, 2, 2, "c", false);
    let edit = session.submit().unwrap().edit;
    let mine = report(2, 2, 0, "c", name(3, 0));
    session.take(changed(0, mine, answer(edit, &[run(3, 0, 1)])));
    session.replace("d", true);
    session.submit().unwrap();
    session.abandon();
    session.undo(step);
    let undo = session.submit().unwrap();
    assert_eq!((undo.base, undo.action), (1, Action::Undo { step }));
    // What the user gave up comes, and then the undo.
    session.take(changed(1, report(3, 3, 0, "d", name(4, 0)), None));
    let gone = report(4, 2, 1, "", name(3, 0));
    session.take(changed(2, gone, answer(undo.edit, &[])));
    session.check();
    assert_eq!(session.view.to_string(), "abd");
    assert_eq!(drafts(&session), [("d".into(), "".into())]);
}

// The caret (first review, B12).

#[test]
fn only_an_undo_moves_the_caret_to_its_text() {
    let place = |session: &mut Session| {
        let edit = session.submit().unwrap().edit;
        let gone = report(3, 2, 1, "", name(1, 0));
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

/// The limit: the text of the edit is reported before its answer, and the user
/// gives the edit up. Then its letters are anyone's, and a caret between them
/// has no letter to stay with (third review, B6).
#[test]
fn a_caret_in_a_text_that_was_given_up_goes_before_it() {
    let mut session = Session::open(text(&[]), 0);
    write(&mut session, 0, 0, "xy", false);
    session.submit().unwrap();
    session.select(Selection::caret(Pos(1)));
    session.take(changed(0, report(0, 0, 0, "xy", name(3, 0)), None));
    session.abandon();
    assert_eq!(session.view.to_string(), "xy");
    assert_eq!(session.selection.head, Pos(0));
}
