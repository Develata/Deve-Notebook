//! Markdown and math to a laid-out, drawable, queryable page of text.
//!
//! A library for clients. It knows no engine, no ledger, no editor and no
//! window system, and it reads no file, clock or environment. The work item is
//! `docs/work/6a-render.md`.

#[allow(dead_code)]
mod block;
mod changes;
mod document;
#[allow(dead_code)]
mod fonts;
mod geometry;
#[allow(dead_code)]
mod math;
mod settings;
#[allow(dead_code)]
mod shown;
mod source;
mod target;
#[cfg(test)]
mod tests;
#[allow(dead_code)]
mod text;

pub use changes::{Affinity, Pos};
pub use document::{Document, DocumentError, DocumentId, Edit, Heading, TextRevision};
pub use fonts::{Font, FontData, FontError, FontFault};
pub use geometry::{Delta, Length, Point, Rect, Size};
pub use settings::{Metrics, Mode, Settings, Type};
pub use target::TargetClass;
