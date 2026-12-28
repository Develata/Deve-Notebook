//! Exactly the proposed §7 projection. IDs here are opaque slots. No
//! reference to their old bodies or to Hot survives capture.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thin {
    pub ids: Set,
    pub letters: Letters,
    // Give the proposal both ranks, even if "height" means only L.
    pub heads: BTreeMap<Id, (usize, usize, u8)>,
    pub exterior: Set,
    pub intents: BTreeSet<(u8, u8)>,
}

impl Book {
    pub fn height(&self, i: Id) -> usize {
        let mut levels = [0; 128];
        for j in 0..=i {
            levels[j] = ids(self.log[j].deps())
                .map(|p| levels[p] + 1)
                .max()
                .unwrap_or(0);
        }
        levels[i]
    }

    pub fn capture(&self, c: Set) -> Thin {
        Thin {
            ids: c,
            letters: self.hot.view(c).text,
            heads: ids(self.heads(c))
                .map(|i| {
                    (
                        i,
                        (
                            self.height(i),
                            self.hot.rows[&i].height,
                            self.log[i].version,
                        ),
                    )
                })
                .collect(),
            exterior: self.hot.heads(self.hot.close(c) & !c),
            intents: ids(c)
                .filter(|&i| self.log[i].kind.primary())
                .map(|i| (self.log[i].author, self.log[i].intent))
                .collect(),
        }
    }
}

impl Thin {
    /// Conditional text gate only. Assume an intrinsically valid candidate
    /// and already eligible parents. For later cuts the intent dictionary
    /// needs the layer after the control's old floor (see counterexample).
    pub fn fits(&self, op: Op, aware: bool) -> bool {
        let covered =
            op.parents & !self.ids != 0 || self.heads.keys().all(|&i| op.parents & bit(i) != 0);
        covered
            && match op.kind {
                Undo(a, k) => aware || !self.intents.contains(&(a, k)),
                Revert(t) => t & self.ids == 0,
                _ => true,
            }
    }

    /// Conditional replay after a trusted install. Project only certified
    /// MAIN text, in slot order, onto the visible chain. Every suffix op
    /// covers C and no control reaches C. Grant and rank checks on the old
    /// history cannot be reconstructed here. No synthetic op is exported.
    pub fn replay(&self, tail: &[(Id, Op)]) -> Result<replay::Hot, Error> {
        let mut h = Hot::default();
        let mut visible = 0;
        for &((i, _), _, a) in &self.letters {
            if visible & bit(i) == 0 {
                h.frozen_primary(i, Op::new(Ins(0, ""), 0).by(a, 0))?;
                visible |= bit(i);
            }
        }
        h.chain(&self.letters);
        assert!(tail.len() <= 128);
        for &(i, mut op) in tail {
            assert!(op.dag == Dag::Text && !op.proposal && self.ids & bit(i) == 0);
            op.parents = (op.parents & !self.ids) | visible;
            op.auth = 0;
            op.grant = None;
            h.at_start(i, op, visible)?;
        }
        Ok(h)
    }
}
