//! Read only the data a scan shares among documents. In particular the
//! index does not retain the histories of all tracked files.
use super::*;

#[derive(Clone)]
pub(in crate::folder) struct Info {
    pub at: Place,
    pub chosen: Option<Place>,
    pub file: FileId,
    pub kind: NodeKind,
    pub observed: Option<Fingerprint>,
    pub read: Option<Attributes>,
    pub pause: Option<(Code, Option<u64>)>,
    pub gone: bool,
    pub present: Option<u64>,
    pub missing: Option<u64>,
    pub trashed: Option<u64>,
    pub answer: Answer,
}

impl Info {
    pub fn from_record(row: Record) -> Self {
        Self {
            at: row.at,
            chosen: row.chosen_for,
            file: row.file,
            kind: if row.doc.is_some() {
                NodeKind::Doc
            } else {
                NodeKind::Dir
            },
            observed: row.doc.as_ref().map(|d| d.observed),
            read: row.doc.as_ref().and_then(|d| d.read),
            pause: row
                .doc
                .as_ref()
                .and_then(|d| d.pause)
                .map(|p| (super::super::kept::reason(p.code), p.since)),
            gone: row.gone,
            present: row.present,
            missing: row.missing,
            trashed: row.trashed,
            answer: row.answer,
        }
    }
}

#[derive(Default)]
pub(in crate::folder) struct Catalog {
    pub rows: BTreeMap<NodeId, Info>,
    pub opens: BTreeMap<NodeId, Publish>,
    pub old: BTreeMap<NodeId, Vec<Token>>,
}

impl Catalog {
    pub fn load(reader: &store::Reader, id: Token) -> store::Result<Self> {
        reader.folder(|view| {
            let mut out = Self::default();
            view.visit::<Record>(&id, |(_, node), row| {
                out.rows.insert(node, Info::from_record(row));
                Ok(true)
            })?;
            view.visit::<Publish>(&id, |(_, node), open| {
                out.opens.insert(node, open);
                Ok(true)
            })?;
            view.visit::<Old>(&id, |(_, name), old| {
                if !publish::parked(out.opens.get(&old.doc), name) {
                    out.old.entry(old.doc).or_default().push(name);
                }
                Ok(true)
            })?;
            Ok(out)
        })
    }

    // A document deleted in the app has no record once the file
    // reaches old/. Until its bytes have been accounted for, only
    // the folder answer can carry the decision over a crash.
    pub fn awaiting_answer(
        &self,
        binding: &mut Bound<'_, impl Files>,
        writer: &mut impl Writer,
        now: Option<u64>,
        report: &mut Report,
    ) -> Result<bool> {
        for (node, names) in &self.old {
            if self.rows.contains_key(node) {
                continue;
            }
            for &name in names {
                let item = publish::Displaced::read(writer, binding.id, name)?;
                match item.inspect(binding.fs, writer, binding.id, &mut binding.row, now) {
                    Ok(publish::Inspection::Retire(_) | publish::Inspection::Waiting { .. }) => {}
                    Ok(publish::Inspection::Changed(sample)) if cfg!(target_os = "macos") => {
                        report.old_save = Some((name, sample));
                        return Ok(true);
                    }
                    Err(e @ Error::Store(_)) => return Err(e),
                    _ => return Ok(true),
                }
            }
        }
        Ok(false)
    }
    pub fn path(&self, place: &Place) -> Result<PathBuf> {
        let mut names = vec![place.name.as_str()];
        let mut next = place.parent;
        while next != NodeId::ROOT {
            if names.len() > self.rows.len() {
                return Err(CORRUPT);
            }
            let parent = self.rows.get(&next).ok_or(BLOCKED)?;
            if parent.kind != NodeKind::Dir {
                return Err(CORRUPT);
            }
            names.push(&parent.at.name);
            next = parent.at.parent;
        }
        Ok(names.into_iter().rev().collect())
    }

    pub fn paths(&self) -> BTreeMap<NodeId, PathBuf> {
        self.rows
            .iter()
            .filter_map(|(&node, row)| self.path(&row.at).ok().map(|path| (node, path)))
            .collect()
    }

    // A rename can be half finished when its next child is blocked.
    // Neither half is a fresh tree. Do not import the destination or
    // infer missing children below the source while retrying it.
    pub fn locations(&self, report: &mut Report) -> BTreeMap<PathBuf, NodeId> {
        let mut roots = BTreeMap::new();
        for (&id, &why) in &report.problems {
            let Some(row) = self.rows.get(&id) else {
                continue;
            };
            if row.kind != NodeKind::Dir {
                continue;
            }
            if let Ok(src) = self.path(&row.at) {
                roots.insert(src, (id, why));
            }
            if let Some(Publish::Rename { to, via: None }) = self.opens.get(&id)
                && let Ok(dest) = self.path(&to.at)
            {
                roots.insert(dest, (id, why));
            }
        }
        let mut locations = BTreeMap::new();
        for (node, path) in self.paths() {
            if let Some(&(_, code)) = path.ancestors().find_map(|p| roots.get(p)) {
                report.problems.entry(node).or_insert(code);
            }
            if !self.rows[&node].gone {
                locations.insert(path, node);
            }
        }
        for (path, (node, _)) in roots {
            locations.insert(path, node);
        }
        locations
    }

    pub fn records(&self, skip: &BTreeSet<NodeId>) -> Vec<names::Record> {
        let record = |(&node, row): (&NodeId, &Info)| {
            let mut record = names::Record {
                node,
                kind: row.kind,
                at: row.at.clone(),
                chosen_for: row.chosen.clone(),
                file: row.file,
                hash: row.observed.map(|h| h.hash),
                staged: None,
                rename: None,
                gone: row.gone,
            };
            match self.opens.get(&node) {
                Some(Publish::Write { file, version, .. }) => {
                    record.staged = Some((*file, version.text.hash))
                }
                Some(Publish::Rename { to, .. }) => {
                    record.rename = Some(names::Rename {
                        to: to.at.clone(),
                        for_place: to.chosen_for.clone(),
                    })
                }
                _ => {}
            }
            record
        };
        let mut result: Vec<_> = self
            .rows
            .iter()
            .filter(|(n, _)| !skip.contains(*n))
            .map(record)
            .collect();
        for (&node, open) in &self.opens {
            if !self.rows.contains_key(&node)
                && !skip.contains(&node)
                && let Publish::Write {
                    file, version, to, ..
                } = open
            {
                result.push(names::Record {
                    node,
                    kind: NodeKind::Doc,
                    at: to.at.clone(),
                    chosen_for: Some(to.chosen_for.clone()),
                    file: *file,
                    hash: Some(version.text.hash),
                    staged: None,
                    rename: None,
                    gone: false,
                });
            }
        }
        result
    }
}
