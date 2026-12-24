//! Source lines by CommonMark: LF, CR, and CRLF as one.

use std::ops::Range;

/// The start of every line. A text that ends in a line ending, and an empty
/// one, have a last line without bytes.
#[derive(Debug, Default)]
pub(crate) struct Lines(Vec<u32>);

impl Lines {
    /// O(n); allocates only while the table grows.
    pub fn read(&mut self, text: &str) {
        self.0.clear();
        self.0.push(0);
        let bytes = text.as_bytes();
        for (i, b) in bytes.iter().enumerate() {
            if *b == b'\n' || (*b == b'\r' && bytes.get(i + 1) != Some(&b'\n')) {
                self.0.push(i as u32 + 1);
            }
        }
    }

    pub fn count(&self) -> usize {
        self.0.len()
    }

    /// Start of line `line`, from 0. Past the last line, the end of the text.
    pub fn start(&self, line: usize, text: &str) -> usize {
        self.0.get(line).map_or(text.len(), |s| *s as usize)
    }

    /// Lines `lines`, with the ending of the last one.
    pub fn range(&self, lines: Range<usize>, text: &str) -> Range<usize> {
        self.start(lines.start, text)..self.start(lines.end, text)
    }

    /// Line `line` without its ending.
    pub fn content(&self, line: usize, text: &str) -> Range<usize> {
        let range = self.range(line..line + 1, text);
        range.start..range.start + text[range].trim_end_matches(['\n', '\r']).len()
    }
}
