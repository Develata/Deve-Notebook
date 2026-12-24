//! Inline content: what a paragraph, a heading or a cell displays.

use std::ops::Range;

use comrak::{
    Node,
    arena_tree::NodeEdge,
    nodes::{NodeValue, TableAlignment},
};

use super::{
    align::{self, Spelling},
    block::{Checked, Fault, Writer},
    content::Content,
    dialect::{self, Overrules},
    model::{Align, Break, MarkKind, What},
    reader::{Construct, Piece, Reading},
};

impl Writer<'_> {
    pub fn table(
        &mut self,
        node: Node<'_>,
        alignments: &[TableAlignment],
        overrules: &Overrules,
    ) -> Checked {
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
                self.inlines(cell, true, overrules)?;
            }
        }
        Ok(())
    }

    /// Displays the inline content of a paragraph, a heading or a cell, from
    /// the start of the block on.
    pub fn inlines(&mut self, node: Node<'_>, cell: bool, overrules: &Overrules) -> Checked {
        let whole = self.src.range(node.data().sourcepos).ok_or(Fault)?;
        if let Some((content, reading)) = overrules.reading(&whole)? {
            return self.reading(content, reading, overrules);
        }
        let from = self.base;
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
            if let NodeValue::Text(literal) = &data.value {
                self.text(range.clone(), literal, cell, range.end > address)?;
                continue;
            }
            if matches!(data.value, NodeValue::Link(_))
                && dialect::is_extended(self.src.text, &range)
            {
                address = range.end;
            }
            self.inline(&data.value, range, cell, overrules)?;
        }
        Ok(())
    }

    /// The same for a content that was read by the dialect's own reader.
    fn reading(&mut self, content: &Content, reading: &Reading, notes: &Overrules) -> Checked {
        let text = self.src.text;
        // The marker line of an alert is a block of its own.
        let base = self.base;
        for mark in reading.marks.iter() {
            let range = mark.start..mark.end;
            if content.start(range.start) < base {
                continue;
            }
            let kind = match &mark.construct {
                Construct::Emph => MarkKind::Emph,
                Construct::Strong => MarkKind::Strong,
                Construct::Strike => MarkKind::Strike,
                Construct::Code => MarkKind::Code,
                Construct::Html if effect(&content.text[range.clone()]).is_some() => continue,
                Construct::Html => MarkKind::Html,
                Construct::Link { url, title } => MarkKind::Link {
                    url: self.body.intern(url),
                    title: self.body.intern(title),
                },
                Construct::Image { url, title } => MarkKind::Image {
                    url: self.body.intern(url),
                    title: self.body.intern(title),
                },
            };
            self.mark(content.range(&range, text), kind);
        }
        for token in reading.tokens.iter().filter(|t| t.start < t.end) {
            let own = token.start..token.end;
            let range = content.range(&own, text);
            if range.start < base {
                continue;
            }
            let raw = &content.text[own.clone()];
            match token.piece {
                Piece::Text | Piece::Escaped | Piece::Address => {
                    self.stretch(content, own, Break::Soft)?;
                }
                Piece::Entity => {
                    let (_, value) = self.tables.decode(raw).ok_or(Fault)?;
                    let value = self.body.intern(value);
                    self.put(range, What::Decoded(value))?;
                }
                Piece::Break(kind) => self.put(range, What::Break(kind))?,
                Piece::Code(ticks) => {
                    let inner = own.start + ticks..own.end - ticks;
                    let shown = unpadded(&content.text[inner.clone()]);
                    let shown = inner.start + shown.start..inner.start + shown.end;
                    for (piece, newline) in content.pieces(shown, text) {
                        if newline {
                            let space = self.body.intern(" ");
                            self.put(piece, What::Decoded(space))?;
                        } else {
                            self.plain(piece)?;
                        }
                    }
                }
                Piece::Math {
                    display,
                    delimiter,
                    code,
                } => {
                    let inner = &raw[delimiter..raw.len() - delimiter];
                    let tex = if code {
                        let shown = inner[unpadded(inner)].replace('\n', " ");
                        self.body.intern(&shown)
                    } else {
                        self.body.intern(inner)
                    };
                    self.put(range, What::Math { display, tex })?;
                }
                Piece::Html => match effect(raw) {
                    Some(what) => self.put(range, what)?,
                    None => self.stretch(content, own, Break::Soft)?,
                },
                Piece::Note => {
                    let (label, number) = notes.note(&raw[2..raw.len() - 1]).ok_or(Fault)?;
                    let number = number.ok_or(Fault)?;
                    let label = self.body.intern(label);
                    self.put(range, What::Footnote { label, number })?;
                }
            }
        }
        Ok(())
    }

    /// Displays a part of `content` as it is, with `end` for its line endings.
    fn stretch(&mut self, content: &Content, range: Range<usize>, end: Break) -> Checked {
        for (piece, newline) in content.pieces(range, self.src.text) {
            if newline {
                self.put(piece, What::Break(end))?;
            } else {
                self.plain(piece)?;
            }
        }
        Ok(())
    }

    fn inline(
        &mut self,
        value: &NodeValue,
        range: Range<usize>,
        cell: bool,
        notes: &Overrules,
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
                if let Some(what) = effect(html) {
                    return self.put(range, what);
                }
                self.mark(range.clone(), MarkKind::Html);
                self.literal(range, html, cell)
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
                let (url, title) = (self.body.intern(&link.url), self.body.intern(&link.title));
                self.mark(range, MarkKind::Link { url, title });
                Ok(())
            }
            NodeValue::Image(link) => {
                let (url, title) = (self.body.intern(&link.url), self.body.intern(&link.title));
                self.mark(range, MarkKind::Image { url, title });
                Ok(())
            }
            NodeValue::FootnoteReference(note) => {
                let (label, number) = notes.note(&note.name).ok_or(Fault)?;
                let number = number.ok_or(Fault)?;
                let label = self.body.intern(label);
                self.put(range, What::Footnote { label, number })
            }
            NodeValue::Math(math) => {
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
        if !align::align(self.src.text, range, literal, how, &mut pieces) {
            return Err(Fault);
        }
        for piece in &pieces {
            match piece {
                align::Piece::Same(r) => self.plain(r.clone())?,
                align::Piece::Newline(r) => self.put(r.clone(), What::Break(Break::Soft))?,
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
        let seen = self.src.text;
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
                align::Piece::Same(r) => {
                    let from = shown.start.saturating_sub(at).min(r.len());
                    let to = (shown.end - at).min(r.len());
                    self.plain(r.start + from..r.start + to)?;
                    at += r.len();
                }
                align::Piece::Newline(r) => {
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
        let seen = &self.src.text[range.clone()];
        if seen == literal {
            return self.plain(range);
        }
        let mut rest = literal;
        let (mut from, mut at) = (0, 0);
        while let Some(i) = seen[at..].find(['&', '\\']) {
            at += i;
            let decoded = if seen[at..].starts_with('&') {
                self.tables.decode(&seen[at..]).filter(|_| entities)
            } else {
                (cell && seen[at..].starts_with("\\|")).then_some((1, ""))
            };
            let Some((len, value)) = decoded else {
                // Backslashes count in pairs: the second one escapes nothing.
                at += 1 + usize::from(cell && seen[at..].starts_with("\\\\"));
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
}

/// What inline HTML does; `None` if it is shown as source.
fn effect(html: &str) -> Option<What> {
    if html.starts_with("<!--") {
        Some(What::Comment)
    } else if is_line_break(html) {
        Some(What::Break(Break::Tag))
    } else {
        None
    }
}

/// What of the inside of a code span is displayed: one blank at each end is
/// not, unless there is nothing else.
fn unpadded(inner: &str) -> Range<usize> {
    let blank = [' ', '\n'];
    let padded = inner.starts_with(blank)
        && inner.ends_with(blank)
        && inner.contains(|c| !blank.contains(&c));
    let pad = usize::from(padded);
    pad..inner.len() - pad
}

/// `<br>`, `<br/>` or `<br />` in any case, without attributes.
fn is_line_break(html: &str) -> bool {
    ["<br>", "<br/>", "<br />"]
        .iter()
        .any(|tag| html.eq_ignore_ascii_case(tag))
}
