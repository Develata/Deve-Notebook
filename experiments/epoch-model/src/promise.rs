//! Manual cut with selective intake. Ordinary validity still interprets
//! every control at its signed past. We never speculate on a new horizon.
pub mod rounds;
mod start;
pub use start::Decision;

use crate::{
    Kind::*,
    delivery::Replica,
    epoch::{Epoch, Rule},
    replay::Hot,
    *,
};

#[derive(Clone, Copy, Debug)]
pub struct Promise {
    asked: Set,
    blocked: Set,
    report: Set,
    covered: Set,
}

fn complete(h: &Hot, asked: Set) -> bool {
    asked & !h.in_dag(h.all, Dag::Text) == 0 && ids(asked).all(|i| h.rows[&i].replay & !asked == 0)
}

impl Promise {
    /// Model the durable transaction with a fixed roster and complete
    /// client settlement. An excluded grant must be blocked from the ask.
    pub fn begin(r: &mut Replica, asked: Set, blocked: Set) -> Option<Set> {
        let h = r.hot.as_ref()?;
        if r.rule != Rule::Promise
            || r.promise.is_some()
            || r.fork != 0
            || asked == r.epoch.horizon
            || r.epoch.horizon & !asked != 0
            || !complete(h, asked)
        {
            return None;
        }
        r.promise = Some(Self {
            asked,
            blocked,
            report: h.all,
            covered: 0,
        });
        Some(h.all)
    }

    pub fn report(self) -> Set {
        self.report
    }
}

// All direct dependencies have been admitted. An event that passes can
// still be invalid. A crossing in an ineffective control matters too.
fn unsafe_at(h: &Hot, c: Set, blocked: Set, op: Op) -> bool {
    if let Anchor(f, None) = op.kind {
        // A malformed frontier outside the signed past is never a pin.
        return f & !h.close(op.deps()) == 0 && c & !h.close(f) != 0;
    }
    if op.dag != Dag::Text {
        return false;
    }
    let base = ids(op.parents).fold(op.parents, |s, j| s | h.rows[&j].replay);
    if c & !base != 0 || op.grant.is_some_and(|g| blocked & bit(g) != 0) {
        return true;
    }
    if !op.kind.control() {
        return false;
    }
    let floor = Epoch::preceding(h, h.close(op.deps())).horizon;
    let exposed = c & !floor;
    match op.kind {
        Undo(a, k) => ids(exposed).any(|i| {
            let p = h.rows[&i].op;
            p.kind.primary() && (p.author, p.intent) == (a, k)
        }),
        Revert(t) => ids(t & base).any(|i| h.rows[&i].reach & exposed != 0),
        _ => unreachable!(),
    }
}

pub(crate) fn wait(h: &Hot, e: Epoch, p: Option<Promise>, i: Id, op: Op) -> bool {
    if let Some(m) = e.last {
        let aware = h.close(op.deps()) & bit(m) != 0;
        if aware {
            // Ordinary checks enforce rights, version, anchor and horizon.
            if manual::needs_recovery(h, e, op) {
                return true;
            }
        } else if unsafe_at(h, e.horizon, h.revoked(e.cut), op) {
            return true;
        }
    }
    p.is_some_and(|p| p.covered & bit(i) == 0 && unsafe_at(h, p.asked, p.blocked, op))
}
