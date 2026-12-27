//! What the tests of several modules share, and the tests of the layers that
//! need all below them.

mod blocks;
mod drawing;
mod externals;
pub(crate) mod font;
mod label;
mod numbers;
mod pages;
mod pane;
mod pointer;
mod preview;
mod query;
mod reveal;
mod shown;
mod table;
mod view;

use std::sync::Arc;

use crate::{
    block::{Area, Given, Laid, lay_out},
    document::{Document, TextRevision},
    geometry::{Length, Size},
    math::{Definitions, Engine},
    numbers::{List, Numbers, Table},
    reveal::Reveal,
    settings::{Metrics, Mode, Settings, TableSource, Type},
    source::model::What,
};

pub(crate) fn document(text: &str) -> Document {
    Document::new(text.to_owned(), TextRevision(1)).unwrap()
}

/// Letters are 5 wide in text and 6 in code, and blanks 2.5 in text.
pub(crate) fn settings(mode: Mode) -> Settings {
    let length = |n| Length::new(n).unwrap();
    let heading = |size| Type::new("Text", size, 2.0 * size, 700).unwrap();
    Settings {
        flow: crate::Flow::Scroll,
        palette: drawing::palette(),
        mode,
        table: TableSource::Cell,
        metrics: Metrics {
            text: Type::new("Text", 10.0, 20.0, 400).unwrap(),
            code: Type::new("Code", 10.0, 16.0, 400).unwrap(),
            headings: [30.0, 25.0, 20.0, 15.0, 12.0, 10.0].map(heading),
            placeholder: Size::new(50.0, 30.0).unwrap(),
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

/// The numbers of a document, all read at once.
pub(crate) fn numbered(
    document: &Document,
    math: &mut Engine,
    definitions: &Definitions,
) -> (List, Table) {
    let blocks = document.blocks();
    let new = blocks.iter().map(|block| (None, &*block.body));
    let mut list = List::new(&List::default(), definitions, new);
    while let Some((block, at)) = list.next() {
        let body = &blocks[block].body;
        let tex = body.spans.iter().find_map(|span| match span.what {
            What::Math { tex, .. } if span.start == at => Some(body.get(tex)),
            _ => None,
        });
        let census = math.census(definitions, tex.unwrap(), true);
        list.read(census.unwrap_or_default());
    }
    let table = list.table();
    (list, table)
}

/// The blocks of a text in a text area of `width`.
pub(crate) fn laid(text: &str, settings: &Settings, width: f32) -> Vec<Laid> {
    let mut res = pane::resources();
    let definitions = res.math.definitions(&settings.macros);
    let document = document(text);
    let area = Area {
        settings,
        definitions: &definitions,
        width,
    };
    let (list, table) = numbered(&document, &mut res.math, &definitions);
    let blocks = document.blocks().iter().enumerate().map(|(i, block)| {
        let source = &text[block.at as usize..][..block.body.len as usize];
        let numbers = Numbers {
            list: &list,
            table: &table,
            block: i,
        };
        let given = Given {
            document: document.id(),
            numbers,
            reveal: &Reveal::Nothing,
            room: None,
            looks: None,
            only: None,
        };
        lay_out(&mut res, &area, &given, source, &block.body)
    });
    blocks.collect()
}
