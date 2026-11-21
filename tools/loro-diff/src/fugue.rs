//! A plain-Fugue interpreter, used only to classify Loro's differences.
//!
//! It is [F] Algorithm 1 (Weidner and Kleppmann, arXiv 2305.00583v3, p. 5)
//! without the FugueMax change of §5.3 item 2: right siblings are ordered
//! by ascending `CharId`, like left siblings, instead of by right origin in
//! reverse list order. Everything else follows `docs/work/1a-semantics.md`
//! §2 (version view, origins counted with tombstones, multi-character
//! inserts as a chain of right children). It is written for obviousness;
//! the tests check it against the FugueMax fixtures where the two agree,
//! and on the two fixtures that tell them apart.

use deve_crdt::causal_order;
use deve_crdt::text::VisibleChar;
use deve_model::{ActorId, CharId, OpId, TextEvent, TextOp};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Node {
    Root,
    Char(CharId),
}

struct Char {
    value: char,
    author: ActorId,
}

#[derive(Default)]
struct Tree {
    chars: BTreeMap<CharId, Char>,
    // Children sorted by CharId (BTreeSet order) on both sides.
    left: BTreeMap<Node, BTreeSet<CharId>>,
    right: BTreeMap<Node, BTreeSet<CharId>>,
}

impl Tree {
    /// In-order traversal of the characters whose op is in `version`,
    /// tombstones included.
    fn traverse(&self, version: &BTreeSet<OpId>) -> Vec<CharId> {
        fn walk(t: &Tree, n: Node, v: &BTreeSet<OpId>, out: &mut Vec<CharId>) {
            let kids = |m: &BTreeMap<Node, BTreeSet<CharId>>| -> Vec<CharId> {
                m.get(&n)
                    .into_iter()
                    .flatten()
                    .filter(|c| v.contains(&c.op))
                    .copied()
                    .collect()
            };
            for c in kids(&t.left) {
                walk(t, Node::Char(c), v, out);
            }
            if let Node::Char(c) = n {
                out.push(c);
            }
            for c in kids(&t.right) {
                walk(t, Node::Char(c), v, out);
            }
        }
        let mut out = Vec::new();
        walk(self, Node::Root, version, &mut out);
        out
    }

    fn has_right_child_in(&self, n: Node, version: &BTreeSet<OpId>) -> bool {
        self.right
            .get(&n)
            .is_some_and(|s| s.iter().any(|c| version.contains(&c.op)))
    }
}

/// Plain-Fugue visible characters of `events`. Panics on an invalid
/// history (positions are assumed valid; the FugueMax reference validates
/// them first).
pub fn fugue_visible(events: &[TextEvent]) -> Vec<VisibleChar> {
    let order = causal_order(events).expect("valid history");
    let mut tree = Tree::default();
    let mut closure: BTreeMap<OpId, BTreeSet<OpId>> = BTreeMap::new();
    let mut deletes: BTreeMap<OpId, Vec<CharId>> = BTreeMap::new();

    let visible = |tree: &Tree, deletes: &BTreeMap<OpId, Vec<CharId>>, v: &BTreeSet<OpId>| {
        let dead: BTreeSet<CharId> = deletes
            .iter()
            .filter(|(op, _)| v.contains(*op))
            .flat_map(|(_, t)| t.iter().copied())
            .collect();
        tree.traverse(v)
            .into_iter()
            .filter(|c| !dead.contains(c))
            .collect::<Vec<_>>()
    };

    for e in order {
        let v: BTreeSet<OpId> = e
            .text_parents
            .iter()
            .flat_map(|p| closure[p].iter().copied())
            .collect();
        let vis = visible(&tree, &deletes, &v);
        match &e.op {
            TextOp::Insert { pos, text } => {
                let pos = *pos as usize;
                let left_origin = if pos == 0 {
                    Node::Root
                } else {
                    Node::Char(vis[pos - 1])
                };
                let all = tree.traverse(&v);
                let right_origin = match left_origin {
                    Node::Root => all.first().copied(),
                    Node::Char(l) => {
                        let i = all.iter().position(|c| *c == l).expect("left origin");
                        all.get(i + 1).copied()
                    }
                };
                let mut parent = left_origin;
                for (k, value) in text.chars().enumerate() {
                    let id = CharId {
                        op: e.id,
                        offset: k as u32,
                    };
                    let side_right = k > 0 || !tree.has_right_child_in(left_origin, &v);
                    if side_right {
                        tree.right.entry(parent).or_default().insert(id);
                    } else {
                        let r = right_origin.expect("a right child implies a next node");
                        tree.left.entry(Node::Char(r)).or_default().insert(id);
                    }
                    tree.chars.insert(
                        id,
                        Char {
                            value,
                            author: e.author,
                        },
                    );
                    parent = Node::Char(id);
                }
            }
            TextOp::Delete { pos, len } => {
                let (pos, len) = (*pos as usize, *len as usize);
                deletes.insert(e.id, vis[pos..pos + len].to_vec());
            }
        }
        let mut own = v;
        own.insert(e.id);
        closure.insert(e.id, own);
    }

    let all: BTreeSet<OpId> = closure.keys().copied().collect();
    visible(&tree, &deletes, &all)
        .into_iter()
        .map(|id| VisibleChar {
            id,
            value: tree.chars[&id].value,
            author: tree.chars[&id].author,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{fixtures, probes};
    use deve_crdt::text::to_string;

    /// The fixtures that distinguish FugueMax from plain Fugue, with the
    /// plain-Fugue text their comments give.
    const DISTINGUISHING: [(&str, &str); 2] = [
        (
            "[F] Fig. 7 with Y's id below X's: FugueMax still gives AXYBC",
            "AYXBC",
        ),
        (
            "probe: `end` sorts after every character, y's id below x's: axyb",
            "ayxb",
        ),
    ];

    #[test]
    fn plain_fugue_matches_fugue_max_except_on_the_distinguishing_fixtures() {
        for f in fixtures().into_iter().chain(probes()) {
            let got = to_string(&fugue_visible(&f.events));
            let expected = DISTINGUISHING
                .iter()
                .find(|(n, _)| *n == f.name)
                .map_or(f.text, |(_, t)| t);
            assert_eq!(got, expected, "{}", f.name);
        }
    }
}
