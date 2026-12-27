//! Count the first scan without running recovery, admitting an entry or
//! touching a public file. A held name is judged by its own record. Only
//! an unbound node can meet a new file by spelling and equal bytes.
use super::*;
use names::spelling::{Rules, proposals};
use std::io::Read;

/// A preview is valid only for this observation. An editor can of course
/// save again later. The real scan always repeats its own checks.
#[derive(Default)]
pub struct Preview {
    /// New and externally changed texts.
    pub incoming: u64,
    /// Live documents to publish.
    pub outgoing: u64,
    /// Equal published and stored texts.
    pub equal: u64,
    /// Files and paths which cannot be entered on this pass.
    pub blocked: u64,
    /// Recorded files absent from a returning folder.
    pub missing: u64,
    /// Identity by inode and birth time passed the trial.
    pub identity: bool,
    /// Ties the answer to the directory, files and notebook previewed.
    pub stamp: [u8; 32],
}

// The first proposal is the user-visible name, including the extension.
// Keep the same directory exclusions as the outgoing pass. A collision
// can change the spelling later but does not add another document.
fn visible(tree: &Tree, catalog: &Catalog, rules: &Rules) -> BTreeSet<NodeId> {
    let children = tree.children();
    let mut todo = vec![(NodeId::ROOT, PathBuf::new())];
    let mut send = BTreeSet::new();
    while let Some((parent, path)) = todo.pop() {
        for &id in children.get(&parent).into_iter().flatten() {
            let node = &tree.nodes[&id];
            let dir = node.kind == NodeKind::Dir;
            let placed = catalog
                .rows
                .get(&id)
                .filter(|info| info.chosen.as_ref() == Some(&node.at));
            let leaf = placed
                .map(|info| info.at.name.clone())
                .or_else(|| proposals(id, node.kind, &node.at.name, false).next());
            let Some(leaf) = leaf else { continue };
            let name = path.join(leaf);
            if !rules.ignored(&name, dir) {
                if dir {
                    todo.push((id, name));
                } else {
                    send.insert(id);
                }
            }
        }
    }
    send
}

// Fold one field at a time. The host keeps the last fingerprint, never
// a serialized copy of the tree. These bytes live for one prompt only.
#[derive(Default)]
struct Stamp([u8; 32]);

impl Stamp {
    fn add(&mut self, field: impl AsRef<[u8]>) {
        self.0 = Fingerprint::stream(self.0.as_slice().chain(field.as_ref()))
            .expect("reading two in-memory slices")
            .hash;
    }
}

impl<F: Files> Bound<'_, F> {
    pub(in crate::folder) fn preview(&self, writer: &impl Writer) -> Result<Preview> {
        let reader = writer.reader();
        let tree = Tree::load(reader)?;
        let catalog = Catalog::load(reader, self.id)?;
        let rules = walk::rules(self.fs)?;
        let mut report = Report::default();
        report.freeze(&tree, &catalog, &rules);
        let options = Options {
            now: None,
            full: true,
            again: &BTreeSet::new(),
            limit: names::NAMES_PER_SCAN,
        };
        let (walk, records, pairs) = self.pair(&catalog, &rules, &mut report, options)?;
        let mut stamp = Stamp::default();
        stamp.add(&self.row.path);
        stamp.add(self.row.root.inode.to_be_bytes());
        if let Some(t) = self.row.root.birth {
            stamp.add(t.seconds.to_be_bytes());
            stamp.add(t.nanos.to_be_bytes());
        }
        stamp.add(self.row.author.0);
        stamp.add([u8::from(self.row.identity)]);
        if reader.folder(|view| view.get::<Folder>(self.id))?.is_some() {
            stamp.add(self.id);
        }
        for head in tree.heads.iter() {
            stamp.add(head.0);
        }
        let mut view = Preview {
            identity: self.row.identity,
            blocked: (walk.blocked.len() + walk.unfit.len()) as u64,
            ..Preview::default()
        };
        stamp.add(rules.source.hash);
        let mut send = visible(&tree, &catalog, &rules);
        let mut homes = incoming::homes(&tree, &catalog);
        let mut dirs = BTreeMap::new();
        // Fold each frontier while it is on the reader. Do not hold
        // every document's heads in memory for a large empty export.
        reader.at_cut(|cut| {
            for &id in &send {
                stamp.add(id.0);
                for h in cut.heads(Target::Doc(id), BranchId::MAIN)?.iter() {
                    stamp.add(h.0);
                }
            }
            Ok(())
        })?;
        for (i, item) in walk.listing.entries.iter().enumerate() {
            stamp.add(walk.paths[i].as_os_str().as_encoded_bytes());
            stamp.add(item.file.inode.to_be_bytes());
            if let Some(hash) = item.hash {
                stamp.add(hash);
            }
            let tracked = pairs.owner[i].map(|r| &records[r]);
            if rules.bad.is_some() && item.kind == NodeKind::Doc && tracked.is_none() {
                if !walk.unfit.contains_key(&i) {
                    view.blocked += 1;
                }
                continue;
            }
            let parent = match item.parent {
                None => Some(NodeId::ROOT),
                Some(n) => dirs.get(&n).copied(),
            };
            let home = tracked
                .map(|r| r.node)
                .or_else(|| homes.get(parent?, self.fs, &walk, i));
            if item.kind == NodeKind::Dir {
                if let Some(id) = home {
                    dirs.insert(i, id);
                }
                continue;
            }
            if walk.unfit.contains_key(&i) {
                if let Some(r) = tracked {
                    send.remove(&r.node);
                }
                continue;
            }
            if let Some(id) = home
                && send.contains(&id)
            {
                let h = reader.at_cut(|cut| cut.heads(Target::Doc(id), BranchId::MAIN))?;
                let text = intake::text(reader, id, &h, BranchId::MAIN)?;
                if item.hash == Some(Fingerprint::of(text.as_bytes()).hash) {
                    send.remove(&id);
                    view.equal += 1;
                    continue;
                }
            }
            if let Some(r) = tracked {
                if item.hash == r.hash {
                    continue;
                }
                send.remove(&r.node);
            }
            view.incoming += 1;
        }
        for (n, record) in records.iter().enumerate() {
            if record.kind == NodeKind::Doc
                && !record.gone
                && pairs.at[n].is_none()
                && send.remove(&record.node)
                && catalog.path(&record.at).is_ok_and(|p| !walk.blocked(&p))
            {
                view.missing += 1;
            }
        }
        view.outgoing = send.len() as u64;
        for n in [
            view.incoming,
            view.outgoing,
            view.equal,
            view.blocked,
            view.missing,
        ] {
            stamp.add(n.to_be_bytes());
        }
        view.stamp = stamp.0;
        Ok(view)
    }
}
