//! One MCP process owns one branch, a temporary cache and at most one bound connection.
mod lines;
mod reads;
mod rpc;
mod settle;
mod tools;
mod writes;

use super::{args, entry::hex, path, read};
use crate::{
    device::{Domain, KeyStore, agent},
    session::{self, CallError, Client, Place, Start, Version, spelled},
};
use deve_model::{
    ActorId, BranchId, NodeId, SignerKey,
    wire::{self, Call, Reply, Signature, TreeRoot},
};
use deve_protocol::client::Response;
use serde_json::{Value, json};
use std::{io, time::Duration};
use tokio::time::{Instant, timeout, timeout_at};

type Result<T> = std::result::Result<T, Fault>;

#[derive(Debug)]
struct Fault(Value);

impl Fault {
    fn new(code: &str) -> Self {
        let mut value = json!({"code":code});
        let advice = match code {
            "CommandNeedsHostSession" => {
                "Stop and tell the owner. Check the host version (restart an older host), its device directory, agents/ permissions and the named agent key."
            }
            "AuthorNotBound" => {
                "Stop and tell the owner. Check the agent key and grants, and restart an older host."
            }
            "IncompatibleClient" => "Stop and tell the owner to restart the older host.",
            "StoreCorrupt" => "Stop and tell the owner. Check the store and its backup.",
            "DeviceKeyUnavailable"
            | "SignRefused"
            | "CapacityExceeded"
            | "BaseNotRepresentable" => "Stop and tell the owner.",
            c if c.starts_with("SigningRefused:") => "Stop and tell the owner.",
            "TooManyChanges" | "RequestTooLarge" => {
                "Send independent edits in separate calls on successive versions. Never split a whole write."
            }
            _ => return Self(value),
        };
        value["message"] = json!(advice);
        Self(value)
    }

    fn code(&self) -> &str {
        self.0["code"].as_str().unwrap_or_default()
    }

    fn invalid() -> Self {
        Self::new("InvalidParams")
    }
}

impl From<CallError> for Fault {
    fn from(error: CallError) -> Self {
        match error {
            CallError::Refused(r) => {
                let mut fault = Self::new(if r.cause == Some(wire::ErrorCode::StoreCorrupt) {
                    "StoreCorrupt"
                } else {
                    r.code.name()
                });
                fault.0["detail"] = serde_json::from_str(&r.detail).unwrap_or(Value::Null);
                if fault.code() == "AmbiguousPath" {
                    fault.0["message"] = json!(r.text);
                }
                fault
            }
            CallError::Connection(deve_protocol::client::Failure::Transport(
                deve_protocol::transport::Error::PeerClosed { reason, .. },
            )) if reason == "StoreCorrupt" => Self::new("StoreCorrupt"),
            CallError::Connection(deve_protocol::client::Failure::Size) => {
                Self::new("RequestTooLarge")
            }
            CallError::Connection(_) => Self::new("ConnectionLost"),
            _ => Self::new("UnexpectedResponse"),
        }
    }
}

impl From<deve_protocol::client::Failure> for Fault {
    fn from(error: deve_protocol::client::Failure) -> Self {
        CallError::from(error).into()
    }
}

struct Host {
    place: Place,
    name: agent::Name,
    client: Option<Client>,
    key: Option<SignerKey>,
}

impl Host {
    async fn connect(&mut self, until: Instant) -> Result<&mut Client> {
        if self.client.is_none() {
            deve_local::state::present(&self.place.store, self.place.real())
                .map_err(|e| Fault::new(&super::Failure::from(e).code))?;
            let proof = agent::open(&self.place.device_dir, &self.name)
                .map_err(|_| Fault::new("DeviceKeyUnavailable"))?;
            let key = proof.public_key();
            if self.key.is_some_and(|last| last != key) {
                return Err(Fault::new("DeviceKeyUnavailable"));
            }
            let mut client = session::start(
                self.place.clone(),
                until.saturating_duration_since(Instant::now()),
                &mut false,
            )
            .await
            .map_err(|e| {
                let why = super::Failure::stopped(e.into(), self.place.real(), self.place.repo);
                Fault::new(&why.code)
            })?;
            if client.host_key() == Some(key) {
                return Err(Fault::new("CommandNeedsHostSession"));
            }
            match client
                .bind(key, |msg| {
                    proof.sign(Domain::LocalSession, msg).ok().map(Signature)
                })
                .await?
            {
                Response::Result(Reply::SessionBind(_)) => (),
                other => return Err(session::unexpected(other).into()),
            }
            self.key = Some(key);
            self.client = Some(client);
        }
        Ok(self.client.as_mut().expect("bound"))
    }
}

struct Server {
    host: Host,
    /// The last author that the host named for the key.
    author: Option<ActorId>,
    branch: BranchId,
    cache: reads::Cache,
    limit: Duration,
}

impl Server {
    async fn call(&mut self, tool: tools::Tool) -> Result<Value> {
        let until = Instant::now() + self.limit;
        if let tools::Tool::Change(change) = &tool {
            let answer = settle::write(self, change, until).await;
            if answer.is_err() {
                self.host.client = None;
            }
            return answer;
        }
        let work = async {
            for attempt in 0..=1 {
                let client = self.host.connect(until).await?;
                let result = self.cache.read(client, self.branch, &tool).await;
                if attempt == 0
                    && result.as_ref().is_err_and(|e| {
                        matches!(e.code(), "ConnectionLost" | "StoreCorrupt" | "StoreStopped")
                    })
                {
                    self.host.client = None;
                    continue;
                }
                return result;
            }
            unreachable!()
        };
        let result = timeout_at(until, work)
            .await
            .unwrap_or_else(|_| Err(Fault::new("DeadlineExceeded")));
        if result.is_err() {
            self.host.client = None;
        }
        result
    }

    async fn run(&mut self, mut queue: tokio::sync::mpsc::Receiver<rpc::Job>) -> io::Result<()> {
        loop {
            let job = receive(&mut self.host.client, &mut queue).await;
            let Some(job) = job else { return Ok(()) };
            job.run(self).await?;
        }
    }
}

pub(super) fn serve(
    place: Place,
    name: agent::Name,
    branch: BranchId,
    limit: Duration,
) -> io::Result<()> {
    let mut server = Server {
        host: Host {
            place,
            name,
            client: None,
            key: None,
        },
        author: None,
        branch,
        limit,
        cache: Default::default(),
    };
    let (input, queue) = rpc::channel();
    // Keep draining stdin, including cancellations, while the host works.
    // A broken stdout must end this process even if the peer keeps stdin
    // open. Join the reader only after it has closed the channel.
    let reader = std::thread::spawn(move || input.read(io::stdin().lock()));
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(server.run(queue))?;
    reader
        .join()
        .map_err(|_| io::Error::other("MCP reader stopped"))?
}

async fn receive<C, J>(
    connection: &mut Option<C>,
    queue: &mut tokio::sync::mpsc::Receiver<J>,
) -> Option<J> {
    if connection.is_some() {
        match timeout(Duration::from_secs(10), queue.recv()).await {
            Ok(item) => return item,
            Err(_) => *connection = None,
        }
    }
    queue.recv().await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn host_session_refusal_names_the_owners_checks() {
        let wire = wire::Error::CommandNeedsHostSession(wire::Empty {});
        let fault = Fault::from(CallError::Refused(wire.into()));
        assert_eq!(fault.code(), "CommandNeedsHostSession");
        let hint = fault.0["message"].as_str().unwrap();
        for clue in ["Stop", "owner", "device directory", "agents/", "restart"] {
            assert!(hint.contains(clue));
        }
    }

    #[test]
    fn idle_disconnects_only_after_ten_seconds() {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap()
            .block_on(async {
                let (send, mut queue) = tokio::sync::mpsc::channel(1);
                let mut held = Some(());
                for seconds in [9, 11] {
                    let send = send.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(seconds)).await;
                        send.send(seconds).await.unwrap();
                    });
                    assert_eq!(receive(&mut held, &mut queue).await, Some(seconds));
                    assert_eq!(held.is_some(), seconds < 10);
                }
            });
    }
}
