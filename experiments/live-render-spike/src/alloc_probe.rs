//! Separate untimed binary. Counts live Rust allocation requests, not native surfaces.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};
struct Count;
static USED: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
#[global_allocator]
static ALLOC: Count = Count;
// SAFETY: delegate unchanged pointers and layouts to System; counters never allocate.
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(l) };
        if !ptr.is_null() {
            PEAK.fetch_max(USED.fetch_add(l.size(), Relaxed) + l.size(), Relaxed);
        }
        ptr
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        USED.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}
pub fn note(label: &str) {
    println!(
        "ALLOC {label} retained={} peak={}",
        USED.load(Relaxed),
        PEAK.load(Relaxed)
    )
}
pub fn compare() {
    use cosmic_text::{Attrs, Buffer, FontSystem, Metrics, Shaping};
    use live_render_spike::{block::WIDTH, editor::CORPUS, layout::Inline};
    let mut fonts = FontSystem::new();
    let sample: Vec<_> = CORPUS.lines().skip(1640).take(70).collect();
    let compact = |f: &mut FontSystem| {
        sample
            .iter()
            .map(|s| {
                Inline {
                    text: s.to_string(),
                    ..Default::default()
                }
                .shape(f, 0..s.len(), 17., WIDTH)
                .unwrap()
            })
            .collect::<Vec<_>>()
    };
    let buffers = |f: &mut FontSystem| {
        sample
            .iter()
            .map(|s| {
                let mut b = Buffer::new(f, Metrics::new(17., 28.));
                b.set_size(Some(WIDTH), None);
                b.set_text(s, &Attrs::new(), Shaping::Advanced, None);
                b.shape_until_scroll(f, false);
                b
            })
            .collect::<Vec<_>>()
    };
    drop(compact(&mut fonts));
    drop(buffers(&mut fonts));
    let a = USED.load(Relaxed);
    let c = compact(&mut fonts);
    let nc = USED.load(Relaxed) - a;
    drop(c);
    let b = USED.load(Relaxed);
    let full = buffers(&mut fonts);
    let nf = USED.load(Relaxed) - b;
    drop(full);
    println!(
        "COMPARE lines={} compact={} buffers={}",
        sample.len(),
        nc,
        nf
    )
}
