//! A search can visit 50,015,001 points in one gap. Remember the edge
//! that won each tie and reconstruct matching runs on the forward pass.
use super::Hunk;

#[derive(Default)]
pub(super) struct Path(Vec<Row>);

struct Row {
    low: i64,
    bits: Box<[u8]>,
}

impl Row {
    fn index(&self, k: i64) -> (usize, u8) {
        let i = ((k - self.low) / 2) as usize;
        (i / 8, 1 << (i % 8))
    }
}

impl Path {
    pub(super) fn begin(&mut self, low: i64, width: usize) {
        self.0.push(Row {
            low,
            bits: vec![0; width.div_ceil(8)].into_boxed_slice(),
        });
    }

    pub(super) fn down(&mut self, k: i64) {
        let row = self.0.last_mut().unwrap();
        let (byte, mask) = row.index(k);
        row.bits[byte] |= mask;
    }

    pub(super) fn replay(&self, mut k: i64, snake: &impl Fn(u32, u32, u32) -> u32) -> Vec<Hunk> {
        let mut steps = Vec::with_capacity(self.0.len() - 1);
        for row in self.0[1..].iter().rev() {
            let (byte, mask) = row.index(k);
            let down = row.bits[byte] & mask != 0;
            steps.push(down);
            k += if down { 1 } else { -1 };
        }
        let (mut x, mut y) = (0, 0);
        let mut out = Vec::new();
        for insert in steps.into_iter().rev() {
            let kept = snake(x, y, u32::MAX);
            x += kept;
            y += kept;
            if kept != 0 || out.is_empty() {
                out.push(Hunk {
                    pos: x,
                    del: 0,
                    ins: y..y,
                });
            }
            let h = out.last_mut().unwrap();
            if insert {
                h.ins.end += 1;
                y += 1;
            } else {
                h.del += 1;
                x += 1;
            }
        }
        out
    }
}
