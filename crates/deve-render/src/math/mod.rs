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
mod spread;
mod structure;
#[cfg(test)]
mod tests;
mod tree;

use std::{
    hash::{Hash, Hasher},
    sync::Arc,
};

use ratex_parser::ParseNode;

use cache::ByteLru;
use formula::Item;
pub(crate) use formula::{Formula, HostGlyph, Ink, State};
use spread::Spread;

/// A longer formula is shown as its source. RaTeX's own limits are on what a
/// formula expands to.
const LONGEST: usize = 64 << 10;

/// How many texts of definitions are known at once.
const MOST_DEFINITIONS: usize = 8;

/// Definitions that go before every formula of a view. They mean the same to
/// every engine.
#[derive(Clone, Debug)]
pub(crate) struct Definitions {
    text: Shared,
    /// Why they are not used, if they are not.
    pub error: Option<Arc<str>>,
}

/// A text that is compared by its place in memory, in O(1).
///
/// Two equal ones may differ, which costs a second layout. Two that differ in
/// what they say are never equal: whoever compares them holds both, so neither
/// place is given away.
#[derive(Clone, Debug)]
struct Shared(Arc<str>);

impl PartialEq for Shared {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Shared {}

impl Hash for Shared {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).cast::<u8>().hash(state);
    }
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
    definitions: Shared,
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
    /// Units and repairs of formulas with errors that were looked at.
    pub looks: u64,
}

/// Lays out formulas and keeps the results.
///
/// A result depends on the request and the host's fonts alone. If the fonts
/// change, the owner calls [`Engine::clear`].
///
/// A formula that is stored costs one lookup. Another one is parsed once if it
/// is right and at most [`recover::MOST_PARSES`] times if it is not, and laid
/// out once, or twice if it needs the host's fonts.
///
/// **Invariant:** the definitions of every key are among `definitions`, so at
/// most [`MOST_DEFINITIONS`] texts are held.
pub(crate) struct Engine {
    formulas: ByteLru<Key, Arc<Formula>>,
    /// The last ones used, the newest at the end.
    definitions: Vec<Definitions>,
    work: Work,
}

impl Engine {
    /// An engine that keeps at most `bytes` of results.
    pub(crate) fn new(bytes: usize) -> Self {
        Self {
            formulas: ByteLru::new(bytes),
            definitions: Vec::new(),
            work: Work::default(),
        }
    }

    /// Takes a text of definitions. If it has an error, or draws something, it
    /// is not used: one wrong line must not spoil every formula.
    pub(crate) fn definitions(&mut self, text: &str) -> Definitions {
        let known = self.definitions.iter().find(|d| *d.text.0 == *text);
        let definitions = known.cloned().unwrap_or_else(|| Definitions {
            text: Shared(text.into()),
            error: Self::check(text).err().map(Into::into),
        });
        self.hold(&definitions);
        definitions
    }

    fn check(text: &str) -> Result<(), String> {
        match text.len() > LONGEST {
            true => Err("the definitions are longer than 64 KiB".to_owned()),
            false => recover::check(text),
        }
    }

    /// Makes `definitions` the newest ones. If there are too many, the oldest go,
    /// and every formula with them.
    fn hold(&mut self, definitions: &Definitions) {
        let mut texts = self.definitions.iter();
        if let Some(known) = texts.position(|d| d.text == definitions.text) {
            self.definitions[known..].rotate_left(1);
            return;
        }
        if self.definitions.len() == MOST_DEFINITIONS {
            let oldest = self.definitions.remove(0).text;
            self.formulas.retain(|key| key.definitions != oldest);
        }
        self.definitions.push(definitions.clone());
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
        self.hold(definitions);
        // Only an environment counts. The others are the same under any number.
        let taken = if source.contains(r"\begin") || !definitions.text.0.is_empty() {
            taken
        } else {
            0
        };
        let key = Key {
            definitions: definitions.text.clone(),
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
    #[cfg(test)]
    pub(crate) fn clear(&mut self) {
        self.formulas.clear();
    }

    #[cfg(test)]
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
            None => &definitions.text.0,
            Some(_) => "",
        };
        let (reading, effort) = recover::read(text, source);
        self.work.parses += u64::from(effort.parses);
        self.work.looks += effort.looks;
        let Some(mut reading) = reading else {
            return failed;
        };
        let spread = Spread::take(&mut reading.nodes, reading.wide, display);
        let is_misplaced = spread.is_none();
        let mut spread = spread.unwrap_or_default();
        let counted = tree::number(&mut reading.nodes, taken);
        let corrected = tree::correct(reading.nodes.iter_mut().chain(spread.nodes()));
        let (tag, several) = take_tag(&mut reading.nodes);
        self.work.layouts += 1;
        let (nodes, tag) = (&reading.nodes, tag.as_deref());
        let targets = &corrected.targets;
        let Some(mut formula) = formula::draw(nodes, &spread, tag, targets, display, host) else {
            return failed;
        };
        let is_red = |item: &Item| item.ink == Ink::Error;
        let is_wrong = is_misplaced || corrected.wrong || several;
        if reading.marked || is_wrong || formula.items.iter().any(is_red) {
            // Red source alone is better shown as source.
            if formula.items.iter().all(is_red) {
                return failed;
            }
            formula.state = State::Marked;
        }
        formula.counted = counted;
        formula
    }
}

/// Takes the content of the last `\tag` that stands outside of every
/// environment. Whether there were several, which is an error in LaTeX.
fn take_tag(nodes: &mut Vec<ParseNode>) -> (Option<Vec<ParseNode>>, bool) {
    let mut tags = Vec::new();
    nodes.retain_mut(|node| match node {
        ParseNode::Tag { tag: content, .. } => {
            tags.push(std::mem::take(content));
            false
        }
        _ => true,
    });
    let several = tags.len() > 1;
    (tags.pop(), several)
}
