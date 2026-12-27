//! Points and sizes. What a host passes in is checked when it is made.

/// A length in logical units: finite, not negative, and at most 65,536.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
pub struct Length(f32);

impl Length {
    /// No length.
    pub const ZERO: Self = Self(0.0);

    /// A length, unless `value` is none.
    #[must_use]
    pub fn new(value: f32) -> Option<Self> {
        (0.0..=65_536.0).contains(&value).then_some(Self(value))
    }

    /// The number of logical units.
    #[must_use]
    pub fn get(self) -> f32 {
        self.0
    }
}

/// The size of a viewport, or of all that can be scrolled to.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    width: f32,
    height: f32,
}

impl Size {
    #[cfg(test)]
    pub(crate) const ZERO: Self = Self {
        width: 0.0,
        height: 0.0,
    };

    /// A size, unless one of the numbers is no [`Length`]. One in an answer can
    /// be larger.
    #[must_use]
    pub fn new(width: f32, height: f32) -> Option<Self> {
        let (width, height) = (Length::new(width)?, Length::new(height)?);
        Some(Self::of(width.get(), height.get()))
    }

    /// The size of a content, which can be higher than any viewport.
    pub(crate) fn of(width: f32, height: f32) -> Self {
        Self { width, height }
    }

    /// From left to right.
    #[must_use]
    pub fn width(self) -> f32 {
        self.width
    }

    /// From top to bottom.
    #[must_use]
    pub fn height(self) -> f32 {
        self.height
    }
}

/// A point of the viewport. Its numbers are finite.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    x: f32,
    y: f32,
}

impl Point {
    /// A point, unless one of the numbers is not finite.
    #[must_use]
    pub fn new(x: f32, y: f32) -> Option<Self> {
        (x.is_finite() && y.is_finite()).then_some(Self { x, y })
    }

    /// From the left edge.
    #[must_use]
    pub fn x(self) -> f32 {
        self.x
    }

    /// Down from the upper edge.
    #[must_use]
    pub fn y(self) -> f32 {
        self.y
    }
}

/// A movement. Its numbers are finite.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Delta {
    x: f32,
    y: f32,
}

impl Delta {
    /// A movement, unless one of the numbers is not finite.
    #[must_use]
    pub fn new(x: f32, y: f32) -> Option<Self> {
        (x.is_finite() && y.is_finite()).then_some(Self { x, y })
    }

    /// To the right.
    #[must_use]
    pub fn x(self) -> f32 {
        self.x
    }

    /// Down.
    #[must_use]
    pub fn y(self) -> f32 {
        self.y
    }
}

/// A rectangle in an answer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// Of the left edge.
    pub x: f32,
    /// Of the upper edge.
    pub y: f32,
    /// From left to right.
    pub width: f32,
    /// From top to bottom.
    pub height: f32,
}

impl Rect {
    /// From the origin.
    pub(crate) fn of(size: Size) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: size.width(),
            height: size.height(),
        }
    }

    /// The part of it that is inside of another one. If there is none, it has no width
    /// or no height, and lies at the nearest edge.
    pub(crate) fn within(self, other: Self) -> Self {
        let cut = |at: f32, long: f32, start: f32, size: f32| {
            let end = start + size;
            if at >= start && at + long <= end {
                return (at, long);
            }
            let from = at.clamp(start, end);
            (from, (at + long).clamp(start, end) - from)
        };
        let (x, width) = cut(self.x, self.width, other.x, other.width);
        let (y, height) = cut(self.y, self.height, other.y, other.height);
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_that_are_none_are_refused() {
        for bad in [f32::NAN, f32::INFINITY, -1.0, 65_537.0] {
            assert_eq!(Length::new(bad), None);
            assert_eq!(Size::new(1.0, bad), None);
        }
        assert_eq!(Length::new(65_536.0).map(Length::get), Some(65_536.0));
        assert_eq!(Point::new(f32::NAN, 0.0), None);
        assert_eq!(Delta::new(0.0, f32::NEG_INFINITY), None);
        assert_eq!(Delta::new(-3.0, 4.0).map(Delta::x), Some(-3.0));
    }
}
