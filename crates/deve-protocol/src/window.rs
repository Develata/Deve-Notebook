//! Cumulative credit. The queue stores actual encoded lengths and a caller's
//! marker, never bodies. Numbering is consecutive from one.
use std::collections::VecDeque;

#[derive(Default)]
pub(crate) struct Window<T> {
    pub sent: u64,
    pub consumed: u64,
    sizes: VecDeque<(u32, T)>,
    bytes: u64,
}

impl<T> Window<T> {
    pub fn room(&self, limit: u32) -> u64 {
        u64::from(limit).saturating_sub(self.bytes)
    }

    pub fn push(&mut self, bytes: u32, marker: T) {
        self.sent += 1;
        self.bytes += u64::from(bytes);
        self.sizes.push_back((bytes, marker));
    }

    pub fn through(&self, n: u64) -> impl Iterator<Item = &T> {
        self.sizes
            .iter()
            .take(n.saturating_sub(self.consumed) as usize)
            .map(|(_, marker)| marker)
    }

    /// Caller validates the highest number handed to the transport first.
    pub fn release(&mut self, n: u64, mut visit: impl FnMut(T)) {
        while self.consumed < n {
            let (size, marker) = self.sizes.pop_front().expect("checked through sent");
            self.bytes -= u64::from(size);
            self.consumed += 1;
            visit(marker);
        }
    }
}
