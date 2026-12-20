//! Session-free boundaries of the order of checks.
use super::{Decode, Failure, Object, Options, Raw, Result, Scratch, parse};
use crate::wire::*;

fn invalid(reason: InvalidRequestReason) -> Error<'static> {
    Error::InvalidRequest(InvalidRequestDetail { reason })
}
fn id(raw: Raw<'_>) -> Result<Text<'_>> {
    let s = parse::text(raw)?;
    if !(1..=128).contains(&s.len())
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
    {
        return Err(ParamRule::Value.into());
    }
    Ok(s)
}

/// A step 3–5 refusal. Neither case echoes a call ID.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum Refusal {
    /// Send the given error with a null ID.
    Answer(Error<'static>),
    /// Close without a reply.
    Close(ErrorCode),
}

/// The ID is valid. Check it against in-flight IDs before reading the method.
pub struct Envelope<'a> {
    /// Echo this in the response, including subsequent refusals.
    pub id: Text<'a>,
    unknown: bool,
    version: Option<Raw<'a>>,
    method: Option<Raw<'a>>,
    params: Option<Raw<'a>>,
}

/// Steps 3–5 after transport checks. None means drop without answering.
pub fn parse_call(text: &str) -> std::result::Result<Option<Envelope<'_>>, Refusal> {
    use InvalidRequestReason::*;
    let raw = parse::parse(text).ok_or(Refusal::Answer(Error::ParseError(Empty {})))?;
    let mut obj = Object::new(raw).map_err(|_| {
        Refusal::Answer(invalid(if raw.get().starts_with('[') {
            Batch
        } else {
            NotObject
        }))
    })?;
    if obj.duplicates() {
        return Err(Refusal::Answer(invalid(Duplicate)));
    }
    let mut take = |k| {
        obj.optional(k)
            .unwrap_or_else(|_| unreachable!("unique keys"))
    };
    let Some(call_id) = take("id") else {
        return Ok(None);
    };
    let id = id(call_id).map_err(|_| Refusal::Close(ErrorCode::InvalidCallId))?;
    Ok(Some(Envelope {
        id,
        version: take("jsonrpc"),
        method: take("method"),
        params: take("params"),
        unknown: obj.finish().is_err(),
    }))
}

impl<'a> Envelope<'a> {
    /// Steps 6–8. Call only after checking for an in-flight ID.
    pub fn method(&self, hello_done: bool) -> std::result::Result<Pending<'a>, Error<'static>> {
        use InvalidRequestReason as Reason;
        if self.unknown {
            return Err(invalid(Reason::Unknown));
        }
        if self.version.and_then(|v| parse::text(v).ok()).as_deref() != Some("2.0") {
            return Err(invalid(Reason::Version));
        }
        let name = self
            .method
            .and_then(|v| parse::text(v).ok())
            .ok_or_else(|| invalid(Reason::Method))?;
        let method = match (hello_done, Method::from_name(&name)) {
            (true, Some(Method::Hello)) => return Err(invalid(Reason::HelloRepeated)),
            (false, Some(Method::Hello)) => Method::Hello,
            (false, _) => return Err(Error::HelloRequired(Empty {})),
            (true, None) => return Err(Error::MethodNotFound(Empty {})),
            (true, Some(method)) => method,
        };
        Ok(Pending {
            method,
            params: self.params,
        })
    }
}

/// The caller marks this method's class before checking params.
pub struct Pending<'a> {
    /// Recognized method for step 9.
    pub method: Method,
    params: Option<Raw<'a>>,
}
impl<'a> Pending<'a> {
    /// Step 10. Command strings may borrow both the message and scratch.
    pub fn decode(
        self,
        options: Options,
        scratch: &'a mut Scratch,
    ) -> std::result::Result<Call<'a>, Error<'static>> {
        self.params
            .ok_or_else(|| Failure::from(ParamRule::Missing))
            .and_then(|raw| self.method.call(raw, options, scratch))
            .map_err(|e| e.render("params"))
    }
}

/// One server message, before any session-dependent checks.
#[derive(Debug)]
pub enum Incoming<'a> {
    /// Look up the in-flight method to decode this result.
    Result(ResultMessage<'a>),
    /// An error with an optional ID.
    Error(Option<Text<'a>>, Error<'a>),
    /// Server notification.
    Push(Push<'a>),
}

/// A result whose call ID is known but whose method the client supplies.
#[derive(Debug)]
pub struct ResultMessage<'a> {
    /// The connection's call ID.
    pub id: Text<'a>,
    raw: Raw<'a>,
}
impl<'a> ResultMessage<'a> {
    /// Decode using the method of the original call.
    pub fn decode(&self, method: Method) -> std::result::Result<Reply<'a>, Error<'static>> {
        method.result(self.raw).map_err(|e| e.render("result"))
    }
}

/// Strict client-side envelope decoding. A malformed message is a local failure.
pub fn incoming(text: &str) -> std::result::Result<Incoming<'_>, Error<'static>> {
    let raw = parse::parse(text).ok_or(Error::ParseError(Empty {}))?;
    response(raw).map_err(|e| e.render("message"))
}
fn response(raw: Raw<'_>) -> Result<Incoming<'_>> {
    let opt = Options::default();
    let mut f = Object::new(raw)?;
    if f.field::<Text>("jsonrpc", opt)? != "2.0" {
        return Err(ParamRule::Value.into());
    }
    let msg = if f.has("method") {
        let name: Text = f.field("method", opt)?;
        Incoming::Push(f.with("params", |v| Push::read(&name, v))?)
    } else if f.has("error") {
        let id = f.with("id", |raw| {
            if raw.get() == "null" {
                Ok(None)
            } else {
                id(raw).map(Some)
            }
        })?;
        let error: Error = f.field("error", opt)?;
        let unaddressed = match &error {
            Error::ParseError(_) | Error::MessageTooLarge(_) => true,
            Error::InvalidRequest(d) => matches!(
                d.reason,
                InvalidRequestReason::Binary
                    | InvalidRequestReason::Batch
                    | InvalidRequestReason::NotObject
                    | InvalidRequestReason::Duplicate
            ),
            _ => false,
        };
        if unaddressed != id.is_none() {
            return Err(ParamRule::Value.into());
        }
        Incoming::Error(id, error)
    } else {
        let id = f.with("id", id)?;
        let raw = f.with("result", |v| {
            if v.get().starts_with('{') {
                Ok(v)
            } else {
                Err(parse::kind(v))
            }
        })?;
        Incoming::Result(ResultMessage { id, raw })
    };
    f.finish()?;
    Ok(msg)
}

/// Decode a single spawned-host event.
pub fn pipe(text: &str) -> std::result::Result<PipeLine, Error<'static>> {
    let raw = parse::parse(text).ok_or(Error::ParseError(Empty {}))?;
    let line = PipeLine::decode(raw, Options::default()).map_err(|e| e.render("pipe"))?;
    if let PipeEvent::Failed(f) = &line.event {
        use crate::code::Code;
        let d = &f.detail;
        let endpoint = f.code == Code::EndpointRefused;
        if d.path.is_some() != endpoint
            || d.reason.is_some() != endpoint
            || d.errno.is_some() != (d.reason == Some(EndpointReason::Io))
            || d.found.is_some() != (f.code == Code::SchemaUnsupported)
        {
            return Err(Failure::from(ParamRule::Value)
                .field("detail")
                .field("failed")
                .field("event")
                .render("pipe"));
        }
    }
    Ok(line)
}
