//! The host of one command, reached again after a lost connection, and the work on a
//! request that is in the journal (P7, "The order within one invocation"). The journal says
//! what comes next, and the caller gets the results: here the questions go to the host.

use super::{Client, Place, Refusal, start};
use crate::{
    device::{DeviceKey, DeviceKeyError, Domain, KeyStore},
    journal::{
        Entry, Form, Rejection, Reply, Status, Want, Work,
        step::{End, Unsendable},
    },
    launch::StartError,
    state::StateError,
};
use deve_model::{
    SignerKey,
    request::{RequestForm, RequestV1},
    wire::{self, Call, ErrorCode, Signature},
};
use deve_protocol::{
    client::{Failure, Response},
    parts::UploadPlan,
};
use std::{io, time::Duration};
use tokio::time::{Instant, timeout_at};

/// How long a command waits for a host without `--deadline-ms`.
const HOST_WAIT: Duration = Duration::from_secs(30);

/// What the host said about a request.
#[derive(Debug)]
pub enum Heard {
    /// It has no record of it.
    Unknown,
    /// It waits for a dependency. Only the answer to a send says more.
    Waiting(Option<wire::Waiting>),
    /// The result. Only the answer to a send has the next base (S2 §2.7).
    Receipt(Box<wire::Receipt>, Option<wire::NextBase>),
    /// Another request has its ID.
    Conflict,
    /// A refusal that is not recorded.
    Refused(Refusal),
}

/// Why the work on an entry stops before its end. The entry is as a kill would leave it.
#[derive(Debug, thiserror::Error)]
pub enum Stopped {
    /// A file of the state root.
    #[error(transparent)]
    State(#[from] StateError),
    /// No host could be reached or started.
    #[error(transparent)]
    Start(#[from] StartError),
    /// The device key cannot be read, so nobody knows whether it is the entry's.
    #[error(transparent)]
    Device(#[from] DeviceKeyError),
    /// The host does not take the proof of the entry's key.
    #[error("{}", .0.text)]
    Refused(Refusal),
    /// Two hosts in turn found the store damaged (P6: a cause that comes back is not
    /// retried).
    #[error("{}", .0.text)]
    Damaged(Refusal),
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

/// `wait`, but no longer than until the command's end.
pub async fn within<T>(
    until: Option<Instant>,
    wait: impl Future<Output = T>,
) -> Result<T, Stopped> {
    match until {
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
    /// Whether a host has said that the store is damaged.
    damaged: bool,
    heard: Option<Heard>,
    missed: Option<String>,
}

impl Link {
    /// Nothing is contacted yet. `until` is the end of the command's time.
    pub fn new(place: Place, until: Option<Instant>) -> Self {
        Self {
            place,
            until,
            connected: None,
            reached: false,
            damaged: false,
            heard: None,
            missed: None,
        }
    }

    /// Whether a host answered.
    pub fn reached(&self) -> bool {
        self.reached
    }

    /// What the host said last about the entry that is worked on, if its last word was not
    /// lost.
    pub fn heard(&self) -> Option<&Heard> {
        self.heard.as_ref()
    }

    /// Why the last question had no answer.
    pub fn missed(&self) -> Option<&str> {
        self.missed.as_deref()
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
        let left = |until: Instant| until.saturating_duration_since(Instant::now());
        let limit = self.until.map_or(HOST_WAIT, left);
        match start(self.place.clone(), limit).await {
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
            Err(error) => Err(error.into()),
        }
    }

    /// A session bound to `key`: the host's own, or this device's by proof (S2 §1.2).
    async fn session(&mut self, key: SignerKey) -> Result<&mut Client, Missed> {
        if self.connected.is_none() {
            self.connect().await?;
        }
        let (client, bound) = self.connected.as_ref().expect("just connected");
        if *bound != key {
            let host = client.host_key() == Some(key);
            let device = (!host).then(|| self.proof(key)).transpose()?;
            // A session is bound once, before its first write.
            self.connect().await?;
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
    /// answer, and what became of the request is then for the next one to say.
    fn answered<T>(
        &mut self,
        answer: Result<Result<T, Refusal>, Failure>,
    ) -> Result<Result<T, Refusal>, Missed> {
        use ErrorCode::{CounterOverflow, StoreCorrupt, StoreIo, StoreStopped};
        let lost = match answer {
            Err(failure) => failure.to_string(),
            Ok(Err(refusal))
                if matches!(
                    refusal.code,
                    StoreCorrupt | StoreIo | CounterOverflow | StoreStopped
                ) =>
            {
                // The detail of `StoreStopped` names the cause.
                let damaged = refusal.code == StoreCorrupt
                    || refusal.code == StoreStopped && refusal.detail.contains(StoreCorrupt.name());
                if damaged && std::mem::replace(&mut self.damaged, true) {
                    return Err(Stopped::Damaged(refusal).into());
                }
                refusal.text
            }
            Ok(answer) => return Ok(answer),
        };
        self.connected = None;
        Err(Missed::Lost(lost))
    }

    /// Do the whole work on an entry. `give` gets its result, once that is due, and says
    /// whether it was given and flushed.
    pub async fn work(
        &mut self,
        work: &mut Work<'_>,
        mut give: impl FnMut(&Work<'_>, &Heard) -> bool,
    ) -> Result<End, Stopped> {
        self.heard = None;
        self.missed = None;
        loop {
            let asked = match work.run()? {
                Want::Status(entry) => self.status(entry).await,
                Want::Send(entry) => self.send(entry).await,
                Want::Page {
                    entry,
                    rejection,
                    number,
                } => self.page(entry, rejection, number).await,
                Want::Give(_) => {
                    let heard = self.heard.as_ref().expect("it is a result of the host");
                    Ok(match give(work, heard) {
                        true => Reply::Given,
                        false => Reply::NotGiven,
                    })
                }
                Want::End(end) => return Ok(end),
            };
            let reply = match asked {
                Ok(reply) => reply,
                Err(Missed::Unsendable(why)) => Reply::Unsendable(why),
                Err(Missed::Stopped(stopped)) => return Err(stopped),
                Err(Missed::Lost(why)) => {
                    self.heard = None;
                    self.missed = Some(why);
                    Reply::Lost
                }
            };
            work.reply(reply)?;
        }
    }

    async fn status(&mut self, entry: &Entry) -> Result<Reply, Missed> {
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
        let answer = within(until, client.call(&call)).await?.map(heard);
        self.hears(answer)
    }

    /// The entry's own bytes, as the typed call, or in parts when that is over a message.
    async fn send(&mut self, entry: &Entry) -> Result<Reply, Missed> {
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
        }
        self.hears(answer)
    }

    fn hears(&mut self, answer: Result<Result<Heard, Refusal>, Failure>) -> Result<Reply, Missed> {
        let heard = self.answered(answer)?.unwrap_or_else(Heard::Refused);
        let status = match &heard {
            Heard::Unknown => Status::Unknown,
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
        };
        self.heard = Some(heard);
        Ok(Reply::Status(status))
    }

    async fn page(
        &mut self,
        entry: &Entry,
        rejection: &Rejection,
        page: u64,
    ) -> Result<Reply, Missed> {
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
            Ok(Some(page)) => Ok(Reply::Page(page)),
            Ok(None) => Err(Missed::Lost("the reply of another method".to_owned())),
            // The store was restored, and the request may have another receipt now. The
            // status comes next, as after a lost connection.
            Err(refusal) => Err(Missed::Lost(refusal.text)),
        }
    }
}

fn heard(response: Response<'_>) -> Result<Heard, Refusal> {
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
