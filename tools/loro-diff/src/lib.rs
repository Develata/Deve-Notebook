//! Replays Deve-Notebook text histories in Loro (work item W5,
//! `docs/work/1a.md`), so that Loro's character order can be compared with
//! the FugueMax reference. The result is evidence for ADR 0017's Loro
//! fallback condition, not a verdict on either implementation.
//!
//! Mapping (checked against `loro-internal` 1.18.0, see
//! `docs/research/2026-11-22-loro-fuguemax-diff.md`):
//!
//! - **One Loro peer per event.** Event `e` gets peer `1 + rank(e.id)`,
//!   where `rank` is `e.id`'s position among all event IDs of the history in
//!   ascending byte order. Loro's only ID tie-break when integrating
//!   concurrent inserts is `other.id.peer > new.id.peer`
//!   (`loro-internal/src/container/richtext/tracker/crdt_rope.rs:187` and
//!   `:217`): smaller peers go first. Ascending peer is then ascending op
//!   ID, which is the direction of ascending `CharId`. Characters of one op
//!   form a chain and never tie with each other.
//! - **Counter = offset.** Each peer makes exactly one change, holding one
//!   op, so the Loro counter of character `k` of an insert is `k`; the tests
//!   check this with non-BMP characters.
//! - **Unicode scalar positions.** `LoroText::insert` and `delete` take
//!   Unicode scalar positions (`loro/src/lib.rs:2923`, `:2940`), the same
//!   unit as `TextOp`.

pub mod diff;
pub mod fixtures;
pub mod fugue;
pub mod history;

use deve_crdt::causal_order;
use deve_crdt::text::VisibleChar;
use deve_model::{OpId, TextEvent, TextOp};
use loro::cursor::Side;
use loro::{ExportMode, Frontiers, ID, LoroDoc, PeerID};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Name of the Loro text container every history writes to.
const TEXT: &str = "text";

/// Why a history could not be replayed in Loro.
#[derive(Debug)]
pub struct LoroDiffError(pub String);

impl fmt::Display for LoroDiffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LoroDiffError {}

fn err(context: &str, e: impl fmt::Debug) -> LoroDiffError {
    LoroDiffError(format!("{context}: {e:?}"))
}

/// The Loro peer of each event: `1 + rank` of its op ID among all events
/// (peer 0 is avoided only for readability; `u64::MAX` is reserved by Loro,
/// `loro-internal/src/loro.rs:263`).
pub fn peer_ids(events: &[TextEvent]) -> BTreeMap<OpId, PeerID> {
    let ids: BTreeSet<OpId> = events.iter().map(|e| e.id).collect();
    ids.into_iter()
        .enumerate()
        .map(|(rank, id)| (id, rank as PeerID + 1))
        .collect()
}

/// For each event, the set of its strict ancestors (by `text_parents`).
/// Expects `order` to be causal.
fn ancestors(order: &[&TextEvent]) -> BTreeMap<OpId, BTreeSet<OpId>> {
    let mut out: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
    for e in order {
        let mut set = BTreeSet::new();
        for p in e.text_parents.iter() {
            set.insert(*p);
            set.extend(out[p].iter().copied());
        }
        out.insert(e.id, set);
    }
    out
}

/// Replays `events` (in any order that has every parent in the set) in Loro,
/// interpreting each event at its own `text_parents` version. Returns
/// Loro's visible characters, mapped back to Deve-Notebook character
/// identities and authors.
///
/// Each event is applied to a fork of the accumulated document at the Loro
/// frontier of the event's parents, under the event's own peer; the new
/// change is then exported and imported into the accumulated document.
pub fn loro_visible(events: &[TextEvent]) -> Result<Vec<VisibleChar>, LoroDiffError> {
    let order = causal_order(events).map_err(|e| err("causal order", e))?;
    let peers = peer_ids(events);
    let anc = ancestors(&order);
    let by_peer: BTreeMap<PeerID, &TextEvent> = order.iter().map(|e| (peers[&e.id], *e)).collect();

    let acc = LoroDoc::new();
    // The Loro ID of the last op of each event: its version's frontier.
    let mut last: BTreeMap<OpId, ID> = BTreeMap::new();
    for e in &order {
        let peer = peers[&e.id];
        // A Deve frontier need not be an antichain; Loro's must be.
        let frontiers: Frontiers = e
            .text_parents
            .iter()
            .filter(|p| {
                !e.text_parents
                    .iter()
                    .any(|q| q != *p && anc[q].contains(*p))
            })
            .map(|p| last[p])
            .collect();
        let fork = if frontiers.is_empty() {
            LoroDoc::new()
        } else {
            acc.fork_at(&frontiers).map_err(|x| err("fork_at", x))?
        };
        fork.set_peer_id(peer).map_err(|x| err("set_peer_id", x))?;
        let text = fork.get_text(TEXT);
        match &e.op {
            TextOp::Insert { pos, text: s } => text.insert(*pos as usize, s),
            TextOp::Delete { pos, len } => text.delete(*pos as usize, *len as usize),
        }
        .map_err(|x| err(&format!("edit of {:?}", e.id), x))?;
        fork.commit();

        let head = fork.oplog_frontiers();
        let id = head
            .as_single()
            .filter(|id| id.peer == peer)
            .ok_or_else(|| err("frontier after one edit", &head))?;
        last.insert(e.id, id);

        let bytes = fork
            .export(ExportMode::updates(&acc.oplog_vv()))
            .map_err(|x| err("export", x))?;
        let status = acc.import(&bytes).map_err(|x| err("import", x))?;
        if status.pending.is_some() {
            return Err(err("import left pending changes", status));
        }
    }

    let text = acc.get_text(TEXT);
    let mut out = Vec::new();
    for (pos, value) in text.to_string().chars().enumerate() {
        let id = text
            .get_cursor(pos, Side::Middle)
            .and_then(|c| c.id)
            .ok_or_else(|| err("no character id at position", pos))?;
        let event = by_peer
            .get(&id.peer)
            .ok_or_else(|| err("unknown peer", id))?;
        let offset = u32::try_from(id.counter).map_err(|x| err("counter", x))?;
        // Sanity check of the mapping: the character must be the one the
        // event inserted at that offset.
        let expected = match &event.op {
            TextOp::Insert { text, .. } => text.chars().nth(offset as usize),
            TextOp::Delete { .. } => None,
        };
        if expected != Some(value) {
            return Err(err(
                "back-mapping mismatch",
                (id, value, expected, event.id),
            ));
        }
        out.push(VisibleChar {
            id: deve_model::CharId {
                op: event.id,
                offset,
            },
            value,
            author: event.author,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{ch, del, ins};

    #[test]
    fn counters_count_unicode_scalars() {
        // a, U+1F600 (outside the BMP: 2 UTF-16 units, 4 UTF-8 bytes), a
        // combining mark, b.
        let events = vec![
            ins(1, 1, &[], 0, "a\u{1F600}\u{301}b"),
            ins(2, 2, &[1], 2, "x"),
        ];
        let got = loro_visible(&events).unwrap();
        let ids: Vec<_> = got.iter().map(|c| c.id).collect();
        assert_eq!(ids, vec![ch(1, 0), ch(1, 1), ch(2, 0), ch(1, 2), ch(1, 3)]);
        assert_eq!(deve_crdt::text::to_string(&got), "a\u{1F600}x\u{301}b");
    }

    #[test]
    fn deletes_use_unicode_scalar_ranges() {
        let events = vec![
            ins(1, 1, &[], 0, "\u{1F44D}\u{1F3FD}ab"),
            del(2, 1, &[1], 1, 2),
        ];
        let got = loro_visible(&events).unwrap();
        assert_eq!(deve_crdt::text::to_string(&got), "\u{1F44D}b");
    }

    #[test]
    fn non_antichain_parents_are_accepted() {
        let events = vec![
            ins(1, 1, &[], 0, "a"),
            ins(2, 1, &[1], 1, "b"),
            ins(3, 2, &[1, 2], 2, "c"),
        ];
        let got = loro_visible(&events).unwrap();
        assert_eq!(deve_crdt::text::to_string(&got), "abc");
    }

    #[test]
    fn concurrent_root_inserts_order_by_op_id() {
        // Same origins (root, end): only the tie-break decides, so Loro's
        // peer order must reproduce ascending op IDs in both directions.
        for (x, y) in [(1, 2), (2, 1)] {
            let events = vec![ins(x, 1, &[], 0, "x"), ins(y, 2, &[], 0, "y")];
            let got = deve_crdt::text::to_string(&loro_visible(&events).unwrap());
            assert_eq!(got, if x < y { "xy" } else { "yx" });
        }
    }

    #[test]
    fn peers_follow_full_id_byte_order() {
        let mut high = ins(0, 1, &[], 0, "H");
        high.id = OpId({
            let mut b = [0u8; 32];
            b[0] = 1;
            b
        });
        let events = vec![high, ins(1, 2, &[], 0, "l")];
        let peers = peer_ids(&events);
        assert_eq!(peers[&OpId::from_u64(1)], 1);
        assert_eq!(peers[&events[0].id], 2);
    }
}
