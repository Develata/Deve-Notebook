//! What a formula says about the numbers and the labels of its document (its
//! *census*), and what the document says to the formula.
//!
//! `\label`, `\ref` and `\eqref` are nodes with their key at first. Those of the
//! labels go when they are counted, and a reference is filled when it is drawn.

use std::{
    hash::{Hash, Hasher},
    sync::Arc,
};

use ratex_parser::{Mode, ParseNode, parse_node::ArrayTag};

use super::tree::{self, children, lists};

/// The styles of the nodes. The key follows. No other property has these names.
pub(super) const LABEL: &str = "--deve-label:";
pub(super) const REFERENCE: &str = "--deve-ref:";
/// A reference in brackets.
pub(super) const EQUATION: &str = "--deve-eqref:";

/// A longer `\tag`, or one that is nested deeper, names nothing.
const LARGEST_TAG: Size = Size {
    nodes: 1024,
    depth: 32,
};

/// What all references of one formula put into it, in nodes.
const MOST_NODES: usize = 16 << 10;

/// Where a formula stands among those of its document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Place {
    /// How many equation numbers were taken before it, if that is known.
    pub taken: Option<u32>,
    /// Whether a label of it was defined before.
    pub again: bool,
}

/// The place of a formula without numbers and labels.
impl Default for Place {
    fn default() -> Self {
        Self {
            taken: Some(0),
            again: false,
        }
    }
}

/// What a key names.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Value {
    /// Not every formula is read, and it is not among those that are.
    Unknown,
    /// No label has this key.
    Missing,
    Number(u32),
    Tag(Arc<Tag>),
}

/// The content of a `\tag`, without the brackets.
///
/// Two of them are equal if they read alike, wherever they stand.
#[derive(Clone, Debug)]
pub(crate) struct Tag {
    nodes: Vec<ParseNode>,
    /// The nodes in letters: they cannot be compared.
    text: Box<str>,
    /// Whether there is a reference inside.
    pub refers: bool,
    /// Whether one of them had no label.
    missing: bool,
}

impl PartialEq for Tag {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}

impl Eq for Tag {}

impl Hash for Tag {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.text.hash(state);
    }
}

impl Tag {
    /// `None` if it is too large.
    fn of(mut nodes: Vec<ParseNode>) -> Option<Self> {
        let mut refers = false;
        for node in &mut nodes {
            strip(node, &mut refers);
        }
        let size = Size::of(&mut nodes);
        let fits = size.nodes <= LARGEST_TAG.nodes && size.depth <= LARGEST_TAG.depth;
        fits.then(|| Self {
            text: format!("{nodes:?}").into(),
            nodes,
            refers,
            missing: false,
        })
    }

    /// The tag with its references replaced. `None` if it is too large then.
    pub(crate) fn resolve(&self, value: &dyn Fn(&str) -> Value) -> Option<Self> {
        let mut nodes = self.nodes.clone();
        let missing = fill(&mut nodes, value).missing;
        Self::of(nodes).map(|tag| Self { missing, ..tag })
    }

    fn bytes(&self) -> usize {
        // Most of a node is on the heap, and no more than its text.
        size_of::<Self>() + 2 * self.text.len() + self.nodes.len() * size_of::<ParseNode>()
    }
}

/// Forgets where the signs stood in the source, and looks for references.
fn strip(node: &mut ParseNode, refers: &mut bool) {
    *refers |= reference(node).is_some();
    if let ParseNode::MathOrd { loc, .. }
    | ParseNode::TextOrd { loc, .. }
    | ParseNode::Atom { loc, .. }
    | ParseNode::SpacingNode { loc, .. } = node
    {
        *loc = None;
    }
    children(node, &mut |child, _| strip(child, refers));
}

#[derive(Clone, Copy, Debug, Default)]
struct Size {
    nodes: usize,
    depth: usize,
}

impl Size {
    fn of(nodes: &mut [ParseNode]) -> Self {
        let mut size = Self::default();
        for node in nodes {
            size.add(node, 1);
        }
        size
    }

    fn add(&mut self, node: &mut ParseNode, depth: usize) {
        self.nodes += 1;
        self.depth = self.depth.max(depth);
        children(node, &mut |child, _| self.add(child, depth + 1));
    }
}

/// What a label names, as its formula says it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Named {
    /// This one of the numbers of the formula, from 1.
    Number(u32),
    Tag(Arc<Tag>),
}

/// What a formula says about itself. It depends on the source, the definitions
/// and the style, and on nothing else.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Census {
    /// How many equation numbers it takes.
    pub numbers: u32,
    /// In the order of the rows. None of them names nothing.
    pub labels: Box<[(Arc<str>, Named)]>,
    /// The keys of its references, as often as they stand there.
    pub references: Box<[Arc<str>]>,
    /// Occurrence of a reference inside a tag, and how many labels in
    /// this formula stand before the tag. Ordinary references have no limit.
    pub scoped: Box<[(u32, u32)]>,
}

impl Census {
    /// What the drawing of the formula depends on, if it stands at `place`.
    pub(crate) fn uses(&self, place: Place, value: &dyn Fn(&str) -> Value) -> Uses {
        Uses {
            place: Place {
                taken: match self.numbers {
                    0 => Some(0),
                    _ => place.taken,
                },
                again: place.again,
            },
            values: self.references.iter().map(|key| value(key)).collect(),
        }
    }

    /// What it holds, for the budget of the store.
    pub(super) fn bytes(&self) -> usize {
        let labels = self.labels.iter().map(|(key, named)| {
            key.len()
                + match named {
                    Named::Number(_) => 0,
                    Named::Tag(tag) => tag.bytes(),
                }
        });
        let keys = self.references.iter().map(|key| key.len());
        size_of::<Self>()
            + size_of_val::<[_]>(&self.labels)
            + size_of_val::<[_]>(&self.references)
            + size_of_val::<[_]>(&self.scoped)
            + labels.chain(keys).sum::<usize>()
    }
}

/// What a drawing depends on beside its formula. It is the same if nothing of the
/// formula can change.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Uses {
    pub place: Place,
    /// Of [`Census::references`].
    pub values: Box<[Value]>,
}

impl Uses {
    /// What it holds beside the tags, which belong to their formulas.
    pub(super) fn bytes(&self) -> usize {
        size_of_val::<[Value]>(&self.values)
    }
}

/// Whether `node` is a label.
pub(super) fn is_label(node: &ParseNode) -> bool {
    key(node, LABEL).is_some()
}

/// The key of a node of this kind.
fn key<'a>(node: &'a ParseNode, mark: &str) -> Option<&'a str> {
    let ParseNode::Html { attributes, .. } = node else {
        return None;
    };
    attributes.get("style")?.strip_prefix(mark)
}

/// The key of a reference, and whether it stands in brackets.
fn reference(node: &ParseNode) -> Option<(&str, bool)> {
    let plain = key(node, REFERENCE).map(|key| (key, false));
    plain.or_else(|| key(node, EQUATION).map(|key| (key, true)))
}

/// Counts a formula that is to be drawn, and takes the labels out: `nodes` with
/// the content of its last `\tag` outside of every environment, and the `texts`
/// between its rows. `is_one` says that all of its rows share the number of the
/// last one.
///
/// Whether two labels name the same row, or two rows have the same label, which
/// LaTeX refuses.
pub(super) fn count<'a>(
    nodes: &mut Vec<ParseNode>,
    tag: Option<&mut Vec<ParseNode>>,
    texts: impl Iterator<Item = &'a mut ParseNode>,
    is_one: bool,
) -> (Census, bool) {
    let mut counter = Counter {
        is_one,
        ..Counter::default()
    };
    // The labels that no row has taken.
    let mut free = Vec::new();
    counter.list(nodes, &mut free);
    if let Some(tag) = tag {
        counter.tag(tag, &mut free);
        counter.name(free, || named(tag));
    }
    for text in texts {
        counter.node(text, &mut Vec::new());
    }
    let mut keys: Vec<&str> = counter.labels.iter().map(|(key, _)| &**key).collect();
    keys.sort_unstable();
    let wrong = counter.wrong || keys.windows(2).any(|two| two[0] == two[1]);
    let census = Census {
        numbers: counter.numbers,
        labels: counter.labels.into(),
        references: counter.references.into(),
        scoped: counter.scoped.into(),
    };
    (census, wrong)
}

#[derive(Default)]
struct Counter {
    is_one: bool,
    numbers: u32,
    labels: Vec<(Arc<str>, Named)>,
    references: Vec<Arc<str>>,
    scoped: Vec<(u32, u32)>,
    before: Option<u32>,
    wrong: bool,
}

impl Counter {
    /// Moves the labels of `nodes` that no row inside of them has to `free`.
    fn list(&mut self, nodes: &mut Vec<ParseNode>, free: &mut Vec<Arc<str>>) {
        Self::take(nodes, free);
        nodes.iter_mut().for_each(|node| self.node(node, free));
    }

    fn tag(&mut self, nodes: &mut Vec<ParseNode>, free: &mut Vec<Arc<str>>) {
        let old = self.before.replace(self.labels.len() as u32);
        self.list(nodes, free);
        self.before = old;
    }

    fn take(nodes: &mut Vec<ParseNode>, free: &mut Vec<Arc<str>>) {
        nodes.retain(|node| {
            let key = key(node, LABEL);
            free.extend(key.map(Arc::from));
            key.is_none()
        });
    }

    /// The numbers are counted in the order of [`tree::number`].
    fn node(&mut self, node: &mut ParseNode, free: &mut Vec<Arc<str>>) {
        if let Some(key) = key(node, LABEL) {
            // It is an argument by itself, and an empty one now.
            free.push(key.into());
            *node = tree::blank();
            return;
        }
        if let Some((key, _)) = reference(node) {
            if let Some(limit) = self.before {
                self.scoped.push((self.references.len() as u32, limit));
            }
            self.references.push(key.into());
        }
        let ParseNode::Array {
            body,
            tags: Some(tags),
            ..
        } = node
        else {
            lists(node, &mut |nodes| Self::take(nodes, free));
            return children(node, &mut |child, _| self.node(child, free));
        };
        let is_one = std::mem::take(&mut self.is_one);
        let mut rows = Vec::with_capacity(tags.len());
        for row in body {
            let mut own = Vec::new();
            row.iter_mut().for_each(|cell| self.node(cell, &mut own));
            rows.push(own);
        }
        if is_one && let Some(last) = rows.len().checked_sub(1) {
            let all = rows.concat();
            rows.fill(Vec::new());
            rows[last] = all;
        }
        for (own, tag) in rows.into_iter().zip(tags) {
            let ArrayTag::Explicit(signs) = tag else {
                continue;
            };
            if tree::is_counted(signs) {
                self.numbers = self.numbers.saturating_add(1);
                let number = self.numbers;
                self.name(own, || Some(Named::Number(number)));
            } else {
                // A label inside of a tag belongs to its row, if that has one.
                let mut own = own;
                self.tag(signs, &mut own);
                self.name(own, || named(signs));
            }
        }
    }

    fn name(&mut self, keys: Vec<Arc<str>>, named: impl FnOnce() -> Option<Named>) {
        if keys.is_empty() {
            return;
        }
        self.wrong |= keys.len() > 1;
        if let Some(named) = named() {
            let labels = keys.into_iter().map(|key| (key, named.clone()));
            self.labels.extend(labels);
        }
    }
}

/// The name that a `\tag` gives, from what RaTeX draws for it.
fn named(signs: &[ParseNode]) -> Option<Named> {
    // The brackets around a `\tag` without a star have no place in the source.
    let is_bracket = |node: &ParseNode| matches!(node, ParseNode::MathOrd { loc: None, .. });
    let content = match signs {
        [first, content @ .., last] if is_bracket(first) && is_bracket(last) => content,
        _ => signs,
    };
    Some(Named::Tag(Arc::new(Tag::of(content.to_vec())?)))
}

/// What became of the references of a formula.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Filled {
    /// Whether one has no label, and is red.
    pub missing: bool,
    /// Whether one shows nothing yet.
    pub unknown: bool,
}

/// Puts the values into the references. What is missing keeps its key in red.
pub(super) fn fill<'a>(
    nodes: impl IntoIterator<Item = &'a mut ParseNode>,
    mut value: impl FnMut(&str) -> Value,
) -> Filled {
    let mut filled = Filled::default();
    let mut left = MOST_NODES;
    for node in nodes {
        fill_node(node, &mut value, &mut left, &mut filled);
    }
    filled
}

fn fill_node(
    node: &mut ParseNode,
    value: &mut dyn FnMut(&str) -> Value,
    left: &mut usize,
    filled: &mut Filled,
) {
    let Some((key, is_equation)) = reference(node) else {
        return children(node, &mut |child, _| fill_node(child, value, left, filled));
    };
    let value = value(key);
    let ParseNode::Html {
        attributes, body, ..
    } = node
    else {
        return;
    };
    // A key can look like a style.
    attributes.clear();
    let content = match value {
        Value::Unknown => {
            filled.unknown = true;
            body.clear();
            return;
        }
        Value::Missing => {
            filled.missing = true;
            return;
        }
        Value::Number(number) => number.to_string().chars().map(upright).collect(),
        Value::Tag(tag) => {
            filled.missing |= tag.missing;
            tag.nodes.clone()
        }
    };
    let mut content: Vec<ParseNode> = content;
    if is_equation {
        content.insert(0, upright('('));
        content.push(upright(')'));
    }
    let nodes = Size::of(&mut content).nodes;
    if nodes > *left {
        filled.missing = true;
        return;
    }
    *left -= nodes;
    *body = vec![ParseNode::Text {
        mode: Mode::Text,
        body: content,
        font: None,
        loc: None,
    }];
}

fn upright(c: char) -> ParseNode {
    ParseNode::TextOrd {
        mode: Mode::Text,
        text: c.to_string(),
        loc: None,
    }
}
