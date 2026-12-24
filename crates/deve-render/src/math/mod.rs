//! Formulas: from TeX to what to draw, in em.
//!
//! RaTeX parses and lays out. Around it lie the commands it lacks (`macros`),
//! corrections of what it would draw wrongly (`tree`), the reading of a formula
//! with errors (`recover`, `structure`), and a store of the results (`cache`).
//! No type of its parser or its layout leaves this module.

mod cache;
mod formula;
mod macros;
mod recover;
mod structure;
#[cfg(test)]
mod tests;
mod tree;

use std::sync::Arc;

use ratex_parser::ParseNode;

use cache::ByteLru;
pub(crate) use formula::{Formula, HostGlyph, Ink, State};

/// A longer formula is shown as its source. RaTeX's own limits are on what a
/// formula expands to.
const LONGEST: usize = 64 << 10;

/// How many texts of definitions are known at once.
const MOST_DEFINITIONS: usize = 8;

/// Definitions that go before every formula of a view.
///
/// A key of the cache holds the number and not the text. The number is never
/// given to another text.
#[derive(Clone, Debug)]
pub(crate) struct Definitions {
    id: u32,
    text: Arc<str>,
    /// Why they are not used, if they are not.
    pub error: Option<Arc<str>>,
}

/// One formula to lay out.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Request<'a> {
    pub definitions: &'a Definitions,
    pub source: &'a str,
    /// In display style. Otherwise in the style of a line of text.
    pub display: bool,
    /// How many equation numbers were taken before it.
    pub taken: u32,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    definitions: u32,
    taken: u32,
    display: bool,
    source: Arc<str>,
}

/// What the engine did, in things done and not in time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Work {
    pub hits: u64,
    pub parses: u64,
    pub layouts: u64,
}

/// Lays out formulas and keeps the results.
///
/// A result depends on the request and the host's fonts alone. If the fonts
/// change, the owner calls [`Engine::clear`].
///
/// A formula that is stored costs one lookup. Another one is parsed once if it
/// is right and at most [`recover::MOST_PARSES`] times if it is not, and laid
/// out once, or twice if it needs the host's fonts.
pub(crate) struct Engine {
    formulas: ByteLru<Key, Arc<Formula>>,
    /// The last ones asked for, the newest at the end.
    definitions: Vec<Definitions>,
    next: u32,
    work: Work,
}

impl Engine {
    /// An engine that keeps at most `bytes` of results.
    pub(crate) fn new(bytes: usize) -> Self {
        Self {
            formulas: ByteLru::new(bytes),
            definitions: Vec::new(),
            next: 0,
            work: Work::default(),
        }
    }

    /// Takes a text of definitions. If it has an error, or draws something, it
    /// is not used: one wrong line must not spoil every formula.
    pub(crate) fn definitions(&mut self, text: &str) -> Definitions {
        if let Some(known) = self.definitions.iter().position(|d| *d.text == *text) {
            let known = self.definitions.remove(known);
            self.definitions.push(known.clone());
            return known;
        }
        let error = recover::check(text).err();
        let definitions = Definitions {
            id: self.next,
            text: text.into(),
            error: error.map(Into::into),
        };
        self.next += 1;
        if self.definitions.len() == MOST_DEFINITIONS {
            self.definitions.remove(0);
        }
        self.definitions.push(definitions.clone());
        definitions
    }

    /// The layout of a formula. `host` gives the size of a glyph of the host's
    /// fonts, or nothing if they lack the character.
    pub(crate) fn formula(
        &mut self,
        request: Request<'_>,
        host: &dyn Fn(char) -> Option<HostGlyph>,
    ) -> Arc<Formula> {
        let Request {
            definitions,
            source,
            display,
            taken,
        } = request;
        // Only an environment counts. The others are the same under any number.
        let taken = if source.contains(r"\begin") || !definitions.text.is_empty() {
            taken
        } else {
            0
        };
        let key = Key {
            definitions: definitions.id,
            taken,
            display,
            source: source.into(),
        };
        if let Some(formula) = self.formulas.get(&key) {
            self.work.hits += 1;
            return formula;
        }
        let formula = Arc::new(self.lay_out(definitions, source, display, taken, host));
        let bytes = formula.bytes() + size_of::<Key>() + source.len();
        self.formulas.insert(key, Arc::clone(&formula), bytes);
        formula
    }

    /// Forgets every result.
    pub(crate) fn clear(&mut self) {
        self.formulas.clear();
    }

    pub(crate) fn work(&self) -> Work {
        self.work
    }

    fn lay_out(
        &mut self,
        definitions: &Definitions,
        source: &str,
        display: bool,
        taken: u32,
        host: &dyn Fn(char) -> Option<HostGlyph>,
    ) -> Formula {
        let failed = Formula::empty(State::Failed);
        if source.len() > LONGEST {
            return failed;
        }
        let text: &str = match definitions.error {
            None => &definitions.text,
            Some(_) => "",
        };
        let (reading, parses) = recover::read(text, source, taken);
        self.work.parses += u64::from(parses);
        let Some(mut reading) = reading else {
            return failed;
        };
        let wrong = tree::correct(&mut reading.nodes);
        let tag = take_tag(&mut reading.nodes);
        self.work.layouts += 1;
        let Some(mut formula) = formula::draw(&reading.nodes, tag.as_deref(), display, host) else {
            return failed;
        };
        if reading.marked || wrong {
            // Red source alone is better shown as source.
            if formula.items.iter().all(|item| item.ink == Ink::Error) {
                return failed;
            }
            formula.state = State::Marked;
        }
        formula.counted = reading.counted;
        formula
    }
}

/// Takes the content of a `\tag` that stands outside of every environment.
fn take_tag(nodes: &mut Vec<ParseNode>) -> Option<Vec<ParseNode>> {
    let mut tag = None;
    nodes.retain_mut(|node| match node {
        ParseNode::Tag { tag: content, .. } => {
            tag = Some(std::mem::take(content));
            false
        }
        _ => true,
    });
    tag
}
