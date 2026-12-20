//! `doc.edit` in Claude's command oracle (P5-6, step 3), from
//! `docs/work/2-s2.md` §2.1 to §2.3, §2.6 and §2.7, `docs/work/2-s1.md` §3 and
//! `docs/work/2-p5.md` (owner item 3 (d) and (h), 6b), never from the builder.

use super::text_rule::{Cut, Hunk, Reason, Splice};
use super::{Call, Decision, Tree, World, fugue, visible};
use deve_ledger::store::codec::{self, Anchor, BaseConflict, Conflict, Detail, RangeReason};
use deve_ledger::{encode, op_id};
use deve_model::{CharId, Frontier, NodeId, NodeKind, Op, OpId, Payload, Target};
use std::collections::{BTreeMap, BTreeSet};

#[path = "diff_v1.rs"]
#[allow(dead_code)]
pub mod diff_v1;

pub enum Input<'a> {
    Splices(&'a [(u32, u32, &'a str)]),
    Whole {
        text: &'a str,
        d_max: u64,
        w_max: u64,
    },
}

pub struct Edit<'a> {
    pub call: Call<'a>,
    pub doc: NodeId,
    pub merge: bool,
    pub input: Input<'a>,
    /// The longest body a frame may have (G9).
    pub body_limit: usize,
}

/// Maximal ranges of consecutive `C` positions, with merged runs.
fn segments(chars: &[(usize, CharId)]) -> Vec<codec::Segment> {
    let mut out: Vec<codec::Segment> = Vec::new();
    for &(at, c) in chars {
        let at = at as u32;
        match out.last_mut() {
            Some(s) if s.hi == at => {
                s.hi += 1;
                let run = s.runs.last_mut().unwrap();
                if run.op == c.op && run.offset + run.len == c.offset {
                    run.len += 1;
                } else {
                    s.runs.push(run_of(c));
                }
            }
            _ => out.push(codec::Segment {
                lo: at,
                hi: at + 1,
                runs: vec![run_of(c)],
            }),
        }
    }
    out
}

fn run_of(c: CharId) -> codec::Run {
    codec::Run {
        op: c.op,
        offset: c.offset,
        len: 1,
    }
}

fn overlap(r: &super::text_rule::Range) -> codec::Overlap {
    codec::Overlap {
        splice_index: r.splice,
        lo: r.lo as u32,
        hi: r.hi as u32,
        reason: match r.reason {
            Reason::RunBroken => RangeReason::RunBroken,
            Reason::GapBroken => RangeReason::GapBroken,
            Reason::AmbiguousSlide => RangeReason::AmbiguousSlide,
        },
    }
}

fn hunk(h: &Hunk<CharId>, s: &Splice) -> codec::Hunk {
    let left = |c: Option<CharId>| c.map_or(Anchor::Start, Anchor::Char);
    let right = |c: Option<CharId>| c.map_or(Anchor::End, Anchor::Char);
    let mut missing: Vec<codec::Missing> = Vec::new();
    for &(c, l, r) in &h.missing {
        let next = codec::Missing {
            run: run_of(c),
            left: left(l),
            right: right(r),
        };
        match missing.last_mut() {
            Some(m)
                if (m.left, m.right) == (next.left, next.right)
                    && m.run.op == c.op
                    && m.run.offset + m.run.len == c.offset =>
            {
                m.run.len += 1;
            }
            _ => missing.push(next),
        }
    }
    codec::Hunk {
        range: overlap(&h.range),
        splice_lo: s.pos as u32,
        splice_hi: (s.pos + s.len) as u32,
        left: left(h.left),
        right: right(h.right),
        intruding: segments(&h.intruding),
        missing,
        candidate_starts: h.starts.iter().map(|x| *x as u32).collect(),
    }
}

impl World {
    /// The document's ops in `view(set, branch)`.
    pub fn text_view(
        &self,
        set: Option<&BTreeSet<OpId>>,
        branch: deve_model::BranchId,
        doc: NodeId,
    ) -> BTreeMap<OpId, &Op> {
        let in_set = |id: &OpId| set.is_none_or(|s| s.contains(id));
        let of_doc = |op: &Op| matches!(op.target, Target::Doc(d) if d == doc);
        let ops = self.ops.iter();
        ops.filter(|(id, op)| in_set(id) && of_doc(op) && visible(op, branch))
            .map(|(id, op)| (*id, op))
            .collect()
    }

    /// The heads along `parents`.
    pub fn heads(view: &BTreeMap<OpId, &Op>) -> BTreeSet<OpId> {
        let named: BTreeSet<OpId> = view
            .values()
            .flat_map(|o| o.parents.iter())
            .copied()
            .collect();
        view.keys()
            .copied()
            .filter(|id| !named.contains(id))
            .collect()
    }

    /// S2 §2.1's base of a document at the current cut: `heads_L(D ∪ T)`.
    pub fn doc_base(&self, branch: deve_model::BranchId, doc: NodeId) -> BTreeSet<OpId> {
        let mut heads = Self::heads(&self.text_view(None, branch, doc));
        heads.extend(self.tree_heads(branch));
        let below = |h: &OpId| {
            let mut others = heads.iter().filter(|o| *o != h);
            others.any(|o| self.closure_l(*o).contains(h))
        };
        heads.iter().copied().filter(|h| !below(h)).collect()
    }

    /// The document's visible characters in a view.
    pub fn text(view: &BTreeMap<OpId, &Op>) -> Vec<(CharId, char)> {
        let text = fugue::replay(view);
        let shown = text.visible().into_iter();
        shown.map(|c| (c, text.values[&c])).collect()
    }

    /// Where a document stands in a tree: live, or the node that breaks its
    /// path and whether that node is in `TRASH`.
    fn state(tree: &Tree, doc: NodeId) -> Option<(NodeId, bool)> {
        Self::breaker(tree, doc).map(|n| (n, tree.contains_key(&n)))
    }

    /// Tag `0x0010` at the current cut.
    fn conflict(&self, c: &Call<'_>, doc: NodeId, conflict: Conflict) -> Detail {
        let text_heads = Self::heads(&self.text_view(None, c.branch, doc));
        Detail::BaseConflict(BaseConflict {
            doc,
            base: c.base.iter().copied().collect(),
            current: self.doc_base(c.branch, doc).into_iter().collect(),
            text_heads: text_heads.into_iter().collect(),
            tree_heads: self.tree_heads(c.branch).into_iter().collect(),
            conflict,
        })
    }

    /// S2 §2.3's table: why a document that is not live in `C` is refused.
    pub fn document_state(
        &self,
        c: &Call<'_>,
        doc: NodeId,
        tree_b: &Tree,
        tree_c: &Tree,
    ) -> Option<Decision> {
        let refuse = |code, n| {
            let detail = Self::positions(tree_b, tree_c, vec![doc, n]);
            Some(Decision::Refused(code, detail))
        };
        match (Self::state(tree_b, doc), Self::state(tree_c, doc)) {
            (_, None) => None,
            (None, Some((n, true))) => {
                let detail = self.conflict(c, doc, Conflict::MovedToTrash(n));
                Some(Decision::Refused("BaseConflict:MovedToTrash", detail))
            }
            (Some(_), Some((n, true))) => refuse("TargetTrashed", n),
            (_, Some((n, false))) => refuse("TargetUnplaced", n),
        }
    }

    /// `doc.edit`, in owner item 3 (d)'s order.
    /// `normalized` takes the splices after the diff and the slide, if it gets
    /// that far.
    pub fn edit(&self, e: &Edit<'_>, normalized: &mut Option<Vec<Splice>>) -> Decision {
        let c = &e.call;
        let past = match self.admit(c) {
            Ok(past) => past,
            Err(refusal) => return *refusal,
        };
        let view_b = self.tree_view(Some(&past), c.branch);
        let tree_b = Self::replay(&view_b);
        let tree_c = self.tree(c.branch);
        let refuse = |code, nodes: Vec<NodeId>| {
            Decision::Refused(code, Self::positions(&tree_b, &tree_c, nodes))
        };
        if Self::created(&view_b, e.doc) != Some(NodeKind::Doc) {
            return refuse("NodeNotInBase", vec![e.doc]);
        }
        let text_b = self.text_view(Some(&past), c.branch, e.doc);
        let chars: Vec<(CharId, char)> = Self::text(&text_b);

        // The range in B.
        if let Input::Splices(list) = e.input {
            let len = chars.len() as u64;
            if list
                .iter()
                .any(|(p, n, _)| u64::from(*p) + u64::from(*n) > len)
            {
                return Decision::Refused("OutOfRange", Detail::None);
            }
        }

        if let Some(refusal) = self.document_state(c, e.doc, &tree_b, &tree_c) {
            return refusal;
        }
        let text_c = self.text_view(None, c.branch, e.doc);
        let conflict = |conflict| self.conflict(c, e.doc, conflict);

        // The splices: as given without the no-ops, or the diff's hunks with
        // their slides, taken leftmost.
        let splices: Vec<Splice> = match e.input {
            Input::Splices(list) => (0..)
                .zip(list)
                .filter(|(_, (_, n, t))| *n > 0 || !t.is_empty())
                .map(|(i, (p, n, t))| Splice::at(i, *p as usize, *n as usize, t))
                .collect(),
            Input::Whole { text, d_max, w_max } => {
                let old: Vec<char> = chars.iter().map(|(_, x)| *x).collect();
                let new: Vec<char> = text.chars().collect();
                let diff = diff_v1::diff(&old, &new, d_max, w_max);
                let hunks = diff.hunks.iter().zip(&diff.ranges);
                (0..)
                    .zip(hunks)
                    .map(|(i, ((_, n, t), &(lo, hi)))| Splice {
                        starts: (lo, hi),
                        ..Splice::at(i, lo, *n, &t.iter().collect::<String>())
                    })
                    .collect()
            }
        };

        *normalized = Some(splices.clone());

        // The text conflicts.
        let ids: Vec<CharId> = chars.iter().map(|(c, _)| *c).collect();
        let order = fugue::replay(&text_c).order;
        let cut = Cut { b: &ids, c: &order };
        // `--merge` skips the overlap checks, never an ambiguous slide.
        let failing: Vec<Hunk<CharId>> =
            cut.hunks(&splices, |r| !e.merge || r.reason == Reason::AmbiguousSlide);
        if let Some(first) = failing.first() {
            let code = match first.range.reason {
                Reason::RunBroken => "BaseConflict:RunBroken",
                Reason::GapBroken => "BaseConflict:GapBroken",
                Reason::AmbiguousSlide => "BaseConflict:AmbiguousSlide",
            };
            let shown: Vec<CharId> = order.iter().filter(|(_, v)| *v).map(|(c, _)| *c).collect();
            let of = |index: u32| splices.iter().find(|s| s.index == index).unwrap();
            let indexes: BTreeSet<u32> = failing.iter().map(|h| h.range.splice).collect();
            let surviving = |s: &Splice| {
                // A slide splice covers its whole slide range.
                let own = &ids[s.starts.0..s.starts.1 + s.len];
                let mine = shown.iter().copied().enumerate();
                segments(&mine.filter(|(_, c)| own.contains(c)).collect::<Vec<_>>())
            };
            let detail = conflict(Conflict::Ranges {
                splices: indexes
                    .iter()
                    .map(|&index| codec::Splice {
                        index,
                        surviving: surviving(of(index)),
                    })
                    .collect(),
                hunks: failing
                    .iter()
                    .map(|h| hunk(h, of(h.range.splice)))
                    .collect(),
            });
            return Decision::Refused(code, detail);
        }

        let caps = deve_model::Caps::TEXT;
        let grant = match self.select_grant(c.host_key, c.author, c.branch, caps, c.now_ms) {
            Ok(g) => g,
            Err(refusal) => return *refusal,
        };
        if splices.is_empty() {
            return Decision::Plan(Vec::new(), Detail::AlreadyAchieved);
        }
        let built = match self.build(e, grant, Self::heads(&text_b), &cut, &splices) {
            Ok(ops) => ops,
            Err(refusal) => return *refusal,
        };
        let skipped: Vec<_> = splices.iter().flat_map(|s| cut.ranges(s)).collect();
        let detail = if skipped.is_empty() {
            Detail::None
        } else {
            Detail::Overlaps(skipped.iter().map(overlap).collect())
        };
        Decision::Plan(built, detail)
    }

    /// The ops in build order: the splices from the last to the first, a
    /// replace's `Delete` before its `Insert`, an insert as D50's chain.
    fn build(
        &self,
        e: &Edit<'_>,
        grant: OpId,
        heads: BTreeSet<OpId>,
        cut: &Cut<'_, CharId>,
        splices: &[Splice],
    ) -> Result<Vec<Op>, Box<Decision>> {
        let target = Target::Doc(e.doc);
        let mut world = World {
            ops: self.ops.clone(),
            ..World::default()
        };
        let mut built = Vec::new();
        let witnesses: BTreeSet<OpId> = [grant, OpId(e.doc.0)].into();
        let op = |world: &World, parents: &Frontier, payload| {
            let auth_deps = world.auth_deps(parents, &witnesses);
            World::op(&e.call, target, grant, parents.clone(), auth_deps, payload)
        };
        let fits = |op: &Op| World::fits(op, e.body_limit).is_none();
        let too_wide = |op: &Op| Box::new(World::fits(op, e.body_limit).unwrap());
        let mut add = |world: &mut World, op: Op| {
            let id = op_id(&encode(&op));
            world.insert(id, op.clone());
            built.push(op);
            id
        };
        let mut heads: Frontier = heads.into_iter().collect();
        for s in splices.iter().rev() {
            let mut next = BTreeSet::new();
            if s.len > 0 {
                let payload = Payload::Delete {
                    pos: s.pos as u32,
                    len: s.len as u32,
                };
                let delete = op(&world, &heads, payload);
                if !fits(&delete) {
                    return Err(too_wide(&delete));
                }
                next.insert(add(&mut world, delete));
            }
            // Under `--merge` with no clean gap, the old left one.
            let mut at = cut.gap(s).unwrap_or(s.pos) as u32;
            let mut rest: Vec<char> = s.text.chars().collect();
            let mut parents = heads.clone();
            let mut last = None;
            while !rest.is_empty() {
                let chunk = |n: usize| {
                    let payload = Payload::Insert {
                        pos: at,
                        text: rest[..n].iter().collect(),
                    };
                    op(&world, &parents, payload)
                };
                let Some(n) = (1..=rest.len()).rev().find(|&n| fits(&chunk(n))) else {
                    return Err(too_wide(&chunk(1)));
                };
                let insert = chunk(n);
                let id = add(&mut world, insert);
                rest.drain(..n);
                at += n as u32;
                parents = [id].into();
                last = Some(id);
            }
            next.extend(last);
            heads = next.into_iter().collect();
        }
        Ok(built)
    }
}
