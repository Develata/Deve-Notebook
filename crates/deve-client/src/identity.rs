//! Private to one opening of a document. Nothing is keyed by path.

use deve_editor::{EditId, Revision, StepId};
use deve_model::{
    IntentId, OpId, SignerKey,
    wire::{Digest, RequestId, Token},
};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    sync::{Arc, OnceLock},
};

pub(crate) fn random() -> Result<[u8; 16], getrandom::Error> {
    let mut bytes = [0; 16];
    getrandom::getrandom(&mut bytes)?;
    Ok(bytes)
}

/// A backup can precede the submission. It sees the same ID, and once
/// available the digest of exactly the request that can be sent.
pub(crate) struct Ticket {
    pub id: RequestId,
    pub sent: OnceLock<(SignerKey, Digest)>,
}

#[derive(Default)]
pub(crate) struct Ids {
    edits: BTreeMap<EditId, Arc<Ticket>>,
    steps: BTreeMap<StepId, IntentId>,
    undos: BTreeMap<StepId, OpId>,
}

impl Ids {
    pub fn request(&mut self, edit: EditId) -> Result<Arc<Ticket>, getrandom::Error> {
        Ok(match self.edits.entry(edit) {
            Entry::Occupied(e) => e.get().clone(),
            Entry::Vacant(e) => e
                .insert(Arc::new(Ticket {
                    id: random()?,
                    sent: OnceLock::new(),
                }))
                .clone(),
        })
    }

    /// Once neither the editor nor its latest backup names an edit, the
    /// only remaining owners can be the worker and the outstanding command.
    pub fn retain(&mut self, keep: impl Fn(EditId) -> bool) {
        self.edits.retain(|id, _| keep(*id));
    }

    pub fn forget(&mut self, edit: EditId) {
        self.edits.remove(&edit);
    }

    pub fn intent(&mut self, step: StepId) -> Result<IntentId, getrandom::Error> {
        Ok(match self.steps.entry(step) {
            Entry::Occupied(e) => *e.get(),
            Entry::Vacant(e) => *e.insert(IntentId(random()?)),
        })
    }

    pub fn target(&self, step: StepId) -> Option<IntentId> {
        self.steps.get(&step).copied()
    }

    pub fn answered(&mut self, undo: StepId, op: OpId) {
        self.undos.insert(undo, op);
    }

    pub fn redo(&self, undo: StepId) -> Option<OpId> {
        self.undos.get(&undo).copied()
    }
}

/// Shared by the event, a waiting submission and the stream. No ref
/// survives a reconnect. A revision is issued only for a complete version.
#[derive(Debug)]
pub(crate) struct Point {
    pub revision: Revision,
    pub heads: Vec<OpId>,
    pub fingerprint: Digest,
    pub cursor: Token,
    pub len: u32,
}

impl Point {
    pub fn after(
        previous: Option<&Self>,
        heads: Vec<OpId>,
        fingerprint: Digest,
        cursor: Token,
        len: u32,
    ) -> Option<Arc<Self>> {
        let revision = match previous {
            None => Revision(0),
            Some(p) => Revision(p.revision.0.checked_add(1)?),
        };
        Some(Arc::new(Self {
            revision,
            heads,
            fingerprint,
            cursor,
            len,
        }))
    }

    pub fn base(self: &Arc<Self>, revision: Revision) -> Option<Arc<Self>> {
        (self.revision == revision).then(|| self.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::wire::Bytes;

    #[test]
    fn ids_belong_to_an_opening_and_only_a_receipt_names_an_undo() {
        let (mut a, mut b) = (Ids::default(), Ids::default());
        let (edit, step) = (EditId(1), StepId(1));
        let first = a.request(edit).unwrap();
        assert_eq!(first.sent.get(), None);
        first.sent.set((SignerKey([4; 32]), [5; 32])).unwrap();
        assert!(Arc::ptr_eq(&first, &a.request(edit).unwrap()));
        assert_ne!(first.id, a.request(EditId(2)).unwrap().id);
        assert_ne!(first.id, b.request(edit).unwrap().id);
        a.retain(|id| id == edit);
        assert_eq!(a.edits.len(), 1);
        assert_eq!(a.request(edit).unwrap().sent.get(), first.sent.get());
        let intent = a.intent(step).unwrap();
        assert_eq!(a.target(step), Some(intent));
        assert_eq!(a.intent(step).unwrap(), intent);
        assert_ne!(a.intent(StepId(2)).unwrap(), intent);
        assert_ne!(b.intent(step).unwrap(), intent);
        assert_eq!(a.redo(step), None);
        let op = OpId([7; 32]);
        a.answered(step, op);
        assert_eq!(a.redo(step), Some(op));
        assert_eq!(b.redo(step), None);
    }

    #[test]
    fn a_queued_revision_does_not_change_the_last_one_taken() {
        let ids = vec![OpId([3; 32]); 1000];
        let p = Point::after(None, ids, [4; 32], Bytes(vec![1]), 2).unwrap();
        let q = Point::after(Some(&p), vec![], [5; 32], Bytes(vec![2]), 0).unwrap();
        assert_eq!(q.revision, Revision(1));
        assert_eq!((p.fingerprint, &p.cursor.0, p.len), ([4; 32], &vec![1], 2));
        assert_eq!(p.heads.capacity() * size_of::<OpId>(), 32_000);
        assert!(Arc::ptr_eq(&p.base(Revision(0)).unwrap(), &p));
        assert!(q.base(Revision(0)).is_none());
        assert!(p.base(q.revision).is_none());
    }
}
