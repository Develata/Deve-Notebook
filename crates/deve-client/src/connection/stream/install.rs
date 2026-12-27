//! Do not ask the protocol for another event between taking an end
//! and acknowledging or discarding it. Pages are ordinary socket turns.
use super::*;
use crate::connection::Lost;
use crate::delivery::Delivery;
use deve_protocol::client::{Heads, Installable};

pub(super) struct Staged {
    raw: Installable,
    heads: Option<Heads>,
    frame: Option<Delivery>,
}

impl Staged {
    pub(super) fn new(raw: Installable, limits: &Limits) -> Result<Self, Failure> {
        let heads = Some(Heads::new(&raw.version, limits)?);
        Ok(Self {
            raw,
            heads,
            frame: None,
        })
    }
}

impl Stream {
    fn installed(&mut self) {
        self.up = true;
        self.paused = None;
        self.faults = Pause::default();
        self.resets = Pause::default();
        self.too_large = false;
        self.snapshot = None;
    }

    pub(super) async fn install<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        socket: &mut Socket<S>,
    ) -> Round<bool> {
        if let Some(s) = &mut self.staged
            && let Some(heads) = &mut s.heads
        {
            if let Some(call) = heads.call() {
                match socket.call(&call).await? {
                    Ok(Reply::FrontierHeads(page)) => heads.accept(page)?,
                    Err(code) => self.snapshot(Some(code)),
                    _ => return Err(Failure::Protocol.into()),
                }
                return Ok(true);
            }
            let ids = s.heads.take().unwrap().finish()?;
            if let Endpoint::Tree(port) = &self.port {
                let port = port.clone();
                let mut stage = self.staged.take().unwrap();
                let frame = crate::tree::Frame::take(&mut stage.raw, ids, self.point.as_deref())?;
                self.installed();
                self.point = Some(frame.point.clone());
                self.access(socket.peer, None);
                port.push(frame);
                socket.ack(&stage.raw).await?;
                return Ok(true);
            }
            s.frame = Some(Delivery::take(&mut s.raw, ids, self.point.as_deref())?);
        }
        let Endpoint::Document(port) = &self.port else {
            return Ok(false);
        };
        let port = port.clone();
        let frame = self.staged.as_ref().and_then(|s| s.frame.as_ref());
        let Some(point) = frame.map(|f| &f.point).or(self.point.as_ref()) else {
            return Ok(false);
        };
        let point = point.clone();
        let mut answer = None;
        let mut undo = None;
        if let Some(p) = &mut self.proof
            && p.pending()
            && Some(p.edit) == port.request()
        {
            let at = if point.heads.len() <= 64 {
                At::Frontier(point.heads.iter().copied().collect())
            } else if let Some(id) = self
                .staged
                .as_ref()
                .map(|s| s.raw.version.frontier_ref)
                .or(self.reference)
            {
                At::FrontierRef(id)
            } else {
                self.snapshot(None);
                return Ok(true);
            };
            if let Some(call) = p.call(port.address, &point, at) {
                let failure = match socket.call(&call).await {
                    Ok(Ok(Reply::ViewInclusion(r))) => {
                        p.inclusion(&point, r).err().map(|_| "ClientProtocol")
                    }
                    Ok(Ok(Reply::HistoryList(r))) => {
                        p.history(&point, r).err().map(|_| "ClientProtocol")
                    }
                    Err(Lost::Contradiction) => Some("ClientProtocol"),
                    Err(lost) => return Err(lost),
                    Ok(Err(
                        code @ (ErrorCode::FrontierRefExpired
                        | ErrorCode::PageCursorInvalidFrontierUnknown
                        | ErrorCode::ResourceExhaustedVersions
                        | ErrorCode::UnknownBase),
                    )) => {
                        self.snapshot(Some(code));
                        return Ok(true);
                    }
                    Ok(Err(code)) => Some(code.name()),
                    _ => return Err(Failure::Protocol.into()),
                };
                if let Some(code) = failure {
                    self.terminal = Some(HostEvent::Unknown {
                        edit: p.edit,
                        code: code.into(),
                    });
                    self.proof = None;
                }
                return Ok(true);
            }
            answer = p.answer(&point, frame.and_then(Delivery::last_change));
            if answer.is_some() {
                undo = p.undo();
            }
        }
        if let Some(mut stage) = self.staged.take() {
            let frame = stage.frame.take().unwrap();
            self.installed();
            self.reference = Some(stage.raw.version.frontier_ref);
            if let Some(previous) = self.point.replace(point.clone()) {
                let mut msg = frame.deliver(&previous, answer);
                msg.undo = undo;
                port.push(msg);
            } else {
                let mut start = frame.first()?;
                start.earlier = std::mem::take(&mut self.opening.earlier);
                self.access(socket.peer, None);
                port.start(start, point);
            }
            // The cursor has crossed the queue boundary even if the
            // acknowledgement itself now loses the connection.
            socket.ack(&stage.raw).await?;
            return Ok(true);
        }
        if let Some(answer) = answer {
            let mut msg = Delivery::at_head(&point, answer);
            msg.undo = undo;
            port.push(msg);
            return Ok(true);
        }
        Ok(false)
    }
}
