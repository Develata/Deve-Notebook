//! Inline content: what a paragraph, a heading or a cell displays.

use std::ops::Range;

use comrak::{
    Node,
    arena_tree::NodeEdge,
    nodes::{NodeLink, NodeValue, TableAlignment},
};

use super::{
    align::{self, Piece, Spelling},
    block::{Checked, Fault, Writer},
    dialect::{self, LineStart},
    entity,
    model::{Align, Break, MarkKind, Str, What},
};

impl<'a> Writer<'a> {
    pub fn table(&mut self, node: Node<'_>, alignments: &[TableAlignment]) -> Checked {
        for row in node.children() {
            let data = row.data();
            let NodeValue::TableRow(kind) = &data.value else {
                return Err(Fault);
            };
            let range = self.src.range(data.sourcepos).ok_or(Fault)?;
            let header = kind.header;
            self.mark(range, MarkKind::Row { header });
            for (cell, align) in row.children().zip(alignments) {
                let range = self.src.range(cell.data().sourcepos).ok_or(Fault)?;
                let align = match align {
                    TableAlignment::None => Align::None,
                    TableAlignment::Left => Align::Left,
                    TableAlignment::Center => Align::Center,
                    TableAlignment::Right => Align::Right,
                };
                self.mark(range, MarkKind::Cell { align });
                self.inlines(cell, true)?;
            }
        }
        Ok(())
    }

    /// Displays the inline content of a paragraph, a heading or a cell, from
    /// the start of the block on.
    pub fn inlines(&mut self, node: Node<'_>, cell: bool) -> Checked {
        let from = self.base;
        let mut line = LineStart::default();
        // The end of the last extended autolink.
        let mut address = 0;
        for edge in node.traverse().skip(1) {
            let NodeEdge::Start(inline) = edge else {
                continue;
            };
            let data = inline.data();
            let range = self.src.range(data.sourcepos).ok_or(Fault)?;
            if range.start < from {
                // The marker line of an alert, which is a block of its own.
                continue;
            }
            line.enter(&data.value, &range);
            if let NodeValue::Text(literal) = &data.value {
                self.text(range.clone(), literal, cell, range.end > address)?;
                continue;
            }
            if matches!(data.value, NodeValue::Link(_))
                && dialect::is_extended(self.src.text, &range)
            {
                address = range.end;
            }
            self.inline(&data.value, range, cell, &line)?;
        }
        Ok(())
    }

    fn inline(
        &mut self,
        value: &NodeValue,
        range: Range<usize>,
        cell: bool,
        line: &LineStart,
    ) -> Checked {
        let text = self.src.text;
        match value {
            // The character is a text inside; the backslash is in no node.
            NodeValue::Escaped => Ok(()),
            NodeValue::SoftBreak | NodeValue::LineBreak => {
                let next = align::line_end(text, range.start, text.len()).1;
                let kind = match value {
                    NodeValue::SoftBreak => Break::Soft,
                    _ => Break::Hard,
                };
                self.put(range.start..next, What::Break(kind))
            }
            NodeValue::Code(code) => {
                let n = code.num_backticks;
                if range.len() < 2 * n {
                    return Err(Fault);
                }
                self.mark(range.clone(), MarkKind::Code);
                self.span_of_code(range.start + n..range.end - n, &code.literal, cell)
            }
            NodeValue::HtmlInline(html) => {
                if html.starts_with("<!--") {
                    self.put(range, What::Comment)
                } else if is_line_break(html) {
                    self.put(range, What::Break(Break::Tag))
                } else {
                    self.mark(range.clone(), MarkKind::Html);
                    self.literal(range, html, cell)
                }
            }
            NodeValue::Emph(_) => {
                self.mark(range, MarkKind::Emph);
                Ok(())
            }
            NodeValue::Strong(_) => {
                self.mark(range, MarkKind::Strong);
                Ok(())
            }
            NodeValue::Strikethrough(_) => {
                self.mark(range, MarkKind::Strike);
                Ok(())
            }
            NodeValue::Link(link) => {
                if !dialect::wrong_link(text, &range, line) {
                    let (url, title) = self.target(&range, link)?;
                    self.mark(range, MarkKind::Link { url, title });
                }
                Ok(())
            }
            NodeValue::Image(link) => {
                let (url, title) = self.target(&range, link)?;
                self.mark(range, MarkKind::Image { url, title });
                Ok(())
            }
            NodeValue::FootnoteReference(note) => {
                let label = self.body.intern(&note.name);
                let number = note.ix;
                self.put(range, What::Footnote { label, number })
            }
            NodeValue::Math(math) => {
                if dialect::wrong_math(text, &range) {
                    let inner = range.start + 1..range.end - 1;
                    self.plain(range.start..inner.start)?;
                    self.literal(inner.clone(), &math.literal, cell)?;
                    return self.plain(inner.end..range.end);
                }
                let tex = self.body.intern(&math.literal);
                let display = math.display_math;
                self.put(range, What::Math { display, tex })
            }
            _ => Err(Fault),
        }
    }

    /// Text that comrak took without decoding anything in it.
    fn literal(&mut self, range: Range<usize>, literal: &str, cell: bool) -> Checked {
        let how = Spelling {
            newline: b'\n',
            cell,
        };
        let mut pieces = std::mem::take(self.pieces);
        pieces.clear();
        if !align::align(self.src.seen, range, literal, how, &mut pieces) {
            return Err(Fault);
        }
        for piece in &pieces {
            match piece {
                Piece::Same(r) => self.plain(r.clone())?,
                Piece::Newline(r) => self.put(r.clone(), What::Break(Break::Soft))?,
            }
        }
        *self.pieces = pieces;
        Ok(())
    }

    /// The inside of a code span: line endings are spaces, and one space at
    /// each end may have been dropped.
    fn span_of_code(&mut self, inner: Range<usize>, literal: &str, cell: bool) -> Checked {
        let how = Spelling {
            newline: b' ',
            cell,
        };
        let mut pieces = std::mem::take(self.pieces);
        pieces.clear();
        let seen = self.src.seen;
        let mut shown = 0..literal.len();
        if !align::align(seen, inner.clone(), literal, how, &mut pieces) {
            pieces.clear();
            let padded = format!(" {literal} ");
            if !align::align(seen, inner, &padded, how, &mut pieces) {
                return Err(Fault);
            }
            shown = 1..literal.len() + 1;
        }
        let mut at = 0;
        for piece in &pieces {
            match piece {
                Piece::Same(r) => {
                    let from = shown.start.saturating_sub(at).min(r.len());
                    let to = (shown.end - at).min(r.len());
                    self.plain(r.start + from..r.start + to)?;
                    at += r.len();
                }
                Piece::Newline(r) => {
                    if shown.contains(&at) {
                        let space = self.body.intern(" ");
                        self.put(r.clone(), What::Decoded(space))?;
                    }
                    at += 1;
                }
            }
        }
        *self.pieces = pieces;
        Ok(())
    }

    /// Text in which entities, unless `entities` is false, and `\|` in a cell
    /// stand for something else.
    fn text(&mut self, range: Range<usize>, literal: &str, cell: bool, entities: bool) -> Checked {
        let seen = &self.src.seen[range.clone()];
        if seen == literal {
            return self.plain(range);
        }
        let mut rest = literal;
        let (mut from, mut at) = (0, 0);
        while let Some(i) = seen[at..].find(['&', '\\']) {
            at += i;
            let decoded = if seen[at..].starts_with('&') {
                self.entities.decode(&seen[at..]).filter(|_| entities)
            } else {
                (cell && seen[at..].starts_with("\\|")).then_some((1, ""))
            };
            let Some((len, value)) = decoded else {
                at += 1;
                continue;
            };
            rest = rest.strip_prefix(&seen[from..at]).ok_or(Fault)?;
            rest = rest.strip_prefix(value).ok_or(Fault)?;
            let here = range.start + at..range.start + at + len;
            let shown = if value.is_empty() {
                What::Hidden
            } else {
                What::Decoded(self.body.intern(value))
            };
            self.plain(range.start + from..here.start)?;
            self.put(here, shown)?;
            at += len;
            from = at;
        }
        if rest != &seen[from..] {
            return Err(Fault);
        }
        self.plain(range.start + from..range.end)
    }

    /// The target and the title of a link or an image.
    fn target(&mut self, range: &Range<usize>, link: &NodeLink) -> Result<(Str, Str), Fault> {
        let masked = self.src.seen[range.clone()] != self.src.text[range.clone()];
        if masked && link.reference.is_none() {
            return self.masked_target(range, link);
        }
        Ok((self.body.intern(&link.url), self.body.intern(&link.title)))
    }

    /// The same for a link in which a byte was masked: the byte may lie in its
    /// target. comrak reads the target once more, from the real text.
    fn masked_target(
        &mut self,
        range: &Range<usize>,
        link: &NodeLink,
    ) -> Result<(Str, Str), Fault> {
        let real = &self.src.text[range.clone()];
        let seen = &self.src.seen[range.clone()];
        if !real.starts_with(['[', '!']) {
            // The address is the text itself, perhaps with a scheme before it.
            // Without a `<` in front, a `>` at the end is a part of it.
            let address = |s: &'a str| s.strip_prefix('<').map_or(s, |s| &s[..s.len() - 1]);
            let scheme = link.url.strip_suffix(address(seen)).ok_or(Fault)?;
            let url = format!("{scheme}{}", address(real));
            return Ok((self.body.intern(&url), self.body.intern("")));
        }
        // A target has no bracket that is not escaped or paired, so its start is
        // the last `](` whose tail comrak reads as the same target.
        for (at, _) in real.rmatch_indices("](") {
            let tail = |s: &str| entity::reparse_link(&unprefixed(&s[at..]));
            if tail(seen).is_some_and(|(url, title)| url == link.url && title == link.title)
                && let Some((url, title)) = tail(real)
            {
                return Ok((self.body.intern(&url), self.body.intern(&title)));
            }
        }
        Err(Fault)
    }
}

/// `s` without the prefixes of its continuation lines.
fn unprefixed(s: &str) -> String {
    s.split_inclusive(['\n', '\r'])
        .enumerate()
        .map(|(i, line)| match i {
            0 => line,
            _ => line.trim_start_matches([' ', '\t', '>']),
        })
        .collect()
}

/// `<br>`, `<br/>` or `<br />` in any case, without attributes.
fn is_line_break(html: &str) -> bool {
    ["<br>", "<br/>", "<br />"]
        .iter()
        .any(|tag| html.eq_ignore_ascii_case(tag))
}
