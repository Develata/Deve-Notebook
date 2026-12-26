//! The immutable part of the fonts. A display list keeps one reference to it.

use super::{Face, FaceId, Family, Font, glyph};
use crate::math;
use cosmic_text::skrifa::FontRef;
use ratex_font::FontId;
use std::sync::Arc;

/// The fonts that RaTeX can name, apart from those of the host.
pub(crate) const MATH: [FontId; 19] = [
    FontId::AmsRegular,
    FontId::CaligraphicRegular,
    FontId::FrakturRegular,
    FontId::FrakturBold,
    FontId::MainBold,
    FontId::MainBoldItalic,
    FontId::MainItalic,
    FontId::MainRegular,
    FontId::MathBoldItalic,
    FontId::MathItalic,
    FontId::SansSerifBold,
    FontId::SansSerifItalic,
    FontId::SansSerifRegular,
    FontId::ScriptRegular,
    FontId::Size1Regular,
    FontId::Size2Regular,
    FontId::Size3Regular,
    FontId::Size4Regular,
    FontId::TypewriterRegular,
];

/// The text faces keep their numbers in the layout. Formula faces follow
/// them and never enter the choice of a face for text.
pub(crate) struct Book {
    pub(super) faces: Vec<Face>,
    pub(super) families: Vec<Family>,
    math: [Font; MATH.len()],
}

impl Book {
    pub(super) fn new(faces: Vec<Face>, families: Vec<Family>) -> Self {
        let math = MATH.map(|font| {
            let name = format!("KaTeX_{}.ttf", font.as_str());
            Font {
                data: Arc::new(ratex_katex_fonts::ttf_bytes(&name).expect("a built-in font")),
                index: 0,
            }
        });
        Self {
            faces,
            families,
            math,
        }
    }

    pub(crate) fn get(&self, id: FaceId) -> Option<&Font> {
        let i = usize::from(id.0);
        if let Some(face) = self.faces.get(i) {
            Some(&face.font)
        } else {
            self.math.get(i - self.faces.len())
        }
    }

    pub(crate) fn color_face(&self, id: FaceId) -> Option<super::fontdb::ID> {
        let face = self.faces.get(usize::from(id.0))?;
        face.has_colours.then_some(face.id)
    }

    pub(super) fn host_face(&self, c: char) -> Option<FaceId> {
        let faces = self.families.iter().flat_map(|f| &f.faces);
        faces.copied().find(|face| self.number(*face, c).is_some())
    }

    fn number(&self, id: FaceId, c: char) -> Option<u16> {
        let font = self.get(id)?;
        let read = FontRef::from_index((*font.data).as_ref(), font.index).ok()?;
        u16::try_from(glyph(&read, c)?.to_u32()).ok()
    }

    /// The face, weight and glyph number, including a formula's fallback to a
    /// host face. These are the same characters and faces used for measurement.
    pub(crate) fn resolve(&self, which: math::Face) -> Option<(FaceId, u16, u16)> {
        let (id, weight, c) = match which {
            math::Face::Host(c) => {
                let id = self.host_face(c)?;
                (id, self.faces[id.0 as usize].weight, c)
            }
            math::Face::BuiltIn(font, c) => {
                let i = MATH.iter().position(|f| *f == font)?;
                let weight = if font.as_str().contains("Bold") {
                    700
                } else {
                    400
                };
                (FaceId(u16::try_from(self.faces.len() + i).ok()?), weight, c)
            }
        };
        Some((id, weight, self.number(id, c)?))
    }
}
