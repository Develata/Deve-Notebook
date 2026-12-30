//! Local projection retention. The oracle keeps the original history
//! to check answers. Only the slots in a start are logically forgotten.
use super::*;

#[derive(Default)]
pub(super) struct Starts {
    removed: Set,
}

impl Starts {
    // The caller supplies a closed candidate after the device, name,
    // placement and source-cut checks of 5b. Check the replay condition.
    pub fn advance(&mut self, b: &Book, doc: Id, heads: Set) -> bool {
        let h = &b.h;
        let dag = b.dag(Target::Doc(doc)).unwrap();
        let local = h.in_dag(b.slots(b.all()), dag);
        let cut = h.replay_closure(h.in_dag(b.slots(heads), dag));
        if !(self.removed & local).within(cut)
            || cut.iter().any(|i| h.op(i).branch != MAIN)
            || (local - cut)
                .iter()
                .any(|i| !cut.within(h.replay_past(i)) || h.reach(i).meets(cut))
        {
            return false;
        }
        self.removed |= cut;
        true
    }

    // A frame is either available whole or supplied by the 5b path.
    pub fn original(&self, b: &Book, id: Id) -> bool {
        let slots = b.events[&id].slots;
        slots.is_empty() || !slots.within(self.removed)
    }

    pub fn cancel_needs_history(&self, b: &Book, addr: Addr) -> bool {
        self.removed.has(b.slot(addr).unwrap())
    }
}
