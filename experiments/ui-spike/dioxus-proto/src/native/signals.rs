//! Signals delivered as GCD dispatch sources on the main queue, exactly as StickyMD does it:
//! the handler runs on the main thread between event-loop iterations, never in signal context.

use std::ffi::c_void;

unsafe extern "C" {
    static _dispatch_source_type_signal: c_void;
    static _dispatch_main_q: c_void;
    fn dispatch_source_create(
        kind: *const c_void,
        handle: usize,
        mask: usize,
        queue: *const c_void,
    ) -> *mut c_void;
    fn dispatch_source_set_event_handler_f(
        source: *mut c_void,
        handler: extern "C" fn(*mut c_void),
    );
    fn dispatch_source_set_registration_handler_f(
        source: *mut c_void,
        handler: extern "C" fn(*mut c_void),
    );
    fn dispatch_set_context(object: *mut c_void, context: *mut c_void);
    fn dispatch_resume(object: *mut c_void);
}

/// Once the source is registered the default action (terminate) can be ignored.
extern "C" fn ignore_default(context: *mut c_void) {
    let signal = context as usize as libc::c_int;
    // SAFETY: sets this process's disposition for a signal number; no other preconditions.
    if unsafe { libc::signal(signal, libc::SIG_IGN) } == libc::SIG_ERR {
        eprintln!(
            "spike: signal {signal} stays fatal: {}",
            std::io::Error::last_os_error()
        );
    }
}

/// Runs `handler` on the main queue whenever `signal` arrives. The source lives for the process.
pub fn on_main_queue(
    signal: libc::c_int,
    handler: extern "C" fn(*mut c_void),
) -> Result<(), String> {
    // SAFETY: creates a signal source on the main queue with plain C handlers; the context is
    // the signal number, not a pointer.
    unsafe {
        let source = dispatch_source_create(
            &raw const _dispatch_source_type_signal,
            signal as usize,
            0,
            &raw const _dispatch_main_q,
        );
        if source.is_null() {
            return Err(format!("dispatch_source_create failed for signal {signal}"));
        }
        dispatch_set_context(source, signal as usize as *mut c_void);
        dispatch_source_set_event_handler_f(source, handler);
        dispatch_source_set_registration_handler_f(source, ignore_default);
        dispatch_resume(source);
    }
    Ok(())
}
