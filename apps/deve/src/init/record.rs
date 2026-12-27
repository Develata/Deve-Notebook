//! The first request record: version 1, and version 2, which replaces a rejected one and
//! says which. Only public fields are stored.

use super::InitError;
use crate::identity_store::Entry;
use deve_ledger::{
    Descriptor, check_binding, decode_frame, parse_frame, store::codec::RequestKey, verify_op,
};
use deve_model::{
    ActorId, ActorKind, AuthorEntry, Caps, IntentId, OpId, Payload, ProposalScope, RepoId,
    SignerKey, request::record_checksum,
};

/// The place of a recovery record in its chain.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Link {
    /// Its number, from 1.
    pub n: u32,
    /// The SHA-256 of the whole file before it.
    pub prev: [u8; 32],
}

/// What a first grant names, after its full check.
pub(super) struct First {
    pub person: AuthorEntry,
    /// Absent in a grant that was made before D121.
    pub editor: Option<AuthorEntry>,
    /// The grant's own label, which is the device's.
    pub label: String,
    pub grant: OpId,
    pub intent: IntentId,
}

pub(super) struct Record {
    /// `None` for `init.request`.
    pub link: Option<Link>,
    pub instance: Vec<u8>,
    pub entry: Entry,
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], InitError> {
        let (field, rest) = self
            .0
            .split_at_checked(n)
            .ok_or(InitError::InitRecordCorrupt)?;
        self.0 = rest;
        Ok(field)
    }
    fn fixed<const N: usize>(&mut self) -> Result<[u8; N], InitError> {
        Ok(*self.take(N)?.first_chunk().expect("fixed length"))
    }
    fn count(&mut self) -> Result<usize, InitError> {
        Ok(u32::from_be_bytes(self.fixed()?) as usize)
    }
    fn blob(&mut self) -> Result<&'a [u8], InitError> {
        let n = self.count()?;
        self.take(n)
    }
    fn end(self) -> Result<(), InitError> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(InitError::InitRecordCorrupt)
        }
    }
}
fn put_blob(bytes: &mut Vec<u8>, value: &[u8]) -> Result<(), InitError> {
    let n = u32::try_from(value.len()).map_err(|_| InitError::InitRecordCorrupt)?;
    bytes.extend_from_slice(&n.to_be_bytes());
    bytes.extend_from_slice(value);
    Ok(())
}

impl Record {
    pub(super) fn encode(&self) -> Result<Vec<u8>, InitError> {
        let mut bytes = Vec::new();
        match self.link {
            None => bytes.extend_from_slice(&1u16.to_be_bytes()),
            Some(Link { n, prev }) => {
                bytes.extend_from_slice(&2u16.to_be_bytes());
                bytes.extend_from_slice(&n.to_be_bytes());
                bytes.extend_from_slice(&prev);
            }
        }
        bytes.extend_from_slice(&self.entry.repo().0);
        put_blob(&mut bytes, &self.instance)?;
        bytes.extend_from_slice(&self.entry.key().creating_key.0);
        bytes.extend_from_slice(&self.entry.key().request_id);
        bytes.extend_from_slice(&self.entry.digest());
        put_blob(&mut bytes, &self.entry.encode())?;
        bytes.extend_from_slice(&record_checksum(&bytes));
        Ok(bytes)
    }

    pub(super) fn decode(bytes: &[u8]) -> Result<Self, InitError> {
        let (fields, checksum) = bytes
            .split_last_chunk::<32>()
            .ok_or(InitError::InitRecordCorrupt)?;
        if &record_checksum(fields) != checksum {
            return Err(InitError::InitRecordCorrupt);
        }
        let mut read = Reader(fields);
        let link = match read.fixed::<2>()? {
            [0, 1] => None,
            [0, 2] => Some(Link {
                n: u32::from_be_bytes(read.fixed()?),
                prev: read.fixed()?,
            }),
            _ => return Err(InitError::InitRecordCorrupt),
        };
        let repo = RepoId(read.fixed()?);
        let instance = read.blob()?.to_vec();
        let key = RequestKey {
            creating_key: SignerKey(read.fixed()?),
            request_id: read.fixed()?,
        };
        let digest = read.fixed::<32>()?;
        let mut request = Reader(read.blob()?);
        read.end()?;
        if request.fixed::<2>()? != [0, 1]
            || request.fixed::<32>()? != repo.0
            || request.fixed::<1>()? != [2]
        {
            return Err(InitError::InitRecordCorrupt);
        }
        let count = request.count()?;
        if count == 0 || count > request.0.len() / 4 {
            return Err(InitError::InitRecordCorrupt);
        }
        let mut frames = Vec::new();
        for _ in 0..count {
            frames.push(request.blob()?.to_vec());
        }
        request.end()?;
        let entry = Entry::new(repo, key, frames).map_err(|_| InitError::InitRecordCorrupt)?;
        if entry.digest() != digest {
            return Err(InitError::InitRecordCorrupt);
        }
        Ok(Self {
            link,
            instance,
            entry,
        })
    }

    pub(super) fn verified(&self, pin: RepoId, descriptor: Descriptor) -> Result<First, InitError> {
        let [frame] = self.entry.frames() else {
            return Err(InitError::InitRecordCorrupt);
        };
        let (decoded, sig) = decode_frame(frame).map_err(|_| InitError::InitRecordCorrupt)?;
        let op = decoded.op;
        let body = parse_frame(frame)
            .map_err(|_| InitError::InitRecordCorrupt)?
            .body;
        if self.entry.repo() != pin
            || op.signer != descriptor.root_key
            || !op.parents.is_empty()
            || !op.auth_deps.is_empty()
            || check_binding(&op, &pin, &descriptor.root_key).is_err()
            || verify_op(body, &descriptor.root_key, sig).is_err()
        {
            return Err(InitError::InitRecordCorrupt);
        }
        let Payload::Grant(grant) = op.payload else {
            return Err(InitError::InitRecordCorrupt);
        };
        // One person, at most one external editor, and nobody else (D121).
        let (mut person, mut editor) = (None, None);
        for author in grant.authors {
            let place = match author.kind {
                ActorKind::Person => &mut person,
                ActorKind::ExternalEditor => &mut editor,
                _ => return Err(InitError::InitRecordCorrupt),
            };
            if author.actor == ActorId::ROOT || place.replace(author).is_some() {
                return Err(InitError::InitRecordCorrupt);
            }
        }
        let person = person.ok_or(InitError::InitRecordCorrupt)?;
        if grant.grantee != self.entry.key().creating_key
            || !grant.main
            || grant.proposals != ProposalScope::Any
            || grant.caps != Caps(Caps::ALL_V1)
            || grant.lease_term != 0
            || grant.enrolment.is_some()
        {
            return Err(InitError::InitRecordCorrupt);
        }
        Ok(First {
            person,
            editor,
            label: grant.label,
            grant: decoded.id,
            intent: op.intent,
        })
    }
}
