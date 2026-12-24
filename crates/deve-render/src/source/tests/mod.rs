//! Tests of the source layer, on documents as the product reads them.

mod conformance;
mod counts;
mod dialect;
mod properties;
mod readers;

use super::html::html;
use crate::document::{Document, TextRevision};

pub(in crate::source) fn document(text: &str) -> Document {
    Document::new(text.to_owned(), TextRevision(0)).expect("short")
}

/// Checks everything that must hold for any text, and returns the document.
pub(super) fn checked(text: &str) -> Document {
    let document = document(text);
    if let Err(e) = check(&document) {
        panic!("{e}\n{text:?}\n{:#?}", document.blocks());
    }
    document
}

/// The blocks cover the text in order, each is sound, and none fell back to
/// its source.
pub(super) fn check(document: &Document) -> Result<(), String> {
    let text = document.text();
    let mut next = 0;
    for block in document.blocks() {
        if block.at as usize != next {
            return Err(format!("a block at {}, not {next}", block.at));
        }
        next += block.body.len as usize;
        let source = text.get(block.at as usize..next).ok_or("a cut character")?;
        block.body.check(source)?;
    }
    if next != text.len() {
        return Err(format!("the blocks end at {next}"));
    }
    match document.work().faults {
        0 => Ok(()),
        n => Err(format!("{n} blocks failed their check")),
    }
}

pub(super) fn rendered(text: &str) -> String {
    html(&checked(text))
}
