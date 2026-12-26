//! Tests of the math engine.

mod arrows;
mod corpus;
mod cost;
mod engine;
mod fonts;
mod hostile;
mod links;
mod meaning;
pub(crate) mod names;
mod picture;
mod places;
mod recovery;
mod spread;

use std::sync::{Arc, LazyLock};

use super::{
    formula::{Face, Link, Segment, Shape},
    spread::Way,
    *,
};

/// A host without fonts.
fn bare(_: char) -> Option<HostGlyph> {
    None
}

/// The first formula of its document.
static FIRST: LazyLock<Uses> = LazyLock::new(Uses::default);

fn ask<'a>(definitions: &'a Definitions, source: &'a str) -> Request<'a> {
    Request {
        definitions,
        source,
        display: true,
        uses: &FIRST,
    }
}

/// A formula in display style, after `definitions`.
fn with(definitions: &str, source: &str) -> Arc<Formula> {
    let mut engine = Engine::new(1 << 20);
    let definitions = engine.definitions(definitions);
    assert_eq!(definitions.error, None);
    alone(&mut engine, &definitions, source)
}

/// A formula that is all of its document.
fn alone(engine: &mut Engine, definitions: &Definitions, source: &str) -> Arc<Formula> {
    let census = engine.census(definitions, source, true);
    let uses = census.map(|census| {
        let named = |key: &str| {
            let label = census.labels.iter().find(|label| *label.0 == *key);
            label.map_or(Value::Missing, |(_, named)| match named {
                Named::Number(number) => Value::Number(*number),
                Named::Tag(tag) => Value::Tag(Arc::clone(tag)),
            })
        };
        census.uses(Place::default(), &named)
    });
    let request = Request {
        uses: &uses.unwrap_or_default(),
        ..ask(definitions, source)
    };
    engine.formula(request, &bare)
}

fn draw(source: &str) -> Arc<Formula> {
    with("", source)
}

/// The signs of `items` in the order in which they are drawn, with what is red
/// in `⟨…⟩`, a line or a rectangle as `-`, and an outline as `~`.
pub(crate) fn signs(items: &[Item]) -> String {
    let mut out = String::new();
    let mut red = false;
    for item in items {
        if (item.ink == Ink::Error) != red {
            out.push(if red { '⟩' } else { '⟨' });
            red = !red;
        }
        out.push(match item.shape {
            Shape::Glyph {
                face: Face::BuiltIn(_, c) | Face::Host(c),
                ..
            } => c,
            Shape::Line { .. } | Shape::Rect { .. } => '-',
            Shape::Path { .. } => '~',
        });
    }
    if red {
        out.push('⟩');
    }
    out
}

/// The items of a formula, and then those of its numbers.
fn aside(formula: &Formula) -> [Vec<Item>; 2] {
    let of = |number| {
        let parts = formula.parts();
        let parts = parts.filter(|(piece, _)| (piece.way == Way::Number) == number);
        parts.flat_map(|(_, items)| items.to_vec()).collect()
    };
    [of(false), of(true)]
}

/// The items where they are in a line of `line` em.
fn placed(formula: &Formula, line: f32) -> Vec<Item> {
    let mut places = Vec::new();
    formula.place(line, &mut places);
    let parts = formula.parts().zip(places);
    let items = parts.flat_map(|((_, items), [x, y])| {
        items.iter().map(move |item| Item {
            x: item.x + x,
            y: item.y + y,
            ..item.clone()
        })
    });
    items.collect()
}

/// The item that draws the sign `c`, which stands in the formula once.
fn find(formula: &Formula, c: char) -> &Item {
    let is_it = |item: &&Item| matches!(item.shape, Shape::Glyph { face: Face::BuiltIn(_, d) | Face::Host(d), .. } if c == d);
    let mut found = formula.items.iter().filter(is_it);
    let first = found.next().unwrap_or_else(|| panic!("no {c}"));
    assert!(found.next().is_none(), "two of {c}");
    first
}
