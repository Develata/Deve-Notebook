//! Page ownership in this benchmark's redb 5.0.0 format-v3 files.
//!
//! Follow both directories in the durable primary slot. User tables are
//! copy-on-write: an unwritten parent cannot lead to a new child
//! (btree_mutator.rs:785,1450–1484). Always walk the small system trees:
//! redb can carry their non-durable epilogue over a commit boundary.

use anyhow::{Context, Result, bail, ensure};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
#[cfg(not(unix))]
use std::io::{Read, Seek, SeekFrom};
#[cfg(unix)]
use std::os::unix::fs::FileExt;
use std::path::Path;

pub(super) type Owners = BTreeMap<String, Vec<u64>>;

fn bytes<const N: usize>(data: &[u8], offset: usize) -> Result<[u8; N]> {
    Ok(data
        .get(offset..offset + N)
        .context("truncated redb field")?
        .try_into()?)
}

#[cfg(unix)]
fn read_at(file: &File, offset: u64, data: &mut [u8]) -> Result<()> {
    Ok(file.read_exact_at(data, offset)?)
}

#[cfg(not(unix))]
fn read_at(mut file: &File, offset: u64, data: &mut [u8]) -> Result<()> {
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(data)?;
    Ok(())
}

pub(super) struct Reader {
    file: File,
    size: u64,
    region_headers: u64,
    region_data: u64,
    prior_tx: Option<u64>,
}

impl Reader {
    pub(super) fn open(path: &Path, size: u64) -> Result<Self> {
        let file = File::open(path)?;
        let mut header = [0; 24];
        read_at(&file, 0, &mut header)?;
        let region_headers = u64::from(u32::from_le_bytes(bytes(&header, 16)?));
        let region_data = u64::from(u32::from_le_bytes(bytes(&header, 20)?));
        ensure!((1..=1 << 20).contains(&region_data) && region_headers <= 1 << 20);
        Ok(Self {
            file,
            size,
            region_headers,
            region_data,
            prior_tx: None,
        })
    }

    fn primary_slot(&self) -> Result<(u8, [u8; 128])> {
        let mut header = [0; 320];
        read_at(&self.file, 0, &mut header)?;
        ensure!(header.starts_with(super::redb_header::MAGIC));
        let flags = header[9];
        ensure!(flags & 0b1000 == 0, "redb primary slot is unflushed");
        ensure!(u64::from(u32::from_le_bytes(bytes(&header, 12)?)) == self.size);
        // page_store/header.rs:51–81, btree_base.rs:138–165.
        let slot = 64 + 128 * usize::from(flags & 1);
        ensure!(header[slot] == 3, "unsupported redb file format");
        Ok((flags, bytes(&header, slot)?))
    }

    /// Resolve the last write to each page against this commit's durable roots.
    pub(super) fn owners(&mut self, mut remaining: BTreeSet<u64>) -> Result<Owners> {
        let (flags, slot) = self.primary_slot()?;
        ensure!(flags & 0b100 == 0, "expected single-phase commit for M7");
        let tx = u64::from_le_bytes(bytes(&slot, 104)?);
        ensure!(
            self.prior_tx.is_none_or(|prev| tx > prev),
            "redb commit did not advance"
        );
        self.prior_tx = Some(tx);

        let mut owners = Owners::new();
        if remaining.remove(&0) {
            owners.insert("header".into(), vec![0]);
        }
        let regions: Vec<_> = remaining
            .iter()
            .copied()
            .filter(|&p| (p - 1) % (self.region_headers + self.region_data) < self.region_headers)
            .collect();
        if !regions.is_empty() {
            remaining.retain(|p| regions.binary_search(p).is_err());
            owners.insert("redb/region_headers".into(), regions);
        }

        let mut walk = Walk {
            snapshot: self,
            remaining,
            owners,
        };
        for (system, present, root) in [(false, 1, 8), (true, 2, 40)] {
            if slot[present] != 0 {
                let number = u64::from_le_bytes(bytes(&slot, root)?);
                walk.directory(number, system, 0)?;
            }
        }
        if !walk.remaining.is_empty() {
            walk.owners.insert(
                "unreachable_at_commit".into(),
                walk.remaining.into_iter().collect(),
            );
        }
        Ok(walk.owners)
    }
    // page_store/base.rs:90–130. The index is in units of the buddy order.
    fn span(&self, number: u64) -> Result<(u64, u64)> {
        let order = number >> 59;
        ensure!(order <= 20, "invalid redb buddy order");
        let count = 1 << order;
        let index = (number & (0xf_ffff >> order)) * count;
        let region = (number >> 20) & 0xf_ffff;
        ensure!(
            index + count <= self.region_data,
            "invalid redb page number"
        );
        Ok((
            1 + region * (self.region_headers + self.region_data) + self.region_headers + index,
            count,
        ))
    }

    fn read(&self, start: u64, count: u64) -> Result<Vec<u8>> {
        let size = self.size;
        let mut data = vec![0; usize::try_from(size * count)?];
        read_at(&self.file, size * start, &mut data)?;
        Ok(data)
    }

    /// P1 incident digest: full buddy allocations in root-first, left-to-right
    /// order, separately for each durable user table.
    pub(super) fn user_table_digests(&self) -> Result<serde_json::Value> {
        let (_, slot) = self.primary_slot()?;
        ensure!(slot[1] == 1, "missing redb user directory");
        let mut result = serde_json::Map::new();
        self.walk_tree(u64::from_le_bytes(bytes(&slot, 8)?), |data| {
            if data[0] == 1 {
                for (name, root) in directory_entries(data)? {
                    let mut pages = 0;
                    let sha256 = crate::spike2::corpus::sha256_stream(name, |output| {
                        pages = 0;
                        if let Some(root) = root {
                            self.walk_tree(root, |data| {
                                output.write_all(data)?;
                                pages += data.len() as u64 / self.size;
                                Ok(())
                            })?;
                        }
                        Ok(())
                    })?;
                    ensure!(
                        result
                            .insert(
                                name.to_owned(),
                                serde_json::json!({
                                    "reachable_pages":pages, "sha256":sha256
                                })
                            )
                            .is_none(),
                        "duplicate redb table {name}"
                    );
                }
            }
            Ok(())
        })?;
        Ok(serde_json::Value::Object(result))
    }

    fn walk_tree(&self, root: u64, mut visit: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
        let mut pending = vec![(root, 0)];
        while let Some((number, depth)) = pending.pop() {
            ensure!(depth < 64, "redb tree depth");
            let (start, count) = self.span(number)?;
            let data = self.read(start, count)?;
            match data[0] {
                1 => {}
                2 => {
                    ensure!(count == 1, "unexpected multi-page branch");
                    pending.extend(
                        children(&data)?
                            .into_iter()
                            .rev()
                            .map(|child| (child, depth + 1)),
                    );
                }
                kind => bail!("unknown redb page {kind}"),
            }
            visit(&data)?;
        }
        Ok(())
    }
}

struct Walk<'a> {
    snapshot: &'a Reader,
    remaining: BTreeSet<u64>,
    owners: Owners,
}

impl Walk<'_> {
    fn claim(&mut self, owner: &str, start: u64, count: u64) {
        let pages: Vec<_> = self
            .remaining
            .range(start..start + count)
            .copied()
            .collect();
        if !pages.is_empty() {
            for page in &pages {
                self.remaining.remove(page);
            }
            self.owners
                .entry(owner.to_owned())
                .or_default()
                .extend(pages);
        }
    }

    fn directory(&mut self, number: u64, system: bool, depth: usize) -> Result<()> {
        ensure!(depth < 64, "redb directory depth");
        let (start, count) = self.snapshot.span(number)?;
        self.claim(
            if system {
                "redb/system_directory"
            } else {
                "redb/user_directory"
            },
            start,
            count,
        );
        let data = self.snapshot.read(start, count)?;
        match data[0] {
            1 => {
                for (name, root) in directory_entries(&data)? {
                    if let Some(root) = root {
                        let owner = if system {
                            format!("redb/{name}")
                        } else {
                            name.to_owned()
                        };
                        self.table(root, &owner, system, 0)?;
                    }
                }
            }
            2 => {
                for child in children(&data)? {
                    self.directory(child, system, depth + 1)?;
                }
            }
            kind => bail!("unknown redb directory page {kind}"),
        }
        Ok(())
    }

    fn table(&mut self, number: u64, name: &str, system: bool, depth: usize) -> Result<()> {
        ensure!(depth < 64, "redb table depth");
        let (start, count) = self.snapshot.span(number)?;
        if !system && !self.remaining.contains(&start) {
            return Ok(());
        }
        self.claim(name, start, count);
        let data = self.snapshot.read(start, 1)?;
        match data[0] {
            1 => {}
            2 => {
                ensure!(count == 1, "unexpected multi-page branch");
                for child in children(&data)? {
                    self.table(child, name, system, depth + 1)?;
                }
            }
            kind => bail!("unknown redb table page {kind}"),
        }
        Ok(())
    }
}

fn directory_entries(data: &[u8]) -> Result<Vec<(&str, Option<u64>)>> {
    // btree_base.rs:517–635, variable-width keys and table definitions.
    let n = u16::from_le_bytes(bytes(data, 2)?) as usize;
    ensure!(n != 0, "empty redb directory leaf");
    let mut key_start = 4 + 8 * n;
    let mut value_start = u32::from_le_bytes(bytes(data, 4 * n)?) as usize;
    let mut entries = Vec::with_capacity(n);
    for i in 0..n {
        let key_end = u32::from_le_bytes(bytes(data, 4 + 4 * i)?) as usize;
        let value_end = u32::from_le_bytes(bytes(data, 4 + 4 * (n + i))?) as usize;
        let name = std::str::from_utf8(data.get(key_start..key_end).context("redb table name")?)?;
        let definition = data
            .get(value_start..value_end)
            .context("redb table definition")?;
        // table_tree_base.rs:414–445, type 3 is a normal v3 table.
        ensure!(
            definition.first() == Some(&3),
            "unsupported redb table {name}"
        );
        let root = if bytes::<1>(definition, 9)?[0] == 0 {
            None
        } else {
            Some(u64::from_le_bytes(bytes(definition, 10)?))
        };
        entries.push((name, root));
        key_start = key_end;
        value_start = value_end;
    }
    Ok(entries)
}

fn children(data: &[u8]) -> Result<Vec<u64>> {
    // btree_base.rs:1974–1993: checksums precede the 8-byte child pointers.
    let count = u16::from_le_bytes(bytes(data, 2)?) as usize + 1;
    (0..count)
        .map(|i| Ok(u64::from_le_bytes(bytes(data, 8 + 16 * count + 8 * i)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use redb::TableDefinition;

    fn changed_pages(before: &[u8], after: &[u8], size: u64) -> BTreeSet<u64> {
        after
            .chunks(size as usize)
            .enumerate()
            .filter_map(|(i, page)| {
                let start = i * size as usize;
                (before.get(start..start + page.len()) != Some(page)
                    && page.iter().any(|&byte| byte != 0))
                .then_some(i as u64)
            })
            .collect()
    }

    #[test]
    fn m7_walks_redb_committed_directory_and_buddy_leaf() {
        let path = std::env::temp_dir().join(format!("p2d3-m7-pages-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        let file = path.join("index.redb");
        let db = redb::Database::create(&file).unwrap();
        let before = std::fs::read(&file).unwrap();
        let write = db.begin_write().unwrap();
        {
            let mut table = write
                .open_table(TableDefinition::<&[u8], &[u8]>::new("reach_L_op"))
                .unwrap();
            for key in 0..160u16 {
                table
                    .insert(key.to_be_bytes().as_slice(), [5; 80].as_slice())
                    .unwrap();
            }
            table
                .insert(b"wide".as_slice(), [7; 15_000].as_slice())
                .unwrap();
            let mut other = write
                .open_table(TableDefinition::<&str, &str>::new("other"))
                .unwrap();
            other.insert("one", "two").unwrap();
        }
        write.commit().unwrap();
        let size = super::super::redb_header::read(&file).unwrap().page_size;
        let after = std::fs::read(&file).unwrap();
        let mut writes = changed_pages(&before, &after, size);
        let unreachable = after.len() as u64 / size + 1;
        writes.insert(unreachable);
        let owners = Reader::open(&file, size).unwrap().owners(writes).unwrap();
        assert_eq!(owners["header"], [0]);
        assert_eq!(owners["other"].len(), 1);
        assert_eq!(owners["redb/user_directory"].len(), 1);
        assert!(owners["reach_L_op"].len() >= 7);
        assert!(owners["unreachable_at_commit"].contains(&unreachable));
        db.close().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn m7_resolves_two_commits_with_unchanged_user_and_pending_free_system_pages() {
        const REACH: TableDefinition<u16, &[u8]> = TableDefinition::new("reach_L_op");
        const OTHER: TableDefinition<&str, &str> = TableDefinition::new("other");
        let path = std::env::temp_dir().join(format!("p2d3-m7-two-commits-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        let file = path.join("index.redb");
        let db = redb::Database::create(&file).unwrap();
        let initial = std::fs::read(&file).unwrap();
        let write = db.begin_write().unwrap();
        {
            let mut table = write.open_table(REACH).unwrap();
            for key in 0..160 {
                table.insert(key, [5; 80].as_slice()).unwrap();
            }
            write
                .open_table(OTHER)
                .unwrap()
                .insert("one", "two")
                .unwrap();
        }
        write.commit().unwrap();
        let first = std::fs::read(&file).unwrap();
        let size = super::super::redb_header::read(&file).unwrap().page_size;
        let mut reader = Reader::open(&file, size).unwrap();
        let first_owners = reader
            .owners(changed_pages(&initial, &first, size))
            .unwrap();
        assert_eq!(first_owners["other"].len(), 1);

        // Pin the first cut so overwritten tree pages enter the pending-free table.
        let pinned = redb::ReadableDatabase::begin_read(&db).unwrap();
        let write = db.begin_write().unwrap();
        write
            .open_table(REACH)
            .unwrap()
            .insert(0, [6; 80].as_slice())
            .unwrap();
        write.commit().unwrap();
        let second = std::fs::read(&file).unwrap();
        let second_owners = reader.owners(changed_pages(&first, &second, size)).unwrap();
        assert!(!second_owners.contains_key("other"));
        assert!(second_owners["reach_L_op"].len() < first_owners["reach_L_op"].len());
        assert_eq!(second_owners["redb/system_directory"].len(), 1);
        assert!(!second_owners["redb/data_pages_unreachable"].is_empty());
        assert!(reader.owners(BTreeSet::new()).is_err());
        drop(pinned);
        db.close().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
}
