//! What the tests of several modules share, and the tests of the layers that
//! need all below them.

mod blocks;
pub(crate) mod font;
mod pane;
mod query;
mod shown;
mod view;

use std::sync::Arc;

use crate::{
    block::{Area, Laid, lay_out},
    document::{Document, TextRevision},
    fonts::Fonts,
    geometry::Length,
    math::Engine,
    settings::{Metrics, Mode, Settings, Type},
};

pub(crate) fn document(text: &str) -> Document {
    Document::new(text.to_owned(), TextRevision(1)).unwrap()
}

/// Letters are 5 wide in text and 6 in code, and blanks 2.5 in text.
pub(crate) fn settings(mode: Mode) -> Settings {
    let length = |n| Length::new(n).unwrap();
    let heading = |size| Type::new("Text", size, 2.0 * size, 700).unwrap();
    Settings {
        mode,
        metrics: Metrics {
            text: Type::new("Text", 10.0, 20.0, 400).unwrap(),
            code: Type::new("Code", 10.0, 16.0, 400).unwrap(),
            headings: [30.0, 25.0, 20.0, 15.0, 12.0, 10.0].map(heading),
            gap: length(12.0),
            indent: length(20.0),
            padding: length(4.0),
            space: length(2.0),
            margin: length(10.0),
            column: length(400.0),
        },
        macros: "".into(),
        alerts: ["Note", "Tip", "Important", "Warning", "Caution"].map(Arc::from),
    }
}

/// The blocks of a text in a text area of `width`.
pub(crate) fn laid(text: &str, settings: &Settings, width: f32) -> Vec<Laid> {
    let mut fonts = Fonts::new(font::fonts()).unwrap();
    let mut math = Engine::new(1 << 20);
    let definitions = math.definitions(&settings.macros);
    let document = document(text);
    let area = Area {
        settings,
        definitions: &definitions,
        width,
    };
    let blocks = document.blocks().iter().map(|block| {
        let source = &text[block.at as usize..][..block.body.len as usize];
        lay_out(&mut fonts, &mut math, &area, source, &block.body)
    });
    blocks.collect()
}
