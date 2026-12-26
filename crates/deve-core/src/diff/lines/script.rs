//! A direct conversion may produce millions of splices. The op cap
//! applies to the chosen base, so even a larger provisional alignment
//! must still be comparable. Keep only lengths, usually a byte each.
use super::Hunk;

#[derive(Debug, Default)]
pub(crate) struct Script {
    bytes: Vec<u8>,
    end: u32,
    count: usize,
    distance: u64,
}

impl Script {
    pub(super) fn push(&mut self, h: Hunk, last: u32) {
        let ins = h.ins.end - h.ins.start;
        for n in [h.pos - self.end, h.del, ins, last - h.pos] {
            if n < 255 {
                self.bytes.push(n as u8);
            } else {
                self.bytes.push(255);
                self.bytes.extend_from_slice(&n.to_le_bytes());
            }
        }
        self.end = h.pos + h.del;
        self.count += 1;
        self.distance += u64::from(h.del) + u64::from(ins);
    }

    pub(crate) fn len(&self) -> usize {
        self.count
    }

    pub(crate) fn distance(&self) -> u64 {
        self.distance
    }

    /// Each insertion borrows the original UTF-8 bytes. Replay already
    /// checked both offsets of every splice, in draft order.
    pub(crate) fn inserted<'a, 'b>(
        &'b self,
        draft: &'a str,
    ) -> impl Iterator<Item = (Hunk, u32, &'a str)> + 'b
    where
        'a: 'b,
    {
        let mut chars = draft.chars();
        let mut at = 0;
        self.iter().map(move |(h, last)| {
            chars
                .by_ref()
                .take((h.ins.start - at) as usize)
                .for_each(drop);
            let tail = chars.as_str();
            chars.by_ref().take(h.ins.len()).for_each(drop);
            at = h.ins.end;
            (h, last, &tail[..tail.len() - chars.as_str().len()])
        })
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (Hunk, u32)> + '_ {
        // Private scratch bytes, produced only by push above.
        let mut bytes = self.bytes.iter().copied();
        let mut read = move || match bytes.next().unwrap() {
            255 => u32::from_le_bytes(std::array::from_fn(|_| bytes.next().unwrap())),
            n => u32::from(n),
        };
        let (mut x, mut y) = (0, 0);
        (0..self.count).map(move |_| {
            let skip = read();
            let pos = x + skip;
            let del = read();
            let start = y + skip;
            x = pos + del;
            y = start + read();
            (
                Hunk {
                    pos,
                    del,
                    ins: start..y,
                },
                pos + read(),
            )
        })
    }
}
