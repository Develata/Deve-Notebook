//! The equation numbers and the labels of a document: a list of the formulas that
//! take part, which is read in portions, and the table that is made from it.

use std::{collections::HashMap, ops::Range, sync::Arc};

use crate::{
    math::{Census, Definitions, Named, Place, Uses, Value},
    source::model::{Body, What},
};

/// A display formula that can take a number or have a label.
#[derive(Clone, Debug)]
struct Entry {
    /// Where it starts in its block.
    at: u32,
    /// `None` until it is read.
    census: Option<Arc<Census>>,
}

/// The formulas of a text that take part, in its order.
///
/// **Invariants:**
/// - `first` has the number of the first entry of each block, and at its end that
///   of all entries. It ascends.
/// - `unread` is the number of entries without a census, and all of those before
///   `next` have one.
#[derive(Debug)]
pub(crate) struct List {
    entries: Vec<Entry>,
    first: Vec<u32>,
    next: usize,
    unread: usize,
    /// Whether a table that was made before may be another one now.
    is_new: bool,
}

impl Default for List {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            first: vec![0],
            next: 0,
            unread: 0,
            is_new: true,
        }
    }
}

impl List {
    /// The list of `blocks`, each with its place in `old` if it was there, and with
    /// nothing if it is new or if the definitions changed. O(blocks + entries),
    /// and O(spans) for those that are new.
    ///
    /// **Pre:** those that were there have their old order. So if nothing came and
    /// there are as many entries as before, they are the same.
    pub fn new<'a>(
        old: &Self,
        definitions: &Definitions,
        blocks: impl Iterator<Item = (Option<usize>, &'a Body)>,
    ) -> Self {
        let mut list = Self {
            is_new: old.is_new,
            ..Self::default()
        };
        for (before, body) in blocks {
            if let Some(before) = before {
                let own = old.of(before);
                list.entries.extend_from_slice(&old.entries[own]);
            } else {
                let formulas = body.spans.iter().filter_map(|span| match span.what {
                    What::Math { display: true, tex } => Some((span.start, body.get(tex))),
                    _ => None,
                });
                let mut in_images = body.in_images();
                let formulas = formulas.filter(|(at, _)| !in_images(*at));
                let part = formulas.filter(|(_, tex)| definitions.can_count(tex));
                list.entries
                    .extend(part.map(|(at, _)| Entry { at, census: None }));
                list.is_new |= list.entries.len() > list.first[list.first.len() - 1] as usize;
            }
            list.first.push(list.entries.len() as u32);
        }
        list.is_new |= list.entries.len() != old.entries.len();
        let unread = list.entries.iter().filter(|entry| entry.census.is_none());
        list.unread = unread.count();
        list
    }

    /// The entries of a block.
    fn of(&self, block: usize) -> Range<usize> {
        self.first[block] as usize..self.first[block + 1] as usize
    }

    /// How many are not read.
    pub fn unread(&self) -> usize {
        self.unread
    }

    /// Whether something changed since the last call of [`Self::seen`].
    pub fn is_new(&self) -> bool {
        self.is_new
    }

    /// Says that the table is up to date.
    pub fn seen(&mut self) {
        self.is_new = false;
    }

    /// The first formula that is not read: its block, and where it starts there.
    /// All calls together take O(entries), and O(log blocks) each.
    pub fn next(&mut self) -> Option<(usize, u32)> {
        let rest = &self.entries[self.next..];
        self.next += rest.iter().take_while(|e| e.census.is_some()).count();
        let entry = self.entries.get(self.next)?;
        let block = self.first.partition_point(|f| *f as usize <= self.next) - 1;
        Some((block, entry.at))
    }

    /// Takes the census of the formula that [`Self::next`] named.
    pub fn read(&mut self, census: Arc<Census>) {
        let entry = &mut self.entries[self.next];
        debug_assert!(entry.census.is_none(), "a formula is read once");
        entry.census = Some(census);
        self.unread -= 1;
        self.is_new = true;
    }

    /// Makes the table. O(entries + labels), beside the tags with references.
    pub fn table(&self) -> Table {
        let mut table = Table {
            places: Vec::with_capacity(self.entries.len()),
            labels: HashMap::new(),
            is_whole: self.unread == 0,
        };
        let mut taken = 0_u32;
        for entry in &self.entries {
            let Some(census) = &entry.census else {
                break;
            };
            let again = census
                .labels
                .iter()
                .any(|l| table.labels.contains_key(&l.0));
            for (key, named) in &census.labels {
                if table.labels.contains_key(key) {
                    continue;
                }
                let value = match named {
                    Named::Number(number) => Value::Number(taken.saturating_add(*number)),
                    Named::Tag(tag) if tag.refers => {
                        // It names only what stands before it, so all of that is
                        // known.
                        let value = |key: &str| table.known(key).unwrap_or(Value::Missing);
                        let tag = tag.resolve(&value);
                        tag.map_or(Value::Missing, |tag| Value::Tag(Arc::new(tag)))
                    }
                    Named::Tag(tag) => Value::Tag(Arc::clone(tag)),
                };
                table.labels.insert(Arc::clone(key), value);
            }
            table.places.push(Place {
                taken: Some(taken),
                again,
            });
            taken = taken.saturating_add(census.numbers);
        }
        table
    }
}

/// The place of a formula that was not counted.
const UNKNOWN: Place = Place {
    taken: None,
    again: false,
};

/// The numbers and the labels, as far as they are known from the top.
#[derive(Debug, Default)]
pub(crate) struct Table {
    /// Of the entries before the first one that was not read.
    places: Vec<Place>,
    /// What their labels name.
    labels: HashMap<Arc<str>, Value>,
    /// Whether that is all of them.
    is_whole: bool,
}

impl Table {
    /// The same numbers for another list. `before` has the place in the old list of
    /// each block of the new one, if it was there. Other blocks get no numbers.
    /// O(blocks + entries).
    pub fn carried(
        mut self,
        old: &List,
        new: &List,
        before: impl Iterator<Item = Option<usize>>,
    ) -> Self {
        let mut places = Vec::with_capacity(new.entries.len());
        for (block, before) in before.enumerate() {
            let own = before.map_or(0..0, |before| old.of(before));
            let known = own.map(|i| self.places.get(i).copied().unwrap_or(UNKNOWN));
            places.extend(known);
            places.resize(new.of(block).end, UNKNOWN);
        }
        self.places = places;
        self
    }

    fn known(&self, key: &str) -> Option<Value> {
        self.labels.get(key).cloned()
    }

    fn value(&self, key: &str) -> Value {
        self.known(key).unwrap_or(match self.is_whole {
            true => Value::Missing,
            false => Value::Unknown,
        })
    }
}

/// A formula of a block, and what it was drawn with.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Used {
    /// Where it starts in the block.
    at: u32,
    census: Arc<Census>,
    uses: Uses,
}

/// What the formulas of one block are told.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Numbers<'a> {
    /// Of the text that the table was made for.
    pub list: &'a List,
    pub table: &'a Table,
    pub block: usize,
}

impl Numbers<'_> {
    /// What the formula at `at` in the block depends on. O(log entries of the
    /// block), and O(1) for each of its references.
    pub fn uses(&self, at: u32, census: &Census) -> Uses {
        let own = self.list.of(self.block);
        let found = self.list.entries[own.clone()].binary_search_by_key(&at, |entry| entry.at);
        let place = match found {
            // One that does not take part has no number that could be unknown.
            Err(_) => Place::default(),
            Ok(i) => {
                let place = self.table.places.get(own.start + i);
                place.copied().unwrap_or(UNKNOWN)
            }
        };
        census.uses(place, &|key| self.table.value(key))
    }

    /// What this formula uses, to be kept with its block.
    pub fn used(&self, at: u32, census: Arc<Census>) -> Used {
        let uses = self.uses(at, &census);
        Used { at, census, uses }
    }

    /// Whether the block would be drawn with the same.
    pub fn agree(&self, used: &[Used]) -> bool {
        used.iter()
            .all(|used| self.uses(used.at, &used.census) == used.uses)
    }
}

#[cfg(test)]
impl List {
    /// The formulas of a block that say anything, and where they start.
    pub fn said(&self, block: usize) -> Vec<(u32, Census)> {
        let own = self.entries[self.of(block)].iter();
        let own = own.map(|e| (e.at, e.census.as_deref().expect("all are read").clone()));
        own.filter(|(_, census)| *census != Census::default())
            .collect()
    }
}

impl Used {
    #[cfg(test)]
    pub fn census(&self) -> (u32, Census) {
        (self.at, Census::clone(&self.census))
    }

    pub fn uses(&self) -> &Uses {
        &self.uses
    }

    /// Whether anything could change it.
    pub fn is_open(&self) -> bool {
        let Census {
            numbers,
            labels,
            references,
        } = &*self.census;
        *numbers > 0 || !labels.is_empty() || !references.is_empty()
    }
}
