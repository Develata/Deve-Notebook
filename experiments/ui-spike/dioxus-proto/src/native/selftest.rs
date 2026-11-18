//! `SPIKE_SELFTEST=keys:<count>:<interval_ms>` or `scroll:<count>:<interval_ms>[:<lines>]`:
//! a permission-free smoke check of the recorder path. A background thread builds NSEvents
//! (key-down/up of `x`, or line scroll-wheel events at the window centre) and hands them to
//! `-[NSApplication postEvent:atStart:]`, so they travel AppKit's own queue → local monitor →
//! winit → Blitz like real input — but NOT through the WindowServer, so the `queue` stage is
//! not comparable with CGEvent-injected runs. The run's window and injection times are written
//! to `$SPIKE_SELFTEST_OUT` (default `selftest.txt` in the cwd) in the harness's raw layout
//! (`window <from> <to>` / `injected …`), then the recorder is flushed as on SIGUSR1.
//!
//! It is a smoke check, not the measurement: the coordinator's numbers come from
//! `stickymd-smoke mac-latency` / `spike-inject`, which post through the WindowServer.

use std::fmt::Write as _;
use std::time::Duration;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};

use super::latency::now_ns;

#[derive(Clone, Copy)]
enum Kind {
    Keys,
    Scroll(i32),
}

#[derive(Clone, Copy)]
struct Plan {
    kind: Kind,
    count: usize,
    interval: Duration,
}

fn plan() -> Option<Plan> {
    let value = std::env::var("SPIKE_SELFTEST").ok()?;
    let mut parts = value.split(':');
    let kind = parts.next()?;
    let count = parts.next()?.parse().ok()?;
    let interval = Duration::from_millis(parts.next()?.parse().ok()?);
    let kind = match kind {
        "keys" => Kind::Keys,
        "scroll" => Kind::Scroll(parts.next().and_then(|v| v.parse().ok()).unwrap_or(-3)),
        _ => return None,
    };
    Some(Plan {
        kind,
        count,
        interval,
    })
}

/// What the self-test needs from a winit window, computed by the caller so this file serves
/// winit 0.30 and 0.31 alike: the AppKit `NSView`, and the surface's logical size and on-screen
/// origin (top-left, points).
pub struct Target {
    pub ns_view: *mut std::ffi::c_void,
    pub size: (f64, f64),
    pub origin: (f64, f64),
}

/// `NSView` → `NSWindow` → (windowNumber, centre in window coordinates).
fn window_info(target: &Target) -> Option<(isize, (f64, f64))> {
    let view = target.ns_view as *mut AnyObject;
    // SAFETY: winit's live NSView; plain getters on the main thread.
    unsafe {
        let ns_window: *mut AnyObject = msg_send![view, window];
        if ns_window.is_null() {
            return None;
        }
        let number: isize = msg_send![ns_window, windowNumber];
        // Make the window key so key-downs are routed to it.
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, activateIgnoringOtherApps: true];
        let _: () = msg_send![ns_window, makeKeyAndOrderFront: std::ptr::null::<AnyObject>()];
        Some((number, (target.size.0 * 0.6, target.size.1 * 0.5)))
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGPoint {
    x: f64,
    y: f64,
}

// SAFETY: plain `{f64, f64}` struct, as AppKit encodes NSPoint.
unsafe impl objc2::Encode for CGPoint {
    const ENCODING: objc2::Encoding =
        objc2::Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventCreateScrollWheelEvent(
        source: *const std::ffi::c_void,
        units: u32,
        wheel_count: u32,
        wheel1: i32,
        ...
    ) -> *mut std::ffi::c_void;
    fn CGEventSetLocation(event: *mut std::ffi::c_void, at: CGPoint);
    fn CFRelease(object: *const std::ffi::c_void);
}

fn key_event(down: bool, number: isize, stamp: f64) -> Option<Retained<AnyObject>> {
    // NSEventTypeKeyDown = 10, KeyUp = 11; keyCode 7 is the `x` key on ANSI layouts.
    let kind: usize = if down { 10 } else { 11 };
    // SAFETY: class factory with plain arguments and NSString literals.
    unsafe {
        let characters: Retained<AnyObject> =
            msg_send![class!(NSString), stringWithUTF8String: c"x".as_ptr()];
        msg_send![
            class!(NSEvent),
            keyEventWithType: kind,
            location: CGPoint { x: 0.0, y: 0.0 },
            modifierFlags: 0usize,
            timestamp: stamp,
            windowNumber: number,
            context: std::ptr::null::<AnyObject>(),
            characters: &*characters,
            charactersIgnoringModifiers: &*characters,
            isARepeat: false,
            keyCode: 7u16
        ]
    }
}

fn scroll_event(lines: i32, global: CGPoint) -> Option<Retained<AnyObject>> {
    // SAFETY: CGEvent creation needs no permission (only posting to the HID tap does); the
    // NSEvent wraps (retains) the CGEvent, which we release once.
    unsafe {
        let event = CGEventCreateScrollWheelEvent(std::ptr::null(), 1, 1, lines);
        if event.is_null() {
            return None;
        }
        CGEventSetLocation(event, global);
        let ns: Option<Retained<AnyObject>> = msg_send![class!(NSEvent), eventWithCGEvent: event];
        CFRelease(event);
        ns
    }
}

/// Starts the run when `SPIKE_SELFTEST` asks for one. Main thread, after the window exists.
pub fn start(target: Target) {
    let Some(plan) = plan() else { return };
    let Some((number, centre)) = window_info(&target) else {
        eprintln!("spike selftest: no AppKit window");
        return;
    };
    // Global (top-left origin) point for scroll events: a point inside the editor.
    let global = CGPoint {
        x: target.origin.0 + centre.0,
        y: target.origin.1 + centre.1,
    };
    let out = std::env::var("SPIKE_SELFTEST_OUT").unwrap_or_else(|_| "selftest.txt".into());
    // NSApplication is not Send; the pointer is only used for the thread-safe `postEvent:`.
    // SAFETY: shared application singleton.
    let app: *mut AnyObject = unsafe { msg_send![class!(NSApplication), sharedApplication] };
    let app = app as usize;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1500));
        let app = app as *mut AnyObject;
        let from = now_ns();
        let mut injected = Vec::with_capacity(plan.count);
        let begin = std::time::Instant::now();
        for index in 0..plan.count {
            let due = begin + plan.interval * index as u32;
            if let Some(rest) = due.checked_duration_since(std::time::Instant::now()) {
                std::thread::sleep(rest);
            }
            let stamp = now_ns();
            let events = match plan.kind {
                Kind::Keys => vec![
                    key_event(true, number, stamp as f64 / 1e9),
                    key_event(false, number, stamp as f64 / 1e9),
                ],
                Kind::Scroll(lines) => vec![scroll_event(lines, global)],
            };
            injected.push(stamp);
            for event in events.into_iter().flatten() {
                // SAFETY: `postEvent:atStart:` may be called from any thread.
                let _: () = unsafe { msg_send![app, postEvent: &*event, atStart: false] };
            }
        }
        std::thread::sleep(Duration::from_millis(1500));
        let to = now_ns();
        let mut text = format!("window {from} {to}\ninjected");
        for time in &injected {
            let _ = write!(text, " {time}");
        }
        text.push('\n');
        if let Err(error) = std::fs::write(&out, text) {
            eprintln!("spike selftest: {out}: {error}");
        }
        // Flush the recorder on the main thread, exactly as the harness does.
        // SAFETY: sends a signal to this process.
        unsafe { libc::kill(libc::getpid(), libc::SIGUSR1) };
        eprintln!(
            "spike selftest: {} events posted, record flushed",
            injected.len()
        );
    });
}
