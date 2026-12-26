//! Formulas: from TeX to what to draw, in em.
//!
//! RaTeX parses and lays out. Around it lie the commands it lacks (`macros`),
//! corrections of what it would draw wrongly (`tree`), the numbers and labels
//! (`names`), the reading of a formula with errors (`recover`, `structure`), and
//! a store of the results (`cache`).
//! No type of its parser or its layout leaves this module.

mod formula;
mod macros;
mod names;
mod recover;
mod spread;
mod structure;
#[cfg(test)]
pub(crate) mod tests;
mod tree;

use std::{
    hash::{Hash, Hasher},
    sync::Arc,
};

use ratex_parser::ParseNode;

use crate::cache::ByteLru;
use formula::Item;
pub use formula::Segment;
pub(crate) use formula::{Face, Formula, HostGlyph, Ink, Shape, State};
pub(crate) use names::{Census, Named, Place, Uses, Value};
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
    /// Whether a command of them can take a number, or refer to a label.
    counts: bool,
    refers: bool,
}

impl Definitions {
    /// Whether a display formula can take part in the numbers and labels of its
    /// document.
    pub(crate) fn can_count(&self, source: &str) -> bool {
        self.counts || has_number(source)
    }

    /// Whether they are the same as `other` to every formula.
    pub(crate) fn is(&self, other: &Self) -> bool {
        self.text == other.text
    }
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
    /// What [`Census::uses`] gives, or nothing if it has no census.
    pub uses: &'a Uses,
}

/// A formula, whatever its document says to it.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Asked {
    definitions: Shared,
    display: bool,
    source: Arc<str>,
}

impl Asked {
    fn bytes(&self) -> usize {
        size_of::<Self>() + self.source.len()
    }
}

/// A formula that is read, and waits for what its document says to it.
struct Read {
    nodes: Vec<ParseNode>,
    /// The content of a `\tag` outside of every environment.
    tag: Option<Vec<ParseNode>>,
    spread: Spread,
    /// Whether something is wrong, or only near to what LaTeX draws.
    marked: bool,
    census: Arc<Census>,
}

impl Read {
    /// All that is drawn of it.
    fn all(&mut self) -> impl Iterator<Item = &mut ParseNode> {
        let nodes = self.nodes.iter_mut().chain(self.tag.iter_mut().flatten());
        nodes.chain(self.spread.nodes())
    }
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
/// change, the owner calls `Engine::clear`.
///
/// A formula that is stored costs one lookup. Another one is parsed once if it
/// is right and at most [`recover::MOST_PARSES`] times if it is not, and laid
/// out once, or twice if it needs the host's fonts. The one that was asked for
/// its census last is not parsed again to be laid out.
///
/// **Invariant:** the definitions of every key are among `definitions`, so at
/// most [`MOST_DEFINITIONS`] texts are held.
pub(crate) struct Engine {
    formulas: ByteLru<(Asked, Uses), Arc<Formula>>,
    censuses: ByteLru<Asked, Arc<Census>>,
    /// The last formula that was read for its census. It is `None` inside if
    /// nothing of it can be read.
    last: Option<(Asked, Option<Read>)>,
    /// The last ones used, the newest at the end.
    definitions: Vec<Definitions>,
    work: Work,
}

impl Engine {
    /// An engine that keeps at most `bytes` of results.
    pub(crate) fn new(bytes: usize) -> Self {
        let censuses = bytes / 8;
        Self {
            formulas: ByteLru::new(bytes - censuses),
            censuses: ByteLru::new(censuses),
            last: None,
            definitions: Vec::new(),
            work: Work::default(),
        }
    }

    /// Takes a text of definitions. If it has an error, or draws something, it
    /// is not used: one wrong line must not spoil every formula.
    pub(crate) fn definitions(&mut self, text: &str) -> Definitions {
        let known = self.definitions.iter().find(|d| *d.text.0 == *text);
        let definitions = known.cloned().unwrap_or_else(|| {
            let error: Option<Arc<str>> = Self::check(text).err().map(Into::into);
            let is_used = error.is_none();
            Definitions {
                counts: is_used && has_number(text),
                refers: is_used && has_reference(text),
                text: Shared(text.into()),
                error,
            }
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
            let stays = |asked: &Asked| asked.definitions != oldest;
            self.formulas.retain(|(asked, _)| stays(asked));
            self.censuses.retain(stays);
            self.last = self.last.take().filter(|(asked, _)| stays(asked));
        }
        self.definitions.push(definitions.clone());
    }

    /// What a formula says about itself. `None` if it can neither take part in
    /// the numbers and labels nor refer to one. Then nothing is read.
    pub(crate) fn census(
        &mut self,
        definitions: &Definitions,
        source: &str,
        display: bool,
    ) -> Option<Arc<Census>> {
        let refers = definitions.refers || has_reference(source);
        if !refers && !(display && definitions.can_count(source)) {
            return None;
        }
        self.hold(definitions);
        let asked = Asked {
            definitions: definitions.text.clone(),
            display,
            source: source.into(),
        };
        if let Some(census) = self.censuses.get(&asked) {
            return Some(census);
        }
        let read = self.read(definitions, source, display);
        let census = read
            .as_ref()
            .map_or_else(Arc::default, |r| Arc::clone(&r.census));
        let bytes = asked.bytes() + census.bytes();
        self.censuses
            .insert(asked.clone(), Arc::clone(&census), bytes);
        self.last = Some((asked, read));
        Some(census)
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
            uses,
        } = request;
        self.hold(definitions);
        let asked = Asked {
            definitions: definitions.text.clone(),
            display,
            source: source.into(),
        };
        let key = (asked, uses.clone());
        if let Some(formula) = self.formulas.get(&key) {
            self.work.hits += 1;
            return formula;
        }
        let read = match self.last.take_if(|(asked, _)| *asked == key.0) {
            Some((_, read)) => read,
            None => self.read(definitions, source, display),
        };
        let formula = Arc::new(match read {
            Some(read) => self.lay_out(read, uses, display, host),
            None => Formula::empty(State::Failed),
        });
        let bytes = formula.bytes() + key.0.bytes() + size_of::<Uses>() + uses.bytes();
        self.formulas.insert(key, Arc::clone(&formula), bytes);
        formula
    }

    /// Forgets every result.
    #[cfg(test)]
    pub(crate) fn clear(&mut self) {
        self.formulas.clear();
        self.censuses.clear();
        self.last = None;
    }

    #[cfg(test)]
    pub(crate) fn work(&self) -> Work {
        self.work
    }

    /// `None` if nothing of it can be read.
    fn read(&mut self, definitions: &Definitions, source: &str, display: bool) -> Option<Read> {
        if source.len() > LONGEST {
            return None;
        }
        let text: &str = match definitions.error {
            None => &definitions.text.0,
            Some(_) => "",
        };
        let (reading, effort) = recover::read(text, source);
        self.work.parses += u64::from(effort.parses);
        self.work.looks += effort.looks;
        let mut reading = reading?;
        let nodes = &mut reading.nodes;
        let (mut tag, mut wrong) = take_tag(nodes);
        if !display {
            // LaTeX has no numbers in a line of text.
            wrong |= tree::drop_numbers(nodes) | tag.take().is_some();
        }
        let spread = Spread::take(nodes, reading.wide, display);
        wrong |= spread.is_none();
        let mut spread = spread.unwrap_or_default();
        let is_one = spread.has_one_number();
        let (census, is_doubled) = names::count(nodes, tag.as_mut(), spread.nodes(), is_one);
        Some(Read {
            nodes: reading.nodes,
            tag,
            spread,
            marked: reading.marked || wrong || is_doubled,
            census: Arc::new(census),
        })
    }

    fn lay_out(
        &mut self,
        mut read: Read,
        uses: &Uses,
        display: bool,
        host: &dyn Fn(char) -> Option<HostGlyph>,
    ) -> Formula {
        let census = Arc::clone(&read.census);
        // The census and fill both visit the cells before the tags, then
        // the outer tag and the texts between rows. Keep occurrences apart.
        let mut keys = census.references.iter();
        let mut values = uses.values.iter();
        let value = |key: &str| {
            debug_assert_eq!(keys.next().map(AsRef::as_ref), Some(key));
            values.next().cloned().unwrap_or(Value::Unknown)
        };
        let counted = tree::number(&mut read.nodes, uses.place.taken);
        let filled = names::fill(read.all(), value);
        debug_assert!(keys.next().is_none());
        let corrected = tree::correct(read.all());
        self.work.layouts += 1;
        let Read {
            nodes,
            tag,
            spread,
            marked,
            ..
        } = &read;
        let (tag, targets) = (tag.as_deref(), &corrected.targets);
        let Some(mut formula) = formula::draw(nodes, spread, tag, targets, display, host) else {
            return Formula::empty(State::Failed);
        };
        formula.smashed = corrected.smashed;
        let is_red = |item: &Item| item.ink == Ink::Error;
        if *marked || corrected.wrong || uses.place.again || formula.items.iter().any(is_red) {
            // Red source alone is better shown as source, but a key is none.
            if formula.items.iter().all(is_red) && !filled.missing {
                return Formula::empty(State::Failed);
            }
            formula.state = State::Marked;
        } else if formula.state == State::Blank && filled.unknown {
            // It is a formula that waits, and none that draws nothing.
            formula.state = State::Clean;
        }
        formula.counted = counted;
        formula
    }
}

/// Whether a text can take a number, or have a label that names something.
fn has_number(text: &str) -> bool {
    text.contains(r"\begin") || text.contains(r"\tag")
}

fn has_reference(text: &str) -> bool {
    text.contains(r"\ref") || text.contains(r"\eqref")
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
