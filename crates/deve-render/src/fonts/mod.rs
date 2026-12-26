//! The host's fonts, and which of them draws a character.

mod book;
pub(crate) use book::Book;
#[cfg(test)]
pub(crate) use book::MATH;

use std::{collections::HashMap, sync::Arc};

use cosmic_text::{
    Attrs, AttrsList, Family as Name, FontSystem, ShapeGlyph, ShapeLine, ShapeSpan, ShapeWord,
    Shaping, Stretch, Style as Slant, Weight,
    fontdb::{self, Database, FaceInfo, Language, Source},
    skrifa::{
        FontRef, GlyphId, MetadataProvider, Tag,
        instance::{LocationRef, Size},
        outline::{DrawSettings, OutlinePen},
    },
};

use crate::math::HostGlyph;

/// The bytes of a font file. The host keeps them, so it can hand over a file
/// that is mapped into memory.
pub type FontData = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// One face of the host.
#[derive(Clone)]
pub struct Font {
    /// The file.
    pub data: FontData,
    /// Which face of a collection; 0 for a file with one.
    pub index: u32,
}

/// Layout and the rasterizer use the same unhinted instance and scale.
pub(crate) const OUTLINE_EM: f32 = 1024.0;

impl Font {
    pub(crate) fn outline(&self, id: u16, weight: u16, pen: &mut impl OutlinePen) -> Option<()> {
        let font = FontRef::from_index((*self.data).as_ref(), self.index).ok()?;
        let location = font.axes().location([("wght", f32::from(weight))]);
        let draw = DrawSettings::unhinted(Size::new(OUTLINE_EM), &location);
        font.outline_glyphs()
            .get(GlyphId::new(u32::from(id)))?
            .draw(draw, pen)
            .ok()
            .map(|_| ())
    }
}

/// Why the fonts were not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("font {index}: {why}")]
pub struct FontError {
    /// The place of the face in the list, from 0.
    pub index: usize,
    /// What is wrong with it.
    pub why: FontFault,
}

/// What is wrong with a face.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FontFault {
    /// It is no font, has no such face, or lacks a table that every font has.
    #[error("it cannot be read")]
    Unreadable,
    /// It has no name in Unicode.
    #[error("it has no name")]
    Unnamed,
    /// Its sizes are no numbers.
    #[error("it has no usable sizes")]
    Sizes,
    /// There are more than 65,000 of them.
    #[error("there are too many")]
    TooMany,
}

/// The formula fonts that text falls back to. The first one also reads the
/// levels and words of every text.
const BUILT_IN: [&str; 4] = [
    "KaTeX_Main-Regular.ttf",
    "KaTeX_Main-Bold.ttf",
    "KaTeX_Main-Italic.ttf",
    "KaTeX_Main-BoldItalic.ttf",
];

const MOST_FACES: usize = 65_000;

/// From this weight on a text is bold.
const BOLD: u16 = 600;

/// Characters for which a choice is remembered.
const MOST_CHOICES: usize = 1 << 14;

/// Kinds of text that are known at once. A set of metrics has at most 32.
const MOST_WANTED: usize = 256;

/// A face in a [`crate::DisplayList`], valid with that list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FaceId(pub(crate) u16);

/// The place of a [`Wanted`] in [`Fonts`]. Good until [`Fonts::trim`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct WantedId(u16);

/// What a text asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub family: Arc<str>,
    pub weight: u16,
    pub slanted: bool,
}

/// A face, and what is made out of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    pub face: FaceId,
    /// Of the glyphs. For a variable font it is the one wanted.
    pub weight: u16,
    /// The face is lighter than what is wanted.
    pub embolden: bool,
    /// The face is upright, and a slanted one is wanted.
    pub slant: bool,
}

struct Face {
    id: fontdb::ID,
    font: Font,
    /// Its name for cosmic-text, which no other face has.
    name: Box<str>,
    slanted: bool,
    weight: u16,
    /// The weights that a variable font has.
    weights: Option<(f32, f32)>,
    has_colours: bool,
    /// Units in an em. Not 0.
    em: f32,
    /// Above and below the baseline, in em.
    ascent: f32,
    descent: f32,
}

struct Family {
    names: Vec<String>,
    faces: Vec<FaceId>,
}

/// What was done, in things and not in time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Work {
    /// Stretches of one face that were shaped.
    pub shaped: u64,
    /// Bytes of these.
    pub bytes: u64,
}

/// The faces, and the state of cosmic-text.
///
/// cosmic-text never looks for a font: every text names its face, and a
/// character that the face lacks is not given to it.
///
/// **Invariants:**
/// - cosmic-text can load every face. It would panic otherwise.
/// - The last family is the built-in one, so there is always a face.
pub(crate) struct Fonts {
    pub(crate) system: FontSystem,
    pub(crate) book: Arc<Book>,
    /// The first built-in face, which knows the levels and words of a text.
    reader: FaceId,
    wanted: Vec<Wanted>,
    chosen: HashMap<(char, WantedId), Choice>,
    work: Work,
}

impl Fonts {
    /// Takes the faces of the host. Their order is the order in which a
    /// character is looked for.
    pub(crate) fn new(fonts: Vec<Font>) -> Result<Self, FontError> {
        let host = fonts.len();
        let built_in = BUILT_IN.iter().map(|name| Font {
            data: Arc::new(
                ratex_katex_fonts::ttf_bytes(name).expect("one of the fonts of that crate"),
            ),
            index: 0,
        });
        let mut db = Database::new();
        let mut faces: Vec<Face> = Vec::with_capacity(host + BUILT_IN.len());
        let mut families: Vec<Family> = Vec::new();
        for (index, font) in fonts.into_iter().chain(built_in).enumerate() {
            let fault = |why| FontError { index, why };
            if index >= MOST_FACES {
                return Err(fault(FontFault::TooMany));
            }
            let (face, names) = Self::read(&mut db, font, index).map_err(fault)?;
            let id = FaceId(index as u16);
            let own = index >= host;
            let same = |f: &&mut Family| {
                f.faces
                    .last()
                    .is_some_and(|l| (l.0 as usize >= host) == own)
                    && f.names.iter().any(|n| names.contains(n))
            };
            match families.iter_mut().find(same) {
                Some(family) => {
                    family.faces.push(id);
                    family.names.extend(names);
                }
                None => families.push(Family {
                    names,
                    faces: vec![id],
                }),
            }
            faces.push(face);
        }
        let reader = FaceId(host as u16);
        db.set_sans_serif_family(&*faces[host].name);
        // The locale only chooses among cosmic-text's own lists of fonts.
        let mut system = FontSystem::new_with_locale_and_db("en".to_owned(), db);
        for (index, face) in faces.iter().enumerate() {
            if system.get_font(face.id, Weight(face.weight)).is_none() {
                let why = FontFault::Unreadable;
                return Err(FontError { index, why });
            }
        }
        Ok(Self {
            system,
            book: Arc::new(Book::new(faces, families)),
            reader,
            wanted: Vec::new(),
            chosen: HashMap::new(),
            work: Work::default(),
        })
    }

    /// Reads one face and gives it to `db` under a name of its own.
    fn read(db: &mut Database, font: Font, at: usize) -> Result<(Face, Vec<String>), FontFault> {
        let Font { data, index } = font;
        let bytes = (*data).as_ref();
        let read = FontRef::from_index(bytes, index).map_err(|_| FontFault::Unreadable)?;
        let sizes = read.metrics(Size::unscaled(), LocationRef::default());
        let em = f32::from(sizes.units_per_em);
        if em == 0.0 || !(sizes.ascent / em).is_finite() || !(sizes.descent / em).is_finite() {
            return Err(FontFault::Sizes);
        }
        // fontdb reads the names, the weight and the slant.
        let mut alone = Database::new();
        alone.load_font_source(Source::Binary(Arc::clone(&data)));
        let info = alone.faces().find(|f| f.index == index);
        let info = info.ok_or(FontFault::Unnamed)?;
        let names = info.families.iter().map(|(name, _)| name.clone());
        let names: Vec<_> = names.filter(|name| !name.is_empty()).collect();
        if names.is_empty() {
            return Err(FontFault::Unnamed);
        }
        let axes = read.axes();
        let axis = axes.get_by_tag(Tag::new(b"wght"));
        let colours = [b"COLR", b"CBDT", b"sbix", b"SVG "];
        let name = at.to_string();
        let id = db.push_face_info(FaceInfo {
            id: fontdb::ID::dummy(),
            source: Source::Binary(Arc::clone(&data)),
            families: vec![(name.clone(), Language::English_UnitedStates)],
            post_script_name: name.clone(),
            ..info.clone()
        });
        let face = Face {
            id,
            font: Font {
                data: Arc::clone(&data),
                index,
            },
            name: name.into(),
            slanted: info.style != Slant::Normal,
            weight: info.weight.0,
            weights: axis.map(|a| (a.min_value(), a.max_value())),
            has_colours: colours
                .iter()
                .any(|tag| read.table_data(Tag::new(tag)).is_some()),
            em,
            ascent: sizes.ascent / em,
            descent: -sizes.descent / em,
        };
        Ok((face, names))
    }

    /// Forgets the kinds of text if there are too many. Their names are not good
    /// any more then, so nobody may hold one.
    pub(crate) fn trim(&mut self) {
        if self.wanted.len() > MOST_WANTED {
            self.wanted.clear();
            self.chosen.clear();
        }
    }

    /// A name for a kind of text.
    pub(crate) fn wanted(&mut self, wanted: &Wanted) -> WantedId {
        let known = self.wanted.iter().position(|w| w == wanted);
        let at = known.unwrap_or_else(|| {
            self.wanted.push(wanted.clone());
            self.wanted.len() - 1
        });
        WantedId(at as u16)
    }

    /// The face that draws `piece`, a character with its marks, for `wanted`.
    /// `None` if no face has all of it nor its first character.
    pub(crate) fn choose(&mut self, piece: &str, wanted: WantedId) -> Option<Choice> {
        let mut visible = piece.chars().filter(|c| !is_silent(*c));
        let Some(first) = visible.next() else {
            // Nothing to see, so any face will do.
            return Some(self.nearest(self.family(wanted), wanted));
        };
        let picture = piece.contains('\u{fe0f}');
        let rest: String = visible.collect();
        if rest.is_empty() && !picture {
            return self.choose_for(first, wanted);
        }
        let has_all = |fonts: &Self, choice: Choice| {
            fonts.has(choice.face, first) && rest.chars().all(|c| fonts.has(choice.face, c))
        };
        let mut all = self.in_order(wanted).filter(|c| has_all(self, *c));
        let whole = match picture {
            true => {
                let mut coloured = self.in_order(wanted).filter(|c| {
                    let face = &self.book.faces[c.face.0 as usize];
                    face.has_colours && has_all(self, *c)
                });
                coloured.next().or_else(|| all.next())
            }
            false => all.next(),
        };
        drop(all);
        whole.or_else(|| self.choose_for(first, wanted))
    }

    fn choose_for(&mut self, c: char, wanted: WantedId) -> Option<Choice> {
        if let Some(choice) = self.chosen.get(&(c, wanted)) {
            return Some(*choice);
        }
        let choice = self
            .in_order(wanted)
            .find(|choice| self.has(choice.face, c))?;
        if self.chosen.len() >= MOST_CHOICES {
            self.chosen.clear();
        }
        self.chosen.insert((c, wanted), choice);
        Some(choice)
    }

    /// The place of the family that `wanted` names, or of the first one.
    fn family(&self, wanted: WantedId) -> usize {
        let name = &self.wanted[wanted.0 as usize].family;
        let is_it = |f: &Family| f.names.iter().any(|n| n.eq_ignore_ascii_case(name));
        self.book.families.iter().position(is_it).unwrap_or(0)
    }

    /// The nearest face of each family: of the one that is wanted, and then of
    /// all in their order.
    fn in_order(&self, wanted: WantedId) -> impl Iterator<Item = Choice> + '_ {
        let first = self.family(wanted);
        std::iter::once(first)
            .chain((0..self.book.families.len()).filter(move |f| *f != first))
            .map(move |f| self.nearest(f, wanted))
    }

    /// The face of a family that is nearest to what is wanted, first in slant
    /// and then in weight.
    fn nearest(&self, family: usize, wanted: WantedId) -> Choice {
        let wanted = &self.wanted[wanted.0 as usize];
        let weight = |face: &Face| match face.weights {
            Some((least, most)) => f32::from(wanted.weight).clamp(least, most) as u16,
            None => face.weight,
        };
        let distance = |id: &&FaceId| {
            let face = &self.book.faces[id.0 as usize];
            let slant = face.slanted != wanted.slanted;
            (slant, weight(face).abs_diff(wanted.weight))
        };
        let id = *self.book.families[family]
            .faces
            .iter()
            .min_by_key(distance)
            .expect("no family is empty");
        let face = &self.book.faces[id.0 as usize];
        Choice {
            face: id,
            weight: weight(face),
            embolden: wanted.weight >= BOLD && weight(face) < BOLD,
            slant: wanted.slanted && !face.slanted,
        }
    }

    fn font(&self, face: FaceId) -> FontRef<'_> {
        let face = &self.book.faces[face.0 as usize];
        FontRef::from_index((*face.font.data).as_ref(), face.font.index).expect("read once already")
    }

    fn has(&self, face: FaceId, c: char) -> bool {
        glyph(&self.font(face), c).is_some()
    }

    /// The width of `c` in em. For a variable font it is that of its default.
    fn width(&self, face: FaceId, c: char) -> Option<f32> {
        let font = self.font(face);
        let sizes = font.glyph_metrics(Size::unscaled(), LocationRef::default());
        let width = sizes.advance_width(glyph(&font, c)?)?;
        Some(width / self.book.faces[face.0 as usize].em)
    }

    /// Above and below the baseline for the lines of `wanted`, in em. It is that
    /// of the family and not of the face that a character comes from.
    pub(crate) fn extent(&self, wanted: WantedId) -> (f32, f32) {
        let choice = self.nearest(self.family(wanted), wanted);
        let face = &self.book.faces[choice.face.0 as usize];
        // A font may say anything here. The line keeps its height in any case.
        let sane = |size: f32| size.clamp(0.0, 2.0);
        (sane(face.ascent), sane(face.descent))
    }

    /// The width of a blank in the lines of `wanted`, in em.
    pub(crate) fn blank(&self, wanted: WantedId) -> f32 {
        let choice = self.nearest(self.family(wanted), wanted);
        self.width(choice.face, ' ').unwrap_or(0.5)
    }

    /// The face that cosmic-text took a glyph from. It is `expected`, but for a
    /// mark that no face has together with its character.
    pub(crate) fn face_of(&self, id: fontdb::ID, expected: FaceId) -> FaceId {
        if self.book.faces[expected.0 as usize].id == id {
            return expected;
        }
        let at = self.book.faces.iter().position(|f| f.id == id);
        at.map_or(expected, |at| FaceId(at as u16))
    }

    /// The size of a glyph for a formula, which asks for no family.
    pub(crate) fn host_glyph(&self, c: char) -> Option<HostGlyph> {
        let id = self.host_face(c)?;
        let face = &self.book.faces[id.0 as usize];
        Some(HostGlyph {
            width: self.width(id, c)?,
            ascent: face.ascent,
            descent: face.descent,
        })
    }

    /// The first face of the list that has `c`.
    pub(crate) fn host_face(&self, c: char) -> Option<FaceId> {
        self.book.host_face(c)
    }

    /// The levels of `text` and its words, without glyphs to draw. `text` must
    /// have no character that separates paragraphs.
    pub(crate) fn words(&mut self, text: &str) -> ShapeLine {
        let name = &self.book.faces[self.reader.0 as usize].name;
        let attrs = AttrsList::new(&Attrs::new().family(Name::Name(name)));
        ShapeLine::new(&mut self.system, text, &attrs, Shaping::Basic, 1)
    }

    /// The glyphs of `text[range]` in one face, from left to right. It lies in
    /// `span`, and the face has every character of it.
    pub(crate) fn shape(
        &mut self,
        text: &str,
        range: std::ops::Range<usize>,
        choice: Choice,
        span: &ShapeSpan,
    ) -> Vec<ShapeGlyph> {
        self.work.shaped += 1;
        self.work.bytes += range.len() as u64;
        let face = &self.book.faces[choice.face.0 as usize];
        let attrs = Attrs::new()
            .family(Name::Name(&face.name))
            .weight(Weight(choice.weight))
            .style(if face.slanted {
                Slant::Italic
            } else {
                Slant::Normal
            })
            .stretch(self.stretch(choice.face));
        let attrs = AttrsList::new(&attrs);
        let (system, shaping) = (&mut self.system, Shaping::Advanced);
        ShapeWord::new(system, text, &attrs, range, span.level, false, shaping).glyphs
    }

    fn stretch(&self, face: FaceId) -> Stretch {
        let id = self.book.faces[face.0 as usize].id;
        self.system
            .db()
            .face(id)
            .map_or(Stretch::Normal, |f| f.stretch)
    }

    #[cfg(test)]
    pub(crate) fn work(&self) -> Work {
        self.work
    }
}

/// The glyph that a font has for `c`, if it has one.
fn glyph(font: &FontRef<'_>, c: char) -> Option<GlyphId> {
    font.charmap().map(c).filter(|g| g.to_u32() != 0)
}

/// Whether `c` draws nothing and only says something about its neighbours. A
/// font need not have it.
pub(crate) fn is_silent(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{180b}'..='\u{180f}'
        | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
        | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{e0000}'..='\u{e0fff}')
}

#[cfg(test)]
mod tests;
