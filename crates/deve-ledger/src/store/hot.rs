//! Store-owned text replicas and the handoff at the transaction boundary.

use super::{Allowance, Share, engine::Text};
use deve_model::DocId;
use std::collections::{BTreeMap, HashMap};

pub(super) struct Hot {
    next_position: i128,
    by_doc: HashMap<DocId, i128>,
    /// Boxed: the map's nodes are half empty, and that room is not charged.
    by_use: BTreeMap<i128, (DocId, u64, Box<Text>)>,
    // Last in drop order: release only after all texts are gone.
    share: Share,
}

impl Hot {
    pub(super) fn new(budget: u64) -> Self {
        Self::shared(Allowance::new(budget, || ()).share())
    }

    pub(super) fn shared(share: Share) -> Self {
        Self {
            share,
            next_position: 0,
            by_doc: HashMap::new(),
            by_use: BTreeMap::new(),
        }
    }

    #[cfg(feature = "testkit")]
    pub(super) fn budget(&self) -> u64 {
        self.share.limit()
    }

    pub(super) fn clear(&mut self) {
        self.by_doc = HashMap::new();
        self.by_use.clear();
        self.next_position = 0;
        self.share.give_back(self.share.held());
    }

    pub(super) fn position(&self, doc: DocId) -> Option<i128> {
        self.by_doc.get(&doc).copied()
    }

    /// Put a withheld replica at its old position or the cold end, without eviction.
    pub(super) fn restore(&mut self, doc: DocId, position: i128, text: Text) {
        let charge = text.charge();
        // A refused walk can grow buffers or split nodes. Drop this
        // replica if it grew past the free space, never its neighbours.
        if self.share.take(charge) {
            self.keep(doc, position, charge, text);
        }
    }

    fn keep(&mut self, doc: DocId, position: i128, charge: u64, text: Text) {
        self.by_doc.insert(doc, position);
        self.by_use.insert(position, (doc, charge, Box::new(text)));
        #[cfg(test)]
        assert!(self.within_budget());
    }

    pub(super) fn take(&mut self, doc: DocId) -> Option<Text> {
        let use_id = self.by_doc.remove(&doc)?;
        let (_, charge, text) = self.by_use.remove(&use_id).expect("resident replica");
        self.share.give_back(charge);
        Some(*text)
    }

    fn evict(&mut self) -> bool {
        let Some((_, (doc, charge, text))) = self.by_use.pop_first() else {
            return false;
        };
        self.by_doc.remove(&doc);
        self.share.discard(charge, text);
        true
    }

    pub(super) fn trim(&mut self, limit: u64) {
        while self.share.held() > limit {
            assert!(self.evict());
        }
    }

    pub(super) fn publish(&mut self, returned: ReturnedText) {
        if self.share.limit() == 0 {
            return;
        }
        'returned: for (last_use, doc, text) in returned.0 {
            self.next_position += 1;
            // Positive positions grow warmer, negative ones colder.
            // Kept uses have already claimed their space before any miss
            // used only for withheld edits can try the remaining room.
            if last_use.is_none() {
                self.restore(doc, -self.next_position, text);
                continue;
            }
            let charge = text.charge();
            if charge > self.share.limit() {
                continue;
            }
            while !self.share.take(charge) {
                if !self.evict() {
                    self.share.request_trim();
                    continue 'returned;
                }
            }
            self.keep(doc, self.next_position, charge, text);
        }
    }

    #[cfg(feature = "testkit")]
    pub(super) fn entries(&self) -> impl Iterator<Item = &(DocId, u64, Box<Text>)> {
        self.by_use.values().rev()
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(super) fn within_budget(&self) -> bool {
        self.share.held() <= self.share.limit()
            && Some(self.share.held())
                == self
                    .by_use
                    .values()
                    .try_fold(0u64, |sum, entry| sum.checked_add(entry.1))
    }
}

#[derive(Default)]
pub(super) struct WorkingText {
    pub(super) text: Option<Text>,
    // None until a frame that is kept uses this replica.
    pub(super) last_use: Option<usize>,
    pub(super) applied: bool,
}

#[derive(Default)]
pub(super) struct ReturnedText(Vec<(Option<usize>, DocId, Text)>);

impl ReturnedText {
    pub(super) fn from_working(docs: HashMap<DocId, WorkingText>, keep_applied: bool) -> Self {
        let mut entries: Vec<_> = docs
            .into_iter()
            .filter_map(|(doc, entry)| {
                (keep_applied || !entry.applied).then_some((entry.last_use, doc, entry.text?))
            })
            .collect();
        // Publish cold misses last, breaking ties independently of HashMap order.
        entries.sort_unstable_by_key(|(last, doc, _)| (last.is_none(), *last, *doc));
        Self(entries)
    }
}
