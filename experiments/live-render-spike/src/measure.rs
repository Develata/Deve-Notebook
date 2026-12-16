//! Timing and revision checks adapted from StickyMD 7264efc68b994d59d3f0671571b5f629ee2f21ec
//! tools/stickymd-smoke/src/mac_gui/latency/model.rs (MIT, see math/LICENSE).
use super::Display;
use live_render_spike::{block::Cost, editor::*, paint::Canvas};
use sha2::{Digest, Sha256};
use std::time::Instant;
pub fn hash(s: &str) -> String {
    format!("{:x}", Sha256::digest(s))
}
pub fn now() -> u64 {
    // SAFETY: Darwin monotonic uptime, same clock as NSEvent.timestamp.
    unsafe { clock_gettime_nsec_np(libc::CLOCK_UPTIME_RAW) }
}
unsafe extern "C" {
    fn clock_gettime_nsec_np(id: libc::clockid_t) -> u64;
}
#[derive(Debug, Default)]
struct Event {
    seq: u64,
    os: u64,
    receive: u64,
    apply: u64,
    rev: Revision,
    scroll: f32,
}
#[derive(Debug, Default)]
struct Frame {
    seq: u64,
    event: u64,
    layout: u64,
    draw: u64,
    submit: u64,
    present: u64,
    rev: Revision,
    complete: bool,
    success: bool,
    cost: Cost,
}
fn pair<'a>(e: &Event, frames: &'a [Frame], complete: bool) -> Option<&'a Frame> {
    frames.iter().find(|f| {
        f.success
            && (!complete || f.complete)
            && f.draw >= e.apply
            && f.event >= e.seq
            && f.rev.doc >= e.rev.doc
            && f.rev.projection >= e.rev.projection
            && f.rev.composition >= e.rev.composition
            && f.rev.scroll >= e.rev.scroll
    })
}
pub struct Log {
    events: Vec<Event>,
    frames: Vec<Frame>,
}
impl Default for Log {
    fn default() -> Self {
        Self {
            events: Vec::with_capacity(1024),
            frames: Vec::with_capacity(2048),
        }
    }
}
impl Display {
    pub fn draw(&mut self, e: &mut Editor) {
        let mut frame = Frame::default();
        self.render(e, &mut frame, None);
    }
    fn render(&mut self, e: &mut Editor, f: &mut Frame, deadline: Option<Instant>) {
        let size = self.window.inner_size();
        let mut buf = self.surface.buffer_mut().unwrap();
        let mut canvas = Canvas {
            pixels: &mut buf,
            width: size.width as usize,
            height: size.height as usize,
            dpi: self.window.scale_factor() as f32,
        };
        let math = e.cost.math;
        let ready = e.paint(&mut canvas);
        if let Some(d) = deadline
            && e.pending.is_none()
            && (!ready || (e.cost.math > math && Instant::now() > d))
        {
            e.show_source();
            e.paint(&mut canvas);
        }
        f.complete = e.pending.is_none();
        f.rev = e.rev;
        f.submit = now();
        let result = buf.present();
        f.present = now();
        f.success = result.is_ok();
        if let Err(err) = result {
            eprintln!("present error {err}")
        }
    }
}
impl Log {
    pub fn len(&self) -> usize {
        self.events.len()
    }
    pub fn input(&mut self, d: &mut Display, e: &mut Editor, input: Input, os: u64) {
        let receive = now();
        let t = Instant::now();
        let (a, s) = e.apply(input);
        let apply = now();
        let seq = self.events.len() as u64 + 1;
        e.update(a, s, t);
        let mut layout = now();
        self.events.push(Event {
            seq,
            os,
            receive,
            apply,
            rev: e.rev,
            scroll: e.scroll,
        });
        for attempt in 0..4 {
            let mut f = Frame {
                seq: self.frames.len() as u64 + 1,
                event: seq,
                layout,
                draw: now(),
                ..Default::default()
            };
            d.render(e, &mut f, (attempt == 0).then_some(t + e.budget));
            f.cost = std::mem::take(&mut e.cost);
            let ok = f.success;
            self.frames.push(f);
            if !ok {
                continue;
            }
            if let Some(r) = e.pending {
                assert!(e.finish(r));
                layout = now()
            } else {
                break;
            }
        }
    }
    pub fn write(&self, name: &str) {
        let mut unpaired = 0;
        let mut disorder = 0;
        for e in &self.events {
            if e.os > e.receive {
                disorder += 1
            }
            if pair(e, &self.frames, false).is_none() || pair(e, &self.frames, true).is_none() {
                unpaired += 1
            }
            println!(
                "E,{name},{},{},{},{},{},{},{},{},{}",
                e.seq,
                e.os,
                e.receive,
                e.apply,
                e.rev.doc,
                e.rev.projection,
                e.rev.composition,
                e.rev.scroll,
                e.scroll
            );
        }
        for f in &self.frames {
            let c = &f.cost;
            println!(
                "F,{name},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                f.seq,
                f.event,
                f.layout,
                f.draw,
                f.submit,
                f.present,
                f.rev.doc,
                f.rev.projection,
                f.rev.composition,
                f.rev.scroll,
                f.success as u8,
                f.complete as u8,
                c.parse.as_nanos(),
                c.index.as_nanos(),
                c.project.as_nanos(),
                c.shape.as_nanos(),
                c.math.as_nanos(),
                c.height.as_nanos(),
                c.page.as_nanos(),
                c.built,
                c.reflow
            );
        }
        println!(
            "Q,{name},{},{},{unpaired},{disorder}",
            self.events.len(),
            self.frames.len()
        );
    }
}
pub fn verify(e: &Editor, typing: bool, count: usize) {
    let mut expected = CORPUS.to_owned();
    if typing {
        expected.insert_str(86809, &"x".repeat(count))
    }
    assert_eq!(hash(&e.text.raw), hash(&expected));
    assert_eq!(e.text.sel.active, 86809 + if typing { count } else { 0 });
    assert_eq!(e.text.rope, expected.as_str());
    if typing && count == 120 {
        assert_eq!(
            hash(&expected),
            "1854dda9d18ec7e105d71ef4e0f400d2858b55670d8dd87946ca21b5acfabac7"
        )
    }
}
pub fn dense(unique: bool) -> String {
    let mut s = String::new();
    for i in 0..192 {
        let n = if unique { i } else { 0 };
        s += &format!(
            "$x_{{{n:03}}}$ 和 $y_{{{n:03}}}$\n\n$$\n\\frac{{1}}{{1+x_{{{n:03}}}^2}}\n$$\n\n"
        )
    }
    let mut text = CORPUS.to_string();
    let byte = |i| CORPUS.char_indices().nth(i).unwrap().0;
    text.replace_range(byte(44962)..byte(54946), &s);
    assert_eq!(
        hash(&text),
        if unique {
            "d2cc511c562350f09cdefca8787f03ccfd709505b84a0eff6352f7fa0854756e"
        } else {
            "4ed2a9700b7d68bd1f45490d5aa47eec7c8e8f7e04913839a8680391c5597069"
        }
    );
    text
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_false_receipts() {
        let e = Event {
            seq: 2,
            apply: 9,
            rev: Revision {
                doc: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut f = Frame {
            draw: 10,
            event: 2,
            success: true,
            ..Default::default()
        };
        assert!(pair(&e, std::slice::from_ref(&f), false).is_none());
        f.rev = e.rev;
        f.draw = 8;
        assert!(pair(&e, std::slice::from_ref(&f), false).is_none());
        f.draw = 10;
        f.success = false;
        assert!(pair(&e, std::slice::from_ref(&f), false).is_none());
        f.success = true;
        assert!(pair(&e, std::slice::from_ref(&f), false).is_some());
        assert!(pair(&e, std::slice::from_ref(&f), true).is_none());
        f.complete = true;
        assert!(pair(&e, &[f], true).is_some());
        assert!(pair(&e, &[], true).is_none());
    }
    #[test]
    fn fixtures() {
        dense(true);
        dense(false);
        assert_eq!(
            hash(CORPUS),
            "50e63b389af726c83eb67506d52212d60bd6a1709e6c8af07d236b6099f2b4c7"
        )
    }
}
