//! The text of one document.

use crate::{Byte, ChangeError, Changes, Pos};
use ropey::{Rope, RopeBuilder};
use std::ops::Range;

/// A text of at most `u32::MAX` scalars.
///
/// A clone shares its nodes with the original and costs O(1). An edit copies
/// the nodes on one path from the root, so the editor can keep the host's text
/// and the text on screen side by side.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Text {
    rope: Rope,
}

/// Why a text cannot be built or read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TextError {
    /// The text would have more than `u32::MAX` scalars.
    #[error("the text is longer than u32::MAX scalars")]
    TooLong,
    /// The position is behind the end of the text.
    #[error("the position is outside the text")]
    OutOfRange,
    /// The byte position is inside the encoding of a scalar.
    #[error("the byte position is not between two scalars")]
    NotBoundary,
}

/// Builds a [`Text`] from pieces, so that a text that arrives in parts is
/// never joined first.
#[derive(Default)]
pub struct TextBuilder {
    rope: RopeBuilder,
}

impl TextBuilder {
    /// Adds a piece at the end.
    pub fn push(&mut self, piece: &str) {
        self.rope.append(piece);
    }

    /// The finished text.
    pub fn finish(self) -> Result<Text, TextError> {
        let rope = self.rope.finish();
        if u32::try_from(rope.len_chars()).is_err() {
            return Err(TextError::TooLong);
        }
        Ok(Text { rope })
    }
}

impl Text {
    /// The length in scalars.
    pub fn len(&self) -> u32 {
        // Every way to build or change a text checks this bound.
        self.rope.len_chars() as u32
    }

    /// Whether the text is empty.
    pub fn is_empty(&self) -> bool {
        self.rope.len_bytes() == 0
    }

    /// The length in bytes.
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// The end of the text.
    pub fn end(&self) -> Pos {
        Pos(self.len())
    }

    /// The byte position of a scalar position. O(log n).
    pub fn byte_of(&self, at: Pos) -> Result<Byte, TextError> {
        self.rope
            .try_char_to_byte(at.0 as usize)
            .map(Byte)
            .map_err(|_| TextError::OutOfRange)
    }

    /// The scalar position of a byte position. O(log n).
    pub fn pos_of(&self, at: Byte) -> Result<Pos, TextError> {
        let pos = self
            .rope
            .try_byte_to_char(at.0)
            .map_err(|_| TextError::OutOfRange)?;
        if self.rope.char_to_byte(pos) != at.0 {
            return Err(TextError::NotBoundary);
        }
        Ok(Pos(pos as u32))
    }

    /// The pieces of a range, in order. The caller sees no copy.
    pub fn chunks(&self, range: Range<Pos>) -> Result<impl Iterator<Item = &str>, TextError> {
        self.rope
            .get_slice(range.start.0 as usize..range.end.0 as usize)
            .map(|slice| slice.chunks())
            .ok_or(TextError::OutOfRange)
    }

    /// Replaces the text by what `changes` lead to. An error changes nothing.
    pub fn apply(&mut self, changes: &Changes) -> Result<(), ChangeError> {
        if changes.len_before() != self.len() {
            return Err(ChangeError::WrongLength {
                expected: changes.len_before(),
                found: self.len(),
            });
        }
        // Last to first, so that each hunk's place is still the one in the
        // text before.
        for hunk in changes.hunks().rev() {
            let at = hunk.at.0 as usize;
            if hunk.deleted > 0 {
                self.rope.remove(at..at + hunk.deleted as usize);
            }
            if !hunk.inserted.is_empty() {
                self.rope.insert(at, hunk.inserted);
            }
        }
        Ok(())
    }

    /// The text that `changes` lead to. Shares what stays the same.
    pub fn changed(&self, changes: &Changes) -> Result<Self, ChangeError> {
        let mut text = self.clone();
        text.apply(changes)?;
        Ok(text)
    }

    pub(crate) fn rope(&self) -> &Rope {
        &self.rope
    }
}

impl TryFrom<&str> for Text {
    type Error = TextError;

    fn try_from(text: &str) -> Result<Self, TextError> {
        let mut builder = TextBuilder::default();
        builder.push(text);
        builder.finish()
    }
}

impl std::fmt::Display for Text {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.rope
            .chunks()
            .try_for_each(|chunk| out.write_str(chunk))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_convert_only_between_scalars() {
        let text = Text::try_from("a数𝄞").unwrap();
        assert_eq!((text.len(), text.len_bytes()), (3, 8));
        let bytes = [0, 1, 4, 8];
        for (pos, byte) in bytes.into_iter().enumerate() {
            let pos = Pos(pos as u32);
            assert_eq!(text.byte_of(pos), Ok(Byte(byte)));
            assert_eq!(text.pos_of(Byte(byte)), Ok(pos));
        }
        for inside in [2, 3, 5, 6, 7] {
            assert_eq!(text.pos_of(Byte(inside)), Err(TextError::NotBoundary));
        }
        assert_eq!(text.pos_of(Byte(9)), Err(TextError::OutOfRange));
        assert_eq!(text.byte_of(Pos(4)), Err(TextError::OutOfRange));
    }

    #[test]
    fn pieces_and_ranges() {
        let mut builder = TextBuilder::default();
        for piece in ["ab", "", "数c"] {
            builder.push(piece);
        }
        let text = builder.finish().unwrap();
        assert_eq!(text.to_string(), "ab数c");
        let middle: String = text.chunks(Pos(1)..Pos(3)).unwrap().collect();
        assert_eq!(middle, "b数");
        assert!(text.chunks(Pos(1)..Pos(5)).is_err());
    }
}
