//! The peer endpoint has its own catalogue. Nothing here enters parse_call.
use super::{Object, Options, Raw, Result, parse};
use crate::wire::{ParamRule, sync::*};

impl Push {
    /// Read one compact text message. The lane checks state-dependent sizes.
    pub fn parse(text: &str) -> std::result::Result<Self, Abort> {
        if text.len() > MESSAGE {
            return Err(Abort::Limit);
        }
        if text.bytes().any(|b| !b.is_ascii_graphic() || b == b'\\') {
            return Err(Abort::Protocol);
        }
        let raw = parse::parse(text).ok_or(Abort::Protocol)?;
        let msg = read(raw).map_err(|_| Abort::Protocol)?;
        if let Self::Data { body, .. } = &msg {
            body.check()?;
        } else if text.len() > 4096 {
            return Err(Abort::Limit);
        }
        Ok(msg)
    }
}

fn read(raw: Raw<'_>) -> Result<Push> {
    let o = Options::default();
    let mut envelope = Object::new(raw)?;
    if envelope.with("jsonrpc", parse::string)? != "2.0" {
        return Err(ParamRule::Value.into());
    }
    let method = envelope.with("method", parse::string)?;
    let mut fields = envelope.with("params", Object::new)?;
    envelope.finish()?;
    let binding = fields.field("binding", o)?;
    let msg = match method {
        "Credit" => Push::Credit {
            binding,
            lane: fields.field("lane", o)?,
            through: fields.field("through", o)?,
        },
        "Stop" => Push::Stop(binding),
        "Abort" => Push::Abort(binding, fields.field("code", o)?),
        _ => {
            return Ok(Push::Data {
                binding,
                lane: fields.field("lane", o)?,
                m: fields.field("m", o)?,
                reply: fields.field("reply", o)?,
                body: Body::read(method, fields, o)?,
            });
        }
    };
    fields.finish()?;
    Ok(msg)
}
