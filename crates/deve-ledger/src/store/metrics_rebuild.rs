//! Counts successful logical operations during rebuild and compares answers.

use super::disk::{DocRow, ReadRows, Tab};
use super::{Result, Store, bytes, engine, reach};
use deve_crdt::{text::TextReplica, tree::TreeReplica};
use deve_model::{NodeId, OpId};
use redb::{ReadableDatabase, ReadableTable};
use sha2::{Digest, Sha256};
use std::cell::Cell;

thread_local! {
    static WORK: Cell<Option<[u64; 6]>> = const { Cell::new(None) };
}

pub(super) fn count(slot: usize) {
    if let Some(mut work) = WORK.get() {
        work[slot] += 1;
        WORK.set(Some(work));
    }
}

impl Store {
    /// Runs the ordinary rebuild. Returns projection frame reads, operation
    /// row reads, reach writes, request headers, claim pages and tree log rows.
    pub fn metrics_rebuild(&mut self) -> Result<[u64; 6]> {
        struct Restore(Option<[u64; 6]>);
        impl Drop for Restore {
            fn drop(&mut self) {
                WORK.set(self.0);
            }
        }
        let _restore = Restore(WORK.replace(Some([0; 6])));
        self.rebuild_derived()?;
        Ok(WORK.get().unwrap())
    }

    /// Hashes stable answers from a committed cut. Includes full visible
    /// character identities, control state and sampled L/R membership.
    /// Delivery and generation are deliberately excluded from the digest.
    pub fn metrics_answer_digest(&self) -> Result<[u8; 32]> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            let rows = ReadRows::read(&txn)?;
            let mut hash = Sha256::new();
            for &tab in Tab::ALL {
                if tab.name().starts_with("reach_") || matches!(tab, Tab::Counters | Tab::Delivery)
                {
                    continue;
                }
                feed(&mut hash, tab.name().as_bytes());
                for entry in rows[tab].iter()? {
                    let (key, value) = entry?;
                    feed(&mut hash, key.value());
                    feed(&mut hash, value.value());
                }
            }
            feed(&mut hash, format!("{:?}", self.tree.nodes()).as_bytes());
            feed(&mut hash, format!("{:?}", self.tree.undone()).as_bytes());
            feed(&mut hash, format!("{:?}", self.tree.control()).as_bytes());
            for entry in rows[Tab::Docs].iter()? {
                let (key, value) = entry?;
                if DocRow::decode(value.value())?.next_seq == 0 {
                    continue;
                }
                let doc = NodeId(bytes::fixed(key.value())?);
                let text = engine::load_text(&rows, &self.versions, doc)?.replica;
                feed(&mut hash, &doc.0);
                feed(&mut hash, format!("{:?}", text.visible()).as_bytes());
                feed(&mut hash, format!("{:?}", text.undone()).as_bytes());
                feed(&mut hash, format!("{:?}", text.control()).as_bytes());
            }
            for entry in rows[Tab::Ops].iter()?.step_by(997) {
                let (key, _) = entry?;
                let id = OpId(bytes::fixed(key.value())?);
                let record = rows.record(&id)?.unwrap();
                if record.state != crate::State::Admitted {
                    continue;
                }
                let frame = rows.frame(&id, &record)?;
                let op = super::probes::decode_kept(&self.versions, frame.value())?.op;
                for index in [reach::Index::L, reach::Index::R] {
                    let query = reach::Query::new(&rows, index);
                    for &candidate in op.parents.iter().chain(op.auth_deps.iter()).chain([&id]) {
                        hash.update([u8::from(query.member(&op, candidate)?)]);
                    }
                }
            }
            Ok(hash.finalize().into())
        })
    }
}

fn feed(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}
