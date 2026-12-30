//! Deliberately invalid v1 prefix. Fixed, public fixture key, not a product grammar.
//! A packet contains one authenticated record and no individually signable children.
use deve_ledger::{encode_frame, op_id, parse_frame, public_key, sign_op, verify_op};
use std::collections::BTreeSet;

pub type Id = [u8; 32];
pub type Set = BTreeSet<Id>;
pub type Result<T> = std::result::Result<T, &'static str>;
const TAG: &[u8] = b"\0\0unit/event/1";
const TEST: [u8; 32] = [3; 32];
const LIMIT: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Hide(u8),
    Cancel(Id, u8),
    Fork,
}

impl Action {
    pub fn slots(self) -> u8 {
        match self {
            Self::Hide(m) | Self::Cancel(_, m) => m,
            Self::Fork => 0,
        }
    }

    pub fn forced(self) -> Set {
        match self {
            Self::Cancel(target, _) => Set::from([target]),
            _ => Set::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub nonce: u128,
    pub action: Action,
    pub data: Set,
    pub proof: Set,
}

impl Record {
    pub fn body(&self, context: Id) -> Result<Vec<u8>> {
        let mut bytes = TAG.to_vec();
        bytes.extend(context);
        bytes.extend(self.nonce.to_be_bytes());
        match self.action {
            Action::Hide(mask) => bytes.extend([1, mask]),
            Action::Cancel(id, mask) => {
                bytes.extend([2, mask]);
                bytes.extend(id);
            }
            Action::Fork => bytes.push(3),
        }
        for links in [&self.data, &self.proof] {
            bytes.push(links.len().try_into().map_err(|_| "limit")?);
            for id in links {
                bytes.extend(id);
            }
        }
        if bytes.len() > LIMIT {
            return Err("limit");
        }
        Ok(bytes)
    }

    pub fn seal(&self, context: Id) -> Result<Vec<u8>> {
        let body = self.body(context)?;
        Ok(encode_frame(&body, &sign_op(&TEST, &body)))
    }
}

fn take<const N: usize>(bytes: &mut &[u8]) -> Result<[u8; N]> {
    let (a, b) = bytes.split_first_chunk::<N>().ok_or("length")?;
    *bytes = b;
    Ok(*a)
}

fn links(bytes: &mut &[u8]) -> Result<Set> {
    let [n] = take(bytes)?;
    let mut result = Set::new();
    for _ in 0..n {
        let id: Id = take(bytes)?;
        if result.last().is_some_and(|x| *x >= id) {
            return Err("order");
        }
        result.insert(id);
    }
    Ok(result)
}

pub fn decode(context: Id, wire: &[u8]) -> Result<(Id, Record)> {
    let frame = parse_frame(wire).map_err(|_| "frame")?;
    if frame.body.len() > LIMIT {
        return Err("limit");
    }
    let mut b = frame.body.strip_prefix(TAG).ok_or("type")?;
    if take::<32>(&mut b)? != context {
        return Err("context");
    }
    verify_op(frame.body, &public_key(&TEST), frame.signature).map_err(|_| "signature")?;
    let nonce = u128::from_be_bytes(take(&mut b)?);
    let action = match take(&mut b)? {
        [1] => Action::Hide(take::<1>(&mut b)?[0]),
        [2] => {
            let [m] = take(&mut b)?;
            Action::Cancel(take(&mut b)?, m)
        }
        [3] => Action::Fork,
        _ => return Err("action"),
    };
    if action != Action::Fork && !(1..=7).contains(&action.slots()) {
        return Err("slots");
    }
    let data = links(&mut b)?;
    let proof = links(&mut b)?;
    if !b.is_empty() {
        return Err("trailing");
    }
    Ok((
        op_id(frame.body).0,
        Record {
            nonce,
            action,
            data,
            proof,
        },
    ))
}

pub fn name(wire: &[u8]) -> Id {
    op_id(parse_frame(wire).unwrap().body).0
}
