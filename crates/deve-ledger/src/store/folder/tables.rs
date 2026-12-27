//! Optional primary tables. Opening an older store, a read and a rebuild
//! must all leave an absent set absent. Open these on demand, independently
//! of the admission tables used by every command.

use super::{
    Folder, Kept, Old, Publish, Record, Row, Token,
    codec::{self, Length, Stored, TABLES},
};
use crate::store::{
    Reader, Result, StoreError,
    disk::{Key, ReadTable, Value},
};
use redb::{
    MultimapTableHandle, ReadTransaction, ReadableTable, TableDefinition, TableHandle,
    WriteTransaction,
};
use std::collections::{BTreeMap, BTreeSet};
const CHILDREN: [&str; 3] = [Record::TABLE, Publish::TABLE, Old::TABLE];

type Table = TableDefinition<'static, Key, Value>;

fn definition(name: &'static str) -> Table {
    TableDefinition::new(name)
}

/// All local rows at a single committed cut. Only the ledger opens tables.
pub struct View {
    tables: BTreeMap<&'static str, ReadTable>,
}

impl Reader {
    /// Read the optional tables together. Closing the store waits for
    /// this callback. Copy the decision inputs here and leave all
    /// filesystem calls and waiting until after this function returns.
    pub fn folder<T>(&self, f: impl FnOnce(&View) -> Result<T>) -> Result<T> {
        self.read_txn(|txn| f(&View::open(txn)?))
    }

    /// Report all readable active IDs, even if an unrelated binding
    /// is damaged. An error still prevents starting the folder.
    pub fn active_folders(&self, mut found: impl FnMut(Token)) -> Result<()> {
        self.read_txn(|txn| {
            let view = View::available(txn)?;
            view.bindings(|id, _| found(id))?;
            view.complete()
        })
    }
}

impl View {
    pub(in crate::store) fn open(txn: &ReadTransaction) -> Result<Self> {
        let view = Self::available(txn)?;
        view.complete()?;
        Ok(view)
    }

    fn available(txn: &ReadTransaction) -> Result<Self> {
        let mut tables = BTreeMap::new();
        for handle in txn.list_multimap_tables()? {
            if TABLES.contains(&handle.name()) {
                return Err(StoreError::StoreCorrupt("folder table is a multimap"));
            }
        }
        for handle in txn.list_tables()? {
            if let Some(&name) = TABLES.iter().find(|&&n| n == handle.name()) {
                tables.insert(name, txn.open_table(definition(name))?);
            }
        }
        Ok(Self { tables })
    }

    fn complete(&self) -> Result<()> {
        if self.exists() && self.tables.len() != TABLES.len() {
            return Err(StoreError::FolderCorrupt("partial folder tables"));
        }
        Ok(())
    }

    /// Whether attach has ever created the tables.
    pub fn exists(&self) -> bool {
        !self.tables.is_empty()
    }

    /// Return a single decoded row. Never look up a missing ID by spelling.
    pub fn get<R: Row>(&self, key: R::Key) -> Result<Option<R>> {
        let Some(table) = self.tables.get(R::TABLE) else {
            return Ok(None);
        };
        let bytes = R::key(key);
        table
            .get(bytes.as_slice())?
            .map(|raw| R::decode(key, raw.value()))
            .transpose()
    }

    /// Stream a key prefix in byte order. An empty prefix visits every row.
    /// Return false from the visitor to stop at a page boundary.
    pub fn visit<R: Row>(
        &self,
        prefix: &[u8],
        mut f: impl FnMut(R::Key, R) -> Result<bool>,
    ) -> Result<()> {
        let Some(table) = self.tables.get(R::TABLE) else {
            return Ok(());
        };
        for result in table.range(prefix..)? {
            let (key, raw) = result?;
            if !key.value().starts_with(prefix) {
                break;
            }
            let key = R::parse(key.value())?;
            if !f(key, R::decode(key, raw.value())?)? {
                break;
            }
        }
        Ok(())
    }

    /// Return only identifiers and lengths, without materializing all kept bytes.
    pub fn kept(&self) -> Result<Vec<(deve_model::DocId, [u8; 32], u64)>> {
        let mut out = Vec::new();
        self.visit::<Length>(&[], |(doc, hash), len| {
            out.push((doc, hash, len.0.into()));
            Ok(true)
        })?;
        Ok(out)
    }

    /// The only active binding, if any. Ambiguity is corruption.
    pub fn attached(&self) -> Result<Option<(Token, Folder)>> {
        let mut found = None;
        self.bindings(|id, row| found = Some((id, row)))?;
        Ok(found)
    }

    fn bindings(&self, mut found: impl FnMut(Token, Folder)) -> Result<()> {
        let Some(table) = self.tables.get(Folder::TABLE) else {
            return Ok(());
        };
        let mut error = None;
        let mut active = false;
        for pair in table.iter()? {
            let (key, value) = pair?;
            let decoded = Folder::parse(key.value())
                .and_then(|id| Folder::decode(id, value.value()).map(|row| (id, row)));
            match decoded {
                Ok((id, row)) if row.attached => {
                    if active {
                        error.get_or_insert(StoreError::FolderCorrupt("several attached folders"));
                    }
                    active = true;
                    found(id, row)
                }
                Err(e) => {
                    error.get_or_insert(e);
                }
                _ => {}
            }
        }
        error.map_or(Ok(()), Err)
    }

    #[cfg(feature = "testkit")]
    pub(in crate::store) fn raw(&self, name: &str) -> Result<crate::store::reads::TableRows> {
        let mut out = Vec::new();
        if let Some(table) = self.tables.get(name) {
            for row in table.iter()? {
                let (k, v) = row?;
                out.push((k.value().to_vec(), v.value().to_vec()));
            }
        }
        Ok(out)
    }

    // Explicit audit only. Opening and rebuilding never decode local rows.
    pub(in crate::store) fn check(&self) -> Result<()> {
        use redb::ReadableTableMetadata;
        self.attached()?;
        if self.exists() && self.tables[Length::TABLE].len()? != self.tables[Kept::TABLE].len()? {
            return Err(StoreError::FolderCorrupt("unpaired kept bytes"));
        }
        for (&name, table) in &self.tables {
            let mut previous = None;
            for result in table.iter()? {
                let (key, value) = result?;
                let key = key.value();
                codec::validate(name, key, value.value())?;
                if name == Kept::TABLE {
                    let id = Kept::parse(key)?;
                    let len = Length::of_payload(value.value());
                    if self.get::<Length>(id)? != Some(len) {
                        return Err(StoreError::FolderCorrupt("kept length"));
                    }
                }
                if CHILDREN.contains(&name) {
                    let prefix = crate::store::bytes::fixed::<16>(&key[..16])?;
                    if previous != Some(prefix) {
                        if self.tables[Folder::TABLE].get(prefix.as_slice())?.is_none() {
                            return Err(StoreError::FolderCorrupt("orphaned folder row"));
                        }
                        previous = Some(prefix);
                    }
                }
            }
        }
        Ok(())
    }
}

/// Writes decided on one writer cut. These are staged before judgment.
/// Rejection of any proposed op discards them all.
#[derive(Default)]
pub struct Changes {
    pending: BTreeMap<&'static str, Vec<Change>>,
}

struct Change {
    key: Vec<u8>,
    value: Option<Vec<u8>>,
}

impl Changes {
    /// Insert or replace a complete row.
    pub fn set<R: Row>(&mut self, key: R::Key, row: &R) -> Result<()> {
        let value = row.encode(key).map_err(|e| match e {
            StoreError::FolderCorrupt(detail) => StoreError::FolderRefused(detail),
            other => other,
        })?;
        let key = R::key(key);
        if R::TABLE == Kept::TABLE {
            let id = Length::parse(&key)?;
            let index = Length::of_payload(&value).encode(id)?;
            self.pending.entry(Length::TABLE).or_default().push(Change {
                key: key.clone(),
                value: Some(index),
            });
        }
        self.pending.entry(R::TABLE).or_default().push(Change {
            key,
            value: Some(value),
        });
        Ok(())
    }

    /// Remove the named row without touching its document's history.
    pub fn remove<R: Row>(&mut self, key: R::Key) {
        let key = R::key(key);
        if R::TABLE == Kept::TABLE {
            self.pending.entry(Length::TABLE).or_default().push(Change {
                key: key.clone(),
                value: None,
            });
        }
        self.pending
            .entry(R::TABLE)
            .or_default()
            .push(Change { key, value: None });
    }

    pub(in crate::store) fn empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub(in crate::store) fn apply(self, txn: &WriteTransaction, exists: bool) -> Result<()> {
        if !exists {
            if !self
                .pending
                .get(Folder::TABLE)
                .is_some_and(|v| v.iter().any(|c| c.value.is_some()))
            {
                return Err(StoreError::FolderRefused("folder changes before attach"));
            }
            for &name in TABLES {
                txn.open_table(definition(name))?;
            }
        }
        let mut affected = BTreeSet::new();
        for (name, changes) in self.pending {
            let mut table = txn.open_table(definition(name))?;
            for Change { key, value } in changes {
                if name == Folder::TABLE && value.is_none()
                    || CHILDREN.contains(&name) && value.is_some()
                {
                    affected.insert(crate::store::bytes::fixed::<16>(&key[..16])?);
                }
                match value {
                    Some(v) => {
                        table.insert(key.as_slice(), v.as_slice())?;
                    }
                    None => {
                        table.remove(key.as_slice())?;
                    }
                }
            }
            if name == Folder::TABLE {
                let mut active = false;
                for row in table.iter()? {
                    let (id, value) = row?;
                    if Folder::decode(Folder::parse(id.value())?, value.value())?.attached
                        && std::mem::replace(&mut active, true)
                    {
                        return Err(StoreError::FolderRefused("another folder is attached"));
                    }
                }
            }
        }
        // Check the final state, independent of deletion/insertion order.
        if !affected.is_empty() {
            let folders = txn.open_table(definition(Folder::TABLE))?;
            for id in affected {
                if folders.get(id.as_slice())?.is_some() {
                    continue;
                }
                for name in CHILDREN {
                    let table = txn.open_table(definition(name))?;
                    if let Some((key, _)) = table.range(id.as_slice()..)?.next().transpose()?
                        && key.value().starts_with(&id)
                    {
                        return Err(StoreError::FolderRefused("orphaned folder row"));
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(feature = "testkit")]
pub(in crate::store) fn raw_change(
    txn: &WriteTransaction,
    name: &str,
    key: &[u8],
    value: Option<&[u8]>,
) -> Result<()> {
    let name = TABLES
        .iter()
        .find(|&&n| n == name)
        .ok_or(StoreError::StoreCorrupt("unknown test table"))?;
    let mut table = txn.open_table(definition(name))?;
    match value {
        Some(v) => {
            table.insert(key, v)?;
        }
        None => {
            table.remove(key)?;
        }
    }
    Ok(())
}
