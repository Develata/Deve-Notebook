//! The log and history order advance with a save. Three other tables
//! scatter writes by OpId. For a large edit they can share one ordering.

use super::{Op, OpId, OpRecord, Result, Tab, Target, WriteRows, bytes, history_key, intent_key};
use deve_model::IntentKey;
use std::collections::BTreeMap;
use std::ops::Bound;

/// Only the writer can see this trial. Record and height lookups consult
/// Rows::staged first. No intent scan runs between prepare and commit.
#[derive(Default)]
pub(super) struct Batch {
    prefix: Option<(IntentKey, Target)>,
    pub(super) rows: BTreeMap<OpId, (OpRecord, u64)>,
}

impl WriteRows<'_> {
    pub(in crate::store) fn begin_edit(&mut self, count: usize, cache_bytes: usize) {
        // Estimate one KiB dirty per small insertion. Avoid sorting if
        // the edit should fit redb's write buffer (half the cache).
        if count > 1 && count > cache_bytes / 2 / 1024 {
            self.edit = Some(Box::default());
        }
    }

    pub(in crate::store) fn project_history(
        &mut self,
        op: &Op,
        id: OpId,
        height: u64,
        record: Option<&OpRecord>, // None on rebuild, which must not rewrite primary rows
    ) -> Result<()> {
        self.put(Tab::HistoryOrder, &history_key(op.target, height, id), &[])?;
        let intent = IntentKey {
            author: op.author,
            intent: op.intent,
        };
        // Wake-ups can belong to other intents or DAGs, or exceed the
        // 100,000-op folder limit. Bound the map, never the transaction.
        if let (Some(batch), Some(record)) = (&mut self.edit, record)
            && batch.rows.len() < 100_000
            && *batch.prefix.get_or_insert((intent, op.target)) == (intent, op.target)
        {
            batch.rows.insert(id, (*record, height));
            return Ok(());
        }
        if let Some(record) = record {
            self.put(Tab::Ops, &id.0, &record.encode())?;
        }
        self.put(Tab::Heights, &id.0, &height_bytes(height))?;
        self.put(Tab::Intents, &intent_key(intent, op.target, id), &[])
    }

    pub(in crate::store) fn flush_edit(&mut self) -> Result<()> {
        let Some(batch) = self.edit.take() else {
            return Ok(());
        };
        let Some((intent, target)) = batch.prefix else {
            return Ok(());
        };
        self.put_runs(
            Tab::Ops,
            batch
                .rows
                .iter()
                .map(|(id, (record, _))| (id.0, record.encode())),
        )?;
        self.put_runs(
            Tab::Heights,
            batch
                .rows
                .iter()
                .map(|(id, (_, h))| (id.0, height_bytes(*h))),
        )?;
        self.put_runs(
            Tab::Intents,
            batch
                .rows
                .keys()
                .map(|&id| (intent_key(intent, target, id), [])),
        )
    }

    // redb packs runs into full leaves, flushing at 1 MiB of entries.
    // Old keys can divide a run into gaps. Seek across those,
    // never walking intervening history. A woken op replaces a pending row.
    fn put_runs(
        &mut self,
        tab: Tab,
        entries: impl ExactSizeIterator<Item = (impl AsRef<[u8]>, impl AsRef<[u8]>)>,
    ) -> Result<()> {
        use redb::ReadableTableMetadata;
        // With more old IDs than new, expect short runs.
        // An intent has its own prefix even in a very long history.
        if tab != Tab::Intents && self[tab].len()? > entries.len() as u64 {
            for (key, value) in entries {
                self.put(tab, key.as_ref(), value.as_ref())?;
            }
            return Ok(());
        }
        let table = &mut self.tables[tab as usize];
        let mut entries = entries.peekable();
        'gaps: while let Some((first, _)) = entries.peek() {
            let mut cursor = table.lower_bound_mut(Bound::Included(first.as_ref()))?;
            for (key, value) in entries.by_ref() {
                #[cfg(all(test, feature = "testkit"))]
                crate::store::tests::observation::put(tab);
                match cursor.insert_before(key.as_ref(), value.as_ref()) {
                    Ok(()) => {}
                    Err(redb::CursorError::UnorderedKey) => {
                        cursor.close()?;
                        table.insert(key.as_ref(), value.as_ref())?;
                        continue 'gaps;
                    }
                    Err(error) => return Err(redb::Error::from(error).into()),
                }
            }
            cursor.close()?;
        }
        Ok(())
    }
}

fn height_bytes(height: u64) -> [u8; 9] {
    let mut value = [bytes::VERSION; 9];
    value[1..].copy_from_slice(&height.to_be_bytes());
    value
}
