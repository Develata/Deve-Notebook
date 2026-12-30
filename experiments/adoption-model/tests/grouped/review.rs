//! Decisions and the D96.4 check observe published versions only. The
//! single-slot judge remains useful for covers, refusal status and reach.

use super::{Event, Study};
use adoption_model::op::{CharId, MAIN, Piece, Set};
use adoption_model::review::Status;
use adoption_model::rights::Caps;
use std::collections::BTreeSet;

impl Study {
    fn visible(&self, v: Set, c: CharId) -> bool {
        let data = self.h.view(v, MAIN);
        self.h.visible(data, self.h.op(c.op).dag).contains(&c)
    }

    fn exposed(&self, v: Set) -> BTreeSet<CharId> {
        let data = self.h.view(v, MAIN);
        let state = self.h.state(data);
        let mut found = BTreeSet::new();
        for d in state.undone.iter().filter(|&d| self.h.op(d).branch != MAIN) {
            for (k, &c) in self.h.targets(d).iter().enumerate() {
                if self.h.op(c.op).branch != MAIN
                    && !self.h.is_declined(Piece { op: d, k }, state)
                    && self.visible(v, c)
                {
                    found.insert(c);
                }
            }
        }
        found
    }

    /// This is a pre-signing check over already recorded complete
    /// decisions. Never feed a synthetic intermediate version into it.
    pub fn first_show(&self, e: Event) -> BTreeSet<CharId> {
        if !e
            .parts
            .iter()
            .any(|i| self.h.op(i).branch == MAIN && self.h.op(i).is_control())
        {
            return BTreeSet::new();
        }
        self.exposed(e.after())
            .into_iter()
            .filter(|&c| {
                !self.visible(e.before, c)
                    && !self.events.iter().any(|z| {
                        z.parts.within(e.before)
                            && (self.visible(z.before, c) || self.visible(z.after(), c))
                    })
            })
            .collect()
    }

    pub fn pending(&self, v: Set) -> BTreeSet<CharId> {
        let review = self.review();
        self.exposed(v)
            .into_iter()
            .filter(|&c| {
                let p = Piece { op: c.op, k: c.k };
                !self.events.iter().any(|z| {
                    z.parts.within(v)
                        && z.grant.covers(Caps::ADOPT)
                        && z.parts.iter().all(|i| self.h.op(i).branch == MAIN)
                        && self.visible(z.after(), c)
                        && (!self.visible(z.before, c)
                            || z.parts.iter().any(|i| review.releases(i, p)))
                })
            })
            .collect()
    }

    /// Compare L-maximal *decisions*. A guarded item makes its whole
    /// event a review point, but not all its siblings guarded targets.
    pub fn disputed(&self, p: Piece, v: Set) -> bool {
        let review = self.review();
        let approving = review.approving(v);
        let decides = |e: &&Event| {
            e.parts.meets(approving)
                && (review.acts(p, e.after())
                    || matches!(review.status(p, e.after()), Status::Declined(_)))
        };
        let events: Vec<_> = self.events.iter().filter(decides).collect();
        let maximal = events
            .iter()
            .filter(|e| !events.iter().any(|later| e.parts.within(later.before)));
        let mut keep = false;
        let mut refuse = false;
        for e in maximal {
            keep |= review.acts(p, e.after());
            refuse |= matches!(review.status(p, e.after()), Status::Declined(_));
        }
        keep && refuse || !keep && review.acts(p, v)
    }
}
