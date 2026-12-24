//! Markdown and math to a laid-out, drawable, queryable page of text.
//!
//! A library for clients. It knows no engine, no ledger, no editor and no
//! window system, and it reads no file, clock or environment. The work item is
//! `docs/work/6a-render.md`.

mod changes;
mod document;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the layout of blocks is its first user")
)]
mod fonts;
mod geometry;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the layout (R3) is its first user")
)]
mod math;
mod settings;
mod source;
mod target;
#[cfg(test)]
mod tests;
#[expect(dead_code, reason = "the layout of blocks is its first user")]
mod text;

pub use changes::{Affinity, Pos};
pub use document::{Document, DocumentError, DocumentId, Edit, Heading, TextRevision};
pub use fonts::{Font, FontData, FontError, FontFault};
pub use geometry::{Delta, Length, Point, Rect, Size};
pub use settings::{Metrics, Mode, Settings, Type};
pub use target::TargetClass;
