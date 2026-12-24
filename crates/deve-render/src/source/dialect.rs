//! comrak set to the product dialect, and the two acceptances that ADR 0022
//! takes back: Unicode whitespace beside a `$`, and an extended autolink in the
//! middle of a word.
//!
//! **Why a second parse.** After a wrong formula or link the rest of the
//! paragraph reads differently: in `$` U+00A0 `x$y$` the formula is `y`. So
//! comrak is shown a copy in which the byte that opened the wrong construct is
//! `%`, which means nothing to it, neither inline nor at the start of a block.
//! Offsets do not move, and what is displayed always comes from the real text.
//!
//! **Why the dollars before it as well.** comrak pairs a `$` only with the next
//! unescaped one, and turns it into text if that pair fails. Without the masked
//! `$`, an earlier one that has already failed would find a later partner. A
//! failed `$` is text for good, because comrak reads from left to right, so
//! masking it changes nothing else.

use std::ops::Range;

use comrak::{
    Node, Options,
    arena_tree::NodeEdge,
    nodes::{NodeLink, NodeValue, Sourcepos},
};

use super::lines::Lines;

/// Parses of one text at most. Each one settles at least the first wrong
/// construct of every paragraph; what is still wrong after the last parse
/// becomes text where it stands.
pub(crate) const MAX_PARSES: u32 = 8;

/// A byte without meaning in Markdown, HTML and TeX delimiters.
const INERT: u8 = b'%';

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

/// The text as it is and as comrak saw it. Both have the same length, and the
/// same line endings.
#[derive(Clone, Copy)]
pub(crate) struct Source<'a> {
    pub text: &'a str,
    pub seen: &'a str,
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

/// Follows the inline nodes of one paragraph, heading or cell and knows where
/// the current source line begins, without the prefixes of its containers.
#[derive(Default)]
pub(crate) struct LineStart {
    at: Option<usize>,
}

impl LineStart {
    /// Call for every inline node in document order.
    pub fn enter(&mut self, value: &NodeValue, range: &Range<usize>) {
        match value {
            NodeValue::SoftBreak | NodeValue::LineBreak => self.at = None,
            _ => {
                self.at.get_or_insert(range.start);
            }
        }
    }
}

/// Whether `$…$` at `range` has Unicode whitespace inside a delimiter. comrak
/// tests space, tab and line endings only.
pub(crate) fn wrong_math(text: &str, range: &Range<usize>) -> bool {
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
/// or `(`.
pub(crate) fn wrong_link(text: &str, range: &Range<usize>, line: &LineStart) -> bool {
    is_extended(text, range)
        && line.at != Some(range.start)
        && text[..range.start]
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_whitespace() && !"*_~(".contains(c))
}

/// The byte that made comrak see a link, if undoing the link means reading its
/// text again. An address is found in text that has already been read, so it
/// never does.
fn trigger(text: &str, range: &Range<usize>) -> Option<usize> {
    let link = &text[range.clone()];
    let at = match link.find("://") {
        Some(colon) => colon,
        None if link.starts_with("www.") => 3,
        None => return None,
    };
    link.contains(['\\', '`', '*', '_', '~', '$', '<', '[', ']', '!', '&'])
        .then_some(range.start + at)
}

/// Whether the text between the brackets of `link` is also its label. Masking
/// a byte in there would lose the link.
fn labelled(link: &NodeLink) -> bool {
    link.reference.is_some()
}

/// The bytes to mask before the text is parsed again; none if comrak and the
/// dialect agree, or if every difference can be undone in place. O(nodes).
pub(crate) fn wrong(root: Node<'_>, source: Source<'_>, masks: &mut Vec<usize>) {
    masks.clear();
    let text = source.text;
    let mut line = LineStart::default();
    // The `$` that are text so far in this paragraph.
    let mut failed: Vec<usize> = Vec::new();
    // Nothing after a construct to undo is certain.
    let mut settled = false;
    let mut labels = 0;
    // Inside an address, where no `$` is read.
    let mut address = false;
    for edge in root.traverse() {
        let node = match edge {
            NodeEdge::Start(node) => node,
            NodeEdge::End(node) => {
                if let NodeValue::Link(l) | NodeValue::Image(l) = &node.data().value {
                    address = false;
                    if labelled(l) {
                        labels -= 1;
                    }
                }
                continue;
            }
        };
        let data = node.data();
        if data.value.block() {
            line = LineStart::default();
            failed.clear();
            settled = false;
            continue;
        }
        let range = source.range(data.sourcepos);
        if let Some(range) = &range {
            line.enter(&data.value, range);
        }
        match (&data.value, range) {
            (NodeValue::Link(l) | NodeValue::Image(l), range) => {
                address = range
                    .as_ref()
                    .is_some_and(|r| !text[r.clone()].starts_with(['[', '!']));
                if labelled(l) {
                    labels += 1;
                } else if labels == 0
                    && let Some(range) = range
                    && wrong_link(text, &range, &line)
                    && let Some(at) = trigger(text, &range)
                {
                    masks.push(at);
                    settled = true;
                }
            }
            (NodeValue::Text(_), Some(range)) if !settled && !address => {
                let dollars = source.seen[range.clone()].match_indices('$');
                failed.extend(dollars.map(|(i, _)| range.start + i));
            }
            (NodeValue::Math(_), Some(range))
                if !settled && labels == 0 && wrong_math(text, &range) =>
            {
                masks.append(&mut failed);
                masks.push(range.start);
                settled = true;
            }
            _ => {}
        }
    }
}

/// Puts the inert byte at every offset in `masks`.
pub(crate) fn mask(seen: String, masks: &[usize]) -> String {
    let mut bytes = seen.into_bytes();
    for at in masks {
        debug_assert!(bytes[*at].is_ascii());
        bytes[*at] = INERT;
    }
    // One ASCII byte in place of another keeps UTF-8 valid.
    String::from_utf8(bytes).expect("only ASCII bytes were replaced")
}
