//! The host of one command, reached again after a lost connection, and the work on a
//! request that is in the journal (P7, "The order within one invocation"). The journal says
//! what comes next, and the caller gets the results: here the questions go to the host.

use super::{CallError, Client, Place, Refusal, Start, Version, pages, start};
use crate::{
    device::{DeviceKey, DeviceKeyError, Domain, KeyStore},
    drafts::{Cutter, Draft, Rejected},
    identity_ipc,
    identity_store::GrantNow,
    journal::{
        Entry, Form, GRANT, Rejection, Reply, Status, TargetKind, Want, Work,
        step::{End, Open, Role, Unsendable},
    },
    launch::StartError,
    state::{self, LookupError, StateError},
};
use deve_model::{
    NodeId, SignerKey,
    request::{Command, CommandBase, EditInput, RequestForm, RequestV1, Splice},
    wire::{self, Call, ErrorCode, Signature},
};
use deve_protocol::{
    client::{Failure, Response},
    parts::UploadPlan,
    transport::Error as Transport,
};
use std::{io, path::Path, time::Duration};
use tokio::time::{Instant, timeout_at};

/// How long a command waits for a host without `--deadline-ms`.
pub(crate) const HOST_WAIT: Duration = Duration::from_secs(30);

/// What the host said about a request.
#[derive(Debug)]
pub enum Heard {
    /// It has no record of it.
    Unknown,
    /// The same, and it takes it from no session: a command that was made under a key which
    /// is not the host's now.
    Stranded,
    /// The same, for a command under the host's key whose author is not the author of this
    /// session. No session that is opened now can send it. One from before may have sent it,
    /// and the host judges it with the author of that one.
    Unbound,
    /// It waits for a dependency. Only the answer to a send says more.
    Waiting(Option<wire::Waiting>),
    /// The result. Only the answer to a send has the next base (S2 §2.7).
    Receipt(Box<wire::Receipt>, Option<wire::NextBase>),
    /// Another request has its ID.
    Conflict,
    /// A refusal that is not recorded.
    Refused(Refusal),
}

/// What goes with a receipt that is given.
#[derive(Debug, Default)]
pub struct Beside {
    /// Where the input of a rejected edit is. It is durable by now.
    pub draft: Option<Draft>,
    /// Of a `grant` that an earlier command made, and that committed: how it stands now, or
    /// why nobody can say.
    pub grant: Option<Result<GrantNow, String>>,
}

/// Why a command has no host any more, or no answer. An entry that was worked on is as a
/// kill would leave it.
#[derive(Debug, thiserror::Error)]
pub enum Stopped {
    /// A file of the state root.
    #[error(transparent)]
    State(#[from] StateError),
    /// The store is not where the command looks for it.
    #[error(transparent)]
    Store(#[from] LookupError),
    /// No host could be reached or started.
    #[error(transparent)]
    Start(#[from] StartError),
    /// The device key cannot be read, so nobody knows whether it is the entry's.
    #[error(transparent)]
    Device(#[from] DeviceKeyError),
    /// The host does not take the proof of the entry's key.
    #[error("{}", .0.text)]
    Refused(Refusal),
    /// A host found the store damaged. Whoever has a request to settle asks one more, and
    /// that one was lost too (P6: a cause that comes back is not retried).
    #[error("{}", .0.text)]
    Damaged(Refusal),
    /// A question that is no request's came to nothing.
    #[error(transparent)]
    Call(#[from] CallError),
    /// `--deadline-ms` ran out.
    #[error("the time of --deadline-ms ran out")]
    Deadline,
}

/// Why a question has no answer.
enum Missed {
    /// The connection is lost. A new one may give the answer.
    Lost(String),
    /// It can never be asked from here.
    Unsendable(Unsendable),
    /// The command stops.
    Stopped(Stopped),
}

impl From<Stopped> for Missed {
    fn from(stopped: Stopped) -> Self {
        Self::Stopped(stopped)
    }
}

/// `wait`, but no longer than until the command's end. After that it is not even begun: a
/// request would be on its way before the clock is looked at.
pub async fn within<T>(
    until: Option<Instant>,
    wait: impl Future<Output = T>,
) -> Result<T, Stopped> {
    match until {
        Some(until) if Instant::now() >= until => Err(Stopped::Deadline),
        Some(until) => timeout_at(until, wait).await.map_err(|_| Stopped::Deadline),
        None => Ok(wait.await),
    }
}

/// The host of one command.
pub struct Link {
    place: Place,
    until: Option<Instant>,
    /// The connection, and the key that its session is bound to.
    connected: Option<(Client, SignerKey)>,
    reached: bool,
    /// What the first host said that found the store damaged. One more is asked then. It is
    /// forgotten once the work on an entry has an answer.
    damaged: Option<Refusal>,
}

/// What the work on one entry came to.
#[derive(Debug)]
pub struct Worked {
    /// Its end.
    pub end: End,
    /// What the host said last of this entry. `None` if it was not asked, or its last word
    /// was lost.
    pub heard: Option<Heard>,
    /// Why the last question had no answer.
    pub missed: Option<String>,
    /// Why nobody can be asked about this entry from here.
    pub unsendable: Option<Unsendable>,
}

impl Link {
    /// Nothing is contacted yet. `until` is the end of the command's time.
    pub fn new(place: Place, until: Option<Instant>) -> Self {
        Self {
            place,
            until,
            connected: None,
            reached: false,
            damaged: None,
        }
    }

    /// Whether a host answered.
    pub fn reached(&self) -> bool {
        self.reached
    }

    /// A session under the host's own key.
    pub async fn client(&mut self) -> Result<&mut Client, Stopped> {
        let own = |(client, key): &(Client, SignerKey)| client.host_key() == Some(*key);
        if !self.connected.as_ref().is_some_and(own) {
            self.connect().await?;
        }
        Ok(&mut self.connected.as_mut().expect("just connected").0)
    }

    async fn connect(&mut self) -> Result<(), Stopped> {
        // One at a time: the host bounds them.
        self.connected = None;
        // What came before may have taken all the time, and then nobody was waited for.
        if self.until.is_some_and(|until| Instant::now() >= until) {
            return Err(Stopped::Deadline);
        }
        state::present(&self.place.store, self.place.real())?;
        let left = |until: Instant| until.saturating_duration_since(Instant::now());
        let limit = self.until.map_or(HOST_WAIT, left);
        let mut damaged = false;
        let started = start(self.place.clone(), limit, &mut damaged).await;
        // The one that says so may still be the first, asked again while it ends. So this is
        // no second time, however often it was heard here.
        if damaged && self.damaged.is_none() {
            self.damaged = Some(store_corrupt());
        }
        match started {
            Ok(client) => {
                let key = client.host_key().expect("known since hello");
                self.connected = Some((client, key));
                self.reached = true;
                Ok(())
            }
            // The first host is still starting, and that has its own code.
            Err(StartError::HostStartTimeout { .. }) if self.reached && self.until.is_some() => {
                Err(Stopped::Deadline)
            }
            // No host came after it. That is the reason to give, not how the wait ended.
            Err(StartError::HostStartTimeout { .. } | StartError::StoreLocked)
                if self.damaged.is_some() =>
            {
                Err(Stopped::Damaged(self.damaged.take().expect("just seen")))
            }
            Err(error) => Err(error.into()),
        }
    }

    /// A session bound to `key`: the host's own, or this device's by proof (S2 §1.2).
    async fn session(&mut self, key: SignerKey) -> Result<&mut Client, Missed> {
        let mut new = self.connected.is_none();
        if new {
            self.connect().await?;
        }
        let (client, bound) = self.connected.as_ref().expect("just connected");
        if *bound != key {
            let host = client.host_key() == Some(key);
            let device = (!host).then(|| self.proof(key)).transpose()?;
            // A session is bound once, before its first write. A new one can still be.
            new &= device.is_some();
            if !new {
                self.connect().await?;
            }
            let until = self.until;
            let (client, bound) = self.connected.as_mut().expect("just connected");
            if let Some(device) = device {
                let sign = |message: &[u8; 99]| {
                    let signed = device.sign(Domain::LocalSession, message);
                    signed.ok().map(Signature)
                };
                let answer = within(until, client.bind(key, sign)).await?;
                match answer.map(|response| match response {
                    Response::Result(_) => Ok(()),
                    Response::Error(error) => Err(Refusal::from(error)),
                }) {
                    Ok(Ok(())) => *bound = key,
                    answer => {
                        self.answered(answer)?.map_err(Stopped::Refused)?;
                    }
                }
            }
        }
        match self.connected.as_mut() {
            Some((client, bound)) if *bound == key => Ok(client),
            _ => Err(Missed::Lost("the host has another key now".to_owned())),
        }
    }

    /// This device's key, if it is `key`.
    fn proof(&self, key: SignerKey) -> Result<DeviceKey, Missed> {
        match DeviceKey::open(&self.place.device_dir) {
            Ok(device) if device.public_key() == key => Ok(device),
            Err(DeviceKeyError::Io(error)) if error.kind() != io::ErrorKind::NotFound => {
                Err(Stopped::Device(DeviceKeyError::Io(error)).into())
            }
            Ok(_) | Err(DeviceKeyError::Io(_)) => Err(Missed::Unsendable(Unsendable::Key)),
            Err(error) => Err(Stopped::Device(error).into()),
        }
    }

    /// Tell an answer from the end of the connection. A host that stops says so in an
    /// answer or in its Close, and what became of the request is then for the next one to
    /// say.
    fn answered<T>(
        &mut self,
        answer: Result<Result<T, Refusal>, Failure>,
    ) -> Result<Result<T, Refusal>, Missed> {
        let ends = match &answer {
            Err(failure) => ends(Err(failure)),
            Ok(Err(refusal)) => ends(Ok(refusal)),
            Ok(Ok(_)) => None,
        };
        let (why, damaged) = match (answer, ends) {
            (Ok(answer), None) => return Ok(answer),
            (Err(failure), damaged) => (failure.to_string(), damaged == Some(true)),
            (Ok(Err(refusal)), Some(damaged)) => (refusal.text, damaged),
            (Ok(Ok(_)), Some(_)) => unreachable!("a result ends nothing"),
        };
        self.connected = None;
        if let Some(known) = self.damaged.take() {
            return Err(Stopped::Damaged(known).into());
        }
        self.damaged = damaged.then(store_corrupt);
        Err(Missed::Lost(why))
    }

    /// Why a command has no answer. A read is not asked again, so damage that any host spoke
    /// of is the reason at once.
    pub fn reason(&mut self, stopped: Stopped) -> Stopped {
        let ends = match &stopped {
            Stopped::Call(CallError::Connection(failure)) => ends(Err(failure)),
            Stopped::Call(CallError::Refused(refusal)) => ends(Ok(refusal)),
            _ => None,
        };
        match (ends, self.damaged.take()) {
            (Some(_), Some(known)) => Stopped::Damaged(known),
            (Some(true), None) => Stopped::Damaged(store_corrupt()),
            _ => stopped,
        }
    }

    /// Do the whole work on an entry. `give` gets its result, once that is due, and says
    /// whether it was given and flushed. `file` is where the command itself had a whole text
    /// from.
    pub async fn work(
        &mut self,
        work: &mut Work<'_>,
        file: Option<&Path>,
        mut give: impl FnMut(&Work<'_>, &Heard, &Beside) -> bool,
    ) -> Result<Worked, Stopped> {
        let (mut heard, mut missed, mut unsendable) = (None, None, None);
        loop {
            let answer = match work.run()? {
                Want::Status(entry) => self.status(entry).await.map(Answered::Heard),
                Want::Send(entry) => self.send(entry).await.map(Answered::Heard),
                Want::Page {
                    entry,
                    rejection,
                    number,
                } => self.page(entry, rejection, number).await,
                Want::Give(_) => {
                    let heard = heard.as_ref().expect("it is a result of the host");
                    let beside = Beside {
                        draft: self.draft(work, heard, file).await?,
                        grant: match (work.role(), work.entry()) {
                            (Role::Same, Some(entry)) => self.grant(entry, heard).await,
                            _ => None,
                        },
                    };
                    Ok(Answered::Given(give(work, heard, &beside)))
                }
                Want::End(End::Open(Open::Unanswered)) if self.damaged.is_some() => {
                    let known = self.damaged.take().expect("just seen");
                    return Err(Stopped::Damaged(known));
                }
                Want::End(end) => {
                    if heard.is_some() {
                        self.damaged = None;
                    }
                    return Ok(Worked {
                        end,
                        heard,
                        missed,
                        unsendable,
                    });
                }
            };
            let reply = match answer {
                Ok(Answered::Heard(said)) => {
                    let status = status(&said);
                    heard = Some(said);
                    Reply::Status(status)
                }
                Ok(Answered::Page(page)) => Reply::Page(page),
                Ok(Answered::Given(true)) => Reply::Given,
                Ok(Answered::Given(false)) => Reply::NotGiven,
                Err(Missed::Unsendable(why)) => {
                    unsendable = Some(why);
                    Reply::Unsendable(why)
                }
                Err(Missed::Stopped(stopped)) => return Err(stopped),
                Err(Missed::Lost(why)) => {
                    (heard, missed) = (None, Some(why));
                    Reply::Lost
                }
            };
            work.reply(reply)?;
        }
    }

    /// How the grant that this entry made stands now: its receipt is true for its own moment
    /// only (S2 §1.8), and nobody was told yet what it takes from its device. `None` if the
    /// entry made none. The receipt is given whatever becomes of this.
    pub async fn grant(
        &mut self,
        entry: &Entry,
        heard: &Heard,
    ) -> Option<Result<GrantNow, String>> {
        let Heard::Receipt(receipt, _) = heard else {
            return None;
        };
        let committed = matches!(receipt.state, wire::ReceiptState::Committed);
        let target = entry.head.target.as_ref()?;
        if entry.head.method != GRANT || !committed || target.kind != TargetKind::Grantee {
            return None;
        }
        let grantee = SignerKey(target.id.as_slice().try_into().ok()?);
        let grant = receipt.ops.first()?.op;
        let until = self.until;
        let read = async {
            let client = self.client().await.map_err(|why| why.to_string())?;
            let read = identity_ipc::standing(client, grantee, grant).await;
            read.map_err(|why| why.to_string())
        };
        let read = within(until, read).await;
        let read = read.unwrap_or_else(|why| Err(why.to_string()));
        if read.is_err() {
            // It may be lost, so nobody uses it again.
            self.connected = None;
        }
        Some(read)
    }

    /// Keep the input of an edit that was rejected.
    async fn draft(
        &mut self,
        work: &Work<'_>,
        heard: &Heard,
        file: Option<&Path>,
    ) -> Result<Option<Draft>, Stopped> {
        let entry = work.entry().expect("it was asked about");
        let (Heard::Receipt(receipt, _), Form::Command(command)) = (heard, entry.form()) else {
            return Ok(None);
        };
        let (
            wire::ReceiptState::Rejected(rejection),
            Command::DocEdit {
                doc, base, input, ..
            },
        ) = (&receipt.state, command.command())
        else {
            return Ok(None);
        };
        let rejected = Rejected {
            entry,
            doc: *doc,
            base,
            input,
            covered: match input {
                EditInput::Splices(splices) => self.covered(*doc, base, splices).await?,
                EditInput::Whole(_) => None,
            },
            fingerprint: &receipt.fingerprint,
            code: rejection.code,
        };
        let keep = async { rejected.keep(work.root(), file) };
        Ok(Some(within(self.until, keep).await??))
    }

    /// What splices cover at the base of their edit, or `None` if that cannot be read now.
    async fn covered(
        &mut self,
        doc: NodeId,
        base: &CommandBase,
        splices: &[Splice<'_>],
    ) -> Result<Option<Vec<String>>, Stopped> {
        let mut cutter = Cutter::new(splices);
        if splices.iter().all(|splice| splice.len == 0) {
            return Ok(Some(cutter.end()));
        }
        let (until, version) = (self.until, Version::Heads(base.base.clone()));
        let read = async {
            let client = self.client().await?;
            let start = Start::of(client, &version).await?;
            let call = |at, page| {
                Call::ViewGet(wire::ViewGet {
                    branch: base.branch,
                    at,
                    scope: wire::Scope::Doc(doc),
                    page,
                })
            };
            pages(client, start, call, |reply| {
                let wire::Reply::ViewGet(page) = reply else {
                    return Err(CallError::Unexpected("the reply of another method"));
                };
                for part in &page.parts {
                    if let wire::ViewPart::Doc(part) = part {
                        cutter.piece(&part.text);
                    }
                }
                Ok(())
            })
            .await?;
            Ok::<_, Stopped>(())
        };
        match within(until, read).await? {
            Ok(()) => Ok(Some(cutter.end())),
            // The draft does without it, if there is still time for one. The connection may be
            // lost, so nobody uses it again.
            Err(_) => {
                self.connected = None;
                Ok(None)
            }
        }
    }

    async fn status(&mut self, entry: &Entry) -> Result<Heard, Missed> {
        let key = entry.head.key;
        // Before anybody is contacted: an entry of another store has nobody to ask here.
        entry
            .belongs_to(self.place.repo, &self.place.instance.0)
            .map_err(Missed::Unsendable)?;
        let call = Call::RequestStatus(wire::RequestStatus {
            request_id: key.request_id,
            digest: entry.head.digest,
        });
        let until = self.until;
        let client = self.session(key.creating_key).await?;
        let foreign = client.host_key() != Some(key.creating_key);
        let author = client.author();
        let answer = within(until, client.call(&call)).await?.map(heard);
        Ok(
            match self.answered(answer)?.unwrap_or_else(Heard::Refused) {
                // A signed entry any session may bring, and a command only the host's own, for
                // its own author.
                Heard::Unknown => match entry.form() {
                    Form::Command(_) if foreign => Heard::Stranded,
                    Form::Command(command) if Some(command.author()) != author => Heard::Unbound,
                    _ => Heard::Unknown,
                },
                heard => heard,
            },
        )
    }

    /// The entry's own bytes, as the typed call, or in parts when that is over a message.
    async fn send(&mut self, entry: &Entry) -> Result<Heard, Missed> {
        let head = &entry.head;
        let (creating_key, request_id) = (head.key.creating_key, head.key.request_id);
        let call = match entry.form() {
            Form::Command(command) => Call::Command(wire::CommandCall {
                creating_key,
                request_id,
                digest: head.digest,
                repo: head.repo,
                method_version: 1,
                command,
            }),
            Form::Entry(frames) => Call::EntrySubmit(wire::EntrySubmit {
                creating_key,
                request_id,
                digest: head.digest,
                repo: head.repo,
                frames: wire::Frames::new(frames).expect("a canonical entry"),
            }),
        };
        let until = self.until;
        let client = self.session(creating_key).await?;
        // A command of the journal leaves only on a session of the host's key (D116). The
        // host takes a command from an agent's session too (D150), so it refuses no longer
        // for every other key.
        if matches!(entry.form(), Form::Command(_)) && client.host_key() != Some(creating_key) {
            let refusal = wire::Error::CommandNeedsHostSession(wire::Empty {});
            return Ok(Heard::Refused(refusal.into()));
        }
        let mut answer = within(until, client.call(&call)).await?.map(heard);
        drop(call);
        if matches!(answer, Err(Failure::Size)) {
            let plan = {
                let form = entry.form();
                let request = match &form {
                    Form::Command(command) => Ok(RequestV1 {
                        repo: head.repo,
                        form: RequestForm::Command(command.clone()),
                    }),
                    Form::Entry(frames) => RequestV1::signed_entry(head.repo, frames),
                };
                let request = request.expect("a canonical request");
                UploadPlan::write(creating_key, request_id, &request)
            };
            if let Some(plan) = plan {
                answer = within(until, client.upload(&plan)).await?.map(heard);
            }
            if matches!(answer, Err(Failure::Size)) {
                // It was made for a host that took more. Nothing was sent to this one.
                let limit = client.limits().expect("known since hello").request_bytes;
                let refusal = wire::Error::RequestTooLarge(wire::ByteLimit { limit });
                answer = Ok(Err(refusal.into()));
            }
        }
        self.answered(answer)
            .map(|answer| answer.unwrap_or_else(Heard::Refused))
    }

    async fn page(
        &mut self,
        entry: &Entry,
        rejection: &Rejection,
        page: u64,
    ) -> Result<Answered, Missed> {
        let key = entry.head.key;
        let call = Call::RequestDetail(wire::RequestDetail {
            request_id: key.request_id,
            digest: entry.head.digest,
            fingerprint: rejection.fingerprint,
            section: 2,
            page,
        });
        let until = self.until;
        let client = self.session(key.creating_key).await?;
        let answer = within(until, client.call(&call)).await?;
        let answer = answer.map(|response| match response {
            Response::Result(wire::Reply::RequestDetail(answer)) => match answer.content {
                wire::DetailPage::Detail(page) => Ok(Some(page.0)),
                wire::DetailPage::Ops(_) => Ok(None),
            },
            Response::Result(_) => Ok(None),
            Response::Error(error) => Err(Refusal::from(error)),
        });
        match self.answered(answer)? {
            Ok(Some(page)) => Ok(Answered::Page(page)),
            Ok(None) => Err(Missed::Lost("the reply of another method".to_owned())),
            // The store was restored, and the request has another receipt now. The status
            // comes next, as after a lost connection.
            Err(refusal) if refusal.code == ErrorCode::PageCursorInvalidReceiptChanged => {
                Err(Missed::Lost(refusal.text))
            }
            Err(refusal) => Ok(Answered::Heard(Heard::Refused(refusal))),
        }
    }
}

/// What came of what the work on an entry wanted.
enum Answered {
    Heard(Heard),
    Page(Vec<u8>),
    /// Whether the result was given.
    Given(bool),
}

/// Whether the host ends with what it said here, and then whether over damage. There is no
/// other place that decides it.
pub(crate) fn ends(said: Result<&Refusal, &Failure>) -> Option<bool> {
    use ErrorCode::{CounterOverflow, StoreCorrupt, StoreIo, StoreStopped};
    match said {
        Err(Failure::Transport(Transport::PeerClosed { reason, .. })) => {
            Some(reason == StoreCorrupt.name())
        }
        Err(_) => Some(false),
        Ok(refusal) => matches!(
            refusal.code,
            StoreCorrupt | StoreIo | CounterOverflow | StoreStopped
        )
        .then(|| [Some(refusal.code), refusal.cause].contains(&Some(StoreCorrupt))),
    }
}

fn store_corrupt() -> Refusal {
    wire::Error::StoreCorrupt(wire::FatalDetail { outcome: None }).into()
}

/// What the journal has to know of an answer.
fn status(heard: &Heard) -> Status {
    match heard {
        Heard::Unknown => Status::Unknown,
        Heard::Stranded => Status::Stranded,
        Heard::Unbound => Status::Unbound,
        Heard::Waiting(_) => Status::Waiting,
        Heard::Conflict => Status::Conflict,
        Heard::Refused(_) => Status::Refused,
        Heard::Receipt(receipt, _) => match &receipt.state {
            wire::ReceiptState::Committed => Status::Committed,
            wire::ReceiptState::Rejected(rejection) => Status::Rejected(Rejection {
                fingerprint: receipt.fingerprint,
                code: rejection.code.name().to_owned(),
                failing: rejection
                    .failing
                    .as_ref()
                    .map(|failing| (failing.index, failing.op.map(|op| op.0))),
                detail_tag: receipt.detail_tag,
                detail_bytes: receipt.detail_bytes,
                detail: receipt.detail.as_ref().map(|detail| detail.0.clone()),
            }),
        },
    }
}

pub(crate) fn heard(response: Response<'_>) -> Result<Heard, Refusal> {
    use wire::{Reply, StatusOutcome, WriteOutcome};
    let answer = match response {
        Response::Error(wire::Error::RequestConflict(_)) => return Ok(Heard::Conflict),
        Response::Error(error) => return Err(error.into()),
        Response::Result(Reply::RequestStatus(answer)) => {
            return Ok(match answer.outcome {
                StatusOutcome::Unknown => Heard::Unknown,
                StatusOutcome::Waiting => Heard::Waiting(None),
                StatusOutcome::RequestConflict => Heard::Conflict,
                StatusOutcome::Receipt(receipt) => Heard::Receipt(receipt, None),
            });
        }
        Response::Result(
            Reply::Command(answer) | Reply::EntrySubmit(answer) | Reply::WriteFinish(answer),
        ) => answer,
        Response::Result(_) => unreachable!("the client checks the method of a reply"),
    };
    Ok(match answer.outcome {
        WriteOutcome::Waiting(waiting) => Heard::Waiting(Some(waiting)),
        WriteOutcome::Receipt(receipt) => Heard::Receipt(receipt, answer.next_base),
    })
}
