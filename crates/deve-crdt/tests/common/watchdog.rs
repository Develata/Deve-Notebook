use std::sync::mpsc;
use std::time::Duration;

/// Runs `case` on its own thread and takes the verdict from the message
/// it sends last. A case that does not finish by the deadline fails the
/// test; the thread is never joined, so a thread stuck after sending
/// cannot hold the test either (spec, "Acceptance commands").
pub fn within<T: Send + 'static>(secs: u64, case: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        // The case's whole result, or its panic's message, is the
        // thread's last send.
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(case)).map_err(|p| {
            p.downcast_ref::<&str>()
                .map(|m| m.to_string())
                .or_else(|| p.downcast_ref::<String>().cloned())
                .unwrap_or_default()
        });
        let _ = tx.send(r);
    });
    match rx.recv_timeout(Duration::from_secs(secs)) {
        Ok(Ok(v)) => v,
        Ok(Err(m)) => panic!("case panicked: {m}"),
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("case did not finish within {secs} s"),
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            panic!("case thread ended without a result")
        }
    }
}
