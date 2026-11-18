//! Byte-compatible port of StickyMD's opt-in input-latency recorder
//! (`apps/stickymd-mac/src/platform/macos/input_latency.rs`, format `stickymd-input-latency 4`).
//!
//! Off unless `STICKYMD_DIAGNOSTIC_INPUT_LATENCY` names an output file. Then it records:
//! - every key-down (and, with `SPIKE_RECORD_SCROLL=1`, every scroll-wheel event) as a `key`
//!   line: the NSEvent's own timestamp and when the main thread saw it, from an AppKit local
//!   monitor that runs before AppKit dispatches the event to winit (same source as StickyMD);
//! - every frame as a `frame` line: when the redraw returned (Vello: after `present` and
//!   `device.poll(Wait)`; softbuffer: after `present`) and how long it took from the start of
//!   Blitz's `RedrawRequested` handling (style + layout + paint + render + present).
//!
//! `presenter <presented> <deferred> <created> <failed>` has no StickyMD presenter behind it here:
//! presented = frames recorded, deferred = redraws skipped while the renderer was inactive,
//! created = renderer resumes (surface creations), failed = always 0.
//!
//! Fixed-capacity buffers, no I/O on the key or frame path; SIGUSR1 writes the file atomically
//! on the main thread. Clock: `CLOCK_UPTIME_RAW` ns, the clock NSEvent timestamps use.

use std::cell::RefCell;
use std::ffi::c_void;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};

pub const ENV: &str = "STICKYMD_DIAGNOSTIC_INPUT_LATENCY";
pub const SCROLL_ENV: &str = "SPIKE_RECORD_SCROLL";
const CAPACITY: usize = 8192;
/// `NSEventMaskKeyDown`.
const KEY_DOWN_MASK: u64 = 1 << 10;
/// `NSEventMaskScrollWheel`.
const SCROLL_WHEEL_MASK: u64 = 1 << 22;

struct Recorder {
    path: PathBuf,
    keys: Vec<(u64, u64)>,
    frames: Vec<(u64, u64)>,
    dropped_keys: u64,
    dropped_frames: u64,
    presenter: [u64; 4],
    _monitor: Option<Retained<AnyObject>>,
}

thread_local! {
    static RECORDER: RefCell<Option<Recorder>> = const { RefCell::new(None) };
}

unsafe extern "C" {
    fn clock_gettime_nsec_np(clock: libc::clockid_t) -> u64;
}

pub fn now_ns() -> u64 {
    // SAFETY: reads a monotonic clock by id; no preconditions.
    unsafe { clock_gettime_nsec_np(libc::CLOCK_UPTIME_RAW) }
}

pub fn enabled() -> bool {
    RECORDER.with(|recorder| recorder.borrow().is_some())
}

/// Call once on the main thread after NSApplication exists (i.e. from `resumed`).
pub fn install_from_environment() {
    let Some(path) = std::env::var_os(ENV).filter(|value| !value.is_empty()) else {
        return;
    };
    if enabled() || now_ns() == 0 {
        return;
    }
    let scroll = std::env::var_os(SCROLL_ENV).is_some_and(|v| v == "1");
    let mask = KEY_DOWN_MASK | if scroll { SCROLL_WHEEL_MASK } else { 0 };
    let block = RcBlock::new(move |event: *mut AnyObject| -> *mut AnyObject {
        if !event.is_null() {
            // SAFETY: AppKit hands the monitor a live NSEvent for the duration of the call.
            let stamp: f64 = unsafe { msg_send![event, timestamp] };
            let seen = now_ns();
            RECORDER.with(|recorder| {
                if let Some(recorder) = recorder.borrow_mut().as_mut() {
                    if recorder.keys.len() < CAPACITY {
                        recorder.keys.push(((stamp * 1e9) as u64, seen));
                    } else {
                        recorder.dropped_keys += 1;
                    }
                }
            });
        }
        event
    });
    // SAFETY: class method taking an event mask and a block it copies, on the main thread.
    let monitor: Option<Retained<AnyObject>> = unsafe {
        msg_send![
            class!(NSEvent),
            addLocalMonitorForEventsMatchingMask: mask,
            handler: &*block
        ]
    };
    if monitor.is_none() {
        eprintln!("input latency diagnostic disabled: no event monitor");
        return;
    }
    RECORDER.with(|recorder| {
        *recorder.borrow_mut() = Some(Recorder {
            path: PathBuf::from(path),
            keys: Vec::with_capacity(CAPACITY),
            frames: Vec::with_capacity(CAPACITY),
            dropped_keys: 0,
            dropped_frames: 0,
            presenter: [0; 4],
            _monitor: monitor,
        });
    });
    if let Err(error) = super::signals::on_main_queue(libc::SIGUSR1, on_flush) {
        eprintln!("input latency diagnostic cannot be written: {error}");
    }
}

/// A frame's redraw returned, `draw` after it started.
pub fn frame_presented(draw: std::time::Duration) {
    RECORDER.with(|cell| {
        if let Some(recorder) = cell.borrow_mut().as_mut() {
            recorder.presenter[0] += 1;
            if recorder.frames.len() < CAPACITY {
                let drawn = u64::try_from(draw.as_nanos()).unwrap_or(u64::MAX);
                recorder.frames.push((now_ns(), drawn));
            } else {
                recorder.dropped_frames += 1;
            }
        }
    });
}

/// A redraw request reached an inactive renderer and drew nothing.
pub fn frame_deferred() {
    RECORDER.with(|cell| {
        if let Some(recorder) = cell.borrow_mut().as_mut() {
            recorder.presenter[1] += 1;
        }
    });
}

/// The renderer (re)created its surface.
pub fn surface_created() {
    RECORDER.with(|cell| {
        if let Some(recorder) = cell.borrow_mut().as_mut() {
            recorder.presenter[2] += 1;
        }
    });
}

extern "C" fn on_flush(_context: *mut c_void) {
    RECORDER.with(|cell| {
        let borrowed = cell.borrow();
        let Some(recorder) = borrowed.as_ref() else {
            return;
        };
        let mut text = String::with_capacity(48 * (recorder.keys.len() + recorder.frames.len()));
        let _ = writeln!(text, "stickymd-input-latency 4");
        let _ = writeln!(
            text,
            "dropped {} {}",
            recorder.dropped_keys, recorder.dropped_frames
        );
        let [presented, deferred, created, failed] = recorder.presenter;
        let _ = writeln!(text, "presenter {presented} {deferred} {created} {failed}");
        for (event, seen) in &recorder.keys {
            let _ = writeln!(text, "key {event} {seen}");
        }
        for (presented, drawn) in &recorder.frames {
            let _ = writeln!(text, "frame {presented} {drawn}");
        }
        if let Err(error) = publish(&recorder.path, text.as_bytes()) {
            eprintln!("input latency diagnostic not written: {error}");
        }
    });
}

/// Same as StickyMD: exclusive temporary beside `path`, fsync, rename.
fn publish(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other("output path has no file name"))?;
    let mut temporary_name = name.to_os_string();
    temporary_name.push(format!(".{}.{}.tmp", std::process::id(), now_ns()));
    let temporary = path.with_file_name(temporary_name);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let written = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| std::fs::rename(&temporary, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}
