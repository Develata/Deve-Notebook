//! Reads and edits locate lines in one immutable version. Only LF starts
//! a new line. The LF itself can start a match on the preceding line.
use super::{Fault, Instant, Result, tools::Edit};
use std::ops::Range;

#[cfg(test)]
mod tests;

fn line_starts(text: &str) -> impl Iterator<Item = usize> + '_ {
    let ends = memchr::memchr_iter(b'\n', text.as_bytes());
    #[cfg(test)]
    let ends = ends.inspect(|_| tests::WALKED.set(tests::WALKED.get() + 1));
    std::iter::once(0).chain(ends.map(|lf| lf + 1))
}

pub(super) fn start(text: &str, line: usize) -> Option<usize> {
    line_starts(text).nth(line.checked_sub(1)?)
}

// An async timeout cannot interrupt the synchronous search. Check the
// deadline between blocks when a single hint skips many short lines.
fn advance(
    lines: &mut impl Iterator<Item = usize>,
    mut count: usize,
    until: Instant,
) -> Result<Option<usize>> {
    const BLOCK: usize = 4096;
    debug_assert!(count > 0);
    loop {
        let step = count.min(BLOCK);
        let next = lines.nth(step - 1);
        if Instant::now() >= until {
            return Err(Fault::new("DeadlineExceeded"));
        }
        count -= step;
        if count == 0 || next.is_none() {
            return Ok(next);
        }
    }
}

// Locate nondecreasing hints with one forward iterator. Keep the next
// start as the upper bound, so repeated hints do not search for LF again.
fn in_order(text: &str, until: Instant) -> impl FnMut(usize) -> Result<Range<usize>> {
    let mut lines = line_starts(text).peekable();
    let (mut previous, mut bounds) = (0, 0..0);
    move |line| {
        debug_assert!(line >= previous);
        if line != previous {
            bounds = match advance(&mut lines, line - previous, until)? {
                Some(from) => from..lines.peek().copied().unwrap_or(text.len()),
                None => 0..0,
            };
            previous = line;
        }
        Ok(bounds.clone())
    }
}

// A hint below the greatest earlier hint needs a saved range. A tie
// uses in_order's current range. Sort just the numbers before allocating
// one range per distinct line we will need to revisit.
fn out_of_order(edits: &[Edit], bytes: usize) -> Vec<(usize, Range<usize>)> {
    let lines = edits
        .iter()
        .filter_map(|e| e.line.filter(|n| (1..=bytes).contains(n)));
    let mut high = 0;
    let mut needed = Vec::new();
    for n in lines {
        if n < high && needed.last() != Some(&n) {
            needed.push(n);
        }
        high = high.max(n);
    }
    needed.sort_unstable();
    needed.dedup();
    needed.into_iter().map(|n| (n, 0..0)).collect()
}

/// Match in request order. The line locator goes only as far as the
/// current hint, saving earlier requested offsets for later edits.
/// A literal can span more lines or require a global search.
pub(super) fn matching_starts<'a>(
    text: &str,
    edits: &'a [Edit],
    until: Instant,
) -> Result<Vec<(usize, &'a Edit)>> {
    if edits.is_empty() {
        return Err(Fault::invalid());
    }
    let mut found = Vec::with_capacity(edits.len());
    let mut locate = in_order(text, until);
    let mut index = None;
    let mut ready = 0;
    for (i, edit) in edits.iter().enumerate() {
        if Instant::now() >= until {
            return Err(Fault::new("DeadlineExceeded"));
        }
        let old = edit.old.as_str();
        if old.is_empty() || edit.line == Some(0) {
            return Err(Fault::invalid());
        }
        if old.len() > text.len() {
            return Err(Fault::new("OldTextNotFound"));
        }
        // A nonempty literal cannot start beyond the last byte.
        let mut starts = 0..0;
        if let Some(n) = edit.line.filter(|&n| n <= text.len()) {
            let hints = index.get_or_insert_with(|| out_of_order(&edits[i..], text.len()));
            // Save each required range before the iterator passes it.
            while ready < hints.len() && hints[ready].0 <= n {
                let (line, range) = &mut hints[ready];
                *range = locate(*line)?;
                ready += 1;
            }
            starts = match hints[..ready].binary_search_by_key(&n, |&(line, _)| line) {
                Ok(i) => hints[i].1.clone(),
                Err(_) => locate(n)?,
            };
        }
        found.push((edit_start(text, old, starts)?, edit));
    }
    Ok(found)
}

fn edit_start(text: &str, old: &str, starts: Range<usize>) -> Result<usize> {
    let text = text.as_bytes();
    let finder = memchr::memmem::Finder::new(old);
    let unique = |text: &[u8]| {
        let Some(i) = finder.find(text) else {
            return Ok(None);
        };
        // A nonempty UTF-8 literal cannot start on a continuation byte.
        // Advance by just one byte to keep overlapping starts.
        if finder.find(&text[i + 1..]).is_some() {
            return Err(Fault::new("OldTextNotUnique"));
        }
        Ok(Some(i))
    };
    if !starts.is_empty() {
        // The last possible start is the LF itself, or earlier on a
        // final line. The byte window can end inside a scalar. A full
        // match of a UTF-8 literal in it always ends on a boundary.
        let end = text.len().min(starts.end - 1 + old.len());
        let window = &text[starts.start..end];
        // A single local start wins even if other lines also match.
        // Two prove ambiguity. Only a miss needs a global search.
        if let Some(i) = unique(window)? {
            return Ok(starts.start + i);
        }
        if window.len() == text.len() {
            return Err(Fault::new("OldTextNotFound"));
        }
    }
    unique(text)?.ok_or_else(|| Fault::new("OldTextNotFound"))
}
