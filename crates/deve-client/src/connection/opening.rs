//! Resolve each source in isolation. A loss invalidates a partial list
//! of answers, never an already durable takeover.
use super::socket::{Lost, Round, Socket};
use crate::{
    backup::{Backup, Found},
    disk::Batch,
    identity::Ids,
    shell::{Port, Waiting},
};
use deve_editor::Kept;
use deve_model::{RepoId, SignerKey, wire::*};
use deve_protocol::client::Failure;
use std::collections::VecDeque;
use tokio::io::{AsyncRead, AsyncWrite};

#[derive(Default)]
pub(crate) struct Opening {
    roots: Option<Vec<Backup>>,
    lookup: Option<VecDeque<RequestStatus>>,
    answers: Vec<Found>,
    pub earlier: Vec<Kept>,
    fence: Option<u64>,
}

impl Opening {
    pub fn lost(&mut self) {
        self.lookup = None;
        self.answers.clear();
    }

    /// True once it is safe to expose the first snapshot. Polling a
    /// disk fence never occupies the connection.
    pub fn ready(&mut self, port: &Port, repo: RepoId, store: &Bytes, key: SignerKey) -> bool {
        let ready = self.prepare(port, repo, store, key);
        let reason = if ready {
            Waiting::Text
        } else if self.lookup.as_ref().is_some_and(|calls| !calls.is_empty()) {
            Waiting::Host("Settling".into())
        } else {
            Waiting::Disk
        };
        port.waiting(reason);
        ready
    }

    fn prepare(&mut self, port: &Port, repo: RepoId, store: &Bytes, key: SignerKey) -> bool {
        if let Some(fence) = self.fence {
            return port.disk.status().durable >= fence;
        }
        if self.roots.is_none() {
            match port.disk.opening() {
                None => return false,
                Some(Err(e)) => {
                    port.failed(e);
                    return false;
                }
                Some(Ok(roots)) => self.roots = Some(roots),
            }
        }
        let roots = self.roots.as_ref().unwrap();
        if roots.is_empty() {
            self.fence = Some(0);
            return true;
        }
        let calls = self
            .lookup
            .get_or_insert_with(|| roots.iter().flat_map(|r| r.checks(store, key)).collect());
        if !calls.is_empty() {
            return false;
        }
        let mut answers = std::mem::take(&mut self.answers).into_iter();
        for file in self.roots.take().unwrap() {
            self.earlier.extend(
                file.restore(store, key, &mut answers)
                    .expect("one answer per lookup"),
            );
        }
        self.lookup = None;
        let mut saved = self.earlier.clone();
        if !port.backups {
            // This editor knows the marks now. It will never send a
            // backup after put_in, so the durable copy cannot promise
            // absence to the next editor, even after a clean close.
            for text in &mut saved {
                text.perhaps = true;
            }
        }
        let batch = Batch::new(
            repo,
            store.clone(),
            port.address,
            key,
            saved,
            &mut Ids::default(),
        )
        .expect("restored texts have no edit IDs");
        self.fence = Some(port.disk.queue(batch));
        false
    }

    pub(super) async fn step<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        socket: &mut Socket<S>,
    ) -> Round<Result<bool, ErrorCode>> {
        let Some(calls) = &mut self.lookup else {
            return Ok(Ok(false));
        };
        let Some(q) = calls.front() else {
            return Ok(Ok(false));
        };
        let found = match socket.call(&Call::RequestStatus(q.clone())).await {
            Ok(Ok(Reply::RequestStatus(s))) => s.outcome.into(),
            Err(Lost::Contradiction) => Found::Conflict,
            Ok(Err(code)) => return Ok(Err(code)),
            Err(lost) => return Err(lost),
            _ => return Err(Failure::Protocol.into()),
        };
        calls.pop_front();
        self.answers.push(found);
        Ok(Ok(true))
    }
}
