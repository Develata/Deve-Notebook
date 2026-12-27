//! The commands on the journal (S2 §1.8, "The commands"). They make no request of their
//! own, and reach a host only for an entry that needs one.

use super::{
    Found,
    args::Request,
    entry::{clears, file, made_by},
    error::Failure,
    output::{Answer, End, Json, Object, Outcome, Output, line},
    path::of_file,
    write::{give, rejected, settle},
};
use crate::{
    journal::{
        self, EntryId, Form, Head, Journal, Listed, Patience, Want,
        step::{self, Answer as Judged, Open, Role, Unsendable},
    },
    session::{Beside, Heard, Link, Stopped, Worked},
};
use deve_local::state::{StateError, StateRoot};
use deve_model::wire::ReceiptState;
use std::{ffi::CString, io::Write, time::Duration};

/// They try the lock of an entry once. One that another process holds is in flight.
const AT_ONCE: Patience = Patience::For(Duration::ZERO);

/// Do one of them.
pub async fn run(
    found: &Found,
    link: &mut Link,
    output: &mut Output<'_>,
    request: Request,
) -> Answer {
    let root = StateRoot::find(&found.root)?;
    let journal = root.as_ref().map(Journal::find).transpose()?.flatten();
    let command = Work {
        found,
        link,
        output,
    };
    match request {
        Request::List { all, status } => {
            let records = root.as_ref().map(journal::unknown_records).transpose()?;
            let records = records.unwrap_or_default();
            command.list(journal, records, all, status).await
        }
        Request::Resend(id) => command.resend(journal, id).await,
        Request::Abandon(id) => command.abandon(journal, id).await,
    }
}

struct Work<'a, 'o> {
    found: &'a Found,
    link: &'a mut Link,
    output: &'a mut Output<'o>,
}

/// An entry as `request list` finds it.
enum State {
    /// Another process works on it. Nothing was checked.
    InFlight,
    /// It fails its checks.
    Corrupt,
    /// Nobody works on it.
    Orphaned,
}

/// The name of a host's answer, if it is one about the request.
fn status(heard: &Heard) -> Option<&'static str> {
    Some(match heard {
        Heard::Unknown | Heard::Stranded | Heard::Unbound => "unknown",
        Heard::Waiting(_) => "waiting",
        Heard::Conflict => "conflict",
        Heard::Receipt(receipt, _) => match receipt.state {
            ReceiptState::Committed => "committed",
            ReceiptState::Rejected(_) => "rejected",
        },
        Heard::Refused(_) => return None,
    })
}

/// What the reader of a rejected receipt can do about it.
fn advised(heard: &Heard) -> Option<&'static str> {
    match heard {
        Heard::Receipt(receipt, _) => match &receipt.state {
            ReceiptState::Rejected(rejection) => Failure::advice(rejection.code),
            ReceiptState::Committed => None,
        },
        _ => None,
    }
}

/// What became of one entry, for the programs that asked for it.
fn row(id: EntryId, state: &str) -> Object {
    Object::new().put("id", &id).put("state", state)
}

fn table(rows: &Vec<Json>) -> Json {
    Object::new().put("entries", rows).value()
}

impl Work<'_, '_> {
    /// Check an entry, before anything is said or done on the strength of its head, its
    /// place included. Gives its head as far as it can be read, or `None` for an entry that
    /// is gone or of another store. A damaged one can be of any, and `all` takes every one.
    fn checked(
        &self,
        work: &mut journal::Work<'_>,
        head: Option<Head>,
        all: bool,
    ) -> Result<Option<(State, Option<Head>)>, StateError> {
        let (state, head) = match work.run()? {
            Want::End(step::End::Gone) => return Ok(None),
            Want::End(step::End::InFlight) => (State::InFlight, head),
            Want::End(_) => (State::Corrupt, head),
            Want::Status(entry) => (State::Orphaned, Some(entry.head.clone())),
            want => unreachable!("a check came to {want:?}"),
        };
        let wanted = all || matches!(state, State::Corrupt) || self.found.has(head.as_ref());
        Ok(wanted.then_some((state, head)))
    }

    /// The whole work on an entry in one of these roles.
    async fn work(&mut self, work: &mut journal::Work<'_>) -> Result<Worked, Stopped> {
        let worked = settle(self.link, self.output, work, true, None).await;
        if self.link.reached() {
            let place = &self.found.place;
            self.output.reached(place.repo, place.instance.clone());
        }
        worked
    }

    /// `records` are the names in `rejected/` that are none of a record's.
    async fn list(
        mut self,
        journal: Option<Journal<'_>>,
        records: Vec<CString>,
        all: bool,
        ask: bool,
    ) -> Answer {
        let (mut rows, mut unknown) = (Vec::new(), Vec::new());
        // Why the host has no answer about an entry. The entries are listed all the same.
        let mut failed: Option<End> = None;
        if let Some(mut journal) = journal {
            let look = journal.look()?;
            unknown.extend(look.unknown.iter().map(|name| ("journal", name.clone())));
            for Listed { id, head } in look.entries {
                let mut work = journal.work(id, Role::List, AT_ONCE);
                let Some((state, head)) = self.checked(&mut work, head, all)? else {
                    continue;
                };
                let here = self.found.has(head.as_ref());
                let (mut said, mut why, mut advice) = (None, None, None);
                if ask && here && failed.is_none() && matches!(state, State::Orphaned) {
                    match self.work(&mut work).await {
                        Ok(Worked {
                            end: step::End::Gone | step::End::InFlight,
                            ..
                        }) => unreachable!("it holds the lock"),
                        Ok(worked) => {
                            said = worked.heard.as_ref().and_then(status);
                            why = worked.heard.as_ref().and_then(rejected);
                            advice = worked.heard.as_ref().and_then(advised);
                            if let (None, step::End::Open(open)) = (said, worked.end) {
                                let open_for = Failure::open(open, &worked);
                                match open {
                                    // It can be asked about nowhere from here.
                                    Open::Unsendable(_) => why = Some(open_for),
                                    _ => failed = Some(open_for.into()),
                                }
                            }
                        }
                        Err(stopped) => failed = Some(stopped.into()),
                    }
                }
                let code = why.map(|why| why.code);
                self.listed(id, head.as_ref(), &state, said, code.as_deref(), advice)?;
                rows.push(entry_row(id, head.as_ref(), &state, said, code.as_deref()));
            }
        }
        unknown.extend(records.into_iter().map(|name| ("rejected", name)));
        let unknown: Vec<String> = unknown
            .iter()
            .map(|(directory, name)| format!("{directory}/{}", of_file(name.to_bytes())))
            .collect();
        self.output.people(|out| {
            let mut names = unknown.iter();
            names.try_for_each(|name| writeln!(out, "not of the journal: {}", line(name)))
        })?;
        let unknown: Vec<&str> = unknown.iter().map(String::as_str).collect();
        let table = Object::new()
            .put("entries", &rows)
            .put("unknown_files", &unknown)
            .value();
        match failed {
            None => Ok(Some(Box::new(table))),
            Some(failed) => {
                self.output.table(table);
                Err(failed)
            }
        }
    }

    /// One entry of a listing, for people.
    fn listed(
        &mut self,
        id: EntryId,
        head: Option<&Head>,
        state: &State,
        said: Option<&str>,
        code: Option<&str>,
        advice: Option<&str>,
    ) -> Result<(), End> {
        let mut words = vec![name(state).to_owned(), id.to_string()];
        words.extend([said, code].into_iter().flatten().map(str::to_owned));
        words.extend(head.map(made_by));
        if let Some(head) = head.filter(|head| !self.found.has(Some(head))) {
            words.push(format!("at {}", line(&of_file(&head.instance))));
        }
        self.output.people(|out| {
            writeln!(out, "{}", words.join(" "))?;
            advice.iter().try_for_each(|text| writeln!(out, "  {text}"))
        })
    }

    async fn resend(mut self, journal: Option<Journal<'_>>, id: Option<EntryId>) -> Answer {
        let gone = |id: EntryId| Failure::no_entry(id);
        let Some(mut journal) = journal else {
            return match id {
                Some(id) => Err(gone(id).into()),
                None => Ok(Some(Box::new(table(&Vec::new())))),
            };
        };
        let mut asked = Vec::new();
        for Listed { id: entry, head } in journal.look()?.entries {
            let mut work = journal.work(entry, Role::List, AT_ONCE);
            let state = match id {
                // It is worked on at once, and checked then.
                Some(id) if entry == id => State::Orphaned,
                Some(_) => continue,
                None => match self.checked(&mut work, head, false)? {
                    Some((state, _)) => state,
                    None => continue,
                },
            };
            asked.push((entry, state));
        }
        if let (Some(id), true) = (id, asked.is_empty()) {
            return Err(gone(id).into());
        }
        // Whatever stops this command, one that was asked for is still open then.
        self.output.unsettled(!asked.is_empty());
        let (mut rows, mut open, mut refused) = (Vec::new(), None::<End>, None);
        let only = id;
        let mut left = asked.into_iter();
        while let Some((id, state)) = left.next() {
            let mut work = journal.work(id, Role::Resend, AT_ONCE);
            let worked = match self.work(&mut work).await {
                Ok(worked) => worked,
                Err(stopped) => {
                    // Nobody worked on the rest, so they are as they were.
                    let rest = [(id, state)].into_iter().chain(left);
                    rows.extend(rest.map(|(id, state)| row(id, kept(&state)).value()));
                    // What ends the command is how it ended. The rows say the rest.
                    open = Some(stopped.into());
                    break;
                }
            };
            rows.push(match worked.end {
                // Its own command finished it in this moment.
                step::End::Gone if only == Some(id) => {
                    self.output.unsettled(false);
                    return Err(gone(id).into());
                }
                step::End::Gone => continue,
                step::End::InFlight => {
                    let failure = Failure::in_flight(&id.to_string());
                    self.stays(&failure)?;
                    open.get_or_insert(failure.into());
                    row(id, "in_flight").value()
                }
                step::End::Settled(_) => {
                    let heard = worked.heard.as_ref().expect("it has a receipt");
                    let entry = work.entry().expect("it was asked about");
                    let beside = Beside {
                        draft: None,
                        grant: self.link.grant(entry, heard).await,
                    };
                    if !give(self.output, &work, heard, &beside, true, true) {
                        return Err(self.output.not_given());
                    }
                    refused = refused.or_else(|| rejected(heard));
                    row(id, "settled").put("clear", clears(id).as_str()).value()
                }
                step::End::Open(why) => {
                    let mut failure = Failure::open(why, &worked);
                    failure.text = format!("{id}: {}", failure.text);
                    self.stays(&failure)?;
                    open.get_or_insert(failure.into());
                    let state = match why {
                        Open::Host(Judged::Waiting) => "waiting",
                        Open::Unsendable(Unsendable::Corrupt) => "corrupt",
                        _ => "kept",
                    };
                    row(id, state).value()
                }
                end => unreachable!("a resend came to {end:?}"),
            });
        }
        let table = table(&rows);
        if let Some(open) = open {
            self.output.table(table);
            return Err(open);
        }
        // Every result is given, so this is how it ended, whatever becomes of the last line.
        match refused {
            Some(refused) => {
                self.output.concluded(Outcome::Refused);
                self.output.table(table);
                Err(refused.into())
            }
            None => {
                self.output.concluded(Outcome::Done);
                Ok(Some(Box::new(table)))
            }
        }
    }

    /// An entry is not settled, for people.
    fn stays(&mut self, why: &Failure) -> Result<(), End> {
        self.output
            .people(|out| writeln!(out, "not settled: {}", line(&why.text)))
    }

    async fn abandon(mut self, journal: Option<Journal<'_>>, id: EntryId) -> Answer {
        let Some(mut journal) = journal else {
            return Err(Failure::no_entry(id).into());
        };
        let mut work = journal.work(id, Role::Abandon, AT_ONCE);
        let stays = |why: Failure| {
            let text = format!("{}: {}", why.code, why.text);
            Failure::not_abandonable(&text).instead_of(why)
        };
        let why: End = match self.work(&mut work).await {
            Err(Stopped::State(error)) => error.into(),
            // Nobody can say what became of it.
            Err(stopped) => stays(self.found.why(stopped)).into(),
            Ok(worked) => match worked.end {
                step::End::Gone => return Err(Failure::no_entry(id).into()),
                step::End::Dequeued(_) | step::End::Removed => {
                    self.output.concluded(Outcome::Done);
                    return self.removed(id, &work, &worked);
                }
                step::End::InFlight => Failure::in_flight(&id.to_string()).into(),
                step::End::Open(Open::NotGiven) => self.output.not_given(),
                step::End::Open(Open::Host(Judged::Unknown)) => Failure::not_abandonable(&format!(
                    "the host does not know the request: `deve request resend {id}` settles it once"
                ))
                .into(),
                step::End::Open(why) => stays(Failure::open(why, &worked)).into(),
                step::End::Settled(_) => unreachable!("it takes the result"),
            },
        };
        self.output.table(row(id, "kept").value());
        Err(why)
    }

    /// The entry is gone. A conflict is no receipt, so nothing said yet where it is kept.
    fn removed(&mut self, id: EntryId, work: &journal::Work<'_>, worked: &Worked) -> Answer {
        let conflict = worked.end == step::End::Dequeued(Judged::Conflict);
        let record = work.record().filter(|_| conflict);
        let late = may_still_commit(work, worked);
        self.output.people(|out| {
            writeln!(out, "removed {id}")?;
            if let Some(record) = record {
                writeln!(out, "  RequestConflict, record {}", line(&file(record)))?;
            }
            if late {
                writeln!(
                    out,
                    "  if it was sent before, the host may still carry it out"
                )?;
            }
            Ok(())
        })?;
        let row = row(id, "removed").put("may_still_commit", &late.then_some(true));
        Ok(Some(Box::new(row.value())))
    }
}

/// Whether a host may still carry out what was given up, if it was sent before (D145, D147).
fn may_still_commit(work: &journal::Work<'_>, worked: &Worked) -> bool {
    // A receipt or a conflict is the end of its request.
    if worked.end != step::End::Removed {
        return false;
    }
    match (&worked.heard, worked.unsendable) {
        (Some(Heard::Unbound), _) => true,
        // A resend of it that was on its way is judged again.
        (Some(Heard::Waiting(_)), _) => true,
        // One of an old host key ended with the host that had it (S2 §1.8).
        (Some(_), _) => false,
        // The same, where that key is not this device's either. Any session of its key can
        // have sent a signed entry.
        (None, Some(Unsendable::Key)) => {
            let form = work.entry().map(|entry| entry.form());
            !matches!(form, Some(Form::Command(_)))
        }
        // Another host has it, or it cannot be read: nobody was asked.
        (None, _) => true,
    }
}

/// What a resend says of an entry that it did not come to.
fn kept(state: &State) -> &'static str {
    match state {
        State::Corrupt => name(state),
        State::InFlight | State::Orphaned => "kept",
    }
}

fn name(state: &State) -> &'static str {
    match state {
        State::InFlight => "in_flight",
        State::Corrupt => "corrupt",
        State::Orphaned => "orphaned",
    }
}

/// One entry of a listing, for programs.
fn entry_row(
    id: EntryId,
    head: Option<&Head>,
    state: &State,
    said: Option<&str>,
    code: Option<&str>,
) -> Json {
    Object::new()
        .put("creating_key", &id.0.creating_key)
        .put("request_id", &id.0.request_id)
        .put("method", &head.map(|head| head.method.as_str()))
        .put("created", &head.and_then(|head| head.created))
        .put("state", name(state))
        .put("status", &said)
        // What an answer says of a rejection. Why there is none is for people.
        .put("code", &said.and(code))
        .value()
}
