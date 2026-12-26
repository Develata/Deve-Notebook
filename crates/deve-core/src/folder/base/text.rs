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
    /// Characters already gone from the version under consideration are
    /// irrelevant. Between retained characters, a deletion breaks the run.
    pub(super) fn shows(&self, among: &Text, deleted: &Deleted<'_>, trace: usize) -> (bool, bool) {
        let mut all = true;
        let mut any = false;
        let mut consecutive = 0;
        let ids = self
            .runs
            .iter()
            .flat_map(|r| (r.offset..r.offset + r.len).map(|offset| CharId { op: r.op, offset }));
        for (id, ch) in ids.zip(self.value.chars()) {
            if among.pos(id).is_none() {
                continue;
            }
            any = true;
            if deleted.contains(id) {
                consecutive = 0;
                all = false;
            } else {
                consecutive += ch.len_utf8();
                if consecutive >= trace {
                    return (true, true);
                }
            }
        }
        (all, any)
    }
}

pub(super) struct Deleted<'a> {
    base: &'a Text,
    bits: Vec<u64>,
}

impl<'a> Deleted<'a> {
    pub(super) fn new(base: &'a Text, edits: &Script) -> Self {
        let mut bits = vec![0; base.value.len().div_ceil(64)];
        for (h, _) in edits.iter() {
            for p in h.pos..h.pos + h.del {
                bits[p as usize / 64] |= 1 << (p % 64);
            }
        }
        Self { base, bits }
    }

    fn contains(&self, id: CharId) -> bool {
        self.base
            .pos(id)
            .is_some_and(|p| self.bits[p as usize / 64] & (1 << (p % 64)) != 0)
    }
}
