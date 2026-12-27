//! Markdown and math to a laid-out, drawable, queryable page of text.
//!
//! A library for clients. It knows no engine, no ledger, no editor and no
//! window system, and it reads no file, clock or environment. The work item is
//! `docs/work/6a-render.md`.

mod block;
mod cache;
mod changes;
mod document;
mod drawing;
mod externals;
mod fonts;
mod frame;
mod geometry;
mod heights;
mod label;
mod math;
mod numbers;
mod pages;
mod preview;
mod query;
pub mod raster;
mod resources;
mod reveal;
mod settings;
mod shown;
mod source;
mod stops;
mod syntax;
mod table;
mod target;
#[cfg(test)]
mod tests;
mod text;
mod view;

pub use changes::{Affinity, Pos};
pub use document::{Document, DocumentError, DocumentId, Edit, Heading, TextRevision};
pub use drawing::{DisplayList, Draw, ExternalRect, Glyph, GlyphRun, Layer, Path, Rectangle};
pub use externals::{External, ExternalError, ExternalId, ExternalKind, ExternalState};
pub use fonts::{FaceId, Font, FontData, FontError, FontFault};
pub use frame::{
    Align, Anchor, Input, Millis, Progress, Report, Scroll, ScrollState, Selection, Stale, Stamp,
    UpdateError,
};
pub use geometry::{Delta, Length, Point, Rect, Size};
pub use label::Label;
pub use math::Segment;
pub use pages::{Flow, Jump, JumpState, Margins, Page, Pages, Paper};
pub use preview::PreviewState;
pub use query::{
    Caret, Hit, Layout, Line, Link, Need, Object, ObjectKind, Passage, Preview, QueryError, Step,
};
pub use resources::{Limits, Resources};
pub use settings::{Color, Metrics, Mode, Palette, Settings, TableSource, Type};
pub use syntax::{ListAction, Plan, SkipReason, Skipped, SyntaxError};
pub use target::TargetClass;
pub use view::View;
