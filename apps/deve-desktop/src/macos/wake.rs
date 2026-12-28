//! A coalescing source and at most one absolute, one-shot deadline.
use super::View;
use objc2_core_foundation::*;
use std::{
    ffi::c_void,
    ptr,
    sync::Arc,
    task::{Wake, Waker},
};

struct Signal(CFRetained<CFRunLoopSource>);
// SAFETY: a retained CF source supports signalling and releasing from
// any thread. The callback runs exclusively on the main run loop.
unsafe impl Send for Signal {}
// SAFETY: signal is thread-safe, no access to the view occurs here.
unsafe impl Sync for Signal {}
impl Wake for Signal {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref()
    }
    fn wake_by_ref(self: &Arc<Self>) {
        // A CF source has one signalled bit even across many wakes.
        self.0.signal();
        CFRunLoop::main().unwrap().wake_up();
    }
}

unsafe extern "C-unwind" fn perform(info: *mut c_void) {
    // SAFETY: registration is invalidated before the last owning window
    // releases the view on this thread. Dispatch itself may close it.
    let view = unsafe { objc2::rc::Retained::retain(info.cast::<View>()).unwrap() };
    view.drive(None);
}

unsafe extern "C-unwind" fn fire(_timer: *mut CFRunLoopTimer, info: *mut c_void) {
    // SAFETY: same registration lifetime as perform, including removal
    // of the window that supplied this context during the tick.
    let view = unsafe { objc2::rc::Retained::retain(info.cast::<View>()).unwrap() };
    if let Some(d) = view.desktop() {
        d.tick()
    }
}

pub(super) struct Events {
    source: Arc<Signal>,
    pub waker: Waker,
    timer: Option<(u64, CFRetained<CFRunLoopTimer>)>,
}

impl Events {
    pub fn new(view: &View) -> Self {
        let mut context = CFRunLoopSourceContext {
            version: 0,
            info: ptr::from_ref(view).cast_mut().cast(),
            retain: None,
            release: None,
            copyDescription: None,
            equal: None,
            hash: None,
            schedule: None,
            cancel: None,
            perform: Some(perform),
        };
        // SAFETY: CF copies this v0 context. The view outlives registration.
        let source = unsafe {
            let source = CFRunLoopSource::new(None, 0, &mut context).unwrap();
            CFRunLoop::main()
                .unwrap()
                .add_source(Some(&source), kCFRunLoopCommonModes);
            Arc::new(Signal(source))
        };
        Self {
            waker: source.clone().into(),
            source,
            timer: None,
        }
    }
    #[cfg(feature = "testkit")]
    pub fn deadline(&self) -> Option<u64> {
        self.timer.as_ref().map(|p| p.0)
    }
    pub fn schedule(&mut self, view: &View, now: u64, next: Option<u64>) {
        if self
            .timer
            .as_ref()
            .is_some_and(|(at, t)| Some(*at) == next && *at > now && t.is_valid())
        {
            return;
        }
        if let Some((_, old)) = self.timer.take() {
            old.invalidate();
        }
        let Some(at) = next else { return };
        let mut context = CFRunLoopTimerContext {
            version: 0,
            info: ptr::from_ref(view).cast_mut().cast(),
            retain: None,
            release: None,
            copyDescription: None,
        };
        let date = CFAbsoluteTimeGetCurrent() + at.saturating_sub(now) as f64 / 1000.;
        // SAFETY: copied context, same main-loop lifetime as the source.
        let timer = unsafe {
            let timer =
                CFRunLoopTimer::new(None, date, 0., 0, 0, Some(fire), &mut context).unwrap();
            CFRunLoop::main()
                .unwrap()
                .add_timer(Some(&timer), kCFRunLoopCommonModes);
            timer
        };
        self.timer = Some((at, timer));
    }
}
impl Drop for Events {
    fn drop(&mut self) {
        self.source.0.invalidate();
        if let Some((_, t)) = self.timer.take() {
            t.invalidate();
        }
    }
}
