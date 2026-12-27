//! The way out of an unreadable binding. Select by key only. Never
//! interpret, or even copy, a folder value to retire its prefix.
use super::{Folder, Old, Publish, Record, Token, codec::Stored};
use crate::store::{Result, Store, WriteOutcome, commit, immediate};
use redb::{ReadableTable, TableDefinition, TableHandle, WriteTransaction};

/// Keys a user may want to inspect before retiring a binding.
#[derive(Default, Debug)]
pub struct Inventory {
    /// At least one key starts with this ID.
    pub present: bool,
    /// First old names (raw suffixes, including damaged ones).
    pub old: Vec<Vec<u8>>,
    /// First nodes with an open publish.
    pub publishes: Vec<Vec<u8>>,
    /// At least one list was truncated or one table is missing.
    pub incomplete: bool,
}
const SCOPED: [&str; 4] = [Folder::TABLE, Record::TABLE, Old::TABLE, Publish::TABLE];
type Table = TableDefinition<'static, &'static [u8], &'static [u8]>;

impl Store {
    /// Remove every folder-scoped row of a detached ID if the caller
    /// agrees on the writer's cut. No operation or global row is touched.
    pub fn forget_folder<T>(
        &mut self,
        id: Token,
        decide: impl FnOnce(Inventory) -> (bool, T),
    ) -> Result<T> {
        self.active_write()?;
        let run = || {
            let txn = immediate(&self.db)?;
            let (remove, value) = decide(inventory(&txn, id)?);
            if remove {
                erase(&txn, id)?;
                commit(txn)?;
            } else {
                txn.abort()?
            }
            Ok(WriteOutcome::Answer(value))
        };
        let result = run();
        self.finish_write(result)
    }
}

fn existing(txn: &WriteTransaction) -> Result<Vec<&'static str>> {
    let mut names = vec![];
    for table in txn.list_tables()? {
        if let Some(name) = SCOPED.iter().find(|&&n| n == table.name()) {
            names.push(*name)
        }
    }
    Ok(names)
}

fn inventory(txn: &WriteTransaction, id: Token) -> Result<Inventory> {
    let names = existing(txn)?;
    let mut out = Inventory {
        incomplete: names.len() != SCOPED.len(),
        ..Default::default()
    };
    for name in names {
        let table = txn.open_table(Table::new(name))?;
        for pair in table.range(id.as_slice()..)? {
            let (key, _) = pair?;
            let Some(suffix) = key.value().strip_prefix(&id) else {
                break;
            };
            out.present = true;
            let sample = match name {
                Old::TABLE => &mut out.old,
                Publish::TABLE => &mut out.publishes,
                _ => break,
            };
            if sample.len() == 32 || suffix.len() > 32 {
                out.incomplete = true;
                break;
            }
            sample.push(suffix.to_vec());
        }
    }
    Ok(out)
}

fn erase(txn: &WriteTransaction, id: Token) -> Result<()> {
    use redb::ReadableTableMetadata;
    let mut empty = true;
    for name in existing(txn)? {
        let mut table = txn.open_table(Table::new(name))?;
        if let Some(end) = u128::from_be_bytes(id).checked_add(1) {
            table.retain_in(id.as_slice()..end.to_be_bytes().as_slice(), |_, _| false)?;
        } else {
            table.retain_in(id.as_slice().., |_, _| false)?;
        }
        empty &= table.is_empty()?;
    }
    // After explicit retirement of the last ID, no scoped data can
    // depend on a missing scoped table. Never infer a missing global one.
    if empty {
        for name in SCOPED {
            txn.open_table(Table::new(name))?;
        }
    }
    Ok(())
}
