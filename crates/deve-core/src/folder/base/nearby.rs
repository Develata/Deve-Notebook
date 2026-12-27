//! An occurrence wholly inside a kept run cancels against the same
//! occurrence on the other side. Count the starts left over, including
//! overlapping occurrences and words straddling an insertion or deletion.
use super::{News, Script, Windows};
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
};

pub(super) fn returns(n: &str, e: &str, script: &Script, trace: usize, news: &mut [News]) {
    let results = search(
        n,
        e,
        script,
        trace,
        news.iter()
            .filter(|p| !p.piece.came)
            .map(|p| p.piece.value.as_str()),
    );
    for (p, returned) in news.iter_mut().filter(|p| !p.piece.came).zip(results) {
        p.lost = returned;
    }
}

fn search<'a>(
    n: &str,
    e: &str,
    script: &Script,
    trace: usize,
    pieces: impl Iterator<Item = &'a str>,
) -> Vec<bool> {
    // A visit can undo an earlier undo. Look up a given deletion
    // only once, however often it appears on the list.
    let mut words = BTreeMap::<usize, HashMap<&[u8], i64>>::new();
    let pieces: Vec<_> = pieces.map(str::as_bytes).collect();
    if pieces.is_empty() {
        return vec![];
    }
    for &piece in &pieces {
        words.entry(piece.len()).or_default().insert(piece, 0);
    }
    let (old, new) = touched(n, e, script);
    let before = Windows::new(n, trace);
    let mut added = None;
    for (width, group) in &mut words {
        old.count(*width, group, -1);
        new.count(*width, group, 1);
        if *width < trace {
            continue;
        }
        // A novel window must touch a change in E. But the same
        // window elsewhere in N disqualifies it, even far away.
        for (&word, extra) in group {
            if *extra <= 0 {
                let after = added.get_or_insert_with(|| {
                    let starts = new.starts(trace).flatten().map(|s| s as u32).collect();
                    Windows::at(e, trace, starts)
                });
                if word.windows(trace).any(|w| after.has(w) && !before.has(w)) {
                    *extra = 1;
                }
            }
        }
    }
    pieces
        .iter()
        .map(|word| words[&word.len()][word] > 0)
        .collect()
}

struct Side<'a> {
    bytes: &'a [u8],
    edits: Vec<Range<usize>>,
}

// Walk the scalar script once to get the corresponding byte ranges.
// There is no per-character table and a trace can cut a scalar.
fn touched<'a>(n: &'a str, e: &'a str, script: &Script) -> (Side<'a>, Side<'a>) {
    let mut old = Side {
        bytes: n.as_bytes(),
        edits: vec![],
    };
    let mut new = Side {
        bytes: e.as_bytes(),
        edits: vec![],
    };
    let mut base = n.chars();
    let (mut pos, mut out) = (0, 0);
    for (h, _, inserted) in script.inserted(e) {
        let before = base.as_str().len();
        base.by_ref().take((h.pos - pos) as usize).for_each(drop);
        out += before - base.as_str().len();
        let start = n.len() - base.as_str().len();
        base.by_ref().take(h.del as usize).for_each(drop);
        old.edits.push(start..n.len() - base.as_str().len());
        new.edits.push(out..out + inserted.len());
        out += inserted.len();
        pos = h.pos + h.del;
    }
    (old, new)
}

impl Side<'_> {
    fn starts(&self, width: usize) -> impl Iterator<Item = Range<usize>> {
        let limit = (self.bytes.len() + 1).saturating_sub(width);
        let mut ranges = self
            .edits
            .iter()
            .map(move |r| r.start.saturating_sub(width - 1)..r.end.min(limit))
            .filter(|r| !r.is_empty())
            .peekable();
        std::iter::from_fn(move || {
            let mut run = ranges.next()?;
            while let Some(next) = ranges.next_if(|next| next.start <= run.end) {
                run.end = run.end.max(next.end);
            }
            Some(run)
        })
    }

    fn count(&self, width: usize, group: &mut HashMap<&[u8], i64>, sign: i64) {
        if width <= 64 {
            for i in self.starts(width).flatten() {
                if let Some(extra) = group.get_mut(&self.bytes[i..i + width]) {
                    *extra += sign;
                }
            }
        } else if width <= self.bytes.len() {
            // Hashing a long word again at every offset would cost
            // quadratic work on a single large replacement.
            for (&word, extra) in group {
                let mut prefix = Vec::<u32>::new();
                for r in self.starts(width) {
                    *extra += sign
                        * occurrences(&self.bytes[r.start..r.end + width - 1], word, &mut prefix);
                }
            }
        }
    }
}

// Knuth-Morris-Pratt. Carry the longest matching proper prefix
// past a match, so "aaa" has two occurrences of "aa".
fn occurrences(text: &[u8], word: &[u8], prefix: &mut Vec<u32>) -> i64 {
    fn advance(word: &[u8], prefix: &[u32], mut len: usize, byte: u8) -> usize {
        while len > 0 && word[len] != byte {
            len = prefix[len - 1] as usize;
        }
        len + usize::from(word[len] == byte)
    }
    if prefix.is_empty() {
        prefix.push(0);
        for &b in &word[1..] {
            let len = advance(word, prefix, *prefix.last().unwrap() as usize, b);
            prefix.push(len as u32);
        }
    }
    let mut len = 0;
    let mut count = 0;
    for &b in text {
        len = advance(word, prefix, len, b);
        if len == word.len() {
            count += 1;
            len = prefix[len - 1] as usize;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::lines::Comparisons;
    use proptest::prelude::*;

    #[test]
    fn repeated_runs_and_crossing_the_change() {
        let original = "abc ".repeat(12_500);
        let changed = format!("{original}end");
        let script = Comparisons::new(&original, &changed).unwrap().latest;
        let (old, new) = touched(&original, &changed, &script);
        assert_eq!(old.starts(3).flatten().count(), 0);
        assert_eq!(new.starts(3).flatten().count(), 3);
        assert_eq!(
            search(
                &original,
                &changed,
                &script,
                24,
                std::iter::repeat_n("xyz", 120)
            ),
            vec![false; 120]
        );
        let run = [b'a'; 200];
        let mut prefix = vec![];
        assert_eq!(occurrences(&run, &run[..65], &mut prefix), 136);
        for n in 1..101 {
            let a = format!("x{}b", "a".repeat(n));
            let b = format!("xa{}b", "a".repeat(n));
            let script = Comparisons::new(&a, &b).unwrap().latest;
            let long = "a".repeat(65);
            assert_eq!(
                search(&a, &b, &script, 24, ["aa", &long, "aa"].into_iter()),
                [true, n == 23 || n >= 64, true]
            );
        }
    }

    #[test]
    fn novelty_is_global_even_when_a_window_crosses_a_seam() {
        for (prefix, expected) in [("", true), ("文a!", false)] {
            let n = format!("{prefix}文-a");
            let e = format!("{prefix}文a");
            let script = Comparisons::new(&n, &e).unwrap().latest;
            assert_eq!(search(&n, &e, &script, 3, ["文ax"].into_iter()), [expected]);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]
        #[test]
        fn grouped_returns_agree_with_whole_strings(
            a in "[abé文\\r\\n]{0,96}", b in "[abé文\\r\\n]{0,96}",
            middle in "[abé文]{0,32}", piece in "[abé文\\r\\n]{1,7}",
            trace in 1usize..25) {
            let n = format!("{a}{middle}{b}{middle}{a}");
            let e = format!("{a}{b}{middle}{piece}{a}");
            let script = Comparisons::new(&n,&e).unwrap().latest;
            let long = format!("{b}{middle}{piece}");
            let words = [piece.as_str(), "a", "aa", "a文", "文a", &long, &piece];
            let got = search(&n, &e, &script, trace, words.into_iter());
            for (word, yes) in words.into_iter().zip(got) {
                let count = |s: &str| s.as_bytes().windows(word.len()).filter(|&w| w == word.as_bytes()).count();
                let novel = word.as_bytes().windows(trace).any(|w| {
                    e.as_bytes().windows(trace).any(|p| p == w)
                        && !n.as_bytes().windows(trace).any(|p| p == w)
                });
                prop_assert_eq!(yes, count(&e) > count(&n) || novel);
            }
        }
    }
}
