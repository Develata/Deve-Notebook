//! The connector owns reaching and authenticating a host. The client
//! owns recovery across those connections, including any report of damage.
mod commands;
mod exchange;
pub(crate) mod opening;
mod schedule;
mod socket;
mod stream;
mod write;

use crate::{
    Driver,
    policy::{Damage, Pause, SLOW},
};
use deve_editor::Code;
use deve_model::{
    RepoId,
    wire::{Bytes, ErrorCode},
};
use deve_protocol::client::Client;
pub(crate) use schedule::Deck;
use schedule::pause;
use socket::{Lost, Socket, wait, watch};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    time::{Duration, Instant},
};

/// One attempt can meet more than one host. Report damage even beside
/// success, and classify a refusal to start over damage as final.
pub struct Attempt<S> {
    /// At least one host reported StoreCorrupt during this attempt.
    pub damaged: bool,
    /// Completed hello in host-signed mode or the connector's decision.
    pub result: Result<Client<S>, ConnectError>,
}

/// The connector decides whether another attempt could help. In
/// particular it must never start a second host after HTTP 503.
pub enum ConnectError {
    /// Retry with exponential backoff, including 503 and StoreIo.
    Later(Code),
    /// Wrong store or repository, incompatible client or corrupt start.
    Final(Code),
}

impl Driver {
    /// Run this repository's one socket owner. The application supplies
    /// the transport and a runtime with time enabled. Returns on shutdown
    /// or a terminal failure. Close each editor with its last backup even
    /// after such a failure.
    pub async fn run<S, F>(self, mut connect: impl FnMut(RepoId, Bytes) -> F)
    where
        S: AsyncRead + AsyncWrite + Unpin,
        F: Future<Output = Attempt<S>>,
    {
        let hub = &self.hub;
        let mut deck = Deck::default();
        let mut damage = Damage::default();
        let mut pauses = Pause::default();
        let corrupt = || Code::from(ErrorCode::StoreCorrupt.name());
        while !hub.ending() {
            if !deck.collect(hub, None) {
                wait(hub, None).await;
                continue;
            }
            pause(hub, "Connecting".into());
            let Ok(attempt) = watch(hub, None, connect(hub.repo, hub.store.clone())).await else {
                break;
            };
            if damage.ended(attempt.damaged, attempt.result.is_ok()) {
                hub.end(corrupt());
                break;
            }
            let (code, delay, forced) = match attempt.result {
                Err(ConnectError::Final(code)) => {
                    hub.end(code);
                    break;
                }
                Err(ConnectError::Later(code)) => (code, pauses.next(), false),
                Ok(client) => {
                    if !client.connected_to(hub.repo, &hub.store) {
                        hub.end("ClientWrongHost".into());
                        break;
                    }
                    let outcome = deck.serve(&self, Socket::new(hub.clone(), client)).await;
                    let stable = deck.up.is_some_and(|at| at.elapsed() >= SLOW);
                    deck.lost(hub);
                    if stable {
                        pauses = Pause::default();
                    }
                    match outcome {
                        Ok(()) => continue,
                        Err(Lost::Stop) => break,
                        Err(Lost::RecordStopped) => {
                            // The record thread still owns its files. Joining
                            // it here would undo cancellation of a hung write.
                            hub.drained().await;
                            if let Some(commands) = hub.commands.get() {
                                commands.stop().await;
                            }
                            return;
                        }
                        Err(Lost::Contradiction) => {
                            unreachable!("handled by the requesting window")
                        }
                        Err(Lost::Drop) => ("Reconnecting".into(), SLOW, true),
                        Err(Lost::Connection {
                            code,
                            damage: reported,
                        }) => {
                            if damage.ended(reported, false) {
                                hub.end(corrupt());
                                break;
                            }
                            (
                                code,
                                if stable {
                                    Duration::ZERO
                                } else {
                                    pauses.next()
                                },
                                false,
                            )
                        }
                    }
                }
            };
            pause(hub, code);
            let clicks = hub.clicks();
            let until = Instant::now() + delay;
            while !hub.ending() && Instant::now() < until && (forced || hub.clicks() == clicks) {
                wait(hub, Some(until)).await;
            }
        }
        if hub.ending() {
            hub.drained().await;
        }
        if let Some(commands) = hub.commands.get() {
            commands.stop().await;
        }
        let _ = self.records.stop().await;
    }
}
