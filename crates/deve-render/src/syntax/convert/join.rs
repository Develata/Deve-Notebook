//! A lone equals can be a setext underline. The original parse then has
//! no formula to ask about. Try the seams on a copy and keep only those
//! backed by a complete math span in the dialect.

use std::ops::Range;

use super::{Formula, Plan, SkipReason, SyntaxError, formulas};
use crate::{
    Document,
    source::{lines::Lines, model::Kind},
    syntax::block_at,
};

pub(super) struct Gap {
    pub source: Range<usize>,
    // Both ends of the removed bytes map to this one position.
    at: usize,
}

pub(super) struct Joined {
    pub doc: Option<Document>,
    gaps: Vec<Gap>,
    // The exact extents established by the trial. Removing only a subset
    // of the proposed seams must not hand them to another formula.
    pub targets: Vec<Range<usize>>,
}

impl Joined {
    pub fn select(
        doc: &Document,
        original: &[Formula<'_>],
        scope: &Range<usize>,
        plan: &mut Plan,
    ) -> Result<Self, SyntaxError> {
        let mut trial = Self::remove(doc, seams(doc));
        let Some(probe) = &trial.doc else {
            return Ok(trial);
        };
        let mut keep = Vec::new();
        for math in formulas(probe) {
            let (range, gaps) = trial.lift(&math.range);
            if gaps.len() < 2 {
                continue;
            }
            let old = &doc.text()[range.clone()];
            let dollars = math.display && math.raw.starts_with("$$") && math.raw.ends_with("$$");
            if !(math.latex() || dollars)
                || old.get(..2) != math.raw.get(..2)
                || old.get(old.len() - 2..) != math.raw.get(math.raw.len() - 2..)
            {
                continue;
            }

            let prior = original.partition_point(|m| m.range.end <= range.start);
            let overlap = original.get(prior).filter(|m| m.range.start < range.end);
            // Recognized dollar math already has the target delimiters.
            if (dollars && overlap.is_some_and(|m| m.range == range))
                || !plan.selected(scope, &range)
            {
                continue;
            }
            if overlap.is_some_and(|m| m.range != range) {
                // One delimiter would now close a different formula.
                return Err(SyntaxError::NonIdempotent);
            }

            if simple(&old[2..old.len() - 2]) {
                keep.extend(gaps.iter().map(|g| g.source.clone()));
                trial.targets.push(range);
            } else {
                // Even so, it might have delimiters we can convert without
                // touching the original seams. Decide on the retained parse.
                plan.skip(range, SkipReason::UnsafeJoin);
            }
        }
        if keep.len() == trial.gaps.len() {
            return Ok(trial);
        }
        let targets = std::mem::take(&mut trial.targets);
        drop(trial);
        let mut retained = Self::remove(doc, keep);
        retained.targets = targets;
        Ok(retained)
    }

    fn remove(doc: &Document, ranges: Vec<Range<usize>>) -> Self {
        let mut gaps = Vec::with_capacity(ranges.len());
        if ranges.is_empty() {
            return Self {
                doc: None,
                gaps,
                targets: Vec::new(),
            };
        }
        let mut text = String::with_capacity(doc.text().len());
        let mut last = 0;
        for source in ranges {
            text.push_str(&doc.text()[last..source.start]);
            last = source.end;
            gaps.push(Gap {
                source,
                at: text.len(),
            });
        }
        text.push_str(&doc.text()[last..]);
        let temp = Document::new(text, doc.revision()).expect("deletions only");
        Self {
            doc: Some(temp),
            gaps,
            targets: Vec::new(),
        }
    }

    // The first byte lies after a deletion at its position. The last
    // byte lies before one at the end of this half-open range.
    pub fn lift(&self, range: &Range<usize>) -> (Range<usize>, &[Gap]) {
        let left = self.gaps.partition_point(|g| g.at <= range.start);
        let right = self.gaps.partition_point(|g| g.at < range.end);
        let lost = |n: usize| match n {
            0 => 0,
            n => self.gaps[n - 1].source.end - self.gaps[n - 1].at,
        };
        let source = range.start + lost(left)..range.end + lost(right);
        (source, &self.gaps[left..right])
    }
}

// Only plain math tokens. In particular there is no text mode, control
// sequence, comment or macro argument here. The equals itself survives,
// so removing math whitespace cannot run the two sides together.
fn simple(tex: &str) -> bool {
    tex.chars()
        .all(|c| c.is_alphanumeric() || " \t\r\n+-*/=().,:<>".contains(c))
}

fn seams(doc: &Document) -> Vec<Range<usize>> {
    let text = doc.text();
    if !text.contains('=') || !(text.contains(r"\(") || text.contains(r"\[") || text.contains("$$"))
    {
        return Vec::new();
    }
    let mut lines = Lines::default();
    lines.read(text);
    let mut gaps = Vec::new();
    let trim = [' ', '\t'];
    for i in 1..lines.count() - 1 {
        let line = lines.content(i, text);
        if text[line.clone()].trim_matches(trim) != "=" {
            continue;
        }
        let prev = lines.content(i - 1, text);
        let next = lines.content(i + 1, text);
        let before = block_at(doc, prev.start);
        let here = block_at(doc, line.start);
        let after = block_at(doc, next.start);
        if ![before, here, after]
            .into_iter()
            .all(|b| matches!(b.body.kind, Kind::Paragraph | Kind::Heading { level: 1 }))
            || (before.at != here.at && text[prev.clone()].trim_matches(trim) != "=")
        {
            continue;
        }
        let left = prev.start + text[prev.clone()].trim_end_matches(trim).len();
        let right = next.end - text[next.clone()].trim_start_matches(trim).len();
        if left == prev.start || right == next.end {
            continue;
        }
        let eq = line.end - text[line].trim_start_matches(trim).len();
        if gaps.last() != Some(&(left..eq)) {
            gaps.push(left..eq);
        }
        gaps.push(eq + 1..right);
    }
    gaps
}
