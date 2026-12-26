//! Pure scan decisions. Match the entire set before committing any name.
//! Indices in a listing are local to that one scan, never node identities.
mod pair;
pub(super) mod spelling;

use std::time::Duration;

use deve_model::{NodeId, NodeKind};

use super::{Digest, FileId, Time};

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Place {
    pub parent: NodeId,
    pub name: String,
}

pub(super) struct Rename {
    pub to: Place,
    pub for_place: Place,
}

pub(super) struct Record {
    pub node: NodeId,
    pub kind: NodeKind,
    pub at: Place,
    pub chosen_for: Option<Place>,
    pub file: FileId,
    pub hash: Option<Digest>,
    pub staged: Option<(FileId, Digest)>,
    pub rename: Option<Rename>,
    pub gone: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Entry {
    /// Index in this listing. None means the folder itself.
    pub parent: Option<usize>,
    pub name: String,
    pub kind: NodeKind,
    pub file: FileId,
    pub hash: Option<Digest>,
}

#[derive(Debug, PartialEq, Eq, Default)]
pub(super) struct Listing {
    /// Parents before children. Only documents and traversable directories.
    pub entries: Vec<Entry>,
    /// Root first, then each directory in the order of its entry.
    pub times: Vec<Time>,
}

#[derive(Debug)]
pub(super) struct Pairs {
    /// Record index -> entry index. The second field asks for OtherFile.
    pub at: Vec<Option<(usize, bool)>>,
    /// Entry index -> record index. A new entry has no record.
    pub owner: Vec<Option<usize>>,
}

impl Listing {
    pub(super) fn pair(&self, again: &Self, records: &[Record], identity: bool) -> Option<Pairs> {
        (self == again).then(|| pair::match_all(records, &self.entries, identity))
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct Found {
    pub chosen_for: Option<Place>,
    pub move_node: bool,
    pub conflict: bool,
}

impl Record {
    /// The ledger place is absent for an app deletion or an undone creation.
    /// Even then remember the location, for the move to old/.
    pub(super) fn found(&self, at: &Place, ledger: Option<&Place>) -> Found {
        let resurrect = ledger.is_none() && self.gone;
        let arrived = self.rename.as_ref().filter(|r| &r.to == at);
        if let Some(rename) = arrived {
            return Found {
                chosen_for: Some(rename.for_place.clone()),
                move_node: resurrect,
                conflict: false,
            };
        }
        if self.at == *at {
            return Found {
                chosen_for: self.chosen_for.clone(),
                move_node: resurrect,
                conflict: false,
            };
        }
        let move_node = resurrect || ledger.is_some() && ledger == self.chosen_for.as_ref();
        let chosen = move_node || ledger == Some(at);
        Found {
            chosen_for: chosen.then(|| at.clone()),
            move_node,
            conflict: !chosen && ledger.is_some(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Missing {
    First,
    Wait,
    Forget,
    Keep,
    Trash,
}

/// A first miss starts the interval. A restart may require a fresh pair
/// of scans. Never count a period with no observations as two misses.
pub(super) fn missing(
    since: Option<Duration>,
    settled: bool,
    app_deleted: bool,
    unpublished: bool,
) -> Missing {
    match since {
        None => Missing::First,
        Some(age) if age < Duration::from_secs(10) || !settled => Missing::Wait,
        _ if app_deleted => Missing::Forget,
        _ if unpublished => Missing::Keep,
        _ => Missing::Trash,
    }
}

pub(super) const NAMES_PER_SCAN: usize = 100_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Halt {
    Folder,
    ManyMissing,
    ManyNames,
}

pub(super) struct Scan {
    pub same_folder: bool,
    pub cohort: usize,
    pub missing: usize,
    pub changes: usize,
    pub new: usize,
    pub first_miss: bool,
    pub answered: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Portion {
    pub deferred: bool,
    pub keep_answer: bool,
}

impl Scan {
    /// cohort and missing are counts over the same set, ten minutes back.
    /// Answering does not authorise work on a different folder.
    pub(super) fn portion(&self, limit: usize) -> Result<Portion, Halt> {
        if !self.same_folder {
            return Err(Halt::Folder);
        }
        if !self.answered {
            if self.missing >= 2 && self.missing == self.cohort
                || self.missing >= 10 && self.missing > self.cohort / 2
            {
                return Err(Halt::ManyMissing);
            }
            if self.changes > limit {
                return Err(Halt::ManyNames);
            }
        }
        let deferred = self.changes.saturating_add(self.new) > limit;
        Ok(Portion {
            deferred,
            keep_answer: self.answered && (deferred || self.first_miss),
        })
    }
}

#[cfg(test)]
mod tests;
