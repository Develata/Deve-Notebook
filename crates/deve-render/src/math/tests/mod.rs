//! Tests of the math engine.

mod corpus;
mod cost;
mod engine;
mod fonts;
mod hostile;
mod links;
mod meaning;
mod picture;
mod places;
mod recovery;

use std::sync::Arc;

use super::{
    formula::{Face, Link, Segment, Shape},
    *,
};

/// A host without fonts.
fn bare(_: char) -> Option<HostGlyph> {
    None
}

fn ask<'a>(definitions: &'a Definitions, source: &'a str) -> Request<'a> {
    Request {
        definitions,
        source,
        display: true,
        taken: 0,
    }
}

/// A formula in display style, after `definitions`.
fn with(definitions: &str, source: &str) -> Arc<Formula> {
    let mut engine = Engine::new(1 << 20);
    let definitions = engine.definitions(definitions);
    assert_eq!(definitions.error, None);
    engine.formula(ask(&definitions, source), &bare)
}

fn draw(source: &str) -> Arc<Formula> {
    with("", source)
}

/// The signs of `items` in the order in which they are drawn, with what is red
/// in `⟨…⟩`, a line or a rectangle as `-`, and an outline as `~`.
fn signs(items: &[Item]) -> String {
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

/// The item that draws the sign `c`, which stands in the formula once.
fn find(formula: &Formula, c: char) -> &Item {
    let is_it = |item: &&Item| matches!(item.shape, Shape::Glyph { face: Face::BuiltIn(_, d) | Face::Host(d), .. } if c == d);
    let mut found = formula.items.iter().filter(is_it);
    let first = found.next().unwrap_or_else(|| panic!("no {c}"));
    assert!(found.next().is_none(), "two of {c}");
    first
}
