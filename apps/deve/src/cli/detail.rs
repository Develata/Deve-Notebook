//! A receipt's detail, decoded: S1 §3's fields by their names for programs, and its lines
//! for people (P7, "Output, exit codes and waiting").

use super::{
    output::{Json, Object, line},
    path,
};
use crate::session::spelled;
use deve_ledger::store::codec::{
    Anchor, BaseConflict, Conflict, Detail, Hunk, Overlap, Position, RangeReason, Run, Segment,
    SigningReason,
};
use deve_model::{Target, json::Encode};

/// The most ranges of a conflict that people get.
const RANGES: usize = 20;

/// The detail for programs, unless there is none.
pub fn json(detail: &Detail) -> Option<Json> {
    let object = Object::new();
    let object = match detail {
        Detail::None => return None,
        Detail::AlreadyAchieved => object.put("already_achieved", &true),
        Detail::Created(node) => object.put("node", node),
        Detail::VisibleChanged(dags) => object.put(
            "visible_changed",
            &list(dags, |(target, changed)| {
                Object::new()
                    .put("dag", &dag(*target))
                    .put("changed", changed)
            }),
        ),
        Detail::Overlaps(overlaps) => object.put("overlaps", &list(overlaps, overlap)),
        Detail::BaseConflict(conflict) => base_conflict(object, conflict),
        Detail::BaseNotRepresentable {
            dag: target,
            exact_parent_count,
            required_bytes,
            limit,
        } => object
            .put("dag", &dag(*target))
            .put("exact_parent_count", exact_parent_count)
            .put("required_bytes", required_bytes)
            .put("limit", limit),
        Detail::TreePositions(nodes) => object.put(
            "nodes",
            &list(nodes, |at| {
                Object::new()
                    .put("node", &at.node)
                    .put("position_B", &at.base.as_ref().map(position))
                    .put("position_C", &at.current.as_ref().map(position))
            }),
        ),
        Detail::SigningRefused { reason, candidates } => {
            object.put("reason", signing(*reason)).put(
                "candidates",
                &list(candidates, |candidate| {
                    Object::new()
                        .put("grant", &candidate.grant)
                        .put("expires_at", &candidate.expires_at)
                        .put("revocations", &candidate.revocations)
                }),
            )
        }
    };
    Some(object.value())
}

fn list<T>(items: &[T], object: impl Fn(&T) -> Object) -> Vec<Json> {
    items.iter().map(|item| object(item).value()).collect()
}

/// As the wire writes a scope.
fn dag(target: Target) -> Json {
    match target {
        Target::Repository => Json("repository".to_json()),
        Target::Tree => Json("tree".to_json()),
        Target::Doc(doc) => Object::new().put("doc", &doc).value(),
    }
}

fn range(lo: u32, hi: u32) -> Vec<u32> {
    vec![lo, hi]
}

pub(super) fn reason(reason: RangeReason) -> &'static str {
    match reason {
        RangeReason::RunBroken => "RunBroken",
        RangeReason::GapBroken => "GapBroken",
        RangeReason::AmbiguousSlide => "AmbiguousSlide",
    }
}

fn signing(reason: SigningReason) -> &'static str {
    match reason {
        SigningReason::Revoked => "Revoked",
        SigningReason::LeaseExpired => "LeaseExpired",
        SigningReason::NoGrant => "NoGrant",
    }
}

fn overlap(overlap: &Overlap) -> Object {
    Object::new()
        .put("splice_index", &overlap.splice_index)
        .put("range", &range(overlap.lo, overlap.hi))
        .put("reason", reason(overlap.reason))
}

fn position(position: &Position) -> Json {
    Object::new()
        .put("parent", &position.parent)
        .put("name", position.name.as_str())
        .value()
}

fn base_conflict(object: Object, conflict: &BaseConflict) -> Object {
    let object = object
        .put("doc", &conflict.doc)
        .put("B", &conflict.base)
        .put("C", &conflict.current)
        .put("text_heads_C", &conflict.text_heads)
        .put("tree_heads_C", &conflict.tree_heads);
    match &conflict.conflict {
        Conflict::MovedToTrash(node) => object.put("moved_to_trash", node),
        Conflict::Ranges { splices, hunks } => object
            .put(
                "surviving_C",
                &list(splices, |splice| {
                    Object::new()
                        .put("splice_index", &splice.index)
                        .put("segments", &list(&splice.surviving, segment))
                }),
            )
            .put("hunks", &list(hunks, hunk)),
    }
}

fn hunk(hunk: &Hunk) -> Object {
    overlap(&hunk.range)
        .put("splice_range", &range(hunk.splice_lo, hunk.splice_hi))
        .put("left", &anchor(hunk.left))
        .put("right", &anchor(hunk.right))
        .put("intruding_C", &list(&hunk.intruding, segment))
        .put(
            "missing",
            &list(&hunk.missing, |missing| {
                Object::new()
                    .put("run", &run(&missing.run).value())
                    .put("left", &anchor(missing.left))
                    .put("right", &anchor(missing.right))
            }),
        )
        .put("candidate_starts", &hunk.candidate_starts)
}

fn segment(segment: &Segment) -> Object {
    Object::new()
        .put("range", &range(segment.lo, segment.hi))
        .put("runs", &list(&segment.runs, run))
}

fn run(run: &Run) -> Object {
    Object::new()
        .put("op", &run.op)
        .put("offset", &run.offset)
        .put("len", &run.len)
}

fn anchor(anchor: Anchor) -> Json {
    match anchor {
        Anchor::Start => Json("start".to_json()),
        Anchor::End => Json("end".to_json()),
        Anchor::Char(id) => Object::new()
            .put("op", &id.op)
            .put("offset", &id.offset)
            .value(),
    }
}

/// The detail for people, a line for each part of it.
pub fn lines(detail: &Detail) -> Vec<String> {
    let ranges = |ranges: Vec<&Overlap>| {
        let mut lines: Vec<_> = ranges
            .iter()
            .take(RANGES)
            .map(|at| {
                format!(
                    "splice {} at [{}, {}): {}",
                    at.splice_index,
                    at.lo,
                    at.hi,
                    reason(at.reason)
                )
            })
            .collect();
        if ranges.len() > RANGES {
            lines.push(format!("and {} more", ranges.len() - RANGES));
        }
        lines
    };
    match detail {
        Detail::None => Vec::new(),
        Detail::AlreadyAchieved => vec!["it was so already: nothing was written".to_owned()],
        Detail::Created(node) => vec![format!("node {}", spelled(node))],
        Detail::VisibleChanged(dags) => dags
            .iter()
            .map(|(target, changed)| {
                let what = match target {
                    Target::Repository => "the repository".to_owned(),
                    Target::Tree => "the tree".to_owned(),
                    Target::Doc(doc) => format!("doc {}", spelled(doc)),
                };
                match changed {
                    true => format!("{what} changed"),
                    false => format!("{what} looks as before"),
                }
            })
            .collect(),
        Detail::Overlaps(overlaps) => ranges(overlaps.iter().collect()),
        Detail::BaseConflict(conflict) => match &conflict.conflict {
            Conflict::MovedToTrash(node) => vec![format!("{} is in the trash", spelled(node))],
            Conflict::Ranges { hunks, .. } => {
                ranges(hunks.iter().map(|hunk| &hunk.range).collect())
            }
        },
        Detail::BaseNotRepresentable {
            required_bytes,
            limit,
            ..
        } => vec![format!(
            "the base takes {required_bytes} bytes of {limit}: start from a newer version"
        )],
        Detail::TreePositions(nodes) => nodes
            .iter()
            .map(|at| {
                let place = |position: &Option<Position>| match position {
                    Some(at) => {
                        let name = path::printed([at.name.as_str()]);
                        format!("{} in {}", line(&name[1..]), spelled(&at.parent))
                    }
                    None => "nowhere".to_owned(),
                };
                format!(
                    "node {}: at the base {}, now {}",
                    spelled(&at.node),
                    place(&at.base),
                    place(&at.current)
                )
            })
            .collect(),
        Detail::SigningRefused { reason, candidates } => {
            let mut lines = vec![match reason {
                SigningReason::Revoked => "this device's grant was revoked".to_owned(),
                SigningReason::LeaseExpired => "this device's grant has expired".to_owned(),
                SigningReason::NoGrant => "no grant lets this device do it".to_owned(),
            }];
            let named = candidates.iter().take(RANGES);
            lines.extend(named.map(|candidate| format!("grant {}", spelled(&candidate.grant))));
            lines
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_ledger::store::codec::{Candidate, Missing, Splice, TreePositions, encode_detail};
    use deve_model::{CharId, NodeId, OpId};
    use serde_json::{Value, json};

    fn id(n: u8) -> String {
        format!("{n:02x}").repeat(32)
    }

    fn op(n: u8) -> OpId {
        OpId([n; 32])
    }

    fn node(n: u8) -> NodeId {
        NodeId([n; 32])
    }

    fn conflict(hunks: usize) -> Detail {
        let run = Run {
            op: op(7),
            offset: 1,
            len: 2,
        };
        let hunk = |n: u32| Hunk {
            range: Overlap {
                splice_index: 0,
                lo: n,
                hi: n + 1,
                reason: RangeReason::RunBroken,
            },
            splice_lo: 0,
            splice_hi: 9,
            left: Anchor::Start,
            right: Anchor::Char(CharId {
                op: op(8),
                offset: 3,
            }),
            intruding: vec![Segment {
                lo: 3,
                hi: 5,
                runs: vec![run],
            }],
            missing: vec![Missing {
                run,
                left: Anchor::Start,
                right: Anchor::End,
            }],
            candidate_starts: vec![1, 2],
        };
        Detail::BaseConflict(BaseConflict {
            doc: node(1),
            base: vec![op(2)],
            current: vec![op(3), op(4)],
            text_heads: vec![op(3)],
            tree_heads: vec![op(4)],
            conflict: Conflict::Ranges {
                splices: vec![Splice {
                    index: 0,
                    surviving: vec![],
                }],
                hunks: (0..hunks as u32).map(hunk).collect(),
            },
        })
    }

    /// Every kind of detail with S1 §3's fields, and each is one that a host can send.
    #[test]
    fn every_detail_has_its_fields_by_name() {
        let run = json!({"op": id(7), "offset": 1, "len": 2});
        let cases = [
            (Detail::AlreadyAchieved, json!({"already_achieved": true})),
            (Detail::Created(node(1)), json!({"node": id(1)})),
            (
                Detail::VisibleChanged(vec![(Target::Tree, true), (Target::Doc(node(2)), false)]),
                json!({"visible_changed": [
                    {"dag": "tree", "changed": true},
                    {"dag": {"doc": id(2)}, "changed": false}
                ]}),
            ),
            (
                Detail::Overlaps(vec![Overlap {
                    splice_index: 1,
                    lo: 2,
                    hi: 2,
                    reason: RangeReason::GapBroken,
                }]),
                json!({"overlaps": [{"splice_index": 1, "range": [2, 2], "reason": "GapBroken"}]}),
            ),
            (
                conflict(1),
                json!({
                    "doc": id(1), "B": [id(2)], "C": [id(3), id(4)],
                    "text_heads_C": [id(3)], "tree_heads_C": [id(4)],
                    "surviving_C": [{"splice_index": 0, "segments": []}],
                    "hunks": [{
                        "splice_index": 0, "range": [0, 1], "reason": "RunBroken",
                        "splice_range": [0, 9], "left": "start", "right": {"op": id(8), "offset": 3},
                        "intruding_C": [{"range": [3, 5], "runs": [run]}],
                        "missing": [{"run": run, "left": "start", "right": "end"}],
                        "candidate_starts": [1, 2]
                    }]
                }),
            ),
            (
                Detail::BaseNotRepresentable {
                    dag: Target::Repository,
                    exact_parent_count: 1 << 40,
                    required_bytes: 9,
                    limit: 8,
                },
                json!({"dag": "repository", "exact_parent_count": "1099511627776",
                       "required_bytes": "9", "limit": "8"}),
            ),
            (
                Detail::TreePositions(vec![TreePositions {
                    node: node(1),
                    base: None,
                    current: Some(Position {
                        parent: node(2),
                        name: "a\n".to_owned(),
                    }),
                }]),
                json!({"nodes": [{"node": id(1), "position_C": {"parent": id(2), "name": "a\n"}}]}),
            ),
            (
                Detail::SigningRefused {
                    reason: SigningReason::LeaseExpired,
                    candidates: vec![Candidate {
                        grant: op(1),
                        expires_at: Some(5),
                        revocations: vec![],
                    }],
                },
                json!({"reason": "LeaseExpired",
                       "candidates": [{"grant": id(1), "expires_at": "5", "revocations": []}]}),
            ),
        ];
        for (detail, expected) in cases {
            let shown: Value = serde_json::from_str(&json(&detail).unwrap().to_json()).unwrap();
            assert_eq!(shown, expected);
            assert!(encode_detail(&detail).is_ok(), "{detail:?}");
            let lines = lines(&detail);
            assert!(!lines.is_empty() && lines.iter().all(|line| !line.contains('\n')));
        }
        assert!(json(&Detail::None).is_none() && lines(&Detail::None).is_empty());
    }

    #[test]
    fn people_get_at_most_twenty_ranges() {
        assert_eq!(lines(&conflict(20)).len(), 20);
        let many = lines(&conflict(25));
        assert_eq!(many.len(), 21);
        assert_eq!(many[0], "splice 0 at [0, 1): RunBroken");
        assert_eq!(many[20], "and 5 more");
    }
}
