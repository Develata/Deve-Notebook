//! When the host is asked to keep what is not in the document.

use super::{Draft, Editor};
use crate::edit::{Edit, FITS, words};
use crate::host::{Kept, Request};

/// Text of the view waits a while, in case the host answers before. A change of
/// the drafts does not wait. So the last backup has every draft, and it is
/// enough to know whether the view differs.
#[derive(Debug)]
pub(super) struct Backups {
    /// The host keeps them.
    on: bool,
    after: u64,
    /// Since when a backup would be another one than the last.
    since: Option<u64>,
    /// The next one does not wait.
    urgent: bool,
    /// The last one had text of the view.
    has_view: bool,
}

impl Backups {
    pub fn new(on: bool, after: u64) -> Self {
        Self {
            on,
            after,
            since: None,
            urgent: false,
            has_view: false,
        }
    }

    /// The text of the view is another one now.
    pub fn differs(&mut self, now: u64) {
        self.since.get_or_insert(now);
    }

    /// The next backup does not wait.
    pub fn hurry(&mut self) {
        self.urgent = true;
    }

    pub fn due(&self) -> Option<u64> {
        let since = self.since.filter(|_| self.on)?;
        Some(since.saturating_add(self.after))
    }
}

impl Editor {
    /// Every text that is not known to be in the document, edit by edit: what a
    /// [`Request::Backup`] would have now.
    pub fn backup(&self) -> Vec<Kept> {
        let mut before = self.base().clone();
        let mut kept = Vec::new();
        for edit in self.edits().filter(|edit| !edit.is_done()) {
            if let Some(changes) = edit.changes() {
                kept.push(Kept {
                    edit: Some(edit.id),
                    perhaps: edit.perhaps,
                    words: words(changes, &before),
                });
                before.apply(changes).expect(FITS);
            }
        }
        let drafts = self.drafts.iter().flat_map(Draft::edits);
        kept.extend(drafts.map(|edit| Kept {
            // The others never went out.
            edit: edit.sent.then_some(edit.id),
            // Nobody waits for its answer any more.
            perhaps: edit.may_be_there(),
            words: edit.words.clone(),
        }));
        kept.extend(self.earlier.iter().cloned());
        kept
    }

    /// Asks for a backup if it is time.
    pub(super) fn save(&mut self, skipped: bool) {
        let has_text = |edit: &Edit| edit.changes().is_some() && !edit.is_done();
        let has_view = self.edits().any(has_text);
        let backups = &mut self.backups;
        if !has_view {
            // Nothing to save, or the last one has text that is done.
            backups.since = match backups.has_view {
                true => backups.since.or(Some(self.now)),
                false => None,
            };
        }
        let due = backups.due().is_some_and(|due| self.now >= due);
        let urgent = std::mem::take(&mut backups.urgent);
        // The first unknown number on disk can still be in flight after a
        // crash. A skipped deletion would look unknown forever and hide
        // the next one. A Submit waits for this backup (host duty 6).
        let gap = skipped && backups.has_view && has_view;
        // Once closed there is no next tick to clear the last pending text.
        let last = self.closed.is_some() && backups.has_view;
        if backups.on && (urgent || due || gap || last) {
            (backups.since, backups.has_view) = (None, has_view);
            let kept = self.backup();
            self.requests.push(Request::Backup(kept));
        }
    }
}
