//! D162 experiment. C is a text version. W is the much larger agreed
//! ledger inventory, including retained history above C and in other DAGs.
pub mod rounds;

use crate::{
    Kind::*,
    delivery::{Frame, Replica, State},
    epoch::{Epoch, Rule},
    replay::Hot,
    *,
};

/// Every exterior event must follow the whole prefix in *replay* order.
/// In particular, the prefix is initial in every topological listing.
pub fn critical(h: &Hot, c: Set) -> bool {
    let text = h.in_dag(h.all, Dag::Text);
    c & !text == 0
        && ids(c).all(|i| h.rows[&i].replay & !c == 0)
        && ids(text & !c).all(|i| c & !h.rows[&i].replay == 0)
}

/// Tested on every wake-up as well as first receipt. A child of an
/// unverified input stays parked, even through a non-text dependency.
pub(crate) fn needs_recovery(h: &Hot, epoch: Epoch, o: Op) -> bool {
    let Some(m) = epoch.last else { return false };
    let past = h.close(o.deps());
    let unaware = past & bit(m) == 0;
    if o.dag == Dag::Text {
        let base = ids(o.parents).fold(o.parents, |s, j| s | h.rows[&j].replay);
        return unaware || epoch.horizon & !base != 0;
    }
    // A frontier outside the anchor's own past is invalid regardless
    // of whether another delivery has made those IDs locally available.
    matches!(o.kind, Anchor(f, _) if unaware && f & !past == 0
        && h.in_dag(h.close(f), Dag::Text) != 0)
}

// Only C goes in the start. The tree, grants, anchors and text suffix
// are verified frames that must be replayed, including at a fresh peer.
fn start(h: &Hot, c: Set) -> Hot {
    let mut image = Hot {
        all: c,
        ..Hot::default()
    };
    image.chain(&h.view(c).text);
    for i in ids(c) {
        let mut row = h.rows[&i].clone();
        // Sentinel fields are never read as original positions or values.
        // Keep control reach and edges for frozen pair observations.
        row.targets.clear();
        row.op.kind = match row.op.kind {
            Ins(..) => Ins(0, ""),
            Del(..) => Del(0, 0),
            k => k,
        };
        image.rows.insert(i, row);
    }
    image.saved = saved(h, h.all, c);
    image
}

pub(crate) fn saved(h: &Hot, w: Set, c: Set) -> BTreeMap<Id, View> {
    let mut saved = BTreeMap::new();
    for (i, view) in h.observe(w, 0).anchors {
        if let Anchor(f, None) = h.rows[&i].op.kind
            && c & h.close(f) != 0
            && c & !h.close(f) != 0
        {
            saved.insert(i, view);
        }
    }
    saved
}

/// A trusted owner's statement in one repository and document. Equality
/// with the committed image models checking a digest, not a second copy
/// to store. The fence protocol supplying W is a separate experiment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    image: Hot,
    id: Id,
    pub(crate) record: Op,
    epoch: Epoch,
    previous: Option<Id>,
}

impl Decision {
    pub fn image(&self) -> &Hot {
        &self.image
    }

    pub fn issue(r: &Replica, id: Id, c: Set) -> Option<Self> {
        let h = r.hot.as_ref()?;
        if r.rule != Rule::Manual
            || r.fork != 0
            || h.all >= bit(id)
            || r.states.contains_key(&id)
            || latest(h, r.epoch.horizon, c) != Some(c)
        {
            return None;
        }
        // heads(W) bind the accepted inventory including the preceding
        // record. D30's text floor and the frozen set are both C.
        Some(Self {
            image: start(h, c),
            id,
            record: Op::new(Seal { cut: c, horizon: c }, h.heads(h.all)).by(0, 0),
            epoch: Epoch {
                last: Some(id),
                cut: h.all,
                horizon: c,
                stable: c,
            },
            previous: r.epoch.last,
        })
    }

    /// A participating replica recomputes the commitment before switching.
    /// Keep a full arm for the judge and a genuinely pruned arm.
    pub fn install(&self, r: &mut Replica, prune: bool) -> bool {
        if Self::issue(r, self.id, self.epoch.horizon).as_ref() != Some(self) {
            return false;
        }
        let mut next = r.clone();
        if prune {
            let Some(h) = self.rebuild(&self.image, &r.local) else {
                return false;
            };
            if h.observe(h.all, 0) != r.hot.as_ref().unwrap().observe(self.epoch.cut, 0) {
                return false;
            }
            next.hot = Some(h);
            next.local.retain(|i, _| bit(*i) & self.epoch.horizon == 0);
        }
        self.publish(&mut next);
        *r = next;
        true
    }

    fn publish(&self, r: &mut Replica) {
        r.hot.as_mut().unwrap().add(self.id, self.record).unwrap();
        r.local.insert(self.id, self.record.into());
        r.states.insert(self.id, State::Applied);
        r.epoch = self.epoch;
        r.retry();
    }

    fn rebuild(&self, image: &Hot, frames: &BTreeMap<Id, Frame>) -> Option<Hot> {
        if image != &self.image {
            return None;
        }
        let mut h = image.clone();
        for i in ids(self.epoch.cut & !self.epoch.horizon) {
            let frame = frames.get(&i)?;
            if frame.sig == 0 {
                return None;
            }
            h.add(i, frame.op).ok()?;
        }
        (h.heads(h.all) == self.record.deps()).then_some(h)
    }

    /// Fresh membership or verified repair, at exactly this decision.
    /// The expected tip comes from outside the possibly stale store.
    pub fn join(&self, tip: Id, image: &Hot, frames: &BTreeMap<Id, Frame>) -> Option<Replica> {
        if tip != self.id {
            return None;
        }
        let h = self.rebuild(image, frames)?;
        let mut r = Replica {
            rule: Rule::Manual,
            states: ids(h.all).map(|i| (i, State::Applied)).collect(),
            local: ids(h.all & !image.all).map(|i| (i, frames[&i])).collect(),
            hot: Some(h),
            ..Replica::default()
        };
        self.publish(&mut r);
        Some(r)
    }
}

/// An effective bit at the tip cannot answer the same question at
/// every retained version. Include cancelled and mixed controls.
pub fn crossing(h: &Hot, c: Set) -> Set {
    select(h.in_dag(h.all, Dag::Text) & !c, |i| {
        h.rows[&i].reach & c != 0
    })
}

fn choose(h: &Hot, old: Set, asked: Set, budget: u64, bytes: impl Fn(Id) -> u64) -> Option<Set> {
    let text = h.in_dag(h.all, Dag::Text);
    // One start cannot stand for two branch views. Refuse even a
    // closed proposal in this model, which has no release certificate.
    if old & !asked != 0 || ids(text).any(|i| h.rows[&i].op.proposal) {
        return None;
    }
    let mut prefix = old;
    let mut left = budget;
    let mut best = None;
    for i in ids(text & !old) {
        if asked & bit(i) == 0 || bytes(i) > left {
            break;
        }
        left -= bytes(i);
        prefix |= bit(i);
        if critical(h, prefix) && crossing(h, prefix) == 0 {
            best = Some(prefix);
        }
    }
    best
}

/// Return no change rather than pass the requested frontier.
pub fn latest(h: &Hot, old: Set, asked: Set) -> Option<Set> {
    choose(h, old, asked, u64::MAX, |_| 0)
}

/// Weigh remaining signed frames once, independently of local page layout.
/// Slots model at most 128 frames, each length fits a u32.
pub fn half(h: &Hot, old: Set, bytes: &[u32]) -> Option<Set> {
    let weight = |i: Id| u64::from(bytes[i]);
    let total: u64 = ids(h.in_dag(h.all, Dag::Text) & !old).map(weight).sum();
    choose(h, old, h.all, total / 2, weight)
}
