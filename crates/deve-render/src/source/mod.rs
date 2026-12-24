//! From text to blocks (work item 6a-render, R1).
//!
//! | Module | Decides |
//! |---|---|
//! | `model` | What a block is. The only thing the rest of the crate sees |
//! | `lines`, `front` | Source lines, and front matter |
//! | `dialect` | How comrak is set up, and where the dialect overrules it |
//! | `extract` | Containers and lines: which blocks there are |
//! | `block`, `inline`, `verbatim` | The spans and marks of one block |
//! | `map` | Between source offsets and displayed ones |
//! | `align`, `entity` | Where a literal lies in the source |
//!
//! comrak's tree never leaves [`Parser::read`].

mod align;
mod block;
mod dialect;
mod entity;
mod extract;
mod front;
mod inline;
pub(crate) mod lines;
#[cfg_attr(not(test), expect(dead_code, reason = "R3 shapes the displayed text"))]
pub(crate) mod map;
pub(crate) mod model;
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
    /// How often comrak parsed the text. 1, unless the dialect overruled it.
    pub parses: u32,
    /// Blocks that are shown as source because their mapping failed its check.
    pub faults: u32,
}

/// Reads documents. Holds buffers only: what it hands out depends on the text
/// alone.
#[derive(Default)]
pub(crate) struct Parser {
    buffers: block::Buffers,
}

impl Parser {
    /// Hands the blocks of `text` to `sink`, in order. They cover the text.
    ///
    /// The whole text is parsed: how much comrak expands references depends on
    /// the length of the whole input, so a part of it can read differently.
    pub fn read(&mut self, text: &str, lines: &Lines, sink: &mut Sink<'_>) -> Read {
        let options = dialect::options();
        let front = front::lines(text, lines);
        let start = lines.start(front, text);
        let mut masked: Option<String> = None;
        let mut masks = Vec::new();
        for parses in 1.. {
            let seen = masked.as_deref().unwrap_or(text);
            let source = dialect::Source {
                text,
                seen,
                lines,
                front,
            };
            let arena = Arena::new();
            let root = comrak::parse_document(&arena, &seen[start..], &options);
            if parses < dialect::MAX_PARSES {
                dialect::wrong(root, source, &mut masks);
            } else {
                masks.clear();
            }
            if masks.is_empty() {
                let faults = extract::blocks(root, source, &mut self.buffers, sink);
                return Read { parses, faults };
            }
            let seen = masked.take().unwrap_or_else(|| text.to_owned());
            masked = Some(dialect::mask(seen, &masks));
        }
        unreachable!("the last parse has no masks")
    }
}
