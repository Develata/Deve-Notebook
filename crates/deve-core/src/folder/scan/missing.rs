use super::*;
use crate::command::folder::Parent;
use names::Missing;

impl<F: Files> incoming::Pass<'_, F> {
    /// True only when this child can be absent from the final tree.
    pub(super) fn missing(&mut self, id: NodeId, no_children: bool, needed: bool) -> Result<bool> {
        let mut change = self.change(id, None)?;
        let Some(record) = change.record.as_mut() else {
            self.plan.update(change, None, None);
            return Ok(false);
        };
        if let Some(pause) = record.doc.as_ref().and_then(|d| d.pause)
            && pause.old
        {
            // An old-file pause still needs a document-level answer.
            self.report
                .problems
                .insert(id, crate::folder::kept::reason(pause.code));
            self.plan.update(change, None, None);
            return Ok(false);
        }
        let live = self.tree.live.contains(&id);
        let restore = self.folder.answer == Answer::Notebook;
        let recent = record
            .trashed
            .zip(self.now)
            .is_some_and(|(t, n)| n.saturating_sub(t) <= WINDOW);
        let revive = record.gone && restore && recent;
        let requested = record.answer == Answer::Notebook
            || (record.present.is_none()
                && record.missing.is_none()
                && record.doc.as_ref().is_some_and(|d| d.read.is_none()));
        if self.folder.answer == Answer::Files {
            // This absence is accepted, including an already trashed
            // member. It must not trip the same alarm once the global
            // answer clears. A future presence starts a new interval.
            record.present = None;
            record.answer = Answer::Files;
        }
        if record.gone && !live && !revive {
            self.plan.update(change, None, None);
            return Ok(true);
        }
        // Only the second name reserved by this open row proves 5a.
        // The stage alone can still be in old/ before the swap.
        let interrupted = match &change.before.open {
            Some(Publish::Write { old, .. }) => {
                old.is_some_and(|token| change.displaced.iter().any(|(name, _)| *name == token))
            }
            other => other.is_some(),
        };
        if (live && (restore || interrupted || record.gone || requested || needed)) || revive {
            let movement =
                revive.then(|| (Parent::Existing(record.at.parent), record.at.name.clone()));
            // Persist the need to fill the gap through a second kill.
            record.gone = false;
            record.trashed = None;
            record.missing = None;
            record.present = None;
            if restore {
                record.answer = Answer::Notebook;
            }
            if let Some(doc) = record.doc.as_mut() {
                doc.read = None;
                doc.pause = None;
            }
            self.report.fill.insert(id);
            self.plan.update(change, movement, None);
            return Ok(false);
        }

        self.report.missing.insert(id);
        let age = record
            .missing
            .zip(self.now)
            .map(|(m, n)| Duration::from_millis(n.saturating_sub(m)));
        let settled = !self.catalog.old.contains_key(&id) && (record.doc.is_some() || no_children);
        let ready = age.is_some_and(|age| age >= Duration::from_secs(10));
        let mut pending = false;
        if ready
            && settled
            && live
            && let Some(doc) = &record.doc
        {
            let current = self
                .reader
                .at_cut(|cut| cut.heads(Target::Doc(id), BranchId::MAIN))?;
            pending = doc
                .history
                .visits
                .last()
                .is_none_or(|v| v.version.heads != current);
            self.plan.guard(id, current);
        }
        let mut movement = None;
        let mut note = None;
        let mut gone = false;
        // An editor may put the very same bytes back between two
        // scans. Only a settled absence ends a public-file pause.
        let absence = names::missing(age, settled, !live, pending);
        if matches!(absence, Missing::Keep | Missing::Trash)
            && let Some(doc) = record.doc.as_mut()
        {
            doc.pause = None;
        }
        match absence {
            Missing::First => {
                self.plan.first_miss = true;
                record.missing = self.now;
            }
            Missing::Wait => {
                if self.folder.answer != Answer::None {
                    record.answer = self.folder.answer;
                }
            }
            Missing::Keep => {
                record.missing = None;
                record.present = None;
                if let Some(doc) = record.doc.as_mut() {
                    doc.read = None;
                }
                note = incoming::mark(record, Kind::Kept);
                self.report.fill.insert(id);
                self.report.missing.remove(&id);
            }
            Missing::Trash => {
                let name = self.tree.place(id).ok_or(CORRUPT)?.name.clone();
                movement = Some((Parent::Existing(NodeId::TRASH), name));
                record.gone = true;
                record.trashed = self.now;
                record.answer = Answer::None;
                gone = true;
                self.report.missing.remove(&id);
            }
            Missing::Forget => {
                change.record = None;
                gone = true;
                self.report.missing.remove(&id);
            }
        }
        self.plan.update(change, movement, note);
        Ok(gone)
    }
}
