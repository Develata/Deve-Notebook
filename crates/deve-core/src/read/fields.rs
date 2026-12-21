//! Canonical starts and the one unit budget shared by all sliced rows.
use super::Units;
use deve_model::{Frontier, Op, Payload, ProposalScope};
use std::ops::Range;

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
pub(super) struct Place {
    pub field: u8,
    pub offset: usize,
}

// A range for every field, including empty ranges for fields wholly before
// or after this fragment. The row origin is special even for all-empty rows.
fn ranges<const N: usize>(
    lengths: [usize; N],
    start: Place,
    left: &mut usize,
) -> Option<([Range<usize>; N], Option<Place>)> {
    let field = usize::from(start.field);
    if start != Place::default()
        && (start.offset >= *lengths.get(field)?
            || (start.offset == 0 && lengths[..field].iter().all(|&n| n == 0)))
    {
        return None;
    }
    let mut next = None;
    let before = *left;
    let slices = std::array::from_fn(|i| {
        if i < field {
            return 0..0;
        }
        let from = if i == field { start.offset } else { 0 };
        let end = from.saturating_add(*left).min(lengths[i]);
        *left -= end - from;
        if end < lengths[i] && next.is_none() {
            next = Some(Place {
                field: i as u8,
                offset: end,
            });
        }
        from..end
    });
    if before == *left {
        // A whole unsliced row costs one unit.
        *left -= 1;
    }
    Some((slices, next))
}

// Borrow each selected field in place. A short array of trait references
// lets the layout below name each field just once without boxing its data.
trait Sliced {
    fn units(&self) -> usize;
    fn keep(&mut self, slice: Range<usize>);
}

impl Sliced for String {
    fn units(&self) -> usize {
        self.chars().count()
    }

    fn keep(&mut self, slice: Range<usize>) {
        if slice.is_empty() {
            *self = String::new();
            return;
        }
        let mut chars = self.char_indices();
        let start = chars.nth(slice.start).expect("checked scalar").0;
        let end = chars.nth(slice.len() - 1).map_or(self.len(), |(i, _)| i);
        // A small fragment must not retain a large name or insertion.
        if end - start < self.capacity() / 2 {
            *self = self[start..end].to_owned();
        } else {
            self.truncate(end);
            self.drain(..start);
        }
    }
}

impl<T> Sliced for Vec<T> {
    fn units(&self) -> usize {
        self.len()
    }

    fn keep(&mut self, slice: Range<usize>) {
        self.truncate(slice.end);
        self.drain(..slice.start);
    }
}

impl Sliced for Frontier {
    fn units(&self) -> usize {
        self.len()
    }

    fn keep(&mut self, slice: Range<usize>) {
        *self = self
            .iter()
            .skip(slice.start)
            .take(slice.len())
            .copied()
            .collect();
    }
}

fn fragment<const N: usize>(
    fields: [Option<&mut dyn Sliced>; N],
    start: Place,
    left: &mut usize,
) -> Option<Option<Place>> {
    let lengths = fields
        .each_ref()
        .map(|f| f.as_deref().map_or(0, Sliced::units));
    let (slices, next) = ranges(lengths, start, left)?;
    for ((field, slice), len) in fields.into_iter().zip(slices).zip(lengths) {
        if let Some(field) = field
            && slice.len() != len
        {
            field.keep(slice);
        }
    }
    Some(next)
}

pub(super) fn alias(
    name: &mut String,
    offset: usize,
    units: Units,
    left: &mut usize,
) -> Option<Option<usize>> {
    let field: Option<&mut dyn Sliced> = match units {
        Units::Wire => Some(name),
        Units::Local => None,
    };
    let next = fragment([field], Place { field: 0, offset }, left)?;
    Some(next.map(|p| p.offset))
}

pub(super) fn operation(
    op: &mut Op,
    start: Place,
    units: Units,
    left: &mut usize,
) -> Option<Option<Place>> {
    let mut fields: [Option<&mut dyn Sliced>; 4] = [None, None, None, None];
    if units == Units::Wire {
        fields[0] = Some(&mut op.parents);
        fields[1] = Some(&mut op.auth_deps);
    }
    match &mut op.payload {
        Payload::Insert { text, .. } => fields[2] = Some(text),
        Payload::Revert { targets } => fields[2] = Some(targets),
        Payload::Grant(g) if units == Units::Wire => {
            fields[2] = Some(&mut g.authors);
            if let ProposalScope::List(list) = &mut g.proposals {
                fields[3] = Some(list);
            }
        }
        _ => {}
    }
    fragment(fields, start, left)
}
