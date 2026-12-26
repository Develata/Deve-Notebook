//! Every pass sees the files left by all the records in the preceding
//! pass. In particular, looking up a path too soon breaks swaps.
use std::collections::{BTreeMap, BTreeSet};

use deve_model::{NodeId, NodeKind};

use super::{Digest, Entry, Pairs, Place, Record};
use crate::folder::SameFile;

pub(super) fn match_all(records: &[Record], entries: &[Entry], identity: bool) -> Pairs {
    let mut search = Search {
        records,
        entries,
        paths: entries
            .iter()
            .enumerate()
            .map(|(i, e)| ((e.parent, e.name.as_str()), i))
            .collect(),
        dirs: BTreeMap::new(),
        pairs: Pairs {
            at: vec![None; records.len()],
            owner: vec![None; entries.len()],
        },
    };
    if identity {
        search.by_file(NodeKind::Dir);
    }
    search.directories();
    if identity {
        search.by_file(NodeKind::Doc);
        search.by_path();
        search.unique_text(false);
    } else {
        search.home_text();
        search.unique_text(true);
        search.by_path();
    }
    search.pairs
}

struct Search<'a> {
    records: &'a [Record],
    entries: &'a [Entry],
    paths: BTreeMap<(Option<usize>, &'a str), usize>,
    dirs: BTreeMap<NodeId, usize>,
    pairs: Pairs,
}

impl Search<'_> {
    fn path(&self, place: &Place) -> Option<usize> {
        let dir = if place.parent == NodeId::ROOT {
            None
        } else {
            Some(*self.dirs.get(&place.parent)?)
        };
        self.paths.get(&(dir, &place.name)).copied()
    }

    fn take(&mut self, r: usize, i: usize, path_only: bool) {
        let record = &self.records[r];
        debug_assert_eq!(self.entries[i].kind, record.kind);
        debug_assert!(self.pairs.owner[i].is_none() && self.pairs.at[r].is_none());
        self.pairs.at[r] = Some((
            i,
            path_only && record.kind == NodeKind::Doc && record.rename.is_some(),
        ));
        self.pairs.owner[i] = Some(r);
        if record.kind == NodeKind::Dir {
            self.dirs.insert(record.node, i);
        }
    }

    fn by_file(&mut self, kind: NodeKind) {
        let mut inodes = BTreeMap::<u64, BTreeSet<usize>>::new();
        for (i, entry) in self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.kind == kind)
        {
            inodes.entry(entry.file.inode).or_default().insert(i);
        }
        // Reserve every still-matching home first. Otherwise, when
        // a and b were hard links and a becomes c, a could claim b.
        for (r, record) in self
            .records
            .iter()
            .enumerate()
            .filter(|(_, rec)| rec.kind == kind)
        {
            let ours = [Some(record.file), record.staged.map(|s| s.0)];
            if let Some(i) = self.path(&record.at)
                && self.pairs.owner[i].is_none()
                && self.entries[i].kind == kind
                && ours
                    .iter()
                    .flatten()
                    .any(|id| id.matches(self.entries[i].file))
            {
                self.take(r, i, false);
                inodes
                    .get_mut(&self.entries[i].file.inode)
                    .unwrap()
                    .remove(&i);
            }
        }
        for (r, record) in self
            .records
            .iter()
            .enumerate()
            .filter(|(_, rec)| rec.kind == kind)
        {
            if self.pairs.at[r].is_some() {
                continue;
            }
            // Hard links have the same birth time. Inspect just the
            // first entry of each set, even for thousands of links.
            let first = [Some(record.file), record.staged.map(|s| s.0)]
                .into_iter()
                .flatten()
                .filter_map(|id| {
                    let &i = inodes.get(&id.inode)?.first()?;
                    id.matches(self.entries[i].file).then_some(i)
                })
                .min();
            if let Some(i) = first {
                self.take(r, i, false);
                inodes
                    .get_mut(&self.entries[i].file.inode)
                    .unwrap()
                    .remove(&i);
            }
        }
    }

    fn directories(&mut self) {
        let mut wanted = BTreeMap::new();
        for (r, rec) in self.records.iter().enumerate() {
            if rec.kind == NodeKind::Dir && self.pairs.at[r].is_none() && !rec.gone {
                wanted
                    .entry((rec.at.parent, rec.at.name.as_str()))
                    .or_insert(r);
            }
        }
        // The parent can be known by inode even if its own name changed.
        for (i, e) in self.entries.iter().enumerate() {
            if e.kind != NodeKind::Dir || self.pairs.owner[i].is_some() {
                continue;
            }
            let parent = match e.parent {
                None => NodeId::ROOT,
                Some(p) => match self.pairs.owner[p] {
                    Some(r) => self.records[r].node,
                    None => continue,
                },
            };
            if let Some(&r) = wanted.get(&(parent, &e.name)) {
                self.take(r, i, true);
            }
        }
    }

    fn by_path(&mut self) {
        let claimed: BTreeSet<_> = self
            .records
            .iter()
            .filter_map(|r| self.path(&r.at))
            .collect();
        for (r, rec) in self.records.iter().enumerate() {
            if rec.kind != NodeKind::Doc || rec.gone || self.pairs.at[r].is_some() {
                continue;
            }
            let home = self.path(&rec.at);
            let to = rec
                .rename
                .as_ref()
                .and_then(|ren| self.path(&ren.to))
                .filter(|i| !claimed.contains(i));
            if let Some(i) = home
                .into_iter()
                .chain(to)
                .find(|&i| self.entries[i].kind == NodeKind::Doc && self.pairs.owner[i].is_none())
            {
                self.take(r, i, true);
            }
        }
    }

    fn home_text(&mut self) {
        for gone in [false, true] {
            for (r, rec) in self.records.iter().enumerate() {
                if rec.kind != NodeKind::Doc || rec.gone != gone {
                    continue;
                }
                if let Some(i) = self.path(&rec.at)
                    && self.pairs.owner[i].is_none()
                    && let Some(t) = self.entries[i].hash
                    && hashes(rec, true).any(|h| h == t)
                {
                    self.take(r, i, false);
                }
            }
        }
    }

    fn unique_text(&mut self, staged: bool) {
        let mut free = BTreeMap::<Digest, Vec<usize>>::new();
        for (i, e) in self.entries.iter().enumerate() {
            if let Some(t) = e.hash
                && self.pairs.owner[i].is_none()
            {
                free.entry(t).or_default().push(i);
            }
        }
        // On a folder without identity, live records have priority over
        // records in the trash. Count the latter only on their own turn.
        let mut counts = BTreeMap::<Digest, usize>::new();
        for last in [false, true] {
            for (r, rec) in self.records.iter().enumerate() {
                if self.pairs.at[r].is_none() && (staged && rec.gone) == last {
                    for h in hashes(rec, staged) {
                        *counts.entry(h).or_default() += 1;
                    }
                }
            }
            for (r, rec) in self.records.iter().enumerate() {
                if self.pairs.at[r].is_some() || (staged && rec.gone) != last {
                    continue;
                }
                let mut mine = hashes(rec, staged).filter_map(|t| free.get(&t)).flatten();
                if let Some(&i) = mine.next()
                    && mine.next().is_none()
                {
                    let t = self.entries[i].hash.unwrap();
                    if counts[&t] == 1 {
                        self.take(r, i, false);
                        free.remove(&t);
                        for h in hashes(rec, staged) {
                            *counts.get_mut(&h).unwrap() -= 1;
                        }
                    }
                }
            }
            if !staged {
                break;
            }
        }
    }
}

fn hashes(rec: &Record, staged: bool) -> impl Iterator<Item = Digest> {
    let second = rec
        .staged
        .map(|s| s.1)
        .filter(|t| staged && Some(*t) != rec.hash);
    rec.hash.into_iter().chain(second)
}
