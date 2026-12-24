//! comrak set to the product dialect, and the blocks that it reads otherwise
//! than ADR 0022 §4 has it. They are read by [`reader`].
//!
//! - It accepts too much: Unicode whitespace beside a `$`, and an extended
//!   autolink in the middle of a word. It reads from left to right, so a block
//!   without a wrong formula or link in its tree has none of these faults.
//! - It misses the end of a comment, of data or of an instruction ([`PASSED`]).
//!   The tree does not show that, but the text does.

use std::{
    collections::{HashMap, hash_map::Entry},
    ops::Range,
};

use comrak::{
    Node, Options,
    nodes::{NodeValue, Sourcepos},
};

use super::{
    block::Fault,
    content::{self, Content},
    entity::{self, Tables},
    lines::Lines,
    reader::{self, Reading, References, Rules},
};

pub(crate) fn options() -> Options<'static> {
    let mut options = Options::default();
    let extension = &mut options.extension;
    extension.table = true;
    extension.strikethrough = true;
    extension.tasklist = true;
    extension.autolink = true;
    extension.footnotes = true;
    extension.math_dollars = true;
    extension.math_dollars_block = false;
    extension.math_code = true;
    extension.math_latex = true;
    // Alerts and front matter are read by the adapter.
    options.parse.leave_footnote_definitions = true;
    options.parse.leave_link_reference_definitions = true;
    options.parse.escaped_char_spans = true;
    options
}

/// Ends of a comment, of data and of an instruction with one more sign before
/// them. The patterns of comrak take that sign and the next ones as a pair or a
/// triple, and so step over the end.
pub(crate) const PASSED: [&str; 3] = ["--->", "]]]>", "??>"];

/// The text, and where its lines are.
#[derive(Clone, Copy)]
pub(crate) struct Source<'a> {
    pub text: &'a str,
    pub lines: &'a Lines,
    /// Lines of front matter, which comrak did not see.
    pub front: usize,
}

impl Source<'_> {
    /// The byte range of a comrak position; `None` if it is not one of this
    /// text. An empty cell gives an empty range.
    pub fn range(&self, at: Sourcepos) -> Option<Range<usize>> {
        let line = |n: usize| {
            let line = n.checked_sub(1)? + self.front;
            (line < self.lines.count()).then(|| self.lines.start(line, self.text))
        };
        let start = line(at.start.line)? + at.start.column.checked_sub(1)?;
        let end = line(at.end.line)? + at.end.column;
        self.text.get(start..end).map(|_| start..end)
    }
}

/// Who reads the inlines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Who {
    /// comrak, except where the dialect overrules it.
    #[default]
    Product,
    /// comrak alone.
    #[cfg(test)]
    Comrak,
    /// The reader alone, by these rules.
    #[cfg(test)]
    Reader(Rules),
}

/// A block or a cell that was read again.
struct Again {
    /// Where it lies in the text.
    range: Range<usize>,
    /// `None` if its lines could not be found.
    read: Option<(Content, Reading)>,
}

/// What comrak's tree does not say, or says wrongly.
#[derive(Default)]
pub(crate) struct Overrules {
    /// In the order of the text.
    again: Vec<Again>,
    references: References,
    /// The footnotes with a reference, by their folded label: their place in
    /// the order of first references, from 1.
    numbers: HashMap<String, u32>,
}

impl Overrules {
    /// O(bytes + nodes · log bytes).
    pub fn of(root: Node<'_>, src: Source<'_>, tables: &mut Tables, who: Who) -> Self {
        let mut wrong: Vec<Node<'_>> = Vec::new();
        let mut footnotes = false;
        // Hardly any text has one.
        let mut passed: Vec<usize> = PASSED
            .iter()
            .flat_map(|end| src.text.match_indices(end))
            .map(|(at, _)| at)
            .collect();
        passed.sort_unstable();
        let holds_passed = |node: Node<'_>| {
            !passed.is_empty()
                && src.range(node.data().sourcepos).is_some_and(|range| {
                    let next = passed.partition_point(|at| *at < range.start);
                    passed.get(next).is_some_and(|at| *at < range.end)
                })
        };
        // The last node that holds inlines, and whether it is in the list.
        let (mut block, mut known) = (root, true);
        for node in root.descendants() {
            let value = &node.data().value;
            footnotes |= matches!(value, NodeValue::FootnoteDefinition(_));
            if let NodeValue::Paragraph | NodeValue::Heading(_) | NodeValue::TableCell = value {
                (block, known) = (node, false);
            }
            let read_again = match who {
                Who::Product => {
                    is_wrong(node, src) || (node.same_node(block) && holds_passed(node))
                }
                #[cfg(test)]
                Who::Comrak => false,
                #[cfg(test)]
                Who::Reader(_) => node.same_node(block),
            };
            if read_again && !known {
                wrong.push(block);
                known = true;
            }
        }
        if wrong.is_empty() && !footnotes {
            return Self::default();
        }
        let rules = match who {
            #[cfg(test)]
            Who::Reader(rules) => rules,
            _ => Rules::Dialect,
        };
        let mut references =
            References::of(root, src.text.len() - src.lines.start(src.front, src.text));
        let mut again = Vec::with_capacity(wrong.len());
        for node in wrong {
            // Cells without bytes hold nothing, and several can lie at one place.
            let range = src.range(node.data().sourcepos);
            let Some(range) = range.filter(|r| !r.is_empty()) else {
                continue;
            };
            let content = match node.data().value {
                NodeValue::TableCell => content::of_cell(node, src),
                _ => content::of_block(node, src, content::before_table(node)),
            };
            let read = content.ok().map(|content| {
                let reading = reader::read(&content, &mut references, tables, rules);
                (content, reading)
            });
            again.push(Again { range, read });
        }
        // `reading` searches them.
        debug_assert!(again.is_sorted_by(|a, b| ends(&a.range) < ends(&b.range)));
        let mut overrules = Self {
            again,
            references,
            numbers: HashMap::new(),
        };
        if footnotes {
            overrules.number(root, src);
        }
        overrules
    }

    /// What was read again at `range`, if anything was.
    pub fn reading(&self, range: &Range<usize>) -> Result<Option<(&Content, &Reading)>, Fault> {
        let Ok(i) = (self.again).binary_search_by_key(&ends(range), |a| ends(&a.range)) else {
            return Ok(None);
        };
        let (content, reading) = self.again[i].read.as_ref().ok_or(Fault)?;
        Ok(Some((content, reading)))
    }

    /// The label of a footnote as its definition has it, and its number.
    pub fn note(&self, label: &str) -> Option<(&str, Option<u32>)> {
        let (folded, label) = reader::note(&self.references, label)?;
        Some((label, self.numbers.get(folded).copied()))
    }

    /// Bytes that the reader looked at.
    pub fn steps(&self) -> usize {
        let readings = self.again.iter().filter_map(|a| a.read.as_ref());
        readings.map(|(_, reading)| reading.steps).sum()
    }

    pub fn count(&self) -> usize {
        self.again.len()
    }

    /// Numbers the footnotes as comrak does: by the references outside of all
    /// footnotes, then by those in the footnotes found so far, and at last by
    /// those in footnotes without a reference.
    fn number(&mut self, root: Node<'_>, src: Source<'_>) {
        let mut inside: HashMap<String, Vec<String>> = HashMap::new();
        let mut in_order = Vec::new();
        for node in root.descendants() {
            if let NodeValue::FootnoteDefinition(note) = &node.data().value {
                let label = entity::label(&note.name).1;
                if !inside.contains_key(&label) {
                    let found = self.referred(node, src);
                    inside.insert(label.clone(), found);
                    in_order.push(label);
                }
            }
        }
        let mut order: Vec<String> = Vec::new();
        let mut walked = 0;
        let mut waiting = in_order.iter();
        let mut found = self.referred(root, src);
        loop {
            for label in found {
                if let Entry::Vacant(number) = self.numbers.entry(label) {
                    order.push(number.key().clone());
                    number.insert(order.len() as u32);
                }
            }
            // Every footnote is walked once.
            let next = order.get(walked).inspect(|_| walked += 1).cloned();
            let next = next.or_else(|| waiting.next().cloned());
            let Some(next) = next else {
                return;
            };
            found = inside.remove(&next).unwrap_or_default();
        }
    }

    /// The footnotes that `container` refers to, in order, but not those in the
    /// footnotes inside it.
    fn referred(&self, container: Node<'_>, src: Source<'_>) -> Vec<String> {
        let mut found = Vec::new();
        let mut waiting: Vec<_> = container.children().collect();
        waiting.reverse();
        while let Some(node) = waiting.pop() {
            let data = node.data();
            match &data.value {
                NodeValue::FootnoteDefinition(_) => continue,
                NodeValue::FootnoteReference(note) => found.push(entity::label(&note.name).1),
                NodeValue::Paragraph | NodeValue::Heading(_) | NodeValue::TableCell => {
                    let range = src.range(data.sourcepos);
                    let again = range.map_or(Ok(None), |range| self.reading(&range));
                    if let Ok(Some((_, reading))) = again {
                        found.extend(reading.notes.iter().cloned());
                        continue;
                    }
                }
                _ => {}
            }
            let from = waiting.len();
            waiting.extend(node.children());
            waiting[from..].reverse();
        }
        found
    }
}

/// Two blocks or cells with bytes never have the same.
fn ends(range: &Range<usize>) -> (usize, usize) {
    (range.start, range.end)
}

/// Whether comrak accepted something at `node` that the dialect refuses. In
/// doubt it did: the reader is right about everything.
fn is_wrong(node: Node<'_>, src: Source<'_>) -> bool {
    let data = node.data();
    match &data.value {
        NodeValue::Math(_) => (src.range(data.sourcepos)).is_some_and(|r| wrong_math(src.text, &r)),
        NodeValue::Link(_) => (src.range(data.sourcepos)).is_some_and(|r| wrong_link(src.text, &r)),
        // comrak drops what it has read in the label.
        NodeValue::FootnoteReference(note) => note.name.contains('$'),
        _ => false,
    }
}

/// Whether `$…$` at `range` has Unicode whitespace inside a delimiter. comrak
/// tests space, tab and line endings only.
fn wrong_math(text: &str, range: &Range<usize>) -> bool {
    let Some(inner) = text[range.clone()]
        .strip_prefix('$')
        .and_then(|s| s.strip_suffix('$'))
    else {
        return false;
    };
    !inner.starts_with(['$', '`'])
        && (inner.starts_with(char::is_whitespace) || inner.ends_with(char::is_whitespace))
}

/// Whether the link at `range` is an extended autolink, one without brackets.
pub(crate) fn is_extended(text: &str, range: &Range<usize>) -> bool {
    !text[range.clone()].starts_with(['[', '<', '!'])
}

/// Whether the link at `range` is an extended autolink in a place where GFM
/// does not start one: it may follow a line start, whitespace, `*`, `_`, `~`
/// or `(`. The marker of a container before it is in doubt.
fn wrong_link(text: &str, range: &Range<usize>) -> bool {
    let before = text[..range.start].chars().next_back();
    is_extended(text, range) && before.is_some_and(|c| !c.is_whitespace() && !"*_~(".contains(c))
}
