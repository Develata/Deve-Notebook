//! Match identities, not repeated occurrences of their characters. Keep
//! insertion runs in document order, with a second order for lookups.
use super::*;
use deve_ledger::store::codec::Run;
use deve_model::CharId;

#[derive(Debug, Default)]
pub(in crate::folder) struct Text {
    pub value: String,
    runs: Vec<(u32, Run)>,
    by_id: Vec<usize>,
}

impl Text {
    pub(in crate::folder) fn new(
        value: String,
        runs: impl IntoIterator<Item = Run>,
    ) -> Result<Self, Error> {
        let mut pos = 0u32;
        let mut spans = vec![];
        for r in runs {
            if r.len == 0 || r.offset.checked_add(r.len).is_none() {
                return Err(Error::Invalid);
            }
            spans.push((pos, r));
            pos = pos.checked_add(r.len).ok_or(Error::Invalid)?;
        }
        let mut order: Vec<_> = (0..spans.len()).collect();
        order.sort_unstable_by_key(|&i| (spans[i].1.op, spans[i].1.offset));
        if pos as usize != value.chars().count()
            || order.windows(2).any(|p| {
                let (a, b) = (spans[p[0]].1, spans[p[1]].1);
                a.op == b.op && a.offset + a.len > b.offset
            })
        {
            return Err(Error::Invalid);
        }
        Ok(Self {
            value,
            runs: spans,
            by_id: order,
        })
    }

    pub(super) fn pos(&self, id: CharId) -> Option<u32> {
        let i = self.by_id.partition_point(|&i| {
            let r = &self.runs[i].1;
            (r.op, r.offset) <= (id.op, id.offset)
        });
        let &(pos, r) = self.runs.get(*self.by_id.get(i.checked_sub(1)?)?)?;
        (r.op == id.op && id.offset - r.offset < r.len).then(|| pos + (id.offset - r.offset))
    }

    #[cfg(test)]
    pub(super) fn ids(&self) -> impl Iterator<Item = CharId> + '_ {
        self.runs.iter().flat_map(|(_, r)| {
            (r.offset..r.offset + r.len).map(|offset| CharId { op: r.op, offset })
        })
    }

    /// Visible only on this side, in maximal runs. This also works for
    /// incomparable versions, e.g. after editing a stale buffer.
    #[cfg(test)]
    fn only(&self, other: &Self, came: bool, out: &mut Vec<Piece>) {
        let mut start = 0;
        let mut value = String::new();
        let mut runs: Vec<Run> = vec![];
        let mut emit = |start, value: &mut String, runs: &mut Vec<Run>| {
            if !value.is_empty() {
                out.push(Piece {
                    came,
                    start,
                    value: std::mem::take(value),
                    runs: std::mem::take(runs),
                });
            }
        };
        for (pos, (id, ch)) in self.ids().zip(self.value.chars()).enumerate() {
            if other.pos(id).is_some() {
                emit(start, &mut value, &mut runs);
                continue;
            }
            if value.is_empty() {
                start = pos as u32;
            }
            value.push(ch);
            if let Some(prev) = runs.last_mut()
                && prev.op == id.op
                && prev.offset + prev.len == id.offset
            {
                prev.len += 1;
            } else {
                runs.push(Run {
                    op: id.op,
                    offset: id.offset,
                    len: 1,
                });
            }
        }
        emit(start, &mut value, &mut runs);
    }

    #[cfg(test)]
    pub(in crate::folder) fn news(&self, previous: &Self) -> Vec<Piece> {
        let mut out = vec![];
        self.only(previous, true, &mut out);
        previous.only(self, false, &mut out);
        out
    }
}

/// The location is in the version where this piece is visible.
#[derive(Debug)]
pub(in crate::folder) struct Piece {
    pub came: bool,
    pub start: u32,
    pub value: String,
    pub runs: Vec<Run>,
}

impl Piece {
    /// Each long insertion stands alone. Adjacent short insertions
    /// count together even if they cross the threshold in total.
    /// A returning deletion is judged as one text.
    pub(super) fn parts(self, trace: usize) -> Vec<Self> {
        if !self.came || self.value.len() < trace || self.runs.len() < 2 {
            return vec![self];
        }
        let mut parts: Vec<Self> = Vec::new();
        let mut start = self.start;
        let mut chars = self.value.chars();
        let mut short = false;
        for group in self.runs.chunk_by(|a, b| a.op == b.op) {
            let len = group.iter().map(|r| r.len).sum::<u32>();
            let rest = chars.as_str();
            chars.by_ref().take(len as usize).for_each(drop);
            let value = &rest[..rest.len() - chars.as_str().len()];
            if short && value.len() < trace {
                let part = parts.last_mut().unwrap();
                part.value.push_str(value);
                part.runs.extend_from_slice(group);
            } else {
                parts.push(Self {
                    came: true,
                    start,
                    value: value.to_owned(),
                    runs: group.to_vec(),
                });
            }
            short = value.len() < trace;
            start += len;
        }
        parts
    }

    /// Characters already gone do not count. Only the save can
    /// interrupt a run. Earlier app insertions between two surviving
    /// characters do not interrupt it, even if MAIN has advanced.
    pub(super) fn shows(&self, among: &Text, changes: &Changes<'_>, trace: usize) -> (bool, bool) {
        let mut all = true;
        let mut any = false;
        let mut consecutive = 0;
        let mut previous = None;
        let ids = self
            .runs
            .iter()
            .flat_map(|r| (r.offset..r.offset + r.len).map(|offset| CharId { op: r.op, offset }));
        for (id, ch) in ids.zip(self.value.chars()) {
            let Some(pos) = among.pos(id) else { continue };
            any = true;
            if changes.deleted(id) {
                consecutive = 0;
                all = false;
            } else {
                if previous.is_some_and(|last| changes.between(last, pos)) {
                    consecutive = 0;
                }
                consecutive += ch.len_utf8();
                if consecutive >= trace {
                    return (true, true);
                }
            }
            previous = Some(pos);
        }
        (all, any)
    }
}

pub(super) struct Changes<'a> {
    base: &'a Text,
    bits: Vec<u64>,
    insertions: Vec<u32>,
}

impl<'a> Changes<'a> {
    pub(super) fn new(base: &'a Text, edits: &Script) -> Self {
        let mut bits = vec![0; base.value.len().div_ceil(64)];
        let mut insertions = Vec::new();
        for (h, _) in edits.iter() {
            let end = h.pos + h.del;
            for p in h.pos..end {
                bits[p as usize / 64] |= 1 << (p % 64);
            }
            if !h.ins.is_empty() && end > 0 {
                insertions.push(end);
            }
        }
        Self {
            base,
            bits,
            insertions,
        }
    }

    /// Translate gaps in the base into gaps in MAIN in one pass. An
    /// insertion is immediately after its left origin, before a run
    /// added by the app at the very same gap.
    pub(super) fn on_main(mut self, delta: &[DiffRun]) -> Self {
        let mut gaps = self.insertions.iter_mut().peekable();
        let (mut base, mut main) = (0, 0);
        for &run in delta {
            if gaps.peek().is_none() {
                break;
            }
            let len = match run {
                DiffRun::Same { len } | DiffRun::Lost { len, .. } => len,
                DiffRun::New { len } => {
                    main += len;
                    continue;
                }
            };
            let same = matches!(run, DiffRun::Same { .. });
            while let Some(p) = gaps.next_if(|p| **p <= base + len) {
                *p = if same { main + (*p - base) } else { main };
            }
            base += len;
            if same {
                main += len;
            }
        }
        self
    }

    fn deleted(&self, id: CharId) -> bool {
        self.base
            .pos(id)
            .is_some_and(|p| self.bits[p as usize / 64] & (1 << (p % 64)) != 0)
    }

    fn between(&self, a: u32, b: u32) -> bool {
        let n = self.insertions.partition_point(|&p| p <= a);
        self.insertions.get(n).is_some_and(|&p| p <= b)
    }
}
