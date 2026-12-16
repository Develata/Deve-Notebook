//! Typed detail values and hunks (S1 §3 and errata U7–U14).

use super::super::bytes::{self, Reader};
use super::{Result, bad};
use crate::wire::Writer;
use deve_model::{CharId, NodeId, OpId, Target};

#[derive(Clone, Debug, Eq, PartialEq)]
/// The typed body selected by a request record's detail tag.
pub enum Detail {
    /// No additional detail.
    None,
    /// A command with zero ops because its result was already achieved.
    AlreadyAchieved,
    /// A created document or directory.
    Created(NodeId),
    /// Per-DAG effect of a control command.
    VisibleChanged(Vec<(Target, bool)>),
    /// Ranges reported by a successful merge.
    Overlaps(Vec<Overlap>),
    /// Conflict reported by an edit at a stale base.
    BaseConflict(BaseConflict),
    /// Exact parent frontier exceeds the representable body size.
    BaseNotRepresentable {
        /// DAG of the rejected edit.
        dag: Target,
        /// Number of parents required.
        exact_parent_count: u64,
        /// Size required by that representation.
        required_bytes: u64,
        /// Maximum representable size.
        limit: u64,
    },
    /// Base and current positions of the nodes named by a tree refusal.
    TreePositions(Vec<TreePositions>),
    /// Grant diagnostics for a signing or alias authorization refusal.
    SigningRefused {
        /// The first applicable refusal.
        reason: SigningReason,
        /// The grants considered during authorization.
        candidates: Vec<Candidate>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[repr(u8)]
/// The failure of a range in the base document.
pub enum RangeReason {
    /// Targets disappeared or a run was interrupted.
    RunBroken = 1,
    /// Adjacent neighbours in the base are separated in the current view.
    GapBroken = 2,
    /// Several equivalent placements differ in the current view.
    AmbiguousSlide = 3,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
/// A failing range in base scalar coordinates.
pub struct Overlap {
    /// Index of the input splice.
    pub splice_index: u32,
    /// Start of the range.
    pub lo: u32,
    /// Exclusive end, equal to the start for a gap.
    pub hi: u32,
    /// Why this range failed.
    pub reason: RangeReason,
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// Frontiers and diagnostics of a stale-base conflict.
pub struct BaseConflict {
    /// Document that the request names.
    pub doc: NodeId,
    /// Requested base frontier.
    pub base: Vec<OpId>,
    /// Current frontier at judgment.
    pub current: Vec<OpId>,
    /// Current text heads.
    pub text_heads: Vec<OpId>,
    /// Current tree heads.
    pub tree_heads: Vec<OpId>,
    /// Reason-specific detail.
    pub conflict: Conflict,
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// Reason-specific fields of a base conflict.
pub enum Conflict {
    /// Text conflict.
    Ranges {
        /// The surviving segments of each failing splice.
        splices: Vec<Splice>,
        /// One diagnostic per failing range.
        hunks: Vec<Hunk>,
    },
    /// The node on the document's path that moved to trash.
    MovedToTrash(NodeId),
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// The surviving characters of one failing splice.
pub struct Splice {
    /// Index of the input splice.
    pub index: u32,
    /// Target characters still present in the current view.
    pub surviving: Vec<Segment>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// Detailed evidence for one failing range.
pub struct Hunk {
    /// Failing range and its reason.
    pub range: Overlap,
    /// Start of the splice's own range in the base.
    pub splice_lo: u32,
    /// Exclusive end of the splice's own range in the base.
    pub splice_hi: u32,
    /// Nearest surviving left neighbour.
    pub left: Anchor,
    /// Nearest surviving right neighbour.
    pub right: Anchor,
    /// New characters between the anchors in the current view.
    pub intruding: Vec<Segment>,
    /// Characters of the range that disappeared.
    pub missing: Vec<Missing>,
    /// Candidate starts when a splice's slide is ambiguous.
    pub candidate_starts: Vec<u32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// One side of a range, identified by a character or a sentinel.
pub enum Anchor {
    /// Beginning of the document.
    Start,
    /// A stable character ID.
    Char(CharId),
    /// End of the document.
    End,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// Consecutive character offsets of one insertion.
pub struct Run {
    /// ID of the insertion.
    pub op: OpId,
    /// Offset of the first scalar in the insertion.
    pub offset: u32,
    /// Number of scalars.
    pub len: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// A contiguous range of current positions and its character IDs.
pub struct Segment {
    /// Start of the range in the current document.
    pub lo: u32,
    /// Exclusive end of the range in the current document.
    pub hi: u32,
    /// IDs in current document order.
    pub runs: Vec<Run>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// Missing IDs in base order, with their surviving neighbours.
pub struct Missing {
    /// The run of missing character IDs.
    pub run: Run,
    /// Surviving left neighbour.
    pub left: Anchor,
    /// Surviving right neighbour.
    pub right: Anchor,
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// A node's placement in a tree view.
pub struct Position {
    /// The parent directory or reserved node.
    pub parent: NodeId,
    /// The name under that parent.
    pub name: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// Placements of a named node in the two tree views.
pub struct TreePositions {
    /// Node identified by the refusal.
    pub node: NodeId,
    /// Placement at the requested base.
    pub base: Option<Position>,
    /// Placement at judgment.
    pub current: Option<Position>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
/// Dominant rule excluding the near-candidate grants.
pub enum SigningReason {
    /// At least one candidate is revoked.
    Revoked = 1,
    /// A qualifying lease expired.
    LeaseExpired = 2,
    /// No grant met the authorization requirements.
    NoGrant = 3,
}

#[derive(Clone, Debug, Eq, PartialEq)]
/// Grant diagnostic recorded at the time of a signing refusal.
pub struct Candidate {
    /// Grant's admitted OpId.
    pub grant: OpId,
    /// Lease expiry in Unix seconds, absent for a zero term.
    pub expires_at: Option<u64>,
    /// The grant's admitted revocations.
    pub revocations: Vec<OpId>,
}

/// Encodes the detail body, without the page version byte.
pub fn encode_detail(detail: &Detail) -> Result<(u16, Vec<u8>)> {
    let mut w = Writer::with_capacity(0);
    let tag = emit_detail(detail, |bytes| w.bytes(bytes))?;
    Ok((tag, w.finish()))
}

trait DetailBytes {
    fn bytes(&mut self, bytes: &[u8]);

    fn u8(&mut self, value: u8) {
        self.bytes(&[value]);
    }

    fn u32(&mut self, value: u32) {
        self.bytes(&value.to_be_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.bytes(&value.to_be_bytes());
    }
}

impl<F: FnMut(&[u8])> DetailBytes for F {
    fn bytes(&mut self, bytes: &[u8]) {
        self(bytes);
    }
}

pub(super) fn emit_detail(detail: &Detail, mut w: impl FnMut(&[u8])) -> Result<u16> {
    let tag = match detail {
        Detail::None => 0,
        Detail::AlreadyAchieved => 1,
        Detail::Created(node) => {
            w.bytes(&node.0);
            2
        }
        Detail::VisibleChanged(dags) => {
            let dags = sorted(dags, |d| bytes::dag(d.0))?;
            w.u64(dags.len() as u64);
            for &(target, changed) in dags {
                w.bytes(&bytes::dag(target));
                w.u8(u8::from(changed));
            }
            3
        }
        Detail::Overlaps(ranges) => {
            let ranges = sorted(ranges, |r| *r)?;
            if ranges.is_empty() {
                return Err(bad("empty overlaps"));
            }
            w.u64(ranges.len() as u64);
            for r in ranges {
                check_range(*r)?;
                if r.reason == RangeReason::AmbiguousSlide {
                    return Err(bad("overlap reason"));
                }
                w.u32(r.splice_index);
                w.u32(r.lo);
                w.u32(r.hi);
                w.u8(r.reason as u8);
            }
            4
        }
        Detail::BaseConflict(c) => {
            write_conflict(&mut w, c)?;
            0x10
        }
        Detail::BaseNotRepresentable {
            dag,
            exact_parent_count,
            required_bytes,
            limit,
        } => {
            w.bytes(&bytes::dag(*dag));
            w.u64(*exact_parent_count);
            w.u64(*required_bytes);
            w.u64(*limit);
            0x11
        }
        Detail::TreePositions(nodes) => {
            let nodes = sorted(nodes, |n| n.node)?;
            w.u64(nodes.len() as u64);
            for n in nodes {
                w.bytes(&n.node.0);
                write_position(&mut w, n.base.as_ref())?;
                write_position(&mut w, n.current.as_ref())?;
            }
            0x12
        }
        Detail::SigningRefused { reason, candidates } => {
            let candidates = sorted(candidates, |c| c.grant)?;
            w.u8(*reason as u8);
            w.u64(candidates.len() as u64);
            for c in candidates {
                w.bytes(&c.grant.0);
                let expiry = c.expires_at.filter(|t| *t != 0);
                w.u8(u8::from(expiry.is_some()));
                if let Some(expiry) = expiry {
                    w.u64(expiry);
                }
                write_ids(&mut w, &c.revocations)?;
            }
            0x13
        }
    };
    Ok(tag)
}

/// Decodes one complete detail and rejects noncanonical bytes.
pub fn decode_detail(tag: u16, value: &[u8]) -> Result<Detail> {
    let mut r = Reader::new(value);
    let detail = match tag {
        0 => Detail::None,
        1 => Detail::AlreadyAchieved,
        2 => Detail::Created(NodeId(r.array()?)),
        3 => Detail::VisibleChanged(seq(&mut r, 34, |r| {
            Ok((bytes::target(r.array()?)?, r.flag()?))
        })?),
        4 => Detail::Overlaps(seq(&mut r, 13, |r| {
            Ok(Overlap {
                splice_index: r.u32()?,
                lo: r.u32()?,
                hi: r.u32()?,
                reason: read_reason(r)?,
            })
        })?),
        0x10 => Detail::BaseConflict(read_conflict(&mut r)?),
        0x11 => Detail::BaseNotRepresentable {
            dag: bytes::target(r.array()?)?,
            exact_parent_count: r.u64()?,
            required_bytes: r.u64()?,
            limit: r.u64()?,
        },
        0x12 => Detail::TreePositions(seq(&mut r, 34, |r| {
            Ok(TreePositions {
                node: NodeId(r.array()?),
                base: r.option(read_position)?,
                current: r.option(read_position)?,
            })
        })?),
        0x13 => {
            let reason = match r.u8()? {
                1 => SigningReason::Revoked,
                2 => SigningReason::LeaseExpired,
                3 => SigningReason::NoGrant,
                _ => return Err(bad("signing reason")),
            };
            let candidates = seq(&mut r, 41, |r| {
                Ok(Candidate {
                    grant: OpId(r.array()?),
                    expires_at: r.option(Reader::u64)?,
                    revocations: read_ids(r)?,
                })
            })?;
            Detail::SigningRefused { reason, candidates }
        }
        _ => return Err(bad("detail tag")),
    };
    r.finish()?;
    if encode_detail(&detail)?.1 != value {
        return Err(bad("noncanonical detail"));
    }
    Ok(detail)
}

// Sort by the spec's raw-byte or numeric key. A repeated key can only
// describe one value, so conflicting duplicates are errors.
fn sorted<T: Eq, K: Ord + Copy>(values: &[T], key: impl Fn(&T) -> K) -> Result<Vec<&T>> {
    let mut sorted: Vec<_> = values.iter().collect();
    sorted.sort_unstable_by_key(|v| key(v));
    if sorted
        .windows(2)
        .any(|w| key(w[0]) == key(w[1]) && w[0] != w[1])
    {
        return Err(bad("conflicting detail entries"));
    }
    sorted.dedup();
    Ok(sorted)
}

fn seq<T>(
    r: &mut Reader<'_>,
    width: usize,
    read: impl Fn(&mut Reader<'_>) -> Result<T>,
) -> Result<Vec<T>> {
    let n = r.u64()?;
    let count = r.count(n, width)?;
    (0..count).map(|_| read(r)).collect()
}

fn write_ids(w: &mut impl DetailBytes, ids: &[OpId]) -> Result<()> {
    let ids = sorted(ids, |id| *id)?;
    w.u64(ids.len() as u64);
    for id in ids {
        w.bytes(&id.0);
    }
    Ok(())
}

fn read_ids(r: &mut Reader<'_>) -> Result<Vec<OpId>> {
    seq(r, 32, |r| Ok(OpId(r.array()?)))
}

fn write_position(w: &mut impl DetailBytes, position: Option<&Position>) -> Result<()> {
    w.u8(u8::from(position.is_some()));
    if let Some(p) = position {
        if p.name.len() > u32::MAX as usize {
            return Err(bad("position name"));
        }
        w.bytes(&p.parent.0);
        w.u32(p.name.len() as u32);
        w.bytes(p.name.as_bytes());
    }
    Ok(())
}

fn read_position(r: &mut Reader<'_>) -> Result<Position> {
    Ok(Position {
        parent: NodeId(r.array()?),
        name: r.str()?.to_owned(),
    })
}

fn write_conflict(w: &mut impl DetailBytes, c: &BaseConflict) -> Result<()> {
    w.bytes(&c.doc.0);
    for ids in [&c.base, &c.current, &c.text_heads, &c.tree_heads] {
        write_ids(w, ids)?;
    }
    match &c.conflict {
        Conflict::Ranges { splices, hunks } => {
            w.u8(1);
            let splices = sorted(splices, |s| s.index)?;
            w.u64(splices.len() as u64);
            for s in splices {
                w.u32(s.index);
                write_segments(w, &s.surviving)?;
            }
            let hunks = sorted(hunks, |h| h.range)?;
            w.u64(hunks.len() as u64);
            for h in hunks {
                write_hunk(w, h)?;
            }
        }
        Conflict::MovedToTrash(node) => {
            w.u8(2);
            w.bytes(&node.0);
        }
    }
    Ok(())
}

fn read_conflict(r: &mut Reader<'_>) -> Result<BaseConflict> {
    let doc = NodeId(r.array()?);
    let base = read_ids(r)?;
    let current = read_ids(r)?;
    let text_heads = read_ids(r)?;
    let tree_heads = read_ids(r)?;
    let conflict = match r.u8()? {
        1 => Conflict::Ranges {
            splices: seq(r, 12, |r| {
                Ok(Splice {
                    index: r.u32()?,
                    surviving: read_segments(r)?,
                })
            })?,
            hunks: seq(r, 47, read_hunk)?,
        },
        2 => Conflict::MovedToTrash(NodeId(r.array()?)),
        _ => return Err(bad("base conflict variant")),
    };
    Ok(BaseConflict {
        doc,
        base,
        current,
        text_heads,
        tree_heads,
        conflict,
    })
}

fn read_reason(r: &mut Reader<'_>) -> Result<RangeReason> {
    match r.u8()? {
        1 => Ok(RangeReason::RunBroken),
        2 => Ok(RangeReason::GapBroken),
        3 => Ok(RangeReason::AmbiguousSlide),
        _ => Err(bad("range reason")),
    }
}

pub(super) fn check_range(r: Overlap) -> Result<()> {
    if r.lo > r.hi || (r.reason == RangeReason::GapBroken && r.lo != r.hi) {
        return Err(bad("range bounds"));
    }
    Ok(())
}

fn write_hunk(w: &mut impl DetailBytes, h: &Hunk) -> Result<()> {
    check_range(h.range)?;
    let width = h
        .splice_hi
        .checked_sub(h.splice_lo)
        .ok_or_else(|| bad("splice range"))?;
    let starts = sorted(&h.candidate_starts, |s| *s)?;
    if h.range.reason == RangeReason::AmbiguousSlide {
        match (starts.first(), starts.last()) {
            (Some(&&first), Some(&&last))
                if first == h.range.lo
                    && first == h.splice_lo
                    && last.checked_add(width) == Some(h.range.hi) => {}
            _ => return Err(bad("slide range")),
        }
    }
    w.u32(h.range.splice_index);
    w.u8(h.range.reason as u8);
    w.u32(h.splice_lo);
    w.u32(h.splice_hi);
    w.u32(h.range.lo);
    w.u32(h.range.hi);
    write_anchor(w, h.left);
    write_anchor(w, h.right);
    write_segments(w, &h.intruding)?;
    let mut missing: Vec<Missing> = Vec::new();
    for &m in &h.missing {
        run_end(m.run)?;
        if let Some(last) = missing.last_mut()
            && last.left == m.left
            && last.right == m.right
            && adjacent(last.run, m.run)?
        {
            last.run.len += m.run.len;
        } else {
            missing.push(m);
        }
    }
    w.u64(missing.len() as u64);
    for m in missing {
        write_run(w, m.run);
        write_anchor(w, m.left);
        write_anchor(w, m.right);
    }
    w.u64(starts.len() as u64);
    for start in starts {
        w.u32(*start);
    }
    Ok(())
}

fn read_hunk(r: &mut Reader<'_>) -> Result<Hunk> {
    let splice_index = r.u32()?;
    let reason = read_reason(r)?;
    let splice_lo = r.u32()?;
    let splice_hi = r.u32()?;
    let range = Overlap {
        splice_index,
        reason,
        lo: r.u32()?,
        hi: r.u32()?,
    };
    let left = read_anchor(r)?;
    let right = read_anchor(r)?;
    let intruding = read_segments(r)?;
    let missing = seq(r, 42, |r| {
        Ok(Missing {
            run: read_run(r)?,
            left: read_anchor(r)?,
            right: read_anchor(r)?,
        })
    })?;
    let candidate_starts = seq(r, 4, |r| r.u32())?;
    Ok(Hunk {
        range,
        splice_lo,
        splice_hi,
        left,
        right,
        intruding,
        missing,
        candidate_starts,
    })
}

fn write_anchor(w: &mut impl DetailBytes, anchor: Anchor) {
    match anchor {
        Anchor::Start => w.u8(0),
        Anchor::Char(char_id) => {
            w.u8(1);
            w.bytes(&char_id.op.0);
            w.u32(char_id.offset);
        }
        Anchor::End => w.u8(2),
    }
}

fn read_anchor(r: &mut Reader<'_>) -> Result<Anchor> {
    match r.u8()? {
        0 => Ok(Anchor::Start),
        1 => Ok(Anchor::Char(CharId {
            op: OpId(r.array()?),
            offset: r.u32()?,
        })),
        2 => Ok(Anchor::End),
        _ => Err(bad("hunk anchor")),
    }
}

fn write_segments(w: &mut impl DetailBytes, segments: &[Segment]) -> Result<()> {
    w.u64(segments.len() as u64);
    let mut previous_hi = None;
    for s in segments {
        if s.lo >= s.hi || previous_hi.is_some_and(|hi| hi >= s.lo) {
            return Err(bad("segment ranges"));
        }
        previous_hi = Some(s.hi);
        let mut runs: Vec<Run> = Vec::new();
        let mut length = 0u64;
        for &run in &s.runs {
            run_end(run)?;
            length += u64::from(run.len);
            if let Some(last) = runs.last_mut()
                && adjacent(*last, run)?
            {
                last.len += run.len;
            } else {
                runs.push(run);
            }
        }
        if length != u64::from(s.hi - s.lo) {
            return Err(bad("segment run length"));
        }
        w.u32(s.lo);
        w.u32(s.hi);
        w.u64(runs.len() as u64);
        for r in runs {
            write_run(w, r);
        }
    }
    Ok(())
}

fn read_segments(r: &mut Reader<'_>) -> Result<Vec<Segment>> {
    seq(r, 16, |r| {
        Ok(Segment {
            lo: r.u32()?,
            hi: r.u32()?,
            runs: seq(r, 40, read_run)?,
        })
    })
}

pub(super) fn run_end(run: Run) -> Result<u32> {
    if run.len == 0 {
        return Err(bad("empty character run"));
    }
    run.offset
        .checked_add(run.len)
        .ok_or_else(|| bad("character run extent"))
}

pub(super) fn adjacent(a: Run, b: Run) -> Result<bool> {
    Ok(a.op == b.op && run_end(a)? == b.offset)
}

fn write_run(w: &mut impl DetailBytes, run: Run) {
    w.bytes(&run.op.0);
    w.u32(run.offset);
    w.u32(run.len);
}

fn read_run(r: &mut Reader<'_>) -> Result<Run> {
    Ok(Run {
        op: OpId(r.array()?),
        offset: r.u32()?,
        len: r.u32()?,
    })
}
