//! An independent computation for the receiving line's FreshControl rule.
//! Only the second parallel implementation ever reads the compressed set.
use super::{Graph, signed::*};

impl Graph {
    fn exposed(&self, heads: &Set) -> Set {
        let full: Set = heads
            .iter()
            .flat_map(|h| &self.nodes[h].data)
            .copied()
            .collect();
        if heads.iter().all(|i| self.nodes[i].line == MAIN) {
            // Explicit MAIN advance. Its entire past is subject to the new-input test.
            return full
                .into_iter()
                .filter(|x| self.nodes[x].has_control())
                .collect();
        }
        let base: Set = full
            .iter()
            .filter(|m| self.nodes[m].line == MAIN)
            .flat_map(|m| &self.nodes[m].data)
            .copied()
            .collect();
        full.difference(&base)
            .copied()
            .filter(|x| self.nodes[x].has_control())
            .collect()
    }

    fn prune(&self, controls: &Set) -> Set {
        controls
            .iter()
            .copied()
            .filter(|x| {
                // With any successor, only one possible OWN author can pass all
                // successors. If this author passes x too, no test needs x.
                let mut newer = controls
                    .iter()
                    .filter(|&y| x != y && self.nodes[y].data.contains(x));
                let Some(y) = newer.next() else { return true };
                let actor = self.nodes[y].actor;
                let allows = |i: &Id| {
                    let n = &self.nodes[i];
                    n.actor == actor && n.controls().all(|c| c.level == OWN)
                };
                allows(y) && newer.all(allows) && !allows(x)
            })
            .collect()
    }

    pub fn frontier(&self, heads: &Set) -> Set {
        self.prune(&self.exposed(heads))
    }

    pub fn fresh(&self, heads: &Set, dest: &Set, actor: u8) -> u8 {
        let needed: Set = self.frontier(heads).difference(dest).copied().collect();
        self.level(actor, &needed, false)
    }
}
