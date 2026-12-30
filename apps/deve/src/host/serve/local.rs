//! Bounded admission without any handle to a store.
use super::{Greeting, Process, Request};
use crate::host::{Point, Repository};
use deve_local::key_file::uid;
use deve_model::{code::Code, wire::StartFailure};
use deve_protocol::{server, transport};
use std::{
    io::{self, Write},
    os::unix::ffi::OsStrExt,
    path::Path,
    sync::Arc,
};
use tokio::net::UnixStream;

const WAITERS: usize = 16;
const PER_PATH: usize = WAITERS / 2;

fn same_user(peer: u32) -> bool {
    peer == uid()
}

#[test]
fn ipc_peer_uid_refusal_decision() {
    let local = uid();
    assert!(same_user(local));
    assert!(!same_user(local.wrapping_add(1)));
    assert!(!same_user(local.wrapping_sub(1)));
}

fn reject(stream: UnixStream, hooks: &dyn crate::host::Hooks) {
    // A single small write on a nonblocking socket. A peer unable to
    // take even that sees a disconnect. Never wait in the accept loop.
    if let Ok(mut stream) = stream.into_std() {
        let _ = stream.write_all(transport::BUSY);
    }
    hooks.reached(Point::Rejected)
}

fn repository(request: &Greeting) -> Result<Repository, StartFailure> {
    let store = Path::new(std::ffi::OsStr::from_bytes(&request.instance.0));
    if !store.is_absolute()
        || request.instance.0.len() > libc::PATH_MAX as usize
        || request.instance.0.contains(&0)
    {
        return Err(StartFailure::new(Code::StoreMissing));
    }
    let descriptor = request
        .descriptor
        .as_ref()
        .map(|d| deve_ledger::Descriptor {
            root_key: d.root_key,
            nonce: d.nonce,
        });
    if let Some(d) = &descriptor
        && deve_ledger::repo_id(&d.root_key, &d.nonce) != request.repo
    {
        return Err(StartFailure::new(Code::StoreCorrupt));
    }
    Ok(Repository {
        repo: request.repo,
        store: store.to_owned(),
        descriptor,
    })
}

impl Process {
    pub(super) fn accept(&mut self, stream: UnixStream) {
        match (self.peer_uid)(&stream) {
            Ok(peer) if same_user(peer) => (),
            Ok(peer) => return self.process_log.event(super::Event::Peer(peer)),
            Err(_) => return self.process_log.event(super::Event::Credentials),
        }
        let waiting = self.table.requests().filter(|(_, r)| r.local()).count();
        if self.pools.admission.full() || self.greetings.len() + waiting >= WAITERS {
            return reject(stream, &*self.open.hooks);
        }
        let limits = self.open.config.limits.clone();
        self.greetings.spawn_local(async move {
            server::greet(stream, &limits)
                .await
                .ok()
                .flatten()
                .map(Box::new)
        });
    }

    pub(super) fn refuse(&mut self, request: Request, failure: StartFailure) {
        let request = match request {
            Request::Local(request) => request,
            // A store that cannot open has nothing to say to another device.
            Request::Peer(peer) => {
                if matches!(failure.code, Code::DeviceBusy | Code::FolderStopping) {
                    self.parked.leave(peer);
                }
                return;
            }
            #[cfg(test)]
            Request::Hold(_) => return,
        };
        self.greetings.spawn_local(async move {
            let _ = request.refuse(failure).await;
            None
        });
    }

    pub(super) fn queue(&mut self, request: Greeting) {
        let target = match repository(&request) {
            Ok(target) => target,
            Err(failure) => return self.refuse(Request::Local(request), failure),
        };
        let path = Arc::from(target.store.as_path());
        let waiting = self.table.waiting(&path).filter(|(_, r)| r.local());
        if waiting.count() >= PER_PATH {
            let busy = StartFailure::new(Code::DeviceBusy);
            return self.refuse(Request::Local(request), busy);
        }
        self.wait_for(path, target, Request::Local(request));
        self.open.hooks.reached(Point::Waiting);
    }

    pub(super) fn attach(&mut self, key: super::Key, request: Request) -> io::Result<()> {
        let instance = self.instances.get_mut(&key).expect("open");
        // Order::Attach has issued one lease, also if the pin or admission
        // fails. Bind its return to this exact opening.
        let lease = super::Lease::new(instance.key.clone(), self.returns.clone());
        let request = match request {
            Request::Local(request) => request,
            Request::Peer(peer) => {
                instance.resume(peer, instance.worker.port.attach(lease));
                return Ok(());
            }
            #[cfg(test)]
            Request::Hold(tx) => {
                let _ = tx.send(instance.worker.port.attach(lease));
                return Ok(());
            }
        };
        if instance.context.repo != request.repo || instance.context.instance != request.instance {
            let failure = StartFailure::new(Code::PinMismatch);
            self.refuse(Request::Local(request), failure);
            return Ok(());
        }
        let Some(reservation) = self.pools.admission.reserve_for(instance.worker.whole_text) else {
            let failure = StartFailure::new(Code::DeviceBusy);
            self.refuse(Request::Local(request), failure);
            return Ok(());
        };
        let mut challenge = [0; 32];
        (self.challenge)(&mut challenge)?;
        self.next += 1;
        instance.attach(*request, lease, reservation, self.next, challenge);
        Ok(())
    }
}
