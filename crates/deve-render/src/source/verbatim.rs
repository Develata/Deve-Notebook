//! Blocks that are read line by line: code, HTML, definitions, and source as
//! it is.

use std::ops::Range;

use comrak::nodes::{NodeCodeBlock, Sourcepos};

use super::{
    block::{Checked, Fault, Writer},
    model::{Break, Fence, Kind, What},
};

/// One line of verbatim content.
pub(crate) struct Row {
    /// Where the content starts and ends in the text.
    range: Range<usize>,
    /// Columns left of a tab that the indentation took a part of.
    tab: u8,
    /// The start of the next line.
    next: usize,
}

impl Writer<'_> {
    /// Lines shown as they are written.
    pub fn source(&mut self, lines: Range<usize>) -> Checked {
        for line in lines {
            let content = self.src.lines.content(line, self.src.text);
            let next = self.src.lines.start(line + 1, self.src.text);
            self.plain(content.clone())?;
            self.put(content.end..next, What::Break(Break::Line))?;
        }
        Ok(())
    }

    /// A reference definition inside `quotes` block quotes.
    pub fn definition(&mut self, lines: Range<usize>, at: Sourcepos, quotes: usize) -> Checked {
        let start = self.src.range(at).ok_or(Fault)?.start;
        for line in lines.clone() {
            let content = self.src.lines.content(line, self.src.text);
            let from = if line == lines.start {
                start
            } else {
                // At most one `>` for every quote, and the blanks beside them.
                let mut from = content.start;
                for _ in 0..quotes {
                    let rest = self.src.text[from..content.end].trim_start_matches([' ', '\t']);
                    match rest.strip_prefix('>') {
                        Some(rest) => from = content.end - rest.len(),
                        None => break,
                    }
                }
                from
            };
            self.plain(from..content.end)?;
            if line + 1 < lines.end {
                let next = self.src.lines.start(line + 1, self.src.text);
                self.put(content.end..next, What::Break(Break::Line))?;
            }
        }
        Ok(())
    }

    pub fn code(
        &mut self,
        code: &NodeCodeBlock,
        at: Sourcepos,
        lines: Range<usize>,
    ) -> Result<Kind, Fault> {
        let word = code.info.split([' ', '\t', '\n', '\r']).next();
        if code.fenced && word == Some("math") {
            let tex = self.body.intern(&code.literal);
            let range = self.src.range(at).ok_or(Fault)?;
            self.put(range, What::Math { display: true, tex })?;
            return Ok(Kind::Math);
        }
        let inner = if code.fenced {
            lines.start + 1..lines.end - usize::from(code.closed)
        } else {
            lines
        };
        self.verbatim(inner, &code.literal)?;
        let rows = std::mem::take(self.rows);
        for row in &rows {
            self.row(row)?;
        }
        *self.rows = rows;
        Ok(Kind::Code {
            fence: match word {
                _ if !code.fenced => Fence::Indented,
                Some("mermaid") => Fence::Mermaid,
                _ => Fence::Plain,
            },
            info: self.body.intern(&code.info),
        })
    }

    /// Displays one verbatim line and its ending.
    fn row(&mut self, row: &Row) -> Checked {
        self.tab(row)?;
        self.plain(row.range.clone())?;
        self.put(row.range.end..row.next, What::Break(Break::Line))
    }

    /// Displays what is left of a tab before a verbatim line.
    fn tab(&mut self, row: &Row) -> Checked {
        if row.tab == 0 {
            return Ok(());
        }
        let blanks = self.body.intern(&"   "[..row.tab as usize]);
        self.put(row.range.start - 1..row.range.start, What::Decoded(blanks))
    }

    /// Finds the lines of `literal` in the source lines `lines`, into `rows`.
    /// Every one is the end of its source line, except that a tab may have been
    /// used up in part.
    fn verbatim(&mut self, lines: Range<usize>, literal: &str) -> Checked {
        self.rows.clear();
        let mut literal = literal.split_inclusive('\n');
        for line in lines {
            let content = self.src.lines.content(line, self.src.text);
            let source = &self.src.text[content.clone()];
            let Some(want) = literal.next() else {
                // Blank lines at the end of indented code belong to no block.
                if source.contains(|c| !matches!(c, ' ' | '\t' | '>')) {
                    return Err(Fault);
                }
                continue;
            };
            let want = want.strip_suffix('\n').unwrap_or(want);
            let blanks = want.len() - want.trim_start_matches(' ').len();
            let tab = (0..=blanks.min(3))
                .find(|n| {
                    source
                        .strip_suffix(&want[*n..])
                        .is_some_and(|before| *n == 0 || before.ends_with('\t'))
                })
                .ok_or(Fault)?;
            self.rows.push(Row {
                range: content.end - (want.len() - tab)..content.end,
                tab: tab as u8,
                next: self.src.lines.start(line + 1, self.src.text),
            });
        }
        match literal.next() {
            None => Ok(()),
            Some(_) => Err(Fault),
        }
    }

    /// An HTML block: comments are hidden, the rest is literal.
    pub fn html(&mut self, lines: Range<usize>, literal: &str) -> Checked {
        self.verbatim(lines, literal)?;
        let text = self.src.text;
        let rows = std::mem::take(self.rows);
        // The position of the next character to display.
        let mut from = 0;
        // Once a comment does not close, no later one does.
        let mut closes = true;
        for i in 0..rows.len() {
            let row = &rows[i].range;
            if from <= row.start {
                self.tab(&rows[i])?;
                from = row.start;
            }
            while closes
                && from <= row.end
                && let Some(at) = text[from..row.end].find("<!--")
            {
                let open = from + at;
                let Some(close) = comment_end(text, open, &rows[i..]) else {
                    closes = false;
                    break;
                };
                self.plain(from..open)?;
                self.put(open..close, What::Comment)?;
                from = close;
            }
            if from <= row.end {
                self.plain(from..row.end)?;
                self.put(row.end..rows[i].next, What::Break(Break::Line))?;
            }
        }
        *self.rows = rows;
        Ok(())
    }
}

/// The end of the comment that opens at `open` in the first of `rows`, by
/// CommonMark 0.31.2; `None` if it does not close.
fn comment_end(text: &str, open: usize, rows: &[Row]) -> Option<usize> {
    let start = open + "<!--".len();
    let first = &text[start..rows[0].range.end];
    for short in [">", "->"] {
        if first.starts_with(short) {
            return Some(start + short.len());
        }
    }
    rows.iter().find_map(|row| {
        let from = row.range.start.max(start);
        let at = text.get(from..row.range.end)?.find("-->")?;
        Some(from + at + "-->".len())
    })
}
