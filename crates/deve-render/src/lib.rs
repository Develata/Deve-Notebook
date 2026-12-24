//! Markdown and math to a laid-out, drawable, queryable page of text.
//!
//! A library for clients. It knows no engine, no ledger, no editor and no
//! window system, and it reads no file, clock or environment. The work item is
//! `docs/work/6a-render.md`.

mod document;
mod source;

pub use document::{Document, DocumentError, Edit, Heading, Revision};
