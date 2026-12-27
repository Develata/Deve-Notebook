//! The life of an edit: every state against every event, and the cases of the
//! three reviews of 2026-12-25 one by one.

use crate::session::{
    AGE, BACKUP_AFTER, Life, SNAPSHOT_WITHIN, Session, paused, read_only, read_write, start,
};
use deve_editor::{
    Action, Answer, Builder, Changes, Code, Confirmed, EditId, Editor, Half, HostEvent, Name,
    NameRun, Names, Pos, Request, Revision, RunId, Selection, Splice, StepId, Then,
};

/// The name of a character of a run that is known by one byte.
pub fn name(run: u8, offset: u32) -> Name {
    let run = RunId([run; 32]);
    Name { run, offset }
}

pub fn run(run: u8, offset: u32, len: u32) -> NameRun {
    NameRun::new(name(run, offset), len).unwrap()
}

/// A text that came as one run each.
pub fn text(runs: &[(u8, &str)]) -> Confirmed {
    let runs: Vec<_> = runs.iter().map(|(id, text)| (*id, 0, *text)).collect();
    pieces(&runs)
}

/// The same for parts of runs, each with the place where it begins in its run.
fn pieces(runs: &[(u8, u32, &str)]) -> Confirmed {
    let all: String = runs.iter().map(|run| run.2).collect();
    let runs = runs
        .iter()
        .map(|(id, at, text)| run(*id, *at, text.chars().count() as u32));
    let names = Names::new(runs).unwrap();
    Confirmed::new(all.as_str().try_into().unwrap(), names).unwrap()
}

/// A report: a place, how much goes, and what comes under which name.
pub fn report(len: u32, at: u32, deleted: u32, text: &str, name: Name) -> Changes {
    let mut report = Builder::new(len);
    report.delete(Pos(at), deleted).unwrap();
    report.insert(Pos(at), text, name).unwrap();
    report.finish().unwrap()
}

pub fn changed(from: u64, changes: Changes, answer: Option<Answer>) -> HostEvent {
    HostEvent::Changed {
        from: Revision(from),
        to: Revision(from + 1),
        changes,
        answer,
    }
}

pub fn snapshot(revision: u64, text: &Confirmed, answer: Option<Answer>) -> HostEvent {
    HostEvent::Snapshot {
        revision: Revision(revision),
        text: text.text().clone(),
        names: text.names().clone(),
        answer,
    }
}

pub fn refused(edit: EditId, then: Then) -> HostEvent {
    let code = Code::from("no");
    HostEvent::Refused { edit, code, then }
}

pub fn unknown() -> HostEvent {
    let (edit, code) = (FIRST, Code::from("nobody knows"));
    HostEvent::Unknown { edit, code }
}

pub fn closed() -> HostEvent {
    let code = Code::from("gone");
    HostEvent::Closed { code }
}

/// The host speaks of the first edit.
pub const FIRST: EditId = EditId(1);

pub fn answer(edit: EditId, names: &[NameRun]) -> Option<Answer> {
    Some(Answer {
        edit,
        names: names.to_vec(),
        place: None,
    })
}

/// Selects a stretch and types over it.
fn write(session: &mut Session, from: u32, to: u32, text: &str, same_step: bool) -> StepId {
    session.select(Selection {
        anchor: Pos(from),
        head: Pos(to),
    });
    session.replace(text, same_step).1
}

/// What the next edit asks of the host.
fn submitted(session: &mut Session) -> Vec<Splice> {
    let next = session.submit().expect("something is left to do");
    let Action::Splices(splices) = next.action else {
        panic!("an edit");
    };
    splices
}

/// The texts of a draft: what may be in the document, and what is not.
fn drafts(session: &Session) -> Vec<(String, String)> {
    let drafts = session.drafts().iter().map(|draft| {
        [draft.perhaps(), draft.rest()].map(|part| {
            let words = part.iter().flat_map(|part| part.words());
            let words = words.map(|swap| match swap.gone.as_str() {
                "" => swap.come.clone(),
                gone => format!("{gone}→{}", swap.come),
            });
            words.collect::<Vec<_>>().join(",")
        })
    });
    drafts.map(|[perhaps, rest]| (perhaps, rest)).collect()
}

// The table.

/// `ab` is in the document. The user has typed `hel`, and then `lo`. If nothing
/// is in flight, both are one batch that can still grow.
pub fn state(life: Life) -> Session {
    let mut session = Session::open(&text(&[(1, "ab")]), 0);
    if life == Life::Idle {
        return session;
    }
    write(&mut session, 2, 2, "hel", false);
    if life == Life::InFlight {
        session.submit().unwrap();
    }
    session.replace("lo", life == Life::Queued);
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
        s.take(changed(0, changes, answer(FIRST, &[run(3, 0, 3)])));
    }),
    ("the edit, and nothing is left of it", |s| {
        s.take(HostEvent::Changed {
            from: Revision(0),
            to: Revision(0),
            changes: Changes::identity(2),
            answer: answer(FIRST, &[run(3, 0, 3)]),
        });
    }),
    ("a snapshot without it", |s| {
        s.take(snapshot(1, &text(&[(2, "X"), (1, "ab")]), None));
    }),
    ("a snapshot with it", |s| {
        s.take(snapshot(
            1,
            &text(&[(2, "X"), (1, "ab"), (3, "hel")]),
            answer(FIRST, &[run(3, 0, 3)]),
        ));
    }),
    ("refused, again", |s| {
        let (edit, then) = (FIRST, Then::Again);
        s.take(refused(edit, then));
    }),
    ("refused, again, while read only", |s| {
        s.take(read_only());
        s.requests.clear();
        let (edit, then) = (FIRST, Then::Again);
        s.take(refused(edit, then));
    }),
    ("refused, draft", |s| {
        let (edit, then) = (FIRST, Then::Draft);
        s.take(refused(edit, then));
    }),
    ("unknown", |s| drop(s.take(unknown()))),
    ("a change that does not follow", |s| {
        s.take(changed(7, report(2, 0, 0, "X", name(2, 0)), None));
    }),
    ("a change that does not fit", |s| {
        s.take(changed(0, report(9, 0, 0, "X", name(2, 0)), None));
    }),
    ("a snapshot that does not fit", |s| {
        s.take(snapshot(1, &text(&[(1, "ba")]), None));
    }),
    ("no snapshot in time", |s| {
        s.take(changed(7, report(2, 0, 0, "X", name(2, 0)), None));
        s.requests.clear();
        s.tick(SNAPSHOT_WITHIN);
    }),
    ("paused", |s| {
        s.take(paused());
        assert!(s.submit().is_none());
    }),
    ("read only", |s| {
        drop(s.take(read_only()));
    }),
    ("read and write", |s| {
        drop(s.take(read_write()));
    }),
    ("closed", |s| drop(s.take(closed()))),
    ("the user types", |s| {
        let end = s.editor.view().len();
        write(s, end, end, "!", true);
    }),
    ("time to submit", |s| drop(s.submit())),
    ("time to submit, while paused", |s| {
        s.take(paused());
        s.submit();
    }),
    ("time to submit, inside a gap", |s| {
        s.take(changed(7, report(2, 0, 0, "X", name(2, 0)), None));
        s.requests.clear();
        s.submit();
    }),
    ("time for a backup", |s| {
        s.tick(BACKUP_AFTER);
    }),
    ("the user gives up", |s| drop(s.give_up())),
];

const LIVES: [Life; 3] = [Life::Idle, Life::Queued, Life::InFlight];

/// The state after the event, the screen, the drafts and the requests.
fn cell(life: Life, act: Act) -> String {
    let mut session = state(life);
    let before = (session.life(), session.view());
    act(&mut session);
    session.check();
    let mut cell = Vec::new();
    if session.is_closed() || before != (session.life(), session.view()) {
        let life = match session.is_closed() {
            true => "Closed".into(),
            false => format!("{:?}", session.life()),
        };
        cell.push(format!("{life} `{}`", session.view()));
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
        Request::Submit { .. } => "+Submit",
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
| refused, again | — | — | +Backup +Submit |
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
| time for a backup | — | InFlight `abhello` +Backup +Submit | +Backup |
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
    let mut session = Session::open(&text(&[(1, "ab")]), 0);
    write(&mut session, 2, 2, "!", false);
    let edit = session.submit().unwrap().edit;
    queue(&mut session);
    session.take(changed(0, report(2, 0, 2, "", name(1, 0)), None));
    session.take(changed(1, report(0, 0, 0, "ab", name(1, 0)), None));
    let mine = report(2, 2, 0, "!", name(3, 0));
    session.take(changed(2, mine, answer(edit, &[run(3, 0, 1)])));
    session.check();
    assert!(session.drafts().is_empty());
    session.view()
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
    let mut session = Session::open(&text(&[(1, "a")]), 0);
    write(&mut session, 1, 1, "!", false);
    let edit = session.submit().unwrap().edit;
    write(&mut session, 0, 1, "", false);
    session.take(snapshot(
        1,
        &text(&[(2, "a"), (1, "a"), (3, "!")]),
        answer(edit, &[run(3, 0, 1)]),
    ));
    session.check();
    assert_eq!(submitted(&mut session)[0].at, Pos(1), "the user's own `a`");
}

// What the two hardest cases of the second review have become.

/// Letters that others typed go before the user's own, and the queue still
/// deletes its own. No answer can leave its text without a name (second
/// review, 3 and 5).
#[test]
fn a_deletion_follows_the_users_own_letter() {
    let mut session = Session::open(&text(&[(1, "a")]), 0);
    let splices = [(0, "x"), (1, "z")].map(|(at, text)| Splice {
        at: Pos(at),
        len: 0,
        text: text.into(),
    });
    let caret = Selection::caret(Pos(3));
    let command = |editor: &mut Editor, now| editor.edit(now, &splices, caret);
    session.call(command).unwrap();
    let edit = session.submit().unwrap().edit;
    session.take(changed(0, report(1, 0, 0, "x", name(2, 0)), None));
    assert_eq!(session.view(), "xaz", "nothing shows yet");
    write(&mut session, 0, 1, "", false);
    let mut mine = Builder::new(2);
    mine.insert(Pos(2), "z", name(3, 1)).unwrap();
    mine.insert(Pos(1), "x", name(3, 0)).unwrap();
    let names = answer(edit, &[run(3, 0, 2)]);
    session.take(changed(1, mine.finish().unwrap(), names));
    session.check();
    assert_eq!(session.editor.confirmed().text().to_string(), "xxaz");
    assert_eq!(submitted(&mut session)[0].at, Pos(1), "the second `x`");
}

/// Someone types an equal letter before a selected one. What is typed over the
/// selection replaces the selected letter (second review, 4).
#[test]
fn typing_replaces_what_was_selected() {
    let mut session = Session::open(&text(&[(1, "ab")]), 0);
    session.select(Selection {
        anchor: Pos(0),
        head: Pos(1),
    });
    session.take(snapshot(1, &text(&[(2, "a"), (1, "ab")]), None));
    session.replace("X", false);
    let splices = submitted(&mut session);
    assert_eq!((splices[0].at, splices[0].len), (Pos(1), 1));
}

/// The limit of what the editor can find: a host that gives a letter another
/// name says that it is gone, and the queued deletion with it (second review,
/// 1).
#[test]
fn a_renamed_letter_is_another_letter() {
    let mut session = Session::open(&text(&[(1, "a")]), 0);
    write(&mut session, 0, 1, "", false);
    session.take(snapshot(1, &text(&[(2, "a")]), None));
    assert_eq!(session.view(), "a");
    assert!(session.submit().is_none(), "nothing is left to delete");
}

/// The limit of what the editor looks for: a host gives a letter the name of
/// another one that is there. When that one goes and comes back, a queued
/// deletion follows the name (third review, B1).
#[test]
fn a_letter_under_a_name_that_is_there_misleads() {
    let mut session = Session::open(&text(&[(1, "a")]), 0);
    session.take(changed(0, report(1, 1, 0, "a", name(1, 0)), None));
    write(&mut session, 1, 2, "", false);
    session.take(changed(1, report(2, 0, 1, "", name(1, 0)), None));
    session.take(snapshot(3, &text(&[(1, "a"), (2, "a")]), None));
    session.check();
    assert_eq!(submitted(&mut session)[0].at, Pos(0));
}

// Drafts (second review, 10).

#[test]
fn a_snapshot_leaves_a_draft_its_place() {
    let mut session = Session::open(&text(&[(1, "abc")]), 0);
    write(&mut session, 1, 2, "", false);
    session.give_up();
    assert_eq!(drafts(&session), [("".into(), "b→".into())]);
    session.take(snapshot(1, &text(&[(2, "b"), (1, "abc")]), None));
    session.put_back(0, Half::Rest);
    assert_eq!(session.view(), "bac");
    assert_eq!(submitted(&mut session)[0].at, Pos(2));
}

/// `cat` is in flight, and the user has typed `u` over its `a`.
fn cat_and_u() -> Session {
    let mut session = Session::open(&text(&[]), 0);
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
    session.take(read_only());
    assert_eq!(drafts(&session), [("".into(), "a→u".into())]);
    cat_is_there(&mut session);
    session.take(read_write());
    session.put_back(0, Half::Rest);
    session.check();
    assert_eq!(session.view(), "cut");
}

/// The host refuses that edit instead. Then both are one draft (B5, F2).
#[test]
fn a_draft_joins_the_edit_it_was_typed_on() {
    let refused = |then| {
        let mut session = cat_and_u();
        session.take(read_only());
        if then == Then::Again {
            session.take(read_write());
        }
        let edit = FIRST;
        session.take(refused(edit, then));
        session
    };
    let mut session = refused(Then::Draft);
    assert_eq!(drafts(&session), [("".into(), "cut".into())]);
    session.take(read_write());
    session.put_back(0, Half::Rest);
    assert_eq!(session.view(), "cut");

    // It goes again under another number, and the draft stays on it.
    let mut session = refused(Then::Again);
    assert_eq!(drafts(&session), [("".into(), "a→u".into())]);
    session.submit().unwrap();
    cat_is_there(&mut session);
    session.put_back(0, Half::Rest);
    session.check();
    assert_eq!(session.view(), "cut");
}

/// Nobody knows about the edit, and the user puts back both parts.
#[test]
fn both_parts_of_a_draft_go_back() {
    let given_up = || {
        let mut session = cat_and_u();
        session.give_up();
        assert_eq!(drafts(&session), [("cat".into(), "a→u".into())]);
        session.put_back(0, Half::Perhaps);
        assert_eq!(session.view(), "cat");
        session
    };
    let mut session = given_up();
    session.put_back(0, Half::Rest);
    assert_eq!(session.view(), "cut");

    // The first part is in the document before the second goes back.
    let mut session = given_up();
    session.submit().unwrap();
    cat_is_there(&mut session);
    session.put_back(0, Half::Rest);
    assert_eq!(session.view(), "cut");

    // The first part leaves again, and the second goes with it.
    let mut session = given_up();
    let (edit, then) = (session.submit().unwrap().edit, Then::Draft);
    session.take(refused(edit, then));
    assert_eq!(drafts(&session), [("cat".into(), "a→u".into())]);

    // The second goes back first, and they are still in their order.
    let mut session = state(Life::InFlight);
    session.give_up();
    session.put_back(0, Half::Rest);
    session.put_back(0, Half::Perhaps);
    assert_eq!(session.view(), "abhello");
}

/// The limit: the user gives up, the edit comes after all, and nobody says that
/// it is the one of the draft. What the second part deleted there stays.
#[test]
fn nobody_says_whose_text_came_late() {
    let mut session = cat_and_u();
    session.give_up();
    session.take(changed(0, report(0, 0, 0, "cat", name(3, 0)), None));
    session.put_back(0, Half::Rest);
    session.check();
    assert_eq!(session.view(), "catu");
    assert_eq!(drafts(&session), [("cat".into(), "".into())]);
}

/// The user types over `from..to` of `start`, types `lo` behind it and gives
/// up. Then the text comes after all, in place of everything. Returns the view
/// with the second part put back.
fn late_in_place_of(start: &str, (from, to): (u32, u32), late: &str) -> String {
    let mut session = Session::open(&text(&[(1, start)]), 0);
    write(&mut session, from, to, "hel", false);
    session.submit().unwrap();
    session.replace("lo", false);
    session.give_up();
    let len = start.len() as u32;
    session.take(changed(0, report(len, 0, len, late, name(3, 0)), None));
    session.put_back(0, Half::Rest);
    session.check();
    session.view()
}

/// The text of an edit that was given up comes, and it replaced a word. What was
/// typed behind it stays behind it (code review of `E1`, B3).
#[test]
fn the_rest_stays_behind_a_replacement_that_came_late() {
    assert_eq!(late_in_place_of("a", (0, 1), "hel"), "hello");
}

/// The same for a text that replaced nothing itself, if others replaced what was
/// around it, behind it or before it.
#[test]
fn the_rest_stays_behind_a_text_that_came_with_a_replacement() {
    assert_eq!(late_in_place_of("ab", (1, 1), "Rhel"), "Rhello");
    assert_eq!(late_in_place_of("a", (0, 0), "helR"), "helRlo");
    assert_eq!(late_in_place_of("a", (1, 1), "Rhel"), "Rhello");
}

/// A text without an answer goes back, and its new edit is refused. Nobody
/// knows yet about the first one (third review, B9).
#[test]
fn a_text_that_may_be_there_keeps_its_mark() {
    let mut session = state(Life::InFlight);
    session.give_up();
    for _ in 0..3 {
        session.put_back(0, Half::Perhaps);
        let edit = session.submit().unwrap().edit;
        let end = session.editor.view().len();
        write(&mut session, end, end, "!", false);
        let then = Then::Draft;
        session.take(refused(edit, then));
        // What was typed behind it was never sent.
        let backup = session.editor.backup();
        let marks: Vec<_> = backup
            .iter()
            .map(|kept| (kept.edit, kept.perhaps))
            .collect();
        assert_eq!(marks[..2], [(None, true), (None, false)]);
        assert_eq!(session.drafts().len(), 1);
        assert_eq!(drafts(&session)[0].0, "hel");
    }
    // Also in the next session.
    let (confirmed, earlier) = (text(&[(1, "ab")]), session.editor.backup());
    let mut session = Session::resume(&confirmed, 0, earlier, 0);
    session.put_in(0);
    let edit = session.submit().unwrap().edit;
    let then = Then::Draft;
    session.take(refused(edit, then));
    assert_eq!(drafts(&session), [("hel".into(), "".into())]);
}

/// The user does not want the first part. The second keeps its place.
#[test]
fn a_part_can_be_discarded() {
    let mut session = state(Life::InFlight);
    session.give_up();
    session.discard(0, Half::Perhaps);
    assert_eq!(drafts(&session), [("".into(), "lo".into())]);
    session.put_back(0, Half::Rest);
    session.check();
    assert_eq!(session.view(), "ablo");
}

// The end of an edit.

/// `a → x` was refused. Then the user deletes the `a` alone, and somebody else
/// brings it back. To the draft it is gone with the user's own edit, whether the
/// host tells of both in one report or in two.
#[test]
fn a_draft_does_not_delete_again_what_the_user_deleted() {
    for at_once in [true, false] {
        let mut session = Session::open(&text(&[(1, "ab")]), 0);
        write(&mut session, 0, 1, "x", false);
        session.submit().unwrap();
        session.take(refused(FIRST, Then::Draft));
        assert_eq!(drafts(&session), [("".into(), "a→x".into())]);
        let delete = |editor: &mut Editor, now| editor.delete(now, Pos(0), Pos(1));
        session.call(delete).unwrap();
        let edit = session.submit().unwrap().edit;
        let gone = report(2, 0, 1, "", name(9, 0));
        let back = report(1, 0, 0, "a", name(1, 0));
        if at_once {
            session.take(changed(0, gone.then(&back).unwrap(), answer(edit, &[])));
        } else {
            session.take(changed(0, gone, answer(edit, &[])));
            session.take(changed(1, back, None));
        }
        assert_eq!(session.view(), "ab");
        session.put_back(0, Half::Rest);
        assert_eq!(session.view(), "xab");
    }
}

/// The answer got lost, the user puts the rest back, and the edit comes late.
#[test]
fn a_late_edit_is_there_once_with_its_rest() {
    let mut session = state(Life::InFlight);
    session.take(unknown());
    assert_eq!(drafts(&session), [("hel".into(), "lo".into())]);
    let late = report(2, 2, 0, "hel", name(3, 0));
    session.take(changed(0, late, None));
    session.put_back(0, Half::Rest);
    session.check();
    assert_eq!(session.view(), "abhello");
    // What may be in the document is still a draft of its own.
    assert_eq!(drafts(&session), [("hel".into(), "".into())]);
}

/// The `hel` of the user is lost, and what they typed on `abhel` since is a
/// draft. The `hel` comes after all, but another edit is in flight, so it does
/// not show yet. The draft is put back then, or a moment later. Returns the view
/// after both, which must be the same.
#[track_caller]
fn put_back_when_it_came(typed: &[(u32, u32, &str)], discards: bool) -> String {
    let views = [true, false].map(|waits| {
        let mut session = Session::open(&text(&[(1, "ab")]), 0);
        write(&mut session, 2, 2, "hel", false);
        session.submit().unwrap();
        for (from, to, text) in typed {
            write(&mut session, *from, *to, text, false);
        }
        session.take(unknown());
        write(&mut session, 0, 0, "x", false);
        let edit = session.submit().unwrap().edit;
        session.take(changed(0, report(2, 2, 0, "hel", name(3, 0)), None));
        assert_eq!(session.view(), "xab");
        let put_back = |session: &mut Session| {
            if discards {
                session.discard(0, Half::Perhaps);
            }
            session.put_back(0, Half::Rest);
            session.check();
        };
        if waits {
            put_back(&mut session);
        }
        let mine = report(5, 0, 0, "x", name(4, 0));
        session.take(changed(1, mine, answer(edit, &[run(4, 0, 1)])));
        if !waits {
            assert_eq!(session.view(), "xabhel");
            put_back(&mut session);
        }
        session.check();
        // It goes to the document from the place where it is seen.
        let mut sent = session.editor.confirmed().text().clone();
        assert_eq!(sent.to_string(), "xabhel");
        while let Some(next) = session.sent.pop_front() {
            assert_eq!(next.base, Revision(2));
            let Action::Splices(splices) = next.action else {
                panic!("no text");
            };
            let changes = Changes::from_splices(sent.len(), &splices).unwrap();
            sent.apply(&changes).unwrap();
        }
        if typed.len() == 1 {
            assert_eq!(sent, *session.editor.view());
        }
        session.view()
    });
    assert_eq!(views[0], views[1], "{typed:?}");
    views[0].clone()
}

/// What the host has said counts, also if it does not show yet. So the second
/// part goes back to where it would go a moment later (joint review of 6a).
#[test]
fn the_rest_goes_behind_a_first_part_that_does_not_show_yet() {
    for discards in [false, true] {
        for (typed, view) in [
            (&[(5, 5, "lo")][..], "xabhello"),
            // Between the two, and in front of both.
            (&[(5, 5, "lo"), (5, 5, "!")], "xabhel!lo"),
            (&[(5, 5, "lo"), (2, 2, "Z"), (3, 3, "!")], "xabZ!hello"),
            // Inside of it, and in its place.
            (&[(4, 4, "!"), (5, 5, "?")], "xabhel!?"),
            (&[(2, 5, "bye"), (5, 5, "!")], "xabhelbye!"),
            (&[(2, 5, "bye"), (2, 2, "!")], "xab!helbye"),
            (&[(1, 2, "B"), (5, 5, "lo")], "xaBhello"),
        ] {
            assert_eq!(put_back_when_it_came(typed, discards), view);
        }
    }
}

/// The same if nobody knows yet what has come, and if another text of the user's
/// is at the same place.
#[test]
fn the_rest_goes_behind_a_first_part_from_a_snapshot() {
    let mut session = state(Life::InFlight);
    session.take(unknown());
    session.take(changed(7, report(9, 0, 0, "X", name(2, 0)), None));
    assert!(session.editor.waits_for_snapshot());
    session.put_back(0, Half::Rest);
    assert_eq!(session.view(), "ablo");
    session.take(snapshot(8, &text(&[(1, "ab"), (3, "hel")]), None));
    session.check();
    assert_eq!(session.view(), "abhello");

    // The `x` can be on either side in the document.
    for (at, discards, view) in [
        (2, false, "abxhello"),
        (5, false, "abhelxlo"),
        (2, true, "abxhello"),
        (5, true, "abhelxlo"),
    ] {
        let mut session = state(Life::InFlight);
        session.take(unknown());
        write(&mut session, 2, 2, "x", false);
        let edit = session.submit().unwrap().edit;
        session.take(changed(0, report(2, 2, 0, "hel", name(3, 0)), None));
        if discards {
            session.discard(0, Half::Perhaps);
        }
        session.put_back(0, Half::Rest);
        assert_eq!(session.view(), "abxlo");
        let mine = report(5, at, 0, "x", name(4, 0));
        session.take(changed(1, mine, answer(edit, &[run(4, 0, 1)])));
        session.check();
        assert_eq!(session.view(), view);
    }
}

/// All replacements in a text of this length, as `(from, to, new)`.
fn replacements(len: u32, new: &'static str) -> impl Iterator<Item = (u32, u32, &'static str)> {
    let ranges = (0..=len).flat_map(move |from| (from..=len).map(move |to| (from, to)));
    let all = ranges.flat_map(move |(from, to)| [(from, to, ""), (from, to, new)]);
    all.filter(|(from, to, new)| from < to || !new.is_empty())
}

/// The same for every two edits. Meanwhile others have written something, or have
/// deleted a letter beside the first part. What they have written, the `Q`, can
/// be on the other side of the user's. In a few cases it is between two of them.
#[test]
fn it_is_the_same_to_put_the_rest_back_now_or_later() {
    let letters = [
        (1, 0, "a"),
        (1, 1, "b"),
        (3, 0, "hel"),
        (1, 2, "c"),
        (1, 3, "d"),
    ];
    let mut documents = vec![letters.to_vec()];
    for at in 1..5 {
        let mut one = letters.to_vec();
        one.insert(at, (2, 0, "Q"));
        documents.push(one);
    }
    for at in [1, 3] {
        let mut one = letters.to_vec();
        one.remove(at);
        documents.push(one.clone());
        one.insert(at, (2, 0, "Q"));
        documents.push(one);
    }
    let documents: Vec<_> = documents.iter().map(|letters| pieces(letters)).collect();
    let view = |edits: [(u32, u32, &str); 2], document: &Confirmed, waits| {
        let mut session = Session::open(&text(&[(1, "abcd")]), 0);
        write(&mut session, 2, 2, "hel", false);
        session.submit().unwrap();
        for (from, to, new) in edits {
            write(&mut session, from, to, new, false);
        }
        session.take(unknown());
        session.take(changed(7, report(9, 0, 0, "X", name(2, 0)), None));
        // The two can cancel out.
        let has_rest = session.drafts()[0].rest().is_some();
        if waits && has_rest {
            session.put_back(0, Half::Rest);
        }
        session.take(snapshot(8, document, None));
        if !waits && has_rest {
            session.put_back(0, Half::Rest);
        }
        session.view()
    };
    let (mut count, mut apart) = (0, 0);
    let is_apart = |view: &str| view.contains("yQz") || view.contains("zQy");
    for one @ (from, to, new) in replacements(7, "y") {
        let len = 7 - (to - from) + new.len() as u32;
        for two in replacements(len, "z") {
            for document in &documents {
                let [now, later] = [true, false].map(|waits| view([one, two], document, waits));
                let what = format!("{one:?} {two:?} {}: {now} {later}", document.text());
                assert_eq!(now.replace('Q', ""), later.replace('Q', ""), "{what}");
                count += 1;
                apart += usize::from(is_apart(&now) != is_apart(&later));
            }
        }
    }
    assert_eq!((count, apart), (22_716, 12));
}

/// The first part has text in two places. The user deletes the first text, and
/// the second one counts as before. The limit: what they typed directly before
/// the second one goes behind it, because it is behind the first one.
#[test]
fn the_rest_goes_behind_the_last_text_of_the_first_part() {
    for (deletes, at) in [(true, 4), (false, 5), (false, 4)] {
        let mut session = Session::open(&text(&[(1, "abcd")]), 0);
        let texts = [(1, "X"), (3, "Y")].map(|(at, text)| Splice {
            at: Pos(at),
            len: 0,
            text: text.into(),
        });
        let caret = Selection::caret(Pos(0));
        let both = |editor: &mut Editor, now| editor.edit(now, &texts, caret);
        session.call(both).unwrap();
        session.submit().unwrap();
        assert_eq!(session.view(), "aXbcYd");
        if deletes {
            write(&mut session, 1, 2, "", false);
        }
        write(&mut session, at, at, "z", false);
        session.take(unknown());
        session.take(changed(7, report(9, 0, 0, "Q", name(2, 0)), None));
        session.put_back(0, Half::Rest);
        assert_eq!(session.view(), "abczd");
        let all = [
            (1, 0, "a"),
            (3, 0, "X"),
            (1, 1, "bc"),
            (3, 1, "Y"),
            (1, 3, "d"),
        ];
        session.take(snapshot(8, &pieces(&all), None));
        session.check();
        assert_eq!(session.view(), "aXbcYzd");
    }
}

/// The limit: an edit goes as a whole. The user makes the `hel` bold, and both
/// marks go behind it.
#[test]
fn an_edit_on_both_sides_of_the_first_part_goes_behind_it() {
    let mut session = Session::open(&text(&[(1, "ab")]), 0);
    write(&mut session, 2, 2, "hel", false);
    session.submit().unwrap();
    let mark = |at| Splice {
        at: Pos(at),
        len: 0,
        text: "**".into(),
    };
    let marks = [mark(2), mark(5)];
    let bold = |editor: &mut Editor, now| editor.edit(now, &marks, Selection::caret(Pos(9)));
    session.call(bold).unwrap();
    assert_eq!(session.view(), "ab**hel**");
    session.take(unknown());
    session.take(changed(7, report(9, 0, 0, "X", name(2, 0)), None));
    session.put_back(0, Half::Rest);
    session.take(snapshot(8, &text(&[(1, "ab"), (3, "hel")]), None));
    session.check();
    assert_eq!(session.view(), "abhel****");
}

/// Once all has shown, the text is a queued one like any other, and stays before
/// what others put into its gap.
#[test]
fn the_rest_lets_others_in_front_of_it_only_until_all_shows() {
    let mut session = state(Life::InFlight);
    session.take(unknown());
    let gap = changed(7, report(9, 0, 0, "X", name(2, 0)), None);
    session.take(gap);
    session.put_back(0, Half::Rest);
    // A pause keeps it here.
    session.take(paused());
    session.take(snapshot(8, &text(&[(1, "ab"), (3, "hel")]), None));
    assert_eq!(session.view(), "abhello");
    session.take(changed(8, report(5, 5, 0, "X", name(2, 0)), None));
    session.check();
    assert_eq!(session.view(), "abhelloX");
}

/// Also in a draft. The user does not want the `hel`, and puts the `lo` back
/// when all has shown and others have gone on.
#[test]
fn a_draft_lets_others_in_front_of_it_only_until_all_shows() {
    let mut session = state(Life::InFlight);
    session.take(unknown());
    session.take(changed(7, report(9, 0, 0, "X", name(2, 0)), None));
    session.discard(0, Half::Perhaps);
    session.take(snapshot(8, &text(&[(1, "ab"), (3, "hel")]), None));
    session.take(changed(8, report(5, 5, 0, "X", name(2, 0)), None));
    assert_eq!(session.view(), "abhelX");
    session.put_back(0, Half::Rest);
    session.check();
    assert_eq!(session.view(), "abhelloX");
}

/// The limit: nothing waits when the second part goes back. It is text like any
/// other then, and the first part is the text of somebody else.
#[test]
fn a_first_part_that_comes_only_later_goes_behind_the_rest() {
    let mut session = state(Life::InFlight);
    session.take(unknown());
    write(&mut session, 0, 0, "x", false);
    let edit = session.submit().unwrap().edit;
    session.put_back(0, Half::Rest);
    session.take(changed(0, report(2, 2, 0, "hel", name(3, 0)), None));
    let mine = report(5, 0, 0, "x", name(4, 0));
    session.take(changed(1, mine, answer(edit, &[run(4, 0, 1)])));
    session.check();
    assert_eq!(session.view(), "xablohel");
}

/// The `lo` waits for the `hel`. Then it goes into another draft with a text far
/// behind it, and comes back without that text. It still waits for the `hel`.
#[test]
fn the_rest_of_two_drafts_goes_behind_the_first_part_of_both() {
    let mut session = Session::open(&text(&[(1, "abcd")]), 0);
    write(&mut session, 2, 2, "hel", false);
    session.submit().unwrap();
    write(&mut session, 5, 5, "lo", false);
    session.take(unknown());
    write(&mut session, 4, 4, "x", false);
    session.submit().unwrap();
    session.take(changed(7, report(9, 0, 0, "X", name(2, 0)), None));
    session.put_back(0, Half::Rest);
    assert_eq!(session.view(), "ablocdx");
    session.give_up();
    let parts = [("hel".into(), "".into()), ("x".into(), "lo".into())];
    assert_eq!(drafts(&session), parts);
    session.put_back(1, Half::Rest);
    assert_eq!(session.view(), "ablocd");
    let all = pieces(&[(1, 0, "ab"), (3, 0, "hel"), (1, 2, "cd")]);
    session.take(snapshot(8, &all, None));
    session.check();
    assert_eq!(session.view(), "abhellocd");
}

/// The user has replaced the first part and a letter behind it, or has deleted
/// both. Others have written behind that letter, and that is not between two
/// texts of the user's.
#[test]
fn a_text_behind_a_replaced_first_part_stays_behind_what_came() {
    for (typed, view) in [
        (&[(2, 6, "bye"), (5, 5, "!")][..], "abhelbye!Qd"),
        (
            &[(5, 5, "lo"), (2, 5, ""), (4, 5, ""), (4, 4, "!")],
            "abhello!Qd",
        ),
    ] {
        for waits in [true, false] {
            let mut session = Session::open(&text(&[(1, "abcd")]), 0);
            write(&mut session, 2, 2, "hel", false);
            session.submit().unwrap();
            for (from, to, new) in typed {
                write(&mut session, *from, *to, new, false);
            }
            session.take(unknown());
            session.take(changed(7, report(9, 0, 0, "X", name(2, 0)), None));
            if waits {
                session.put_back(0, Half::Rest);
            }
            let all = [
                (1, 0, "ab"),
                (3, 0, "hel"),
                (1, 2, "c"),
                (2, 0, "Q"),
                (1, 3, "d"),
            ];
            session.take(snapshot(8, &pieces(&all), None));
            if !waits {
                session.put_back(0, Half::Rest);
            }
            session.check();
            assert_eq!(session.view(), view, "{waits}");
        }
    }
}

/// The change with the answer is the one that got lost.
#[test]
fn a_gap_can_swallow_the_answer() {
    let mut session = state(Life::InFlight);
    session.take(changed(1, report(5, 0, 0, "X", name(2, 0)), None));
    let edit = Some(FIRST);
    assert_eq!(session.requests, [Request::Resync { edit }]);
    // What comes before the snapshot does not count.
    session.take(changed(2, report(6, 0, 0, "Y", name(4, 0)), None));
    assert_eq!(session.view(), "abhello");
    assert!(session.submit().is_none());
    session.take(snapshot(
        3,
        &text(&[(4, "Y"), (2, "X"), (1, "ab"), (3, "hel")]),
        answer(FIRST, &[run(3, 0, 3)]),
    ));
    session.check();
    assert_eq!(session.view(), "YXabhello");
    let next = session.submit().expect("the rest goes now");
    assert_eq!(next.base, Revision(3));
}

/// The call for a snapshot named no edit, so the snapshot could not tell about
/// one that goes out after the call.
#[test]
fn nothing_goes_out_inside_a_gap() {
    let mut session = state(Life::Queued);
    session.take(changed(1, report(5, 0, 0, "X", name(2, 0)), None));
    assert_eq!(session.requests, [Request::Resync { edit: None }]);
    assert!(session.submit().is_none());
    session.take(snapshot(2, &text(&[(2, "X"), (1, "ab")]), None));
    assert_eq!(session.submit().map(|sent| sent.base), Some(Revision(2)));
}

/// The host cannot sign now. Its adapter keeps the request, so the edit stays
/// what it is: no other number, and the same place on screen (second review,
/// 7).
#[test]
fn a_pause_makes_no_new_edit() {
    let mut session = state(Life::InFlight);
    session.take(paused());
    session.take(changed(0, report(2, 0, 0, "X", name(2, 0)), None));
    session.take(read_write());
    assert_eq!(session.in_flight(), Some(FIRST));
    assert_eq!(session.view(), "abhello");
    assert!(session.submit().is_none(), "the host has the edit");
    assert_eq!(session.requests, []);
    // The user need not wait for it.
    session.give_up();
    assert_eq!(session.view(), "Xab");
    assert_eq!(drafts(&session), [("hel".into(), "lo".into())]);
}

/// Only the host's word that an edit is not there and never will be gives its
/// text another number.
#[test]
fn a_refused_edit_goes_again_as_a_new_one() {
    let mut session = state(Life::InFlight);
    session.take(changed(0, report(2, 0, 0, "X", name(2, 0)), None));
    let (edit, then) = (FIRST, Then::Again);
    session.take(refused(edit, then));
    assert_eq!(session.view(), "Xabhello");
    let again = session.submit().expect("it goes again");
    assert!(again.edit > EditId(2), "under a new number");
    assert_eq!(again.base, Revision(1));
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
    assert!(!session.editor.waits_for_snapshot());
    let (edit, then) = (FIRST, Then::Draft);
    session.take(refused(edit, then));
    session.check();
    assert!(session.requests.contains(&Request::Resync { edit: None }));
    assert_eq!(session.view(), "ab");
    assert_eq!(drafts(&session), [("".into(), "hello".into())]);
}

/// An undo's answer can name a place that is not in the text.
#[test]
fn a_place_outside_the_text_does_not_fit() {
    let mut session = Session::open(&text(&[(1, "ab")]), 0);
    write(&mut session, 2, 2, "c", false);
    let edit = session.submit().unwrap().edit;
    let mine = report(2, 2, 0, "c", name(3, 0));
    session.take(changed(0, mine, answer(edit, &[run(3, 0, 1)])));
    assert!(session.undo());
    let edit = session.submit().unwrap().edit;
    let mut outside = answer(edit, &[]).unwrap();
    outside.place = Some(Pos(4));
    session.take(changed(1, Changes::identity(3), Some(outside)));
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
    assert!(!session.is_closed());
    session.tick(4 + SNAPSHOT_WITHIN);
    assert!(!session.is_closed(), "it does not count twice");
    session.tick(5 + SNAPSHOT_WITHIN);
    assert!(session.is_closed());
}

/// A call for a snapshot always ends. The time runs on over all pauses, and
/// does not begin again (third review, B2).
#[test]
fn a_snapshot_has_its_time() {
    let mut session = state(Life::Queued);
    session.take(changed(7, report(2, 0, 0, "X", name(2, 0)), None));
    let mut now = 0;
    for taken in 1..=SNAPSHOT_WITHIN {
        assert!(!session.is_closed());
        now += 1;
        session.tick(now);
        assert_eq!(session.is_closed(), taken == SNAPSHOT_WITHIN);
        // A pause, however long, does not count.
        session.take(paused());
        now += 5 * SNAPSHOT_WITHIN;
        session.tick(now);
        session.take(read_write());
    }
    assert_eq!(session.view(), "abhello", "the last screen stays");
    assert_eq!(drafts(&session), [("".into(), "hello".into())]);
}

/// The time is over, and the next call brings a word of the host or of the user.
/// The session ends first, and its draft is still saved.
#[test]
fn a_late_word_finds_the_session_over() {
    let acts: [Act; 3] = [
        |s| drop(s.take(paused())),
        |s| drop(s.take(snapshot(8, &text(&[(1, "ab")]), None))),
        |s| drop(s.give_up()),
    ];
    for act in acts {
        let mut session = state(Life::Queued);
        session.take(changed(7, report(2, 0, 0, "X", name(2, 0)), None));
        session.requests.clear();
        session.now = SNAPSHOT_WITHIN;
        act(&mut session);
        session.check();
        assert!(session.is_closed());
        assert_eq!(drafts(&session), [("".into(), "hello".into())]);
        assert!(matches!(session.requests[..], [Request::Backup(_)]));
    }
}

/// Loss of access does not stop the clock, only a pause does.
#[test]
fn a_snapshot_has_its_time_without_access_too() {
    let mut session = state(Life::InFlight);
    session.take(changed(7, report(2, 0, 0, "X", name(2, 0)), None));
    session.take(read_only());
    session.tick(SNAPSHOT_WITHIN);
    assert!(session.is_closed());
}

/// An undo has nothing on screen, so nothing goes with it.
#[test]
fn a_refused_undo_takes_nothing_along() {
    let mut session = Session::open(&text(&[(1, "ab")]), 0);
    write(&mut session, 2, 2, "c", false);
    let edit = session.submit().unwrap().edit;
    let mine = report(2, 2, 0, "c", name(3, 0));
    session.take(changed(0, mine, answer(edit, &[run(3, 0, 1)])));
    assert!(session.undo());
    let edit = session.submit().unwrap().edit;
    write(&mut session, 3, 3, "d", false);
    let then = Then::Draft;
    session.take(refused(edit, then));
    session.check();
    assert_eq!(session.view(), "abcd");
    assert!(session.drafts().is_empty());
}

/// A user who types so fast that only the age closes a batch. The first `c` is
/// in the document, and the `d` of the same step is in flight.
fn two_batches() -> (Session, StepId) {
    let mut start = start(&text(&[(1, "ab")]), 0);
    start.timing.pause = 10 * AGE;
    let mut session = Session::try_open(start, 0).unwrap();
    session.select(Selection::caret(Pos(2)));
    let (_, step) = session.replace("c", true);
    session.tick(AGE);
    let edit = session.sent.pop_front().unwrap().edit;
    assert_eq!(session.replace("d", true).1, step);
    let mine = report(2, 2, 0, "c", name(3, 0));
    session.take(changed(0, mine, answer(edit, &[run(3, 0, 1)])));
    session.tick(2 * AGE);
    assert_eq!(session.sent.pop_front().unwrap().step, step);
    (session, step)
}

/// The first batch of a step is in the document, the second is refused.
#[test]
fn half_a_step_can_be_undone() {
    let (mut session, step) = two_batches();
    let (edit, then) = (session.in_flight().unwrap(), Then::Draft);
    session.take(refused(edit, then));
    assert_eq!(session.view(), "abc");

    // Nothing of this one ever was in the document.
    write(&mut session, 3, 3, "e", false);
    let edit = session.submit().unwrap().edit;
    session.take(refused(edit, then));
    assert!(session.undo());
    assert_eq!(session.submit().unwrap().action, Action::Undo(step));
    assert!(!session.undo(), "no other step is left");
}

/// Two batches of one step. The second is given up, and is in the document
/// after all. An undo of the step has nothing of it below, so it takes back the
/// first alone (third review, B7).
#[test]
fn an_edit_that_was_given_up_is_not_undone_with_its_step() {
    let (mut session, step) = two_batches();
    session.give_up();
    assert!(session.undo());
    let undo = session.submit().unwrap();
    assert_eq!((undo.base, undo.action), (Revision(1), Action::Undo(step)));
    // What the user gave up comes, and then the undo.
    session.take(changed(1, report(3, 3, 0, "d", name(4, 0)), None));
    let gone = report(4, 2, 1, "", name(3, 0));
    session.take(changed(2, gone, answer(undo.edit, &[])));
    session.check();
    assert_eq!(session.view(), "abd");
    assert_eq!(drafts(&session), [("d".into(), "".into())]);
}

/// The same in the other order. What the user gave up is below the undo then,
/// and both batches have one intent. So the undo takes back both.
#[test]
fn an_undo_takes_what_was_given_up_if_it_is_below() {
    let (mut session, step) = two_batches();
    session.give_up();
    session.take(changed(1, report(3, 3, 0, "d", name(4, 0)), None));
    assert_eq!(session.view(), "abcd");
    assert!(session.undo());
    let undo = session.submit().unwrap();
    assert_eq!((undo.base, undo.action), (Revision(2), Action::Undo(step)));
    let gone = report(4, 2, 2, "", name(3, 0));
    session.take(changed(2, gone, answer(undo.edit, &[])));
    session.check();
    assert_eq!(session.view(), "ab");
    assert_eq!(drafts(&session), [("d".into(), "".into())]);
}

// The caret (first review, B12).

#[test]
fn only_an_undo_moves_the_caret_to_its_text() {
    let place = |session: &mut Session| {
        let edit = session.submit().unwrap().edit;
        let gone = report(3, 2, 1, "", name(1, 0));
        session.take(HostEvent::Changed {
            from: Revision(1),
            to: Revision(2),
            changes: gone,
            answer: Some(Answer {
                edit,
                names: Vec::new(),
                place: Some(Pos(2)),
            }),
        });
        session.editor.selection().head
    };
    let undone = || {
        let mut session = Session::open(&text(&[(1, "ab")]), 0);
        write(&mut session, 2, 2, "c", false);
        let edit = session.submit().unwrap().edit;
        let mine = report(2, 2, 0, "c", name(3, 0));
        session.take(changed(0, mine, answer(edit, &[run(3, 0, 1)])));
        session.select(Selection::caret(Pos(0)));
        assert!(session.undo());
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
    let mut session = Session::open(&text(&[]), 0);
    write(&mut session, 0, 0, "xy", false);
    session.submit().unwrap();
    session.select(Selection::caret(Pos(1)));
    session.take(changed(0, report(0, 0, 0, "xy", name(3, 0)), None));
    session.give_up();
    assert_eq!(session.view(), "xy");
    assert_eq!(session.editor.selection().head, Pos(0));
}

/// Two unknown entries on disk after a crash. Only the second can still arrive.
/// It cannot overtake the backup that removes the skipped deletion.
#[test]
fn a_skipped_deletion_cannot_hide_the_next_submission_after_a_crash() {
    for backups in [true, false] {
        let mut options = start(&text(&[(1, "a")]), 0);
        options.backups = backups;
        let mut session = Session::try_open(options, 0).unwrap();
        write(&mut session, 0, 0, "p", false);
        let first = session.submit().unwrap().edit;
        session
            .call(|e, now| e.delete(now, Pos(1), Pos(2)))
            .unwrap();
        session.replace("b", false);
        session.call(Editor::end_step);
        session.tick(BACKUP_AFTER);
        if backups {
            let Some(Request::Backup(file)) = session.requests.last() else {
                panic!("a file with all three edits")
            };
            assert_eq!(file.len(), 3);
            assert_eq!(file[1].words[0].gone, "a");
            assert_eq!(file[2].words[0].come, "b");
        }
        session.requests.clear();
        session.now += 1;
        let both = report(1, 0, 1, "p", name(2, 0));
        session.take(changed(0, both, answer(first, &[run(2, 0, 1)])));
        assert_eq!(session.view(), "pb");
        let Some((Request::Submit { edit, .. }, before)) = session.requests.split_last() else {
            panic!("the insertion after the skipped deletion")
        };
        if backups {
            let [Request::Backup(file)] = before else {
                panic!("the backup that removes the skipped edit must go first")
            };
            assert_eq!(file.len(), 1);
            assert_eq!(file[0].edit, Some(*edit));
            assert_eq!(file[0].words[0].come, "b");
        } else {
            assert!(before.is_empty());
        }
    }
}

/// The answer comes while a second edit cannot leave. The next backup has only
/// that one, and it comes in its time.
#[test]
fn an_answered_edit_leaves_the_backup_while_another_waits() {
    let mut session = state(Life::InFlight);
    session.tick(BACKUP_AFTER);
    let come = |session: &mut Session| match session.requests.pop() {
        Some(Request::Backup(kept)) => {
            let words = kept.into_iter().flat_map(|kept| kept.words);
            words.map(|swap| swap.come).collect::<Vec<_>>()
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(come(&mut session), ["hel", "lo"]);
    session.take(paused());
    let mine = report(2, 2, 0, "hel", name(3, 0));
    session.take(changed(0, mine, answer(FIRST, &[run(3, 0, 3)])));
    assert_eq!(session.requests, []);
    assert_eq!(session.editor.next_call(), Some(2 * BACKUP_AFTER));
    session.tick(2 * BACKUP_AFTER);
    assert_eq!(come(&mut session), ["lo"]);
}

/// Even if nothing leaves for a draft, the file must forget both edits.
#[test]
fn cancelled_edits_leave_the_backup_while_an_answer_waits() {
    let mut session = Session::open(&text(&[]), 0);
    session.replace("p", false);
    let first = session.submit().unwrap().edit;
    session.replace("x", false);
    session
        .call(|e, now| e.delete(now, Pos(1), Pos(2)))
        .unwrap();
    session.tick(BACKUP_AFTER);
    assert!(matches!(session.requests.last(), Some(Request::Backup(file)) if file.len() == 3));
    session.requests.clear();
    session.now += 1;
    session.take(read_only());
    assert!(session.drafts().is_empty());
    assert_eq!(session.view(), "p");
    session.take(paused());
    if session.requests.is_empty() {
        let due = session.editor.next_call().expect("the file still has x");
        assert!(due <= session.now + BACKUP_AFTER);
        session.tick(due);
    }
    let [Request::Backup(file)] = &session.requests[..] else {
        panic!("only p remains")
    };
    assert_eq!(file.len(), 1);
    assert_eq!(file[0].edit, Some(first));
}

#[test]
fn retrying_an_undo_does_not_bring_the_backup_forward() {
    let mut session = Session::open(&text(&[]), 0);
    session.replace("p", false);
    let first = session.submit().unwrap().edit;
    let mine = report(0, 0, 0, "p", name(2, 0));
    session.take(changed(0, mine, answer(first, &[run(2, 0, 1)])));
    assert!(session.undo());
    let undo = session.submit().unwrap().edit;
    session.replace("b", false);
    session.call(Editor::end_step);
    session.requests.clear();
    session.take(refused(undo, Then::Again));
    assert!(matches!(
        &session.requests[..],
        [Request::Submit {
            action: Action::Undo(_),
            ..
        }]
    ));
    assert_eq!(session.editor.next_call(), Some(BACKUP_AFTER));
}

/// A closed session has no next tick. The last write has to clear the file
/// even when the queue cancels to an empty draft.
#[test]
fn closing_clears_cancelled_edits_without_a_timer() {
    for timeout in [false, true] {
        let mut s = Session::open(&text(&[]), 0);
        s.take(changed(1, Changes::identity(0), None));
        assert_eq!(s.requests, [Request::Resync { edit: None }]);
        s.replace("x", false);
        s.call(|e, now| e.delete(now, Pos(0), Pos(1))).unwrap();
        s.tick(BACKUP_AFTER);
        assert!(matches!(s.requests.last(), Some(Request::Backup(file)) if file.len() == 2));
        s.requests.clear();
        if timeout {
            s.tick(SNAPSHOT_WITHIN);
        } else {
            s.now += 1;
            s.take(closed());
        }
        assert!(s.editor.closed().is_some());
        assert!(s.drafts().is_empty());
        assert_eq!(s.editor.next_call(), None);
        assert_eq!(s.requests, [Request::Backup(vec![])]);
        s.requests.clear();
        s.tick(SNAPSHOT_WITHIN + BACKUP_AFTER);
        assert!(s.requests.is_empty());
    }
}
