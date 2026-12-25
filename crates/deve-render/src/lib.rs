//! Markdown and math to a laid-out, drawable, queryable page of text.
//!
//! A library for clients. It knows no engine, no ledger, no editor and no
//! window system, and it reads no file, clock or environment. The work item is
//! `docs/work/6a-render.md`.

mod block;
mod changes;
mod document;
mod externals;
mod fonts;
mod frame;
mod geometry;
mod heights;
mod math;
mod numbers;
mod preview;
mod query;
mod resources;
mod reveal;
mod settings;
mod shown;
mod source;
mod stops;
mod table;
mod target;
#[cfg(test)]
mod tests;
mod text;
mod view;

pub use changes::{Affinity, Pos};
pub use document::{Document, DocumentError, DocumentId, Edit, Heading, TextRevision};
pub use externals::{External, ExternalError, ExternalId, ExternalKind, ExternalState};
pub use fonts::{Font, FontData, FontError, FontFault};
pub use frame::{
    Align, Anchor, Input, Millis, Progress, Report, Scroll, ScrollState, Selection, Stale, Stamp,
    UpdateError,
};
pub use geometry::{Delta, Length, Point, Rect, Size};
pub use preview::PreviewState;
pub use query::{
    Caret, Hit, Layout, Line, Link, Need, Object, ObjectKind, Preview, QueryError, Step,
};
pub use resources::{Limits, Resources};
pub use settings::{Metrics, Mode, Settings, TableSource, Type};
pub use target::TargetClass;
pub use view::View;
