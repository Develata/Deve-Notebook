//! The platform-neutral model of editing one document.
//!
//! This is part `E0` of `docs/work/6a-editor.md`: what depends neither on the
//! interface to the host nor on the renderer.
//!
//! - [`Text`]: a rope with positions in Unicode scalars ([`Pos`]) and UTF-8
//!   bytes ([`Byte`]), and movement by grapheme clusters and words.
//! - [`Changes`]: one text turned into another. Changes compose, carry
//!   positions along, and pass over each other ([`rebase`]).
//! - [`correct`]: the step from what the editor shows to what the host
//!   answered, which never moves a character that stays visible.
//!
//! The interface to the host is not here yet. Until it is signed, nothing in
//! this crate is a public contract.
//!
//! No thread, no clock, no I/O.

mod boundary;
mod changes;
mod correct;
mod diff;
mod position;
mod rebase;
mod text;

pub use changes::{Builder, ChangeError, Changes, Hunk, Piece, Splice};
pub use correct::{Correction, correct};
pub use diff::{OwnRun, replaced_middle};
pub use position::{Byte, Pos, Role, Selection};
pub use rebase::{Rebased, rebase};
pub use text::{Text, TextBuilder, TextError};
