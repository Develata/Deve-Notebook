//! A unit of text to clusters with a width.

use std::ops::Range;

use cosmic_text::ShapeSpan;
use unicode_segmentation::UnicodeSegmentation;

use super::{Glyph, Run, Unit};
use crate::fonts::{Choice, FaceId, Fonts};

/// What stands for an object while the levels and words are read: a letter
/// without a direction (UAX 14 class AL, UAX 9 class ON) that is as long in
/// UTF-8, and that the reading face has.
const LETTER: char = '\u{2217}';

/// The width of the box for a character that no face has, in em.
const MISSING: f32 = 0.6;

/// A stretch of so many bytes takes nothing more in, and a grapheme that is longer
/// is a box. cosmic-text looks for marks that no face has in O(n²), so this keeps
/// a long text at O(n). A longer word loses the kerning between two letters.
pub(super) const LONGEST: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    Text,
    /// Its width depends on its place.
    Tab,
    /// The number of an object.
    Object(u32),
}

/// The smallest stretch that is not divided at the end of a row: one or more
/// graphemes with glyphs of their own. It ends where the next one starts.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Cluster {
    pub start: u32,
    pub kind: Kind,
    pub level: u8,
    /// Not negative.
    pub width: f32,
    /// From left to right.
    pub glyphs: Range<u32>,
}

/// Clusters between two places where a row may end, or one blank.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Word {
    /// Behind its last cluster.
    pub end: u32,
    pub blank: bool,
    /// A row may begin with it.
    pub opens: bool,
}

/// **Invariants:** the clusters are ascending, and the first one starts at 0. The
/// words cover them. Each cluster starts at one of `graphemes`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Shaped {
    pub rtl: bool,
    /// Bytes of the text.
    pub len: u32,
    pub clusters: Vec<Cluster>,
    pub words: Vec<Word>,
    /// `x` counts from the left edge of the cluster.
    pub glyphs: Vec<Glyph>,
    /// Where they start.
    pub graphemes: Vec<u32>,
}

/// The same character without a meaning for the direction of paragraphs, and
/// with the same length in UTF-8. UAX 9 has seven that separate paragraphs, and
/// cosmic-text panics if two of these in one text have different directions.
fn plain(c: char) -> char {
    match c {
        super::OBJECT => LETTER,
        '\n' | '\r' | '\u{1c}'..='\u{1e}' => ' ',
        '\u{85}' => '\u{a0}',
        '\u{2029}' => '\u{2002}',
        _ => c,
    }
}

/// Blanks after which no row ends.
fn holds(c: char) -> bool {
    matches!(c, '\u{a0}' | '\u{2007}' | '\u{202f}')
}

/// Whether `c` takes no width at the end of a row.
pub(crate) fn is_blank(c: char) -> bool {
    plain(c).is_whitespace() && !holds(c)
}

pub(super) fn shape(fonts: &mut Fonts, unit: &Unit<'_>) -> Shaped {
    let text: String = unit.text.chars().map(plain).collect();
    let mut shaped = Shaped {
        len: text.len() as u32,
        ..Shaped::default()
    };
    if text.is_empty() {
        return shaped;
    }
    // An object is a grapheme of its own, also with a mark behind it.
    let mut objects = unit.objects.iter().map(|o| o.at).peekable();
    for (at, grapheme) in text.grapheme_indices(true) {
        let at = at as u32;
        shaped.graphemes.push(at);
        if objects.next_if_eq(&at).is_some() && grapheme.len() > LETTER.len_utf8() {
            shaped.graphemes.push(at + LETTER.len_utf8() as u32);
        }
    }
    let line = fonts.words(&text);
    shaped.rtl = line.rtl;
    let mut shaper = Shaper {
        fonts,
        unit,
        text: &text,
        shaped,
        run: 0,
        object: 0,
        grapheme: 0,
    };
    // The last character of the word before.
    let mut before: Option<char> = None;
    for span in &line.spans {
        // The words of a span with the other direction stand in reverse.
        let bounds = span.words.iter().filter_map(|word| {
            let (first, last) = (word.glyphs.first()?, word.glyphs.last()?);
            let range = first.start.min(last.start)..first.end.max(last.end);
            Some((range, word.blank))
        });
        let mut words: Vec<_> = bounds.collect();
        if words.first().map(|w| w.0.start) > words.last().map(|w| w.0.start) {
            words.reverse();
        }
        for (at, (range, blank)) in words.into_iter().enumerate() {
            let word = &text[range.clone()];
            let first = word.chars().next().unwrap_or(' ');
            let blank = blank && !holds(first);
            let opens = match before {
                None => true,
                Some(c) if c.is_whitespace() => !holds(c),
                // At a change of direction it is not known.
                Some(_) if at == 0 => false,
                Some(c) => {
                    !holds(first) && !(c.is_ascii_punctuation() && first.is_ascii_punctuation())
                }
            };
            let clusters = shaper.shaped.clusters.len();
            shaper.word(range, span);
            let end = shaper.shaped.clusters.len();
            // A mark behind a blank is a word for UAX 14 and a part of the blank
            // here.
            if end > clusters {
                let end = end as u32;
                shaper.shaped.words.push(Word { end, blank, opens });
                before = word.chars().next_back();
            }
        }
    }
    shaper.shaped
}

/// What is shaped together.
struct Piece {
    range: Range<usize>,
    choice: Choice,
    /// The number of its run.
    run: usize,
    /// The number of its first grapheme.
    grapheme: usize,
}

struct Shaper<'a> {
    fonts: &'a mut Fonts,
    unit: &'a Unit<'a>,
    /// That of the unit with [`plain`] characters.
    text: &'a str,
    shaped: Shaped,
    /// The next ones, in the order of the text.
    run: usize,
    object: usize,
    grapheme: usize,
}

impl Shaper<'_> {
    /// Adds the clusters of the word `range` in `span`.
    fn word(&mut self, range: Range<usize>, span: &ShapeSpan) {
        let mut piece: Option<Piece> = None;
        let level = span.level.number();
        while let Some(&start) = self.shaped.graphemes.get(self.grapheme)
            && (start as usize) < range.end
        {
            self.grapheme += 1;
            let next = self.shaped.graphemes.get(self.grapheme);
            let end = next.map_or(self.text.len(), |n| *n as usize);
            let at = start as usize;
            while let Some(next) = self.unit.runs.get(self.run + 1)
                && next.start <= start
            {
                self.run += 1;
            }
            let run = self.unit.runs[self.run];
            let object = self.unit.objects.get(self.object);
            if let Some(object) = object.filter(|o| o.at == start) {
                self.flush(&mut piece, span);
                self.push(start, Kind::Object(self.object as u32), level, object.width);
                self.object += 1;
                continue;
            }
            let grapheme = &self.text[at..end];
            if grapheme == "\t" {
                self.flush(&mut piece, span);
                self.push(start, Kind::Tab, level, 0.0);
                continue;
            }
            // The sign for an object that somebody typed is no object.
            let is_typed = self.unit.text[at..].starts_with(super::OBJECT);
            let choice = match is_typed || grapheme.len() > LONGEST {
                true => None,
                false => self.fonts.choose(grapheme, run.wanted),
            };
            let Some(choice) = choice else {
                self.flush(&mut piece, span);
                self.push(start, Kind::Text, level, MISSING * run.size);
                // A blank has a width and shows nothing.
                if !grapheme.chars().all(char::is_whitespace) {
                    self.missing(&run);
                }
                continue;
            };
            match &mut piece {
                Some(piece)
                    if piece.choice == choice
                        && piece.run == self.run
                        && piece.range.len() < LONGEST =>
                {
                    piece.range.end = end;
                }
                _ => {
                    self.flush(&mut piece, span);
                    piece = Some(Piece {
                        range: at..end,
                        choice,
                        run: self.run,
                        grapheme: self.grapheme - 1,
                    });
                }
            }
        }
        self.flush(&mut piece, span);
    }

    fn push(&mut self, start: u32, kind: Kind, level: u8, width: f32) {
        let end = self.shaped.glyphs.len() as u32;
        self.shaped.clusters.push(Cluster {
            start,
            kind,
            level,
            width,
            glyphs: end..end,
        });
    }

    /// Puts a box in the last cluster.
    fn missing(&mut self, run: &Run) {
        self.shaped.glyphs.push(Glyph {
            face: FaceId(0),
            id: 0,
            weight: 0,
            embolden: false,
            slant: false,
            style: run.style,
            size: run.size,
            x: 0.0,
            y: run.raise,
        });
        self.shaped
            .clusters
            .last_mut()
            .expect("just added")
            .glyphs
            .end += 1;
    }

    /// Shapes a stretch of one face and adds its clusters.
    fn flush(&mut self, piece: &mut Option<Piece>, span: &ShapeSpan) {
        let Some(piece) = piece.take() else {
            return;
        };
        let Piece {
            range, choice, run, ..
        } = piece;
        let run = self.unit.runs[run];
        let found = self.fonts.shape(self.text, range.clone(), choice, span);
        let rtl = span.level.is_rtl();
        let first = self.shaped.clusters.len();
        // Glyphs of one cluster stand together. From left to right the clusters
        // of a text from right to left descend.
        let mut at = 0;
        while at < found.len() {
            let start = found[at].start;
            let len = found[at..].iter().take_while(|g| g.start == start).count();
            self.shaped.clusters.push(Cluster {
                start: start as u32,
                kind: Kind::Text,
                level: span.level.number(),
                width: 0.0,
                glyphs: at as u32..(at + len) as u32,
            });
            at += len;
        }
        let clusters = &mut self.shaped.clusters;
        if rtl {
            clusters[first..].reverse();
        }
        // The shaper drops a character without a glyph, and it can divide what
        // is one grapheme here. So the first cluster takes what is before it,
        // and one that starts inside of a grapheme joins the one before.
        if found.is_empty() {
            clusters.push(Cluster {
                start: 0,
                kind: Kind::Text,
                level: span.level.number(),
                width: 0.0,
                glyphs: 0..0,
            });
        }
        clusters[first].start = range.start as u32;
        let mut graphemes = self.shaped.graphemes[piece.grapheme..].iter().peekable();
        let mut last = first;
        for next in first + 1..clusters.len() {
            let start = clusters[next].start;
            while graphemes.next_if(|at| **at < start).is_some() {}
            if start > clusters[last].start && graphemes.peek() == Some(&&start) {
                last += 1;
                clusters.swap(last, next);
            } else {
                let more = clusters[next].glyphs.clone();
                let glyphs = &mut clusters[last].glyphs;
                *glyphs = glyphs.start.min(more.start)..glyphs.end.max(more.end);
            }
        }
        clusters.truncate(last + 1);
        for cluster in &mut clusters[first..] {
            let mut x = 0.0;
            for glyph in &found[cluster.glyphs.start as usize..cluster.glyphs.end as usize] {
                let face = self.fonts.face_of(glyph.font_id, choice.face);
                self.shaped.glyphs.push(Glyph {
                    face,
                    id: glyph.glyph_id,
                    weight: choice.weight,
                    embolden: choice.embolden,
                    slant: choice.slant,
                    style: run.style,
                    size: run.size,
                    x: x + glyph.x_offset * run.size,
                    y: run.raise + glyph.y_offset * run.size,
                });
                x += glyph.x_advance * run.size;
            }
            // A font can move a glyph back by more than its width.
            cluster.width = x.max(0.0);
            let len = cluster.glyphs.len() as u32;
            let end = self.shaped.glyphs.len() as u32;
            cluster.glyphs = end - len..end;
        }
    }
}

#[cfg(test)]
pub(super) fn plain_text(text: &str) -> String {
    text.chars().map(plain).collect()
}
