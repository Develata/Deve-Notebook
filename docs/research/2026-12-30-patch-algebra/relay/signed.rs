//! Typed inputs for one test repository and one document. These labels deliberately
//! do not encode v1 or v2. Root, keys, fork salts and actor numbers are fixtures.
pub use adoption_model::rights::Caps;
use deve_ledger::{op_id, public_key, sign_op, verify_op};
use deve_model::OpId;
use std::collections::BTreeSet;

pub type Id = OpId;
pub type Set = BTreeSet<Id>;
pub type Result<T> = std::result::Result<T, &'static str>;
pub type Line = Option<Id>;

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Policy {
    CrossOnly,
    EveryControl,
    Restart, // Deliberately flawed alternative, permits implicit re-creation of a line.
    #[default]
    FreshControl,
}
pub const MAIN: Line = None;
pub const TEXT: u8 = Caps::TEXT.0;
pub const OWN: u8 = Caps::UNDO_OWN.0;
pub const ANY: u8 = Caps::UNDO_ANY.0;
pub const ADOPT: u8 = Caps::ADOPT.0;
pub const STAGE: u8 = 32; // Synthetic predicate on one named grant, not a proposed wire bit.

#[derive(Clone, Copy, Debug)]
pub struct Grant {
    pub line: Line,
    pub actor: u8,
    pub device: u8,
    pub caps: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Put(char),
    Undo(Id),
    Revert(Id),
    Import,
}

#[derive(Clone, Debug)]
pub struct Step {
    pub rule: Policy,
    pub grant: Id,
    pub actor: u8,
    pub line: Line,
    pub nonce: u16,
    pub dest: Set,
    pub source: Set,
    pub evidence: Set,
    pub actions: Vec<Action>,
}

#[derive(Clone, Debug)]
pub enum Entry {
    Fork { base: Set, salt: u16 },
    Grant(Grant),
    Revoke(Id),
    Step(Step),
}

#[derive(Clone)]
pub struct Packet {
    pub signer: u8,
    pub entry: Entry,
    pub signature: [u8; 64],
}

// Multi-control envelopes are the only source of non-singleton text IDs.
pub fn slot(envelope: Id, index: usize) -> Id {
    let mut bytes = b"\0\0relay/fixture/slot".to_vec();
    bytes.extend(envelope.0);
    bytes.extend(u32::try_from(index).unwrap().to_be_bytes());
    op_id(&bytes)
}

fn label(b: &mut Vec<u8>, line: Line) {
    b.push(u8::from(line.is_some()));
    if let Some(root) = line {
        b.extend(root.0);
    }
}

fn ids(b: &mut Vec<u8>, set: &Set) {
    b.extend(u32::try_from(set.len()).unwrap().to_be_bytes());
    for id in set {
        b.extend(id.0);
    }
}

fn body(signer: u8, e: &Entry) -> Vec<u8> {
    let mut b = b"\0\0relay/fixture/1".to_vec();
    b.push(signer);
    match e {
        Entry::Fork { base, salt } => {
            b.push(4);
            b.extend(salt.to_be_bytes());
            ids(&mut b, base);
        }
        Entry::Grant(g) => {
            b.extend([1, g.actor, g.device, g.caps]);
            label(&mut b, g.line);
        }
        Entry::Revoke(id) => {
            b.push(2);
            b.extend(id.0);
        }
        Entry::Step(t) => {
            b.extend([3, t.actor, t.rule as u8]);
            label(&mut b, t.line);
            b.extend(t.nonce.to_be_bytes());
            b.extend(t.grant.0);
            for set in [&t.dest, &t.source, &t.evidence] {
                ids(&mut b, set);
            }
            b.extend(u32::try_from(t.actions.len()).unwrap().to_be_bytes());
            for &action in &t.actions {
                match action {
                    Action::Put(c) => {
                        b.push(1);
                        b.extend(u32::from(c).to_be_bytes());
                    }
                    Action::Undo(id) => {
                        b.push(2);
                        b.extend(id.0);
                    }
                    Action::Revert(id) => {
                        b.push(3);
                        b.extend(id.0);
                    }
                    Action::Import => b.push(4),
                }
            }
        }
    }
    b
}

impl Packet {
    pub fn sign(signer: u8, entry: Entry) -> Self {
        let signature = sign_op(&[signer; 32], &body(signer, &entry));
        Self {
            signer,
            entry,
            signature,
        }
    }

    pub fn verify(&self) -> Result<Id> {
        let b = body(self.signer, &self.entry);
        verify_op(&b, &public_key(&[self.signer; 32]), &self.signature).map_err(|_| "signature")?;
        Ok(op_id(&b))
    }
}
