//! Physical softbuffer pixels using the logical fragment list.
use crate::{block::WIDTH, editor::*, mapping::*};
use cosmic_text::Color;
use std::time::Instant;
pub struct Canvas<'a> {
    pub pixels: &'a mut [u32],
    pub width: usize,
    pub height: usize,
    pub dpi: f32,
}
impl Canvas<'_> {
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: u32) {
        let (a, b) = (
            (x * self.dpi) as usize,
            (((x + w) * self.dpi).ceil() as usize).min(self.width),
        );
        if b <= a {
            return;
        }
        for j in (y * self.dpi) as usize..(((y + h) * self.dpi).ceil() as usize).min(self.height) {
            self.pixels[j * self.width + a..j * self.width + b].fill(color);
        }
    }
    fn pixel(&mut self, x: i32, y: i32, c: u32, alpha: u8) {
        let (x, y) = (x as usize, y as usize);
        if x >= self.width || y >= self.height || alpha == 0 {
            return;
        }
        let p = &mut self.pixels[y * self.width + x];
        let a = alpha as u32;
        let blend = |mask: u32| (((c & mask) * a + (*p & mask) * (256 - a)) >> 8) & mask;
        *p = blend(0xff00ff) | blend(0xff00);
    }
}
impl Editor {
    pub fn paint(&mut self, c: &mut Canvas) -> Vec<usize> {
        c.pixels.fill(0xffffff);
        if let Some(v) = self.pages {
            c.pixels.fill(0xe8eaee);
            for f in &self.visible {
                let page = self.slots[f.block].breaks.as_ref().unwrap().rows[f.row].page;
                let (x, y) = v.origin(page);
                c.rect(
                    x - 20. * v.zoom,
                    y - self.scroll - 20. * v.zoom,
                    (WIDTH + 40.) * v.zoom,
                    (crate::pages::PAPER + 40.) * v.zoom,
                    0xffffff,
                )
            }
        }
        let authors = if self.attribution {
            self.text.authors()
        } else {
            vec![]
        };
        let selection = self.text.sel.range();
        let mut failed = Vec::new();
        let mut late = Vec::new();
        for f in &self.visible {
            let slot = &self.slots[f.block];
            let geo = slot.geo.as_ref().unwrap();
            let row = &geo.rows[f.row];
            let p = &geo.projection;
            let z = f.scale;
            let scale = c.dpi * z;
            if row.columns > 0 {
                for j in 0..=row.columns {
                    c.rect(
                        f.x + WIDTH * z * j as f32 / row.columns as f32,
                        f.y,
                        1.,
                        row.height * z,
                        0xcbd6df,
                    )
                }
                c.rect(f.x, f.y, WIDTH * z, 1., 0xcbd6df)
            }
            if slot.block.code {
                c.rect(f.x, f.y, WIDTH * z, row.height * z, 0xf1f4f6)
            }
            if p.errors > 0 {
                c.rect(f.x - 7., f.y, 4., row.height * z, 0xbb3311)
            }
            for l in &row.lines {
                let x = f.x + l.inset * z;
                let y = f.y + l.top * z;
                let baseline = y + l.baseline * z;
                if l.placeholder {
                    let side = l.cells[0].right * z;
                    c.rect(x, y, side, side, 0xbb3311);
                    c.rect(
                        x + 2.,
                        y + 2.,
                        (side - 4.).max(0.),
                        (side - 4.).max(0.),
                        0xffffff,
                    );
                }
                if !row.derived {
                    let mut mark = |r, dy: f32, h: f32, col| {
                        for cell in p.fragments(l, slot.base, r) {
                            c.rect(
                                x + cell.left * z,
                                y + dy * z,
                                (cell.right - cell.left) * z,
                                h * z,
                                col,
                            )
                        }
                    };
                    if !selection.is_empty() && self.text.mark.is_none() {
                        mark(selection.clone(), 0., l.height, 0xc7dffe)
                    }
                    if let Some(r) = &self.review {
                        mark(r.clone(), 0., l.height, 0xffdcbb)
                    }
                    for (r, id) in &authors {
                        mark(
                            r.clone(),
                            l.height - *id as f32 * 2.,
                            2.,
                            if *id == 1 { 0x14a180 } else { 0x9271cf },
                        )
                    }
                    if let Some(m) = &self.text.mark {
                        for piece in p.pieces.iter().filter(|t| t.kind == Kind::Transient) {
                            for cell in &l.cells {
                                if intersects(&piece.display, &cell.bytes) {
                                    let a = piece.display.start;
                                    if let Some(r) = &m.cursor
                                        && intersects(&(a + r.start..a + r.end), &cell.bytes)
                                    {
                                        c.rect(
                                            x + cell.left * z,
                                            y,
                                            (cell.right - cell.left) * z,
                                            l.height * z,
                                            0xc7dffe,
                                        )
                                    }
                                    c.rect(
                                        x + cell.left * z,
                                        baseline + 2.,
                                        (cell.right - cell.left) * z,
                                        1.,
                                        0x215ec3,
                                    )
                                }
                            }
                        }
                    }
                }
                for g in &l.glyphs {
                    if g.metadata != 0 {
                        let o = &p.run.objects[g.metadata - 1];
                        let t = Instant::now();
                        let left = ((x + g.x * z) * c.dpi).round() as i32;
                        let top = ((baseline - o.up * z) * c.dpi).round() as i32;
                        let result = self.math.draw(
                            o.tex.clone(),
                            o.kind,
                            o.size * scale,
                            [26, 35, 44, 255],
                            |r| {
                                for (i, rgba) in r.pixels.chunks_exact(4).enumerate() {
                                    let a = rgba[3] as u32;
                                    if a == 0 {
                                        continue;
                                    }
                                    let ch = |k: usize| (rgba[k] as u32 * 255 / a).min(255);
                                    c.pixel(
                                        left + (i % r.width as usize) as i32,
                                        top + (i / r.width as usize) as i32,
                                        (ch(0) << 16) | (ch(1) << 8) | ch(2),
                                        rgba[3],
                                    );
                                }
                            },
                        );
                        if result.is_err() {
                            failed.push(f.block)
                        }
                        let elapsed = t.elapsed();
                        self.cost.math += elapsed;
                        if elapsed > self.budget && late.last() != Some(&f.block) {
                            late.push(f.block);
                        }
                    } else {
                        let glyph = g.physical((x * c.dpi, baseline * c.dpi), scale);
                        self.glyphs.with_pixels(
                            &mut self.fonts,
                            glyph.cache_key,
                            g.color_opt.unwrap_or(Color::rgb(26, 35, 44)),
                            |dx, dy, col| {
                                c.pixel(glyph.x + dx, glyph.y + dy, col.0 & 0xffffff, col.a())
                            },
                        )
                    }
                }
            }
        }
        if let Some(r) = self.caret() {
            c.rect(r.x, r.y, 1.5, r.h, 0x1261bc)
        }
        if self.text.refused.is_some() {
            c.rect(0., 0., W as f32, 5., 0xba2814)
        }
        if self.glyphs.image_cache.len() > 8192 {
            self.glyphs.image_cache.clear()
        }
        if !failed.is_empty() {
            let anchor = self.first_text();
            for i in failed {
                self.slots[i].raster_error = true;
            }
            self.layout(anchor, false);
            return self.paint(c);
        }
        late
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_shape_failure_is_visible() {
        let mut e = Editor::new("head\n[test:shape-error]\ntail", false, 0);
        let mut pixels = vec![0; 480000];
        e.paint(&mut Canvas {
            pixels: &mut pixels,
            width: 800,
            height: 600,
            dpi: 1.,
        });
        let f = e.visible[1];
        let g = e.slots[f.block].geo.as_ref().unwrap();
        assert_eq!(g.projection.errors, 1);
        let l = &g.rows[f.row].lines[0];
        assert!(l.placeholder && l.height > 0.);
        assert_eq!(pixels[f.y as usize * 800 + f.x as usize], 0xbb3311);
        assert!(e.visible[2].y >= f.y + l.height);
    }
    #[test]
    fn failed_raster_reverts_to_source() {
        let mut e = Editor::new("a\n\n$x$\n\n$y$", true, 0);
        e.math.fail_draws_for_test("x");
        let mut pixels = vec![0; 480000];
        e.paint(&mut Canvas {
            pixels: &mut pixels,
            width: 800,
            height: 600,
            dpi: 1.,
        });
        let p = &e.slots[2].geo.as_ref().unwrap().projection;
        assert_eq!(p.run.text, "$x$\n");
        assert!(p.errors > 0);
        assert_eq!(
            e.slots[4]
                .geo
                .as_ref()
                .unwrap()
                .projection
                .run
                .objects
                .len(),
            1
        );
    }
}
