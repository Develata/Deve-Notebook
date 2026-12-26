//! Where the ink of the built-in painter may go.

use tiny_skia::{FillRule, Mask, PathBuilder, Rect, Transform};

/// One buffer of a byte per pixel serves all clips of a layer. There is none
/// while everything may be painted.
///
/// **Invariant:** the mask is 0 outside of `used`.
pub(super) struct Clip {
    /// Of the surface, in pixels.
    size: [u32; 2],
    /// Right and bottom of the viewport, in pixels.
    viewport: [f32; 2],
    mask: Option<Mask>,
    /// Left, top, right and bottom of what the last clip can have set.
    used: [usize; 4],
    is_whole: bool,
}

impl Clip {
    /// Begins with the viewport.
    pub fn new(size: [u32; 2], viewport: [f32; 2]) -> Self {
        let mut clip = Self {
            size,
            viewport,
            mask: None,
            used: [0; 4],
            is_whole: false,
        };
        clip.set([0.0, 0.0, viewport[0], viewport[1]]);
        clip
    }

    pub fn mask(&self) -> Option<&Mask> {
        self.mask.as_ref().filter(|_| !self.is_whole)
    }

    /// From here on only inside of this rectangle, in pixels, and the viewport.
    /// O(its pixels + those of the clip before).
    pub fn set(&mut self, [left, top, right, bottom]: [f32; 4]) {
        let [width, height] = self.size;
        let [w, h] = [width as f32, height as f32];
        let (left, right) = (left.max(0.0), right.min(self.viewport[0]).min(w));
        let (top, bottom) = (top.max(0.0), bottom.min(self.viewport[1]).min(h));
        self.is_whole = [left, top, right, bottom] == [0.0, 0.0, w, h];
        if self.is_whole {
            return;
        }
        let mask = self.mask.get_or_insert_with(|| {
            Mask::new(width, height).expect("the surface has the same size")
        });
        let [x0, y0, x1, y1] = std::mem::take(&mut self.used);
        for row in mask
            .data_mut()
            .chunks_exact_mut(width as usize)
            .take(y1)
            .skip(y0)
        {
            row[x0..x1].fill(0);
        }
        if let Some(rect) = Rect::from_ltrb(left, top, right, bottom) {
            let path = PathBuilder::from_rect(rect);
            mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
            self.used = [
                left as usize,
                top as usize,
                right.ceil() as usize,
                bottom.ceil() as usize,
            ];
        }
    }
}
