//! What a document is made of, in the terms of the dialect (ADR 0022 §4).
//!
//! No type of comrak appears here. Layout, reveal and the HTML writer of the
//! tests read this model and nothing else.

use std::ops::Range;

/// A string in [`Body::text`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Str {
    at: u32,
    len: u32,
}

/// One block: whole source lines, shown as one piece.
///
/// **Invariants** (checked by `Body::check` in the tests):
/// 1. `spans` are ascending, not empty, and cover `0..len` without gaps, so
///    every byte of the source is accounted for.
/// 2. `marks` nest: two of them are disjoint or one contains the other, and an
///    outer mark comes before the marks inside it.
/// 3. A mark starts and ends between two spans, or inside hidden syntax, so one
///    span has one style.
///
/// Offsets are relative to the block, so a block that only moved is unchanged.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Body {
    pub kind: Kind,
    /// Length in bytes, with the line ending of the last line.
    pub len: u32,
    /// The containers around the block, outermost first.
    pub path: Vec<Container>,
    pub spans: Vec<Span>,
    pub marks: Vec<Mark>,
    /// The strings that [`Str`] points into: what the source spells
    /// differently from what is meant.
    pub text: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Kind {
    /// Lines without content. `lines` counts them; the last one of a document
    /// may have no bytes at all, and is still a place for a caret.
    Blank {
        lines: u32,
    },
    Paragraph,
    Heading {
        level: u8,
    },
    /// Code, line for line. `info` is the whole info string.
    Code {
        fence: Fence,
        info: Str,
    },
    /// A `math` fence. Its one object is the formula.
    Math,
    /// Raw HTML: literal source, except for its comments.
    Html,
    /// Rows and cells are marks.
    Table {
        columns: u32,
    },
    Rule,
    /// A link reference definition.
    Definition,
    FrontMatter,
    /// The first line of an alert.
    AlertMarker,
    /// Shown as it is written: a later duplicate of a footnote, or a block
    /// whose mapping failed its check.
    #[default]
    Source,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fence {
    Indented,
    Plain,
    Mermaid,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Container {
    /// This block is the first one of the container. Two neighbours are in
    /// the same container exactly if the second one does not open it.
    pub opens: bool,
    pub kind: Within,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Within {
    Quote {
        alert: Option<Alert>,
    },
    Item {
        /// The item is the first one of its list.
        opens_list: bool,
        /// The number of an ordered item, and the character after it.
        number: Option<(u32, u8)>,
        tight: bool,
        /// Whether a task item is checked.
        task: Option<bool>,
    },
    Footnote {
        label: Str,
        /// The place of its first reference among all of them, from 1.
        number: Option<u32>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Alert {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

/// A stretch of source and what is displayed for it. It ends where the next
/// one starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Span {
    pub start: u32,
    pub what: What,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum What {
    /// The source bytes themselves. Never contains NUL or a line ending.
    Text,
    /// Something else in their place.
    Decoded(Str),
    /// NUL, displayed as U+FFFD and yet not one.
    Nul,
    /// Syntax: nothing is displayed.
    Hidden,
    /// An HTML comment: nothing is displayed.
    Comment,
    Break(Break),
    Math {
        display: bool,
        tex: Str,
    },
    /// A footnote reference: the label, and the number of the footnote.
    Footnote {
        label: Str,
        number: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Break {
    /// A line ending inside a paragraph.
    Soft,
    /// Two spaces or a backslash before a line ending.
    Hard,
    /// `<br>`.
    Tag,
    /// The end of one line of code, HTML or source.
    Line,
}

/// An inline construct with everything that belongs to it, delimiters
/// included.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Mark {
    pub start: u32,
    pub end: u32,
    pub kind: MarkKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum MarkKind {
    Emph,
    Strong,
    Strike,
    Code,
    /// Inline HTML without effect, shown as source.
    Html,
    Link {
        url: Str,
        title: Str,
    },
    /// The marks and spans inside are its alternative text.
    Image {
        url: Str,
        title: Str,
    },
    /// The brackets of a task item and what is between them.
    Task,
    Row {
        header: bool,
    },
    Cell {
        align: Align,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Align {
    None,
    Left,
    Center,
    Right,
}

impl Body {
    /// Empties the body and keeps its memory.
    pub fn clear(&mut self) {
        self.kind = Kind::Source;
        self.len = 0;
        self.path.clear();
        self.spans.clear();
        self.marks.clear();
        self.text.clear();
    }

    /// Adds a string to [`Body::text`].
    pub fn intern(&mut self, s: &str) -> Str {
        let at = self.text.len() as u32;
        self.text.push_str(s);
        Str {
            at,
            len: s.len() as u32,
        }
    }

    pub fn get(&self, s: Str) -> &str {
        &self.text[s.at as usize..(s.at + s.len) as usize]
    }

    /// The spans with their ranges in the block.
    pub fn spans(&self) -> impl Iterator<Item = (Range<usize>, What)> + '_ {
        let ends = self.spans.iter().skip(1).map(|s| s.start);
        self.spans
            .iter()
            .zip(ends.chain([self.len]))
            .map(|(s, end)| (s.start as usize..end as usize, s.what))
    }

    /// The same from the span on that has the byte at `start`. O(log spans).
    pub fn spans_from(&self, start: usize) -> impl Iterator<Item = (Range<usize>, What)> + '_ {
        let next = self.spans.partition_point(|s| s.start as usize <= start);
        let own = &self.spans[next.saturating_sub(1)..];
        let ends = own.iter().skip(1).map(|s| s.start).chain([self.len]);
        own.iter()
            .zip(ends)
            .map(|(s, end)| (s.start as usize..end as usize, s.what))
    }

    /// Appends what is displayed for `what` to `out`. `source` is the text of
    /// the block. Formulas and footnotes give their source, breaks a newline.
    pub fn display(&self, source: &str, range: Range<usize>, what: What, out: &mut String) {
        match what {
            What::Text | What::Math { .. } | What::Footnote { .. } => {
                out.push_str(&source[range]);
            }
            What::Decoded(s) => out.push_str(self.get(s)),
            What::Nul => out.push('\u{fffd}'),
            What::Hidden | What::Comment => {}
            What::Break(_) => out.push('\n'),
        }
    }

    /// Says of places that ascend whether they are in the alternative text of an
    /// image. Nothing in there is a link, and no formula has a number.
    pub fn in_images(&self) -> impl FnMut(u32) -> bool {
        let is_image = |m: &&Mark| matches!(m.kind, MarkKind::Image { .. });
        let mut images = self.marks.iter().filter(is_image).peekable();
        let mut end = 0;
        move |at| {
            while let Some(image) = images.next_if(|image| image.start <= at) {
                end = end.max(image.end);
            }
            at < end
        }
    }

    /// Says which invariant is broken, if one is. `source` is the text of the
    /// block.
    #[cfg(test)]
    pub fn check(&self, source: &str) -> Result<(), String> {
        if source.len() != self.len as usize {
            return Err(format!("{} bytes, not {}", source.len(), self.len));
        }
        if self.len > 0 && self.spans.first().is_none_or(|s| s.start != 0) {
            return Err("the spans do not start at 0".into());
        }
        for (range, what) in self.spans() {
            if range.is_empty() || range.end > source.len() {
                return Err(format!("span {range:?} is empty or outside"));
            }
            let Some(s) = source.get(range.clone()) else {
                return Err(format!("span {range:?} cuts a character"));
            };
            if what == What::Text && s.contains(['\0', '\n', '\r']) {
                return Err(format!("text {range:?} has a control character"));
            }
        }
        let mut open: Vec<Mark> = Vec::new();
        for mark in &self.marks {
            // An empty cell at the end of its row is still inside the row.
            let empty = mark.start == mark.end;
            while open
                .last()
                .is_some_and(|o| o.end < mark.start || (o.end == mark.start && !empty))
            {
                open.pop();
            }
            if mark.start > mark.end || open.last().is_some_and(|o| mark.end > o.end) {
                return Err(format!("{mark:?} is not inside {:?}", open.last()));
            }
            if source.get(mark.start as usize..mark.end as usize).is_none() {
                return Err(format!("{mark:?} cuts a character"));
            }
            open.push(*mark);
            for at in [mark.start, mark.end] {
                let next = self.spans.partition_point(|s| s.start <= at);
                let inside = next.checked_sub(1).map(|i| self.spans[i]);
                if at < self.len && inside.is_some_and(|s| s.start < at && s.what != What::Hidden) {
                    return Err(format!("{mark:?} cuts {inside:?}"));
                }
            }
        }
        Ok(())
    }
}
