//! A preview never runs a recovery step. A restored copy may carry
//! publishes whose names no longer belong to the same files.
use super::*;

impl<F: Files> Bound<'_, F> {
    /// Report only paired documents. A new file has no earlier record
    /// here. An unanswered deletion is counted separately.
    pub(in crate::folder) fn differences(
        &self,
        writer: &mut impl Writer,
    ) -> Result<(u64, u64, u64)> {
        self.root_matches(writer)?;
        let tree = Tree::load(writer.reader())?;
        let catalog = Catalog::load(writer.reader(), self.id)?;
        let rules = walk::rules(self.fs)?;
        let mut report = Report::default();
        report.freeze(&tree, &catalog, &rules);
        let again = BTreeSet::new();
        let options = Options {
            full: true,
            again: &again,
            now: None,
            limit: names::NAMES_PER_SCAN,
        };
        let (b, records, pairs) = self.pair(&catalog, &rules, &mut report, options)?;
        let mut changed = 0;
        let mut known = 0;
        let mut unmatched = BTreeMap::new();
        let mut missing = 0;
        for (r, record) in records.iter().enumerate() {
            if record.kind != NodeKind::Doc
                || record.gone
                || !catalog.rows.contains_key(&record.node)
            {
                continue;
            }
            let Some((i, _)) = pairs.at[r] else {
                if catalog.path(&record.at).is_ok_and(|p| !b.blocked(&p)) {
                    missing += 1;
                }
                continue;
            };
            let entry = &b.listing.entries[i];
            if entry.hash == record.hash {
                continue;
            }
            changed += 1;
            let Some(hash) = entry.hash else {
                continue;
            };
            let snapshot = Snapshot::read(writer, self.id, record.node)?;
            let item = snapshot.record.and_then(|r| r.doc).ok_or(CORRUPT)?;
            if item
                .history
                .visits
                .iter()
                .chain(item.history.witness.iter())
                .any(|v| v.version.text.hash == hash)
                || record.staged.is_some_and(|(_, h)| h == hash)
            {
                known += 1;
            } else {
                unmatched.insert(record.node, hash);
            }
        }
        if !unmatched.is_empty() {
            writer.reader().folder(|view| {
                view.visit::<Old>(&self.id, |_, item| {
                    if unmatched.get(&item.doc).is_some_and(|&hash| {
                        item.history
                            .visits
                            .iter()
                            .any(|v| v.version.text.hash == hash)
                    }) {
                        unmatched.remove(&item.doc);
                        known += 1;
                    }
                    Ok(!unmatched.is_empty())
                })?;
                view.visit::<store::folder::Candidate>(&[], |_, item| {
                    if unmatched.get(&item.doc) == Some(&item.version.text.hash) {
                        unmatched.remove(&item.doc);
                        known += 1;
                    }
                    Ok(!unmatched.is_empty())
                })
            })?;
            for (node, hash) in unmatched {
                let heads = writer
                    .reader()
                    .at_cut(|c| c.heads(Target::Doc(node), BranchId::MAIN))?;
                let main = intake::text(writer.reader(), node, &heads, BranchId::MAIN)?;
                known += u64::from(Fingerprint::of(main.as_bytes()).hash == hash);
            }
        }
        self.root_matches(writer)?;
        Ok((changed, known, missing))
    }
}
