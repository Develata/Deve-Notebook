//! A logical copy of one redb snapshot. Copying the open data file can
//! mix commits. Replaying the primary data would lose the delivery cut.

use super::{FINAL, binding, connect, guard, immediate, sync_directory, writable};
use crate::store::disk::{self, Key, ReadRows, Tab, Value};
use crate::store::{
    BATCH_BYTES, Options, Reader, Result, Store, StoreError, commits, folder, stop::Stop,
};
use redb::{
    Database, ReadTransaction, ReadableTable, ReadableTableMetadata, TableDefinition, TableHandle,
};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::sync::Arc;

impl Reader {
    /// Populate and verify a private, empty staging directory. The caller
    /// owns this directory exclusively, must discard it on failure, and
    /// publishes it by one exclusive rename followed by a parent sync.
    pub fn write_backup(&self, directory: &Path) -> Result<()> {
        if fs::read_dir(directory)?.next().transpose()?.is_some() {
            return Err(io::Error::from(io::ErrorKind::DirectoryNotEmpty).into());
        }
        let path = directory.join(FINAL);
        let stopped = Arc::new(Stop::default());
        let options = Options {
            cache_bytes: 8 * 1024 * 1024,
            ..Options::default()
        };
        let db = connect(
            writable().create_new(true).open(&path)?,
            None,
            &stopped,
            options,
            #[cfg(any(feature = "testkit", feature = "store-metrics"))]
            &Arc::default(),
        )?;
        let (limits, tip, digest) = self.read_txn(|txn| {
            let (_, limits) = binding(txn, self.repo)?;
            let rows = ReadRows::read(txn)?;
            disk::check_frame_count(&rows)?;
            rows.check_admission_counts()?;
            folder::View::open(txn)?.check()?;
            Ok((limits, commits::tip(&rows)?, walk(txn, Some(&db))?))
        })?;
        stopped.checked(db.close().map_err(StoreError::from))?;
        File::open(&path)?.sync_all()?;
        sync_directory(directory)?;

        // No witness belongs to this layout yet. Its first real open runs
        // the full check. Keep the original limits so no held op wakes up.
        let options = Options { limits, ..options };
        let copy = Store::open(directory, self.repo, options, &|| None)?;
        copy.reader().read_txn(|txn| {
            if commits::tip(&ReadRows::read(txn)?)? != tip || walk(txn, None)? != digest {
                return Err(StoreError::StoreCorrupt("backup differs from snapshot"));
            }
            Ok(())
        })?;
        copy.close()?;
        // Normal close tolerates a lost witness. Before publication we can
        // still report a failure instead of leaving that cost to a restore.
        File::open(directory.join(guard::table::TABLE))?.sync_all()?;
        sync_directory(directory)?;
        Ok(())
    }
}

fn destination<'a>(
    write: Option<&'a redb::WriteTransaction>,
    def: TableDefinition<'_, Key, Value>,
) -> io::Result<Option<disk::WriteTable<'a>>> {
    write
        .map(|t| t.open_table(def))
        .transpose()
        .map_err(io::Error::other)
}

// Even empty tables and transactions without admissions matter. Frame
// every field so the digest also covers the partition into tables and rows.
fn walk(txn: &ReadTransaction, into: Option<&Database>) -> Result<[u8; 32]> {
    if txn.list_multimap_tables()?.next().is_some() {
        return Err(io::Error::other("unsupported backup table").into());
    }
    let mut tables = txn.list_tables()?.collect::<Vec<_>>();
    // Local folder tables are primary too. Discover them in the snapshot.
    tables.sort_unstable_by(|a, b| {
        let derived = |name: &str| Tab::DERIVED.iter().any(|tab| tab.name() == name);
        derived(a.name())
            .cmp(&derived(b.name()))
            .then_with(|| a.name().cmp(b.name()))
    });
    let mut hash = Sha256::new();
    hash.update((tables.len() as u64).to_be_bytes());
    // Only destination errors cross this boundary as I/O errors. They
    // must never trip the source Reader's shared corruption stop.
    let start = || into.map(immediate).transpose().map_err(io::Error::other);
    let mut write = start()?;
    let mut bytes = 0;
    for table in tables {
        let name = table.name();
        let def = TableDefinition::<Key, Value>::new(name);
        let source = txn.open_table(def)?;
        let len = source.len()?;
        hash.update((name.len() as u64).to_be_bytes());
        hash.update(name);
        hash.update(len.to_be_bytes());
        let mut output = destination(write.as_ref(), def)?;
        let mut count = 0;
        for row in source.iter()? {
            let (key, value) = row?;
            let (key, value) = (key.value(), value.value());
            for field in [key, value] {
                hash.update((field.len() as u64).to_be_bytes());
                hash.update(field);
            }
            // Cap dirty pages across tables, allowing a single large row.
            if bytes >= BATCH_BYTES {
                drop(output);
                write
                    .take()
                    .expect("writing")
                    .commit()
                    .map_err(io::Error::other)?;
                write = start()?;
                output = destination(write.as_ref(), def)?;
                bytes = 0;
            }
            if let Some(output) = output.as_mut() {
                output.insert(key, value).map_err(io::Error::other)?;
                bytes += key.len() + value.len();
            }
            count += 1;
        }
        if count != len {
            return Err(StoreError::StoreCorrupt("backup count"));
        }
    }
    if let Some(write) = write {
        write.commit().map_err(io::Error::other)?;
    }
    Ok(hash.finalize().into())
}
