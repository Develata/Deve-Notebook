//! The commands on the journal (S2 §1.8, "The commands"). They make no request of their
//! own, and reach a host only for an entry that needs one.

use super::{
    Found,
    args::Request,
    entry::{about, made_by},
    error::Failure,
    output::{Answer, End, Json, Object, Output, line},
    write::{give, rejected},
};
use crate::{
    journal::{
        EntryId, Head, Journal, Listed, Want,
        step::{self, Answer as Judged, Open, Role, Unsendable},
    },
    session::{Heard, Link, Stopped},
    state::StateRoot,
};
use deve_model::wire::{Bytes, ReceiptState};
use std::{io::Write, time::Instant};

/// Do one of them.
pub async fn run(found: &Found, output: &mut Output<'_>, request: Request) -> Answer {
    let root = StateRoot::find(&found.root)?;
    let journal = root.as_ref().map(Journal::find).transpose()?.flatten();
    let mut link = Link::new(found.place.clone(), found.until);
    let command = Work {
        found,
        link: &mut link,
        output,
    };
    match request {
        Request::List { all, status } => command.list(journal, all, status).await,
        Request::Resend(id) => command.resend(journal, id).await,
        Request::Abandon(id) => command.abandon(journal, id).await,
    }
}

struct Work<'a, 'o> {
    found: &'a Found,
    link: &'a mut Link,
    output: &'a mut Output<'o>,
}

/// What one of these commands found out about an entry.
struct Row {
    /// `orphaned`, `in_flight`, or `removed` once it is gone.
    state: &'static str,
    /// The host's answer, if it was asked and had one.
    status: Option<&'static str>,
    /// The stable code of what is wrong with it.
    code: Option<String>,
}

impl Row {
    fn new(state: &'static str) -> Self {
        Self {
            state,
            status: None,
            code: None,
        }
    }

    /// The host was asked about it.
    fn asked(state: &'static str, link: &Link) -> Self {
        let status = link.heard().map(|heard| match heard {
            Heard::Unknown => "unknown",
            Heard::Waiting(_) => "waiting",
            Heard::Conflict => "conflict",
            Heard::Refused(_) => "refused",
            Heard::Receipt(receipt, _) => match receipt.state {
                ReceiptState::Committed => "committed",
                ReceiptState::Rejected(_) => "rejected",
            },
        });
        Self {
            status,
            code: link.heard().and_then(rejected).map(|failure| failure.code),
            ..Self::new(state)
        }
    }

    fn with(self, code: &str) -> Self {
        Self {
            code: Some(code.to_owned()),
            ..self
        }
    }

    fn object(&self, id: EntryId, head: Option<&Head>) -> Object {
        about(id, head)
            .put("state", self.state)
            .put("status", &self.status)
            .put("code", &self.code.as_deref())
    }

    fn line(&self, id: EntryId, head: Option<&Head>) -> String {
        let mut said = format!("{} {id}", self.state);
        for word in [self.status, self.code.as_deref()].into_iter().flatten() {
            said.push_str(&format!(" {word}"));
        }
        if let Some(head) = head {
            said.push_str(&format!(" {}", made_by(head)));
        }
        said
    }
}

impl Work<'_, '_> {
    /// The whole work on an entry in one of these roles.
    async fn work(&mut self, work: &mut crate::journal::Work<'_>) -> Result<step::End, Stopped> {
        let Self {
            link,
            output,
            found,
        } = self;
        let end = link
            .work(work, |work, heard| give(output, work, heard, true))
            .await;
        if link.reached() {
            output.reached(found.place.repo, found.place.instance.clone());
        }
        end
    }

    async fn list(mut self, journal: Option<Journal<'_>>, all: bool, status: bool) -> Answer {
        let (mut rows, mut unknown) = (Vec::new(), Vec::new());
        if let Some(mut journal) = journal {
            let look = journal.look()?;
            for name in look.unknown {
                unknown.push(format!("journal/{}", name.to_string_lossy()));
            }
            for name in journal.unknown_records()? {
                unknown.push(format!("rejected/{}", name.to_string_lossy()));
            }
            for Listed { id, head } in look.entries {
                if !all && !self.found.has(head.as_ref()) {
                    continue;
                }
                let Some(row) = self.listed(&mut journal, id, head.as_ref(), status).await? else {
                    continue;
                };
                self.output
                    .people(|out| writeln!(out, "{}", row.line(id, head.as_ref())))?;
                let mut object = row.object(id, head.as_ref());
                if let Some(head) = head.as_ref().filter(|_| all) {
                    let instance = Bytes(head.instance.clone());
                    object = object.put("repo", &head.repo).put("instance", &instance);
                }
                rows.push(object.value());
            }
        }
        self.output.people(|out| {
            let mut names = unknown.iter();
            names.try_for_each(|name| writeln!(out, "not of the journal: {}", line(name)))
        })?;
        let table = Object::new().put("entries", &rows);
        let unknown: Vec<&str> = unknown.iter().map(String::as_str).collect();
        Ok(Some(Box::new(table.put("unknown", &unknown).value())))
    }

    /// One entry of a listing, or `None` if it is gone meanwhile.
    async fn listed(
        &mut self,
        journal: &mut Journal<'_>,
        id: EntryId,
        head: Option<&Head>,
        status: bool,
    ) -> Result<Option<Row>, End> {
        let mut work = journal.work(id, Role::List, Instant::now());
        // Its checks are made here. The host is asked only on demand.
        let end = match work.run()? {
            Want::End(end) => end,
            _ if self.found.has(head) && !status => return Ok(Some(Row::new("orphaned"))),
            _ if !status => step::End::Open(Open::Unsendable(Unsendable::Instance)),
            _ => self.work(&mut work).await?,
        };
        Ok(match end {
            step::End::Gone => None,
            step::End::InFlight => Some(Row::new("in_flight")),
            step::End::Settled(_) => {
                let heard = self.link.heard().expect("it has a receipt");
                if !give(self.output, &work, heard, true) {
                    return Err(self.output.not_given());
                }
                Some(Row::asked("orphaned", self.link))
            }
            step::End::Open(Open::Host(Judged::Unknown | Judged::Waiting)) => {
                Some(Row::asked("orphaned", self.link))
            }
            step::End::Open(open) => {
                let code = Failure::open(open, self.link).code;
                Some(Row::asked("orphaned", self.link).with(&code))
            }
            end => unreachable!("a listing came to {end:?}"),
        })
    }

    async fn resend(mut self, journal: Option<Journal<'_>>, id: Option<EntryId>) -> Answer {
        let gone = |id: EntryId| Failure::no_entry(id);
        let Some(mut journal) = journal else {
            return match id {
                Some(id) => Err(gone(id).into()),
                None => Ok(Some(Box::new(table(Vec::new())))),
            };
        };
        let look = journal.look()?.entries.into_iter();
        let asked: Vec<Listed> = match id {
            Some(id) => look.filter(|listed| listed.id == id).collect(),
            None => look
                .filter(|listed| self.found.has(listed.head.as_ref()))
                .collect(),
        };
        if let (Some(id), true) = (id, asked.is_empty()) {
            return Err(gone(id).into());
        }
        // Whatever stops this command, one that was asked for is still open then.
        self.output.unsettled(!asked.is_empty());
        let (mut rows, mut open, mut refused) = (Vec::new(), None, None);
        let only = id;
        for Listed { id, head } in asked {
            let mut work = journal.work(id, Role::Resend, Instant::now());
            let end = self.work(&mut work).await?;
            let row = match end {
                // Its own command finished it in this moment.
                step::End::Gone if only == Some(id) => {
                    self.output.unsettled(false);
                    return Err(gone(id).into());
                }
                step::End::Gone => continue,
                step::End::InFlight => {
                    open.get_or_insert(Failure::in_flight(&id.to_string()));
                    Row::new("in_flight")
                }
                step::End::Settled(_) => {
                    let heard = self.link.heard().expect("it has a receipt");
                    if !give(self.output, &work, heard, true) {
                        return Err(self.output.not_given());
                    }
                    self.output.people(|out| {
                        writeln!(
                            out,
                            "  it stays for its own command: `deve request abandon {id}` clears it"
                        )
                    })?;
                    if let Some(rejected) = self.link.heard().and_then(rejected) {
                        refused.get_or_insert(rejected);
                    }
                    Row::asked("orphaned", self.link)
                }
                step::End::Open(why) => {
                    let mut failure = Failure::open(why, self.link);
                    failure.text = format!("{id}: {}", failure.text);
                    self.output
                        .people(|out| writeln!(out, "not settled: {}", line(&failure.text)))?;
                    let row = Row::asked("orphaned", self.link).with(&failure.code);
                    open.get_or_insert(failure);
                    row
                }
                end => unreachable!("a resend came to {end:?}"),
            };
            rows.push(row.object(id, head.as_ref()).value());
        }
        self.output.unsettled(open.is_some());
        match open.or(refused) {
            Some(failure) => {
                self.output.table(table(rows));
                Err(failure.into())
            }
            None => Ok(Some(Box::new(table(rows)))),
        }
    }

    async fn abandon(mut self, journal: Option<Journal<'_>>, id: EntryId) -> Answer {
        let Some(mut journal) = journal else {
            return Err(Failure::no_entry(id).into());
        };
        let mut work = journal.work(id, Role::Abandon, Instant::now());
        let stays = |why: Failure| {
            End::from(Failure::not_abandonable(&format!(
                "{}: {}",
                why.code, why.text
            )))
        };
        let end = match self.work(&mut work).await {
            Ok(end) => end,
            Err(Stopped::State(error)) => return Err(error.into()),
            // Nobody can say what became of it.
            Err(stopped) => return Err(stays(self.found.why(stopped))),
        };
        let (row, record) = match end {
            step::End::Gone => return Err(Failure::no_entry(id).into()),
            step::End::InFlight => return Err(Failure::in_flight(&id.to_string()).into()),
            // It is no receipt, so nothing said it yet.
            step::End::Dequeued(Judged::Conflict) => (
                Row::asked("removed", self.link).with("RequestConflict"),
                work.record(),
            ),
            step::End::Dequeued(_) | step::End::Removed => (Row::asked("removed", self.link), None),
            step::End::Open(Open::NotGiven) => return Err(self.output.not_given()),
            step::End::Open(Open::Host(Judged::Unknown)) => {
                return Err(Failure::not_abandonable(&format!(
                    "the host does not know the request: `deve request resend {id}` settles it once"
                ))
                .into());
            }
            step::End::Open(why) => return Err(stays(Failure::open(why, self.link))),
            step::End::Settled(_) => unreachable!("it takes the result"),
        };
        let record = record.map(|path| path.to_string_lossy().into_owned());
        self.output.people(|out| {
            writeln!(out, "{}", row.line(id, None))?;
            match &record {
                Some(record) => writeln!(out, "  record {}", line(record)),
                None => Ok(()),
            }
        })?;
        let head = work.entry().map(|entry| &entry.head);
        let object = row.object(id, head).put("record", &record.as_deref());
        Ok(Some(Box::new(object.value())))
    }
}

fn table(rows: Vec<Json>) -> Json {
    Object::new().put("entries", &rows).value()
}
