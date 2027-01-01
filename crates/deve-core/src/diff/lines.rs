//! Lines first, then scalar edits (3-intake, "Which diff").
//! Offsets that leave this module count scalars, even in a file with a BOM.
pub(crate) mod breaks;
mod script;
pub(crate) use script::Script;
#[cfg(test)]
mod tests;

use super::{
    BaseText, DiffDefect, DiffLimits, Hunk, StopReason, Trace, check_replay, search, slide_to,
};

const MAX_LINES: usize = 1 << 20;
const MAX_BREAKS: u32 = 100_000;

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("TooManyChanges")]
    TooManyChanges,
    #[error(transparent)]
    Defect(#[from] DiffDefect),
}

/// A save has exactly one comparison against the latest file.
/// Only the shared search of older versions can be inconclusive.
/// Reading and looking for pieces never reach either counter.
pub(crate) struct Comparisons {
    pub(crate) latest: Script,
    older: Budget,
}

impl Comparisons {
    pub(crate) fn new(base: &str, draft: &str) -> Result<Self, Error> {
        Self::start(base, draft, 0)
    }

    #[cfg(test)]
    pub(crate) fn limited(base: &str, draft: &str, left: u64) -> Result<Self, Error> {
        Self::start(base, draft, DiffLimits::V1.w_max - left)
    }

    fn start(base: &str, draft: &str, work: u64) -> Result<Self, Error> {
        let fresh = || Budget {
            work,
            ..Default::default()
        };
        let latest = lines(base, draft, &mut fresh(), true)?;
        Ok(Self {
            latest,
            older: fresh(),
        })
    }

    pub(crate) fn earlier(&mut self, base: &str, draft: &str) -> Result<Option<Script>, Error> {
        let script = lines(base, draft, &mut self.older, false)?;
        Ok((!self.older.spent).then_some(script))
    }
}

/// Reviewing a proposal needs a complete diff, including whole
/// replacement blocks. It has no exact line-ending searches.
pub(crate) fn review(base: &str, draft: &str) -> Result<Script, Error> {
    lines(base, draft, &mut Budget::default(), false)
}

#[derive(Default, Debug)]
struct Budget {
    work: u64,
    spent: bool,
    searched: u32,
    fallbacks: u32,
}

impl Budget {
    /// The exact search is for the file's last version only. Even if a
    /// search goes over D, D132 charges it once, with no partial answer.
    fn run(
        &mut self,
        n: u32,
        m: u32,
        exact: bool,
        snake: impl Fn(u32, u32, u32) -> u32,
    ) -> Result<Option<Vec<Hunk>>, Error> {
        let mut limits = DiffLimits::V1;
        limits.w_max = if exact {
            u64::MAX
        } else {
            limits.w_max - self.work
        };
        let mut t = Trace {
            reason: StopReason::Precheck,
            d: None,
            d_stop: None,
            k_stop: None,
            w: 0,
            raw: vec![],
        };
        if n.abs_diff(m) <= limits.d_max {
            t.reason = search::<true>(n, m, 0, limits, &mut t, snake)?;
        }
        if exact {
            self.searched += t.d.unwrap_or(limits.d_max);
            if self.searched > MAX_BREAKS {
                return Err(Error::TooManyChanges);
            }
        } else {
            self.work += t.w;
            self.spent |= t.reason == StopReason::WMax;
        }
        self.fallbacks += u32::from(t.d.is_none());
        Ok(t.d.map(|_| t.raw))
    }
}

fn lines(base: &str, draft: &str, budget: &mut Budget, last: bool) -> Result<Script, Error> {
    if base == draft {
        return Ok(Script::default());
    }
    if base.len().max(draft.len()) > u32::MAX as usize {
        return Err(DiffDefect("folder text exceeds u32").into());
    }
    let mut raw = Raw::default();
    if breaks::alone(base, draft) {
        breaks::compare(base, draft, &mut raw, budget, last)?;
    } else if let (Some(a), Some(b)) = (Table::new(base), Table::new(draft)) {
        a.compare(&b, &mut raw, budget)?;
    } else {
        raw.append(char_hunks(base, draft, budget, false)?, 0, 0);
    }
    let mut script = Script::default();
    slide_to(
        base,
        draft,
        BaseText::len(base),
        raw.edits.iter().map(|(h, _)| h).chain(raw.pending),
        |h, hi| script.push(h, hi),
    )?;
    check_replay(base, draft, script.iter().map(|(h, _)| h))?;
    Ok(script)
}

/// A block can end in a splice and the next start in another. The slide
/// needs the actual unchanged gaps, independent of these boundaries.
#[derive(Default)]
struct Raw {
    edits: Script,
    pending: Option<Hunk>,
}

impl Raw {
    fn push(&mut self, h: Hunk) {
        if let Some(prev) = self.pending.as_mut()
            && prev.pos + prev.del == h.pos
        {
            debug_assert_eq!(prev.ins.end, h.ins.start);
            prev.del += h.del;
            prev.ins.end = h.ins.end;
        } else if let Some(prev) = self.pending.replace(h) {
            let pos = prev.pos;
            self.edits.push(prev, pos);
        }
    }

    fn append(&mut self, block: Vec<Hunk>, x: u32, y: u32) {
        for mut h in block {
            h.pos += x;
            h.ins.start += y;
            h.ins.end += y;
            self.push(h);
        }
    }
}

struct Line {
    byte: u32,
    scalar: u32,
    key: std::ops::Range<u32>,
}

struct Table<'a> {
    text: &'a str,
    lines: Vec<Line>,
    len: u32,
}

impl<'a> Table<'a> {
    fn new(text: &'a str) -> Option<Self> {
        let (mut tail, mut scalar, mut lines) = (text, 0, vec![]);
        while !tail.is_empty() {
            if lines.len() == MAX_LINES {
                return None;
            }
            let body = &tail[..tail.find(['\r', '\n']).unwrap_or(tail.len())];
            let rest = tail[body.len()..].trim_start_matches(['\r', '\n']);
            let trimmed = body.trim_start_matches([' ', '\t']);
            let byte = (text.len() - tail.len()) as u32;
            let start = byte + (body.len() - trimmed.len()) as u32;
            let end = start + trimmed.trim_end_matches([' ', '\t']).len() as u32;
            lines.push(Line {
                byte,
                scalar,
                key: start..end,
            });
            scalar += BaseText::len(&tail[..tail.len() - rest.len()]);
            tail = rest;
        }
        Some(Self {
            text,
            lines,
            len: scalar,
        })
    }

    fn key(&self, i: usize) -> &str {
        let key = &self.lines[i].key;
        &self.text[key.start as usize..key.end as usize]
    }

    fn slice(&self, i: usize, j: usize) -> (&str, u32) {
        let at = |index| {
            self.lines
                .get(index)
                .map_or(self.text.len(), |l: &Line| l.byte as usize)
        };
        let start = self.lines.get(i).map_or(self.len, |l| l.scalar);
        (&self.text[at(i)..at(j)], start)
    }

    fn compare(&self, other: &Self, raw: &mut Raw, budget: &mut Budget) -> Result<(), Error> {
        let (n, m) = (self.lines.len(), other.lines.len());
        let prefix = (0..n.min(m))
            .take_while(|&i| self.key(i) == other.key(i))
            .count();
        let suffix = (0..n.min(m) - prefix)
            .take_while(|&i| self.key(n - 1 - i) == other.key(m - 1 - i))
            .count();
        let (a, b) = (n - prefix - suffix, m - prefix - suffix);
        let edits = if a == 0 || b == 0 {
            vec![Hunk {
                pos: 0,
                del: a as u32,
                ins: 0..b as u32,
            }]
        } else {
            let Some(edits) = budget.run(a as u32, b as u32, false, |x, y, cap| {
                (x as usize..a)
                    .zip(y as usize..b)
                    .take(cap as usize)
                    .take_while(|&(i, j)| self.key(prefix + i) == other.key(prefix + j))
                    .count() as u32
            })?
            else {
                // The model discards even the line anchors if this search
                // failed. Character trimming still applies to the full block.
                return block(self.text, other.text, 0, 0, raw, budget);
            };
            edits
        };
        let (mut i, mut j) = (0, 0);
        for h in edits {
            let (x, y) = (prefix + h.pos as usize, prefix + h.ins.start as usize);
            while i < x {
                self.pair(other, i, j, raw, budget)?;
                i += 1;
                j += 1;
            }
            debug_assert_eq!(j, y);
            i += h.del as usize;
            j += h.ins.len();
            let (a, from) = self.slice(x, i);
            let (b, to) = other.slice(y, j);
            block(a, b, from, to, raw, budget)?;
        }
        while i < n {
            self.pair(other, i, j, raw, budget)?;
            i += 1;
            j += 1;
        }
        Ok(())
    }

    fn pair(
        &self,
        other: &Self,
        i: usize,
        j: usize,
        raw: &mut Raw,
        budget: &mut Budget,
    ) -> Result<(), Error> {
        let (a, x) = self.slice(i, i + 1);
        let (b, y) = other.slice(j, j + 1);
        if a != b {
            raw.append(char_hunks(a, b, budget, false)?, x, y);
        }
        Ok(())
    }
}

fn block(
    a: &str,
    b: &str,
    x: u32,
    y: u32,
    raw: &mut Raw,
    budget: &mut Budget,
) -> Result<(), Error> {
    if a == b {
        return Ok(());
    }
    let hunks = char_hunks(a, b, budget, false)?;
    if hunks.len() > 1 {
        let (mut left, mut right) = (a.chars(), b.chars());
        let (mut i, mut j, mut cuts) = (0, 0, 0);
        let mut kept = BaseText::len(a);
        for h in &hunks {
            left.by_ref().take((h.pos - i) as usize).for_each(drop);
            right
                .by_ref()
                .take((h.ins.start - j) as usize)
                .for_each(drop);
            let has_text = |c| !matches!(c, '\r' | '\n');
            // Both iterators must advance even after we see a non-break.
            cuts += u32::from(
                left.by_ref()
                    .take(h.del as usize)
                    .chain(right.by_ref().take(h.ins.len()))
                    .filter(|&c| has_text(c))
                    .count()
                    != 0,
            );
            kept -= h.del;
            (i, j) = (h.pos + h.del, h.ins.end);
        }
        if kept < 4 * cuts.saturating_sub(1) {
            raw.push(Hunk {
                pos: x,
                del: BaseText::len(a),
                ins: y..y + BaseText::len(b),
            });
            return Ok(());
        }
    }
    raw.append(hunks, x, y);
    Ok(())
}

/// For scalar random access, one byte position per 32 scalars on non-ASCII
/// middles only. No pair of character arrays for a pair of 16 MiB texts.
struct Middle<'a> {
    text: &'a str,
    offsets: Vec<u32>,
}

impl<'a> Middle<'a> {
    fn new(text: &'a str, scalars: u32) -> Self {
        let mut offsets = Vec::new();
        // The trimmed lengths are already known. Exactly ASCII has
        // one byte per scalar. Every partial last block also needs a start.
        if text.len() != scalars as usize {
            offsets = Vec::with_capacity((scalars as usize).div_ceil(32));
            offsets.extend(text.char_indices().step_by(32).map(|(i, _)| i as u32));
        }
        Self { text, offsets }
    }

    fn at(&self, i: u32) -> &str {
        if self.offsets.is_empty() {
            return &self.text[i as usize..];
        }
        let offset = self
            .offsets
            .get(i as usize / 32)
            .copied()
            .unwrap_or(self.text.len() as u32);
        let mut tail = self.text[offset as usize..].chars();
        tail.by_ref().take((i % 32) as usize).for_each(drop);
        tail.as_str()
    }
}

/// One ASCII scalar occupies one byte, including CR and LF. Limit both
/// slices before comparing words so we never read past the search budget.
fn ascii_common(a: &[u8], b: &[u8], cap: u32) -> u32 {
    let n = a.len().min(b.len()).min(cap as usize);
    let (a, b) = (&a[..n], &b[..n]);
    let mut count = 0;
    for (l, r) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
        if l != r {
            break;
        }
        count += 8;
    }
    count += a[count..]
        .iter()
        .zip(&b[count..])
        .take_while(|(l, r)| l == r)
        .count();
    count as u32
}

fn char_hunks(a: &str, b: &str, budget: &mut Budget, exact: bool) -> Result<Vec<Hunk>, Error> {
    let mut p = 0;
    let bytes = a
        .chars()
        .zip(b.chars())
        .take_while(|(l, r)| l == r)
        .map(|(c, _)| {
            p += 1;
            c.len_utf8()
        })
        .sum::<usize>();
    let (a, b) = (&a[bytes..], &b[bytes..]);
    let end = a
        .chars()
        .rev()
        .zip(b.chars().rev())
        .take_while(|(l, r)| l == r)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>();
    let (a, b) = (&a[..a.len() - end], &b[..b.len() - end]);
    let (n, m) = (BaseText::len(a), BaseText::len(b));
    if n == 0 && m == 0 {
        return Ok(vec![]);
    }
    if n != 0 && m != 0 {
        // The distance precheck or the first budget charge can end the
        // search before a single comparison. Neither needs a scalar index.
        let indexed = std::cell::LazyCell::new(|| (Middle::new(a, n), Middle::new(b, m)));
        let ascii = a.len() == n as usize && b.len() == m as usize;
        if let Some(mut edits) = budget.run(n, m, exact, |x, y, cap| {
            if ascii {
                ascii_common(
                    &a.as_bytes()[x as usize..],
                    &b.as_bytes()[y as usize..],
                    cap,
                )
            } else {
                let (a, b) = &*indexed;
                a.at(x)
                    .chars()
                    .zip(b.at(y).chars())
                    .take(cap as usize)
                    .take_while(|(l, r)| l == r)
                    .count() as u32
            }
        })? {
            for h in &mut edits {
                h.pos += p;
                h.ins.start += p;
                h.ins.end += p;
            }
            return Ok(edits);
        }
    }
    Ok(vec![Hunk {
        pos: p,
        del: n,
        ins: p..p + m,
    }])
}
