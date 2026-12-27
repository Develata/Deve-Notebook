//! The platform-neutral model of editing one document.
//!
//! [`Editor`] is one open document in one window. It gets the user's input from
//! the shell and events from a host ([`HostEvent`]), and asks the host for what
//! it needs ([`Request`]). The contract is `docs/work/6a-editor.md`.
//!
//! What it is made of can be used alone:
//!
//! - [`Text`]: a rope with positions in Unicode scalars ([`Pos`]) and UTF-8
//!   bytes ([`Byte`]), and movement by grapheme clusters and words.
//! - [`Changes`]: one text turned into another. Changes compose, carry
//!   positions along, and pass over each other ([`rebase`]).
//! - [`Confirmed`]: the host's text with the name of each character
//!   ([`Names`]). It takes in what the host reports, and finds the step from
//!   what the editor shows, which never moves a character that stays visible.
//!
//! No thread, no clock, no I/O.

mod boundary;
mod changes;
mod confirmed;
mod edit;
mod editor;
mod host;
mod lines;
mod names;
// The unit tests of the layout share the pane of the integration tests.
#[cfg(all(test, feature = "layout"))]
extern crate self as deve_editor;
#[cfg(all(test, feature = "layout"))]
#[path = "../tests/pane/mod.rs"]
mod pane;
mod position;
mod rebase;
mod text;
mod units;

pub use changes::{Builder, ChangeError, Changes, Hunk, Splice};
pub use confirmed::Confirmed;
pub use editor::{
    CaretTo, Draft, DraftId, Editor, Half, InputError, Locked, Part, Pending, Reason, Start, Timing,
};
#[cfg(feature = "layout")]
pub use editor::{Frame, Motion, Pointer, VisualError};
pub use host::{
    Access, Action, Answer, Code, EditId, HostEvent, Kept, Request, Revision, StepId, Swap, Then,
    Words,
};
pub use names::{Name, NameRun, Names, RunId};
pub use position::{Byte, Pos, Role, Selection};
pub use rebase::{First, Rebased, rebase};
pub use text::{Text, TextBuilder, TextError};
pub use units::{Direction, Unit};
