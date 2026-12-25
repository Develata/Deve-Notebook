//! What all views of a process share.

use crate::{
    fonts::{Font, FontError, Fonts},
    math::Engine,
};

/// How much memory the stores may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Bytes for formulas that are laid out, and for what formulas say about
    /// numbers and labels. What is on screen is held beside them.
    pub formulas: usize,
}

/// The fonts, and the store of the formulas. One serves all views of a process.
pub struct Resources {
    pub(crate) fonts: Fonts,
    pub(crate) math: Engine,
}

impl Resources {
    /// Takes the fonts of the host. A character is looked for in the family that
    /// a text asks for, then in the others by their first place in the list, and
    /// at last in the built-in fonts for formulas. So the list may be empty.
    ///
    /// # Errors
    ///
    /// [`FontError`], with the place of the first face that cannot be used.
    pub fn new(fonts: Vec<Font>, limits: Limits) -> Result<Self, FontError> {
        Ok(Self {
            fonts: Fonts::new(fonts)?,
            math: Engine::new(limits.formulas),
        })
    }
}
