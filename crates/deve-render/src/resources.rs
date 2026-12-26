//! What all views of a process share.

use crate::{
    document::DocumentId,
    externals::{External, ExternalError, ExternalId, ExternalState, Externals},
    fonts::{Font, FontError, Fonts},
    math::Engine,
    raster::Glyphs,
};

/// How much memory the stores may take.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    /// Bytes for formulas that are laid out, and for what formulas say about
    /// numbers and labels. What is on screen is held beside them.
    pub formulas: usize,
    /// Bytes for glyph outlines and colour images, excluding the index and
    /// scratch space. Zero (the default) keeps none between draws.
    pub glyphs: usize,
}

/// The fonts, the store of the formulas, and the images and diagrams. One serves
/// all views of a process.
pub struct Resources {
    pub(crate) fonts: Fonts,
    pub(crate) math: Engine,
    pub(crate) externals: Externals,
    pub(crate) glyphs: Glyphs,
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
            externals: Externals::default(),
            glyphs: Glyphs::new(limits.glyphs),
        })
    }

    /// What is known of an image or a diagram. `None` if it is gone.
    #[must_use]
    pub fn external(&self, id: ExternalId) -> Option<External<'_>> {
        self.externals.get(id)
    }

    /// All images and diagrams of a document that a view has shown, in the order
    /// in which they were first shown. Of those that no view shows now the oldest
    /// can be missing.
    pub fn externals(&self, document: &DocumentId) -> impl Iterator<Item = ExternalId> {
        self.externals.of(document)
    }

    /// Says how far the host is with an image or a diagram. The next update of
    /// each view shows it.
    ///
    /// # Errors
    ///
    /// [`ExternalError`]. Nothing has changed then.
    pub fn set_external(
        &mut self,
        id: ExternalId,
        state: ExternalState,
    ) -> Result<(), ExternalError> {
        self.externals.set(id, state)
    }

    /// Drops the images and diagrams of a document that is closed.
    pub fn forget(&mut self, document: &DocumentId) {
        self.externals.forget(document);
    }
}
