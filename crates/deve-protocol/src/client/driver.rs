//! One call at a time. The response borrows the last text until the next call.
use super::*;
use crate::{
    parts::UploadPlan,
    transport::{self, Socket},
};
use tokio::io::{AsyncRead, AsyncWrite};

/// Client over an already connected byte stream. Cancelling a call
/// abandons the socket, since the request may already be on the wire.
pub struct Client<S> {
    socket: Option<Socket<S>>,
    session: Session,
    text: Option<transport::Text>,
    max: usize,
}
impl<S: AsyncRead + AsyncWrite + Unpin> Client<S> {
    /// Negotiate deve.v1. The first call must be hello.
    pub async fn connect(
        io: S,
        limits: &HostLimits,
        repo: RepoId,
        instance: Bytes,
    ) -> Result<Self, Failure> {
        if !limits.valid() {
            return Err(Failure::Size);
        }
        let socket = Socket::upgrade(io, limits, false).await?;
        Ok(Self {
            socket: Some(socket),
            session: Session::new(repo, instance),
            text: None,
            max: limits.wire.message_bytes as usize,
        })
    }
    /// Send one typed request.
    pub async fn call(&mut self, call: &Call<'_>) -> Result<Response<'_>, Failure> {
        let payload = self.session.start(call)?;
        self.round(payload).await
    }
    /// Bind with the challenge received on this connection.
    pub async fn bind(
        &mut self,
        key: SignerKey,
        sign: impl FnOnce(&[u8; 99]) -> Option<Signature>,
    ) -> Result<Response<'_>, Failure> {
        let payload = self.session.bind(key, sign)?;
        self.round(payload).await
    }
    async fn round(&mut self, payload: String) -> Result<Response<'_>, Failure> {
        let mut socket = self.socket.take().ok_or(Failure::State)?;
        if payload.len() > self.max {
            return Err(Failure::Size);
        }
        self.text = None;
        let text = socket.exchange(payload).await?;
        let response = self.session.receive(self.text.insert(text))?;
        if !self.session.closed() {
            self.socket = Some(socket);
        }
        Ok(response)
    }

    /// Send begin, every missing part, and finish. Return the first
    /// refusal or the final response. Repeating begin resumes a held prefix.
    pub async fn upload(&mut self, plan: &UploadPlan) -> Result<Response<'_>, Failure> {
        let limits = self.session.limits().ok_or(Failure::State)?;
        let width = limits.part_bytes as usize;
        if plan.bytes.len() > limits.request_bytes as usize {
            return Err(Failure::Size);
        }
        let count = plan.bytes.len().div_ceil(width) as u32;
        let mut payload = self.session.start(&plan.begin(count))?;
        let mut sent = None;
        loop {
            let (upload, index) = match self.round(payload).await? {
                Response::Result(Reply::WriteBegin(u) | Reply::FrontierBegin(u)) => {
                    (u.upload_id, u.received)
                }
                Response::Result(Reply::WritePart(p) | Reply::FrontierPart(p)) => {
                    let (id, index) = sent.expect("part follows begin");
                    if p.received != index + 1 {
                        self.socket = None;
                        return Err(Failure::Protocol);
                    }
                    (id, p.received)
                }
                Response::Error(_) => break,
                _ => unreachable!("method selected by outstanding id"),
            };
            if index > count {
                self.socket = None;
                return Err(Failure::Protocol);
            }
            if index == count {
                let finish = self.session.begin(&plan.finish(upload), plan.method)?;
                return self.round(finish).await;
            }
            sent = Some((upload, index));
            let start = index as usize * width;
            let end = (start + width).min(plan.bytes.len());
            // Base64 contains no JSON escapes. Reuse the model's encoder.
            let encoded = Bytes(plan.bytes[start..end].to_vec()).to_json();
            let data = PartData::new(&encoded[1..encoded.len() - 1]);
            payload = self.session.start(&plan.part(upload, index, data))?;
        }
        // Borrow the already checked refusal outside the loop.
        match json::incoming(self.text.as_ref().unwrap()) {
            Ok(Incoming::Error(_, e)) => Ok(Response::Error(e)),
            _ => unreachable!("checked refusal"),
        }
    }
}
