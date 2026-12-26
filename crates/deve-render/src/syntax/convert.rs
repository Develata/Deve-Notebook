//! ADR 0022 §6. All parses use the same adapter as the open document.
//! A trial is private. Only edits in the original coordinates can escape.

mod join;
mod spaces;

use std::ops::Range;

use super::{Plan, SkipReason, Skipped, SyntaxError, block_at};
use crate::{
    Document,
    source::model::{Kind, What},
};
use join::{Gap, Joined};

impl Document {
    /// [`Self::convert_delimiters_with`] for a host that does not say which
    /// macros it has. Any command may be one of them, so no formula with a
    /// command is joined.
    ///
    /// # Errors
    ///
    /// The same.
    pub fn convert_delimiters(&self, scope: Option<Range<usize>>) -> Result<Plan, SyntaxError> {
        self.convert(scope, None)
    }

    /// Plan the equals-line join and conversion to dollar delimiters.
    /// None selects the whole document. Some selects exactly those bytes.
    /// `macros` is that of the [`Settings`](crate::Settings). A formula with a
    /// command that it mentions is not joined.
    /// [Plan::skipped] gives the original ranges of partial or failed changes.
    ///
    /// # Errors
    ///
    /// [SyntaxError::Range] for invalid offsets. [SyntaxError::NonIdempotent]
    /// if the formulas compete for the same bytes or the mapped selection
    /// would change again on a second run.
    pub fn convert_delimiters_with(
        &self,
        scope: Option<Range<usize>>,
        macros: &str,
    ) -> Result<Plan, SyntaxError> {
        self.convert(scope, Some(macros))
    }

    fn convert(
        &self,
        scope: Option<Range<usize>>,
        macros: Option<&str>,
    ) -> Result<Plan, SyntaxError> {
        let scope = scope.unwrap_or(0..self.text().len());
        self.text().get(scope.clone()).ok_or(SyntaxError::Range)?;
        if scope.is_empty() {
            return Ok(Plan::new(self));
        }
        let (mut plan, next) = pass(self, &scope, macros)?;
        if let Some(next) = next {
            // No edit crosses the selection. Conversion never grows the text.
            let removed = self.text().len() - next.text().len();
            let mapped = scope.start..scope.end - removed;
            if pass(&next, &mapped, macros)?.1.is_some() {
                return Err(SyntaxError::NonIdempotent);
            }
        }
        plan.skipped.sort_by_key(|s| s.range.start);
        plan.skipped.dedup();
        Ok(plan)
    }
}

struct Formula<'a> {
    range: Range<usize>,
    raw: &'a str,
    display: bool,
    tex: &'a str,
}

impl Formula<'_> {
    fn latex(&self) -> bool {
        if self.display {
            self.raw.starts_with(r"\[") && self.raw.ends_with(r"\]")
        } else {
            self.raw.starts_with(r"\(") && self.raw.ends_with(r"\)")
        }
    }
}

fn formulas(doc: &Document) -> Vec<Formula<'_>> {
    let mut result = Vec::new();
    for block in doc.blocks() {
        if block.body.kind == Kind::Math {
            continue; // A math fence is already in its own syntax.
        }
        let at = block.at as usize;
        for (span, what) in block.body.spans() {
            if let What::Math { display, tex } = what {
                let range = at + span.start..at + span.end;
                result.push(Formula {
                    raw: &doc.text()[range.clone()],
                    range,
                    display,
                    tex: block.body.get(tex),
                });
            }
        }
    }
    result
}

impl Plan {
    fn skip(&mut self, range: Range<usize>, reason: SkipReason) {
        self.skipped.push(Skipped { range, reason });
    }

    fn selected(&mut self, scope: &Range<usize>, range: &Range<usize>) -> bool {
        if scope.start <= range.start && range.end <= scope.end {
            return true;
        }
        if scope.start < range.end && range.start < scope.end {
            self.skip(range.clone(), SkipReason::Partial);
        }
        false
    }
}

// One formula owns both its joins and its delimiters. A failed reparse
// withdraws the whole group, even if its joins alone would have worked.
struct Change<'a> {
    source: Range<usize>,
    gaps: &'a [Gap],
    math: &'a Formula<'a>,
}

impl Change<'_> {
    fn append(&self, plan: &mut Plan) {
        let dollar = if self.math.display { "$$" } else { "$" };
        let start = self.source.start;
        let end = self.source.end;
        if self.math.latex() {
            plan.replace(start..start + 2, dollar);
        }
        for gap in self.gaps {
            plan.replace(gap.source.clone(), "");
        }
        if self.math.latex() {
            plan.replace(end - 2..end, dollar);
        }
    }
}

/// How many formulas of one block can fail one by one. Each costs a parse of the
/// document, so there is an end to it: then all that still fail are withdrawn
/// together, and if others fail after that, the command is refused.
const ROUNDS: usize = 64;

fn pass(
    doc: &Document,
    scope: &Range<usize>,
    macros: Option<&str>,
) -> Result<(Plan, Option<Document>), SyntaxError> {
    let mut plan = Plan::new(doc);
    let original = formulas(doc);
    let joined = Joined::select(doc, &original, scope, macros, &mut plan)?;
    let read;
    let candidates = if let Some(temp) = &joined.doc {
        read = formulas(temp);
        &read
    } else {
        &original
    };
    let mut changes = Vec::new();
    let mut targets = joined.targets.iter();
    for math in candidates {
        let (source, gaps) = joined.lift(&math.range);
        if (gaps.is_empty() && !math.latex()) || !plan.selected(scope, &source) {
            continue;
        }
        if !gaps.is_empty() && targets.next() != Some(&source) {
            return Err(SyntaxError::NonIdempotent);
        }
        changes.push(Change { source, gaps, math });
    }
    if targets.next().is_some() {
        // With just the safe seams removed some formula disappeared.
        return Err(SyntaxError::NonIdempotent);
    }
    if changes.iter().all(|c| !c.math.latex()) {
        // Only repaired existing display delimiters, or nothing to do.
        for change in changes {
            change.append(&mut plan);
        }
        return Ok((plan, joined.doc));
    }

    // R1 parses a batch in the original surroundings. The new dollars of a
    // failed candidate can take those of the candidates after it. So only the
    // first failure of each block is withdrawn, and the rest are tried again.
    //
    // A second run begins with the text of the first round, so it withdraws the
    // same candidates and has nothing to do.
    for round in 0..=ROUNDS + 1 {
        let next = preview(doc, &changes, &mut plan);
        let parsed = formulas(&next);
        let count = changes.len();
        let mut removed = 0;
        let mut failed = None;
        changes.retain(|c| {
            let start = c.source.start - removed;
            let len = c.math.raw.len()
                - if c.math.latex() && !c.math.display {
                    2
                } else {
                    0
                };
            removed += c.source.len() - len;
            let i = parsed.partition_point(|m| m.range.start < start);
            let ok = parsed.get(i).is_some_and(|m| {
                m.range == (start..start + len)
                    && m.display == c.math.display
                    && m.tex == c.math.tex
            });
            if ok {
                return true;
            }
            let block = Some(block_at(&next, start).at);
            if round < ROUNDS && failed == block {
                return true;
            }
            failed = block;
            plan.skip(c.source.clone(), SkipReason::Delimiter);
            false
        });
        if changes.len() == count {
            return Ok((plan, Some(next)));
        }
        plan.edits.clear();
        if changes.is_empty() {
            return Ok((plan, None));
        }
    }
    Err(SyntaxError::NonIdempotent)
}

fn preview(doc: &Document, changes: &[Change<'_>], plan: &mut Plan) -> Document {
    for c in changes {
        c.append(plan);
    }
    let mut text = String::with_capacity(doc.text().len());
    let mut at = 0;
    for edit in &plan.edits {
        text.push_str(&doc.text()[at..edit.range.start]);
        text.push_str(&edit.text);
        at = edit.range.end;
    }
    text.push_str(&doc.text()[at..]);
    Document::new(text, doc.revision()).expect("a conversion cannot grow the document")
}
