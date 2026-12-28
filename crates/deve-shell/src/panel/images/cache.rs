//! One process-wide budget. A handle owns its entry until eviction or close.
//! Eviction wakes the previous window so even an idle pane repaints.
use super::{ImageFailure, RgbaImage, STORED};
use std::{sync::Mutex, task::Waker};

static CACHE: Mutex<Cache> = Mutex::new(Cache {
    entries: Vec::new(),
    clock: 0,
});
struct Entry {
    id: u64,
    pixels: RgbaImage,
    visible: u8,
    last: u64,
    wake: Option<Waker>,
}
struct Cache {
    entries: Vec<Entry>,
    clock: u64,
}
impl Cache {
    fn insert(
        &mut self,
        pixels: RgbaImage,
        limit: usize,
    ) -> Result<(u64, Vec<Waker>), ImageFailure> {
        if pixels.len() > limit {
            return Err(ImageFailure::TooLarge);
        }
        let mut total = pixels.len() + self.entries.iter().map(|e| e.pixels.len()).sum::<usize>();
        let mut wakes = vec![];
        while total > limit {
            let i = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| (e.visible != 0, e.last))
                .unwrap()
                .0;
            let e = self.entries.swap_remove(i);
            total -= e.pixels.len();
            if let Some(w) = e.wake {
                wakes.push(w);
            }
        }
        self.clock += 1;
        let id = self.clock;
        self.entries.push(Entry {
            id,
            pixels,
            last: id,
            visible: 0,
            wake: None,
        });
        Ok((id, wakes))
    }
    fn seen(&mut self, id: u64, mask: u8, visible: bool) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            let before = e.visible;
            if visible {
                e.visible |= mask;
            } else {
                e.visible &= !mask;
            }
            if before != e.visible {
                self.clock += 1;
                e.last = self.clock;
            }
        }
    }
}
#[derive(Debug)]
pub(super) struct Bitmap(u64);
impl Bitmap {
    pub fn store(pixels: RgbaImage) -> Result<Self, ImageFailure> {
        let (id, wakes) = CACHE.lock().unwrap().insert(pixels, STORED)?;
        for wake in wakes {
            wake.wake()
        }
        Ok(Self(id))
    }
    pub fn read<T>(&self, f: impl FnOnce(&RgbaImage) -> T) -> Option<T> {
        let cache = CACHE.lock().unwrap();
        cache
            .entries
            .iter()
            .find(|e| e.id == self.0)
            .map(|e| f(&e.pixels))
    }
    pub fn watch(&self, wake: &Waker) -> bool {
        let mut cache = CACHE.lock().unwrap();
        let Some(e) = cache.entries.iter_mut().find(|e| e.id == self.0) else {
            return false;
        };
        if e.wake.as_ref().is_none_or(|old| !old.will_wake(wake)) {
            e.wake = Some(wake.clone());
        }
        true
    }
    pub fn seen(&self, mask: u8, visible: bool) {
        CACHE.lock().unwrap().seen(self.0, mask, visible)
    }
}
impl Drop for Bitmap {
    fn drop(&mut self) {
        CACHE.lock().unwrap().entries.retain(|e| e.id != self.0);
    }
}
#[test]
fn longest_hidden_goes_first() {
    let mut c = Cache {
        entries: vec![],
        clock: 0,
    };
    let one = || RgbaImage::new(1, 1);
    for _ in 0..3 {
        c.insert(one(), 12).unwrap();
    }
    for i in 1..=3 {
        c.seen(i, 1, true)
    }
    c.seen(3, 1, false);
    c.seen(2, 1, false);
    assert!(c.insert(RgbaImage::new(4, 1), 12).is_err());
    assert_eq!(c.entries.len(), 3);
    let (last, _) = c.insert(one(), 12).unwrap();
    assert!(c.entries.iter().map(|e| e.id).eq([1, 2, last]));
}
