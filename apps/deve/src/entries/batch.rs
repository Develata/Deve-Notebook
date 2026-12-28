//! Resumable device revocation. The caller persists the action and each
//! prepared batch before sending it. P7 owns all journal file formats.

use super::*;
use crate::identity_store::SubmitError;
use deve_ledger::{
    op_id, parse_frame,
    store::{Clock, Receipt, ReceiptState, RequestStatus, Settlement},
};
use deve_model::RepoId;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

/// A batch's frozen public evidence. Frames may be missing after P7's cut-file publication.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BatchRecord {
    /// Request ID in the action's namespace.
    pub request_id: [u8; 16],
    /// Digest frozen before sending.
    pub digest: [u8; 32],
    /// Exact sorted grant IDs of this batch.
    pub grants: Vec<OpId>,
    /// Frozen frames when the journal has them.
    pub frames: Option<Vec<Vec<u8>>>,
    /// Last revocation of the previous committed batch.
    pub start: Option<OpId>,
    /// Last revocation of this batch.
    pub end: OpId,
}

/// A single owner's action, with the original cut and the recorded batch sequence.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActionRecord {
    /// Trusted pin.
    pub repo: RepoId,
    /// Canonical store path in this invocation.
    pub instance: PathBuf,
    /// Namespace used by all batches.
    pub creating_key: SignerKey,
    /// Original action, including its reason.
    pub action: DeviceRevocation,
    /// Exact first parents fixed by the original cut.
    pub heads: Frontier,
    /// Live grants at the original cut, in ID order.
    pub grants: Vec<OpId>,
    /// Already prepared batches, in signing order.
    pub batches: Vec<BatchRecord>,
}

/// Invocation identity checked independently against a recovered action record.
pub struct Invocation<'a> {
    /// Canonical path of the open repository.
    pub instance: &'a Path,
    /// Session key.
    pub creating_key: SignerKey,
    /// Target device.
    pub device: SignerKey,
    /// Reason given on this invocation.
    pub reason: RevocationReason,
}

/// One batch ready for durable handoff, or a stopping outcome.
#[derive(Debug)]
pub enum Preparation {
    /// Caller must publish the record before sending this batch.
    Ready(Prepared),
    /// A receipt rejected this action. Further batches must not be signed.
    Rejected(Box<Receipt>),
    /// No frames are available to resend this waiting claim.
    Waiting(usize),
    /// Every original grant has been covered. These live grants are outside the cut.
    Complete(Vec<OpId>),
}

/// An immutable batch returned to the caller before it can be sent.
#[derive(Debug)]
pub struct Prepared {
    /// Zero-based position in the durable action record.
    pub index: usize,
    /// Frozen namespace, ID, digest and exact frame occurrences.
    entry: Entry,
    instance: PathBuf,
}

impl Prepared {
    /// Frozen namespace, ID, digest and exact frame occurrences for the journal.
    pub fn entry(&self) -> &Entry {
        &self.entry
    }
}

/// Progress at this prepare call. Unrecorded grants are grouped when their turn arrives.
#[derive(Debug)]
pub struct Progress {
    /// Matching committed batch positions, in order.
    pub done: Vec<usize>,
    /// Recorded batch positions still awaiting commitment.
    pub pending: Vec<usize>,
    /// Provisional groups of original live grants still to send, in ID order.
    /// Each group is re-planned when its predecessor has committed.
    pub unsent: Vec<Vec<OpId>>,
    /// The next action allowed at this point.
    pub next: Preparation,
}

/// Capture all initial facts in a single store read.
pub fn begin(
    store: &impl IdentityStore,
    instance: &Path,
    creating_key: SignerKey,
    action: DeviceRevocation,
) -> Result<ActionRecord, EntryError> {
    let facts = store.cut(&action.cut, Grants::Key(action.device))?;
    Ok(ActionRecord {
        repo: store.repo(),
        instance: instance.to_owned(),
        creating_key,
        action,
        heads: facts.heads,
        grants: facts
            .grants
            .into_iter()
            .filter(|g| g.revocations.is_empty())
            .map(|g| g.id)
            .collect(),
        batches: Vec::new(),
    })
}

impl ActionRecord {
    /// Whether the first revocation of the original cut fits one operation and one request.
    /// It is measured and not signed.
    pub(crate) fn can_begin(&self, signer: &RootSigner<'_>, limit: u64) -> Result<(), EntryError> {
        let Some(&grant) = self.grants.first() else {
            return Ok(());
        };
        let chain = Chain {
            signer,
            action: &self.action,
            heads: &self.heads,
        };
        let body = chain.body(None, grant)?;
        require_size(REQUEST_HEADER_LEN + 4 + body.frame_len() as u64, limit, 1)
    }
    fn check(&self, store: &impl IdentityStore, inv: &Invocation<'_>) -> Result<(), EntryError> {
        if self.repo != store.repo()
            || self.instance != inv.instance
            || self.creating_key != inv.creating_key
            || self.action.device != inv.device
            || self.action.reason != inv.reason
        {
            return Err(EntryError::JournalCorrupt);
        }
        Ok(())
    }
    fn key(&self, id: [u8; 16]) -> RequestKey {
        RequestKey {
            creating_key: self.creating_key,
            request_id: id,
        }
    }
    fn live(&self, store: &impl IdentityStore) -> Result<(Vec<OpId>, Vec<OpId>), EntryError> {
        let original: HashSet<_> = self.grants.iter().copied().collect();
        let recorded: HashSet<_> = self
            .batches
            .iter()
            .flat_map(|b| b.grants.iter().copied())
            .collect();
        let mut remaining = Vec::new();
        let mut warning = Vec::new();
        for grant in store
            .cut(&Cut::Tip, Grants::Key(self.action.device))?
            .grants
        {
            if !grant.revocations.is_empty() {
                continue;
            }
            if !original.contains(&grant.id) {
                warning.push(grant.id);
            } else if !recorded.contains(&grant.id) {
                remaining.push(grant.id);
            }
        }
        Ok((remaining, warning))
    }
}

/// Ask status first. Reuse frozen frames or reconstruct only a frameless,
/// unknown batch from its recorded grants. New planning uses the current tip.
pub fn prepare(
    store: &impl IdentityStore,
    signer: &RootSigner<'_>,
    inv: &Invocation<'_>,
    record: &mut ActionRecord,
) -> Result<Progress, EntryError> {
    prepare_with_limit(store, signer, inv, record, REQUEST_LIMIT)
}

pub(crate) fn prepare_with_limit(
    store: &impl IdentityStore,
    signer: &RootSigner<'_>,
    inv: &Invocation<'_>,
    record: &mut ActionRecord,
    limit: u64,
) -> Result<Progress, EntryError> {
    check_repo(signer, store)?;
    record.check(store, inv)?;
    let mut done = Vec::new();
    let mut tail = None;
    let chain = Chain {
        signer,
        action: &record.action,
        heads: &record.heads,
    };
    for index in 0..record.batches.len() {
        let batch = &record.batches[index];
        let key = record.key(batch.request_id);
        let status = store.status(key, batch.digest)?;
        if batch.start != tail || batch.grants.is_empty() {
            return Err(EntryError::JournalCorrupt);
        }
        let next = match status {
            RequestStatus::RequestConflict => return Err(EntryError::JournalCorrupt),
            RequestStatus::Receipt(receipt) => {
                if receipt.repo != record.repo
                    || receipt.key != key
                    || receipt.digest != batch.digest
                {
                    return Err(EntryError::JournalCorrupt);
                }
                if receipt.state == ReceiptState::Committed {
                    done.push(index);
                    tail = Some(batch.end);
                    continue;
                }
                Preparation::Rejected(Box::new(receipt))
            }
            RequestStatus::Waiting if batch.frames.is_none() => Preparation::Waiting(index),
            RequestStatus::Waiting | RequestStatus::Unknown => {
                let frames = match &batch.frames {
                    Some(frames) => frames.clone(),
                    None => chain.frames(&batch.grants, batch.start, None)?,
                };
                let entry =
                    Entry::new(record.repo, key, frames).map_err(|_| EntryError::JournalCorrupt)?;
                if entry.digest() != batch.digest
                    || last_id(&entry)? != batch.end
                    || entry.frames().len() != batch.grants.len()
                {
                    return Err(EntryError::JournalCorrupt);
                }
                if batch.frames.is_none() {
                    record.batches[index].frames = Some(entry.frames().to_vec());
                }
                Preparation::Ready(Prepared {
                    index,
                    entry,
                    instance: record.instance.clone(),
                })
            }
        };
        return Ok(Progress {
            done,
            pending: (index..record.batches.len()).collect(),
            unsent: unsent_batches(&record.live(store)?.0, limit),
            next,
        });
    }

    let (remaining, warning) = record.live(store)?;
    if remaining.is_empty() {
        return Ok(Progress {
            done,
            pending: vec![],
            unsent: vec![],
            next: Preparation::Complete(warning),
        });
    }
    let frames = chain.frames(&remaining, tail, Some(limit))?;
    let count = frames.len();
    let mut id = [0; 16];
    getrandom::getrandom(&mut id).map_err(|_| EntryError::Random)?;
    let entry = Entry::new(record.repo, record.key(id), frames)?;
    check_size(&entry, limit)?;
    let index = record.batches.len();
    record.batches.push(BatchRecord {
        request_id: id,
        digest: entry.digest(),
        grants: remaining[..count].to_vec(),
        frames: Some(entry.frames().to_vec()),
        start: tail,
        end: last_id(&entry)?,
    });
    Ok(Progress {
        done,
        pending: vec![index],
        unsent: unsent_batches(&remaining[count..], limit),
        next: Preparation::Ready(Prepared {
            index,
            entry,
            instance: record.instance.clone(),
        }),
    })
}

fn last_id(entry: &Entry) -> Result<OpId, EntryError> {
    let last = entry.frames().last().ok_or(EntryError::JournalCorrupt)?;
    Ok(op_id(
        parse_frame(last)
            .map_err(|_| EntryError::JournalCorrupt)?
            .body,
    ))
}

fn unsent_batches(grants: &[OpId], limit: u64) -> Vec<Vec<OpId>> {
    // These groups all follow a recorded batch. Each has one parent, making
    // its canonical v1 occurrence 278 bytes (S2 §6.2). Actual bytes are
    // checked again by the builder before a group becomes durable.
    let count = usize::try_from(limit.saturating_sub(39) / 278)
        .unwrap_or(usize::MAX)
        .max(1);
    grants.chunks(count).map(<[OpId]>::to_vec).collect()
}

/// Settle only the batch previously handed to the caller. Completion is
/// determined by the next prepare call's four-value status check.
pub fn send(
    store: &mut impl IdentityStore,
    instance: &Path,
    prepared: &Prepared,
    clock: Clock<'_>,
) -> Result<Settlement, SubmitError> {
    if instance != prepared.instance {
        return Err(SubmitError::JournalCorrupt);
    }
    store.settle(&prepared.entry, clock)
}
