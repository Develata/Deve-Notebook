//! A fragmented history row repeats all fields except its slices and
//! more (P6). Keep only those fixed fields and the last slice boundary.
use deve_model::{
    Frontier, OpId,
    wire::{self, HistoryPayload},
};

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Fragments(Option<Box<(wire::HistoryRow<'static>, Field)>>);

// Declaration order is the order in which P6 fills the slices.
#[derive(Clone, Copy, PartialOrd, Ord, PartialEq, Eq)]
enum Field {
    Parent(OpId),
    Dependency(OpId),
    Text,
    Target(OpId),
}

impl Fragments {
    pub(super) fn history(&mut self, row: &wire::HistoryRow<'_>) -> bool {
        // Insert text and Revert targets are nonempty in an admitted
        // operation. They are sliced last, so the final piece must reach
        // them, even if earlier pieces carried only parents or auth_deps.
        if !row.more {
            let complete = match &row.payload {
                HistoryPayload::Insert(p) => !p.text.is_empty(),
                HistoryPayload::Revert(p) => !p.targets.is_empty(),
                HistoryPayload::Delete(_) | HistoryPayload::Undo(_) => true,
            };
            if !complete || self.0.is_none() {
                return complete;
            }
        }

        // The decoder checks order within a set. Only the boundary
        // between successive fragments remains to be checked.
        let mut first = None;
        let mut last = None;
        let mut include = |field| {
            first.get_or_insert(field);
            last = Some(field);
        };
        row.parents
            .iter()
            .copied()
            .map(Field::Parent)
            .for_each(&mut include);
        row.auth_deps
            .iter()
            .copied()
            .map(Field::Dependency)
            .for_each(&mut include);
        let payload = match &row.payload {
            HistoryPayload::Insert(p) => {
                if !p.text.is_empty() {
                    include(Field::Text);
                }
                HistoryPayload::Insert(wire::InsertPayload {
                    text: "".into(),
                    ..*p
                })
            }
            HistoryPayload::Revert(p) => {
                p.targets
                    .iter()
                    .copied()
                    .map(Field::Target)
                    .for_each(&mut include);
                HistoryPayload::Revert(wire::RevertPayload {
                    targets: Frontier::root(),
                })
            }
            HistoryPayload::Undo(p) => HistoryPayload::Undo(p.clone()),
            HistoryPayload::Delete(p) => HistoryPayload::Delete(p.clone()),
        };
        let (Some(first), Some(last)) = (first, last) else {
            // The final fragment must make progress too.
            return false;
        };
        let fixed = wire::HistoryRow {
            parents: Frontier::root(),
            auth_deps: Frontier::root(),
            payload,
            more: false,
            ..*row
        };
        if let Some((before, end)) = self.0.as_deref_mut() {
            if *before != fixed || !(*end < first || (*end == Field::Text && first == Field::Text))
            {
                return false;
            }
            *end = last;
            if !row.more {
                self.0 = None;
            }
        } else {
            self.0 = Some(Box::new((fixed, last)));
        }
        true
    }
}
