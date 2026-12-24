//! From text to blocks (work item 6a-render, R1).
//!
//! | Module | Decides |
//! |---|---|
//! | `model` | What a block is. The only thing the rest of the crate sees |
//! | `lines`, `front` | Source lines, and front matter |
//! | `dialect` | How comrak is set up, and where the dialect overrules it |
//! | `content`, `reader`, `scan` | The inlines of a block where it does |
//! | `extract` | Containers and lines: which blocks there are |
//! | `block`, `inline`, `verbatim` | The spans and marks of one block |
//! | `map` | Between source offsets and displayed ones |
//! | `align`, `entity` | Where a literal lies in the source |
//!
//! comrak's tree never leaves [`Parser::read`].

mod align;
mod block;
mod content;
mod dialect;
mod entity;
mod extract;
mod front;
mod inline;
pub(crate) mod lines;
#[cfg_attr(not(test), expect(dead_code, reason = "R3 shapes the displayed text"))]
pub(crate) mod map;
pub(crate) mod model;
mod reader;
mod scan;
mod verbatim;

#[cfg(test)]
pub(crate) mod html;
#[cfg(test)]
pub(crate) mod tests;

use comrak::Arena;

pub(crate) use extract::Sink;
use lines::Lines;

/// What one reading did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Read {
    /// Blocks and cells that the dialect's own reader read.
    pub again: u32,
    /// Bytes that it looked at.
    pub steps: usize,
    /// Blocks that are shown as source because their mapping failed its check.
    pub faults: u32,
}

/// Reads documents. Holds buffers only: what it hands out depends on the text
/// alone.
#[derive(Default)]
pub(crate) struct Parser {
    buffers: block::Buffers,
    #[cfg(test)]
    who: dialect::Who,
}

impl Parser {
    /// A parser whose inlines are read by `who`.
    #[cfg(test)]
    pub fn by(who: dialect::Who) -> Self {
        Self {
            who,
            ..Self::default()
        }
    }

    /// Hands the blocks of `text` to `sink`, in order. They cover the text.
    ///
    /// The whole text is parsed, once: how much comrak expands references
    /// depends on the length of the whole input, so a part of it can read
    /// differently.
    pub fn read(&mut self, text: &str, lines: &Lines, sink: &mut Sink<'_>) -> Read {
        #[cfg(test)]
        let who = self.who;
        #[cfg(not(test))]
        let who = dialect::Who::Product;
        let front = front::lines(text, lines);
        let start = lines.start(front, text);
        let source = dialect::Source { text, lines, front };
        let arena = Arena::new();
        let root = comrak::parse_document(&arena, &text[start..], &dialect::options());
        let overrules = dialect::Overrules::of(root, source, self.buffers.tables(), who);
        let faults = extract::blocks(root, source, &overrules, &mut self.buffers, sink);
        Read {
            again: overrules.count() as u32,
            steps: overrules.steps(),
            faults,
        }
    }
}
