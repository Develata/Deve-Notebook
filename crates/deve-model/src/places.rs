//! Positions in one supplied text. Search keeps no index or version.
//! LF starts a row. A column counts Unicode scalars, including a CR.
mod myers;
#[cfg(test)]
mod tests;

use myers::Pattern;
use std::collections::BinaryHeap;

/// Largest searchable document, in UTF-8 bytes.
pub const MAX_TEXT_BYTES: usize = 16 << 20;
/// Maximum length before folding, in Unicode scalars.
pub const MAX_QUERY: usize = 256;
/// Upper bound on the heap and the number of end searches.
pub const MAX_RESULTS: usize = 64;

/// A one-based coordinate in the original text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    /// Line number.
    pub row: usize,
    /// Scalar column.
    pub column: usize,
}

impl Place {
    fn advance(mut self, text: &str) -> Self {
        #[cfg(test)]
        tests::ADVANCED.set(tests::ADVANCED.get() + text.len());
        for ch in text.chars() {
            if ch == '\n' {
                self.row += 1;
                self.column = 1;
            } else {
                self.column += 1;
            }
        }
        self
    }
}

/// One half-open span and a short view of the line where it starts.
#[derive(Debug, PartialEq, Eq)]
pub struct Hit<'a> {
    /// First matched scalar.
    pub start: Place,
    /// Immediately after the last matched scalar.
    pub end: Place,
    /// Up to 200 scalars of the original line around the start, excluding LF.
    pub excerpt: &'a str,
}

/// The first search that returned any places.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Verbatim, including whitespace.
    Exact,
    /// Case and whitespace runs ignored.
    Folded,
    /// At most one edit per four query scalars.
    Near,
    /// No match at any stage.
    None,
}

/// Search one document, preferring fewer edits, then starts nearer the
/// optional line, then earlier starts. Returns None on an empty query,
/// zero line or limit, or an input above the module's bounds.
///
/// Exact and folded matching stream KMP. For n text and m query scalars
/// the near scan costs O(n ceil(m/64)) word operations. It keeps masks
/// for only the distinct query characters and no table indexed by n.
pub fn find<'a>(
    text: &'a str,
    query: &str,
    line: Option<usize>,
    limit: usize,
) -> Option<(Stage, Vec<Hit<'a>>)> {
    if text.len() > MAX_TEXT_BYTES
        || query.is_empty()
        || query.chars().nth(MAX_QUERY).is_some()
        || line == Some(0)
        || !(1..=MAX_RESULTS).contains(&limit)
    {
        return None;
    }
    let mut best = Best {
        line,
        limit,
        hits: BinaryHeap::new(),
    };
    let mut needle: Vec<_> = query.chars().collect();
    exact(text, literal(text), &needle, &mut best);
    if !best.hits.is_empty() {
        return Some((Stage::Exact, finish(text, best.hits.into_vec())));
    }
    let folded_query: Vec<_> = folded(query).map(|s| s.ch).collect();
    exact(text, folded(text), &folded_query, &mut best);
    if !best.hits.is_empty() {
        return Some((Stage::Folded, finish(text, best.hits.into_vec())));
    }
    if needle.len() < 4 {
        return Some((Stage::None, Vec::new()));
    }
    let hits = near(text, &mut needle, best);
    let stage = if hits.is_empty() {
        Stage::None
    } else {
        Stage::Near
    };
    Some((stage, finish(text, hits)))
}

fn newlines(s: &str) -> usize {
    s.bytes().filter(|&b| b == b'\n').count()
}

// Rank only offsets during the scan. Even a single long line of repeated
// characters must not cost a line scan or an allocation per match.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Candidate {
    edits: usize,
    distance: usize,
    start: usize,
    end: usize,
}

struct Best {
    line: Option<usize>,
    limit: usize,
    hits: BinaryHeap<Candidate>,
}

impl Best {
    fn offer(&mut self, edits: usize, row: usize, start: usize, end: usize) {
        let hit = Candidate {
            edits,
            distance: self.line.map_or(0, |hint| hint.abs_diff(row)),
            start,
            end,
        };
        if self.hits.len() < self.limit {
            self.hits.push(hit);
        } else if hit < *self.hits.peek().unwrap() {
            *self.hits.peek_mut().unwrap() = hit;
        }
    }
}

fn finish(text: &str, mut hits: Vec<Candidate>) -> Vec<Hit<'_>> {
    hits.sort_unstable();
    let mut pos = Place { row: 1, column: 1 };
    let mut result: Vec<_> = hits
        .iter()
        .map(|h| Hit {
            start: pos,
            end: pos,
            excerpt: excerpt(text, h.start),
        })
        .collect();
    // Overlapping hits can span the same arbitrarily long folded space.
    // Visit both ends in text order, writing directly into rank order.
    let mut endpoints: Vec<_> = hits
        .iter()
        .zip(&mut result)
        .flat_map(|(h, hit)| [(h.start, &mut hit.start), (h.end, &mut hit.end)])
        .collect();
    endpoints.sort_unstable_by_key(|&(offset, _)| offset);
    let mut from = 0;
    for (offset, slot) in endpoints {
        pos = pos.advance(&text[from..offset]);
        *slot = pos;
        from = offset;
    }
    result
}

fn excerpt(text: &str, start: usize) -> &str {
    // Spend up to 80 characters before the match. Give unused space
    // back to the other side, so a short line is always shown whole.
    let mut left = start;
    let mut right = start;
    let mut before = text[..start]
        .char_indices()
        .rev()
        .take_while(|&(_, c)| c != '\n');
    let mut budget = 200;
    for (i, _) in before.by_ref().take(80) {
        left = i;
        budget -= 1;
    }
    for c in text[start..]
        .chars()
        .take(budget)
        .take_while(|&c| c != '\n')
    {
        right += c.len_utf8();
        budget -= 1;
    }
    if let Some((i, _)) = before.take(budget).last() {
        left = i;
    }
    &text[left..right]
}

// A folded scalar may expand. Never return a span cutting an expansion.
struct Symbol {
    ch: char,
    start: Option<usize>,
    end: Option<usize>,
}

fn literal(text: &str) -> impl Iterator<Item = Symbol> {
    text.char_indices().map(|(i, ch)| Symbol {
        ch,
        start: Some(i),
        end: Some(i + ch.len_utf8()),
    })
}

fn folded(text: &str) -> impl Iterator<Item = Symbol> {
    let mut source = text.char_indices().peekable();
    std::iter::from_fn(move || {
        let (i, mut ch) = source.next()?;
        let mut end = i + ch.len_utf8();
        if ch.is_whitespace() {
            ch = ' ';
            while let Some((j, c)) = source.next_if(|(_, c)| c.is_whitespace()) {
                end = j + c.len_utf8();
            }
        }
        let mut chars = ch.to_lowercase().flat_map(char::to_uppercase).peekable();
        let mut start = Some(i);
        Some(std::iter::from_fn(move || {
            let ch = chars.next()?;
            Some(Symbol {
                ch,
                start: start.take(),
                end: chars.peek().is_none().then_some(end),
            })
        }))
    })
    .flatten()
}

fn exact(text: &str, input: impl Iterator<Item = Symbol>, query: &[char], best: &mut Best) {
    let m = query.len();
    let mut prefix = vec![0; m];
    let advance = |mut k: usize, c: char, prefix: &[usize]| {
        while k > 0 && query[k] != c {
            k = prefix[k - 1];
        }
        k + usize::from(query[k] == c)
    };
    for i in 1..m {
        prefix[i] = advance(prefix[i - 1], query[i], &prefix);
    }
    let mut starts = vec![None; m];
    let (mut k, mut row, mut from) = (0, 1, 0);
    for (i, symbol) in input.enumerate() {
        starts[i % m] = symbol.start;
        k = advance(k, symbol.ch, &prefix);
        if k == m {
            if let (Some(start), Some(end)) = (starts[(i + 1) % m], symbol.end) {
                if best.line.is_some() {
                    row += newlines(&text[from..start]);
                    from = start;
                }
                best.offer(0, row, start, end);
                // After the hint, new starts may still beat an early,
                // distant hit. Stop only once even the worst is as near.
                if best.hits.len() == best.limit
                    && best.line.is_none_or(|hint| {
                        row >= hint && row - hint >= best.hits.peek().unwrap().distance
                    })
                {
                    break;
                }
            }
            k = prefix[k - 1];
        }
    }
}

fn near(text: &str, query: &mut [char], mut best: Best) -> Vec<Candidate> {
    // A free prefix in reverse gives the minimum cost at each *start*.
    // Rank those before looking for ends. A repetitive text can have n
    // qualifying starts, but only the bounded winners need a second scan.
    let m = query.len();
    query.reverse();
    let mut pattern = Pattern::new(query);
    let mut row = newlines(text) + 1;
    for (start, c) in text.char_indices().rev() {
        row -= usize::from(c == '\n');
        let edits = pattern.step(c, false);
        if edits <= m / 4 {
            best.offer(edits, row, start, start);
        }
    }
    let mut hits = best.hits.into_vec();
    if hits.is_empty() {
        return hits;
    }
    query.reverse();
    let mut pattern = Pattern::new(query);
    for hit in &mut hits {
        pattern.reset(m);
        let mut gap = usize::MAX;
        for (i, (offset, c)) in text[hit.start..]
            .char_indices()
            .take(m + hit.edits)
            .enumerate()
        {
            let difference = (i + 1).abs_diff(m);
            if pattern.step(c, true) == hit.edits && difference < gap {
                hit.end = hit.start + offset + c.len_utf8();
                gap = difference;
                if gap == 0 {
                    break;
                }
            }
        }
        debug_assert!(hit.end > hit.start);
    }
    hits
}
