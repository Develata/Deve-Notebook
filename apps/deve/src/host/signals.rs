//! Only the dedicated host process uses this waiter. Keep stop signals blocked
//! through process exit: even after a clean close a late signal could kill it.
use super::Stop;
use std::{io, mem, os::unix::thread::JoinHandleExt, ptr, thread};
use tokio::sync::oneshot;

pub(super) struct Waiter {
    thread: Option<thread::JoinHandle<()>>,
}

fn check(code: i32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code))
    }
}

pub(super) fn start(stop: Stop) -> io::Result<(oneshot::Receiver<()>, Option<Waiter>)> {
    if let Stop::Channel(rx) = stop {
        return Ok((rx, None));
    }

    // The dedicated host owns these signals. SIG_IGN survives exec and can
    // discard even the SIGTERM used to wake our own sigwait on shutdown.
    const SIGNALS: [i32; 3] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];
    // SAFETY: zero is valid storage for sigaction and sigset_t. Initialize
    // both masks before use. The sets and action live through each call.
    #[allow(unsafe_code)]
    let set = unsafe {
        let mut set: libc::sigset_t = mem::zeroed();
        let mut action: libc::sigaction = mem::zeroed();
        action.sa_sigaction = libc::SIG_DFL;
        if libc::sigemptyset(&mut set) != 0 || libc::sigemptyset(&mut action.sa_mask) != 0 {
            return Err(io::Error::last_os_error());
        }
        for signal in SIGNALS {
            if libc::sigaddset(&mut set, signal) != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        check(libc::pthread_sigmask(
            libc::SIG_UNBLOCK,
            &set,
            ptr::null_mut(),
        ))?;
        for signal in SIGNALS {
            if libc::sigaction(signal, &action, ptr::null_mut()) != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        check(libc::pthread_sigmask(
            libc::SIG_BLOCK,
            &set,
            ptr::null_mut(),
        ))?;
        set
    };

    let (tx, rx) = oneshot::channel();
    let thread = thread::Builder::new()
        .name("deve-sigwait".into())
        .stack_size(64 * 1024)
        .spawn(move || {
            let mut signal = 0;
            // SAFETY: this thread inherited the blocked set. Either result requests a stop.
            #[allow(unsafe_code)]
            unsafe {
                libc::sigwait(&set, &mut signal);
            }
            let _ = tx.send(());
        })?;
    Ok((
        rx,
        Some(Waiter {
            thread: Some(thread),
        }),
    ))
}

impl Drop for Waiter {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            // SAFETY: the joinable thread ID remains owned until join. Wake
            // a pending sigwait on idle exit or failed publication.
            #[allow(unsafe_code)]
            let wake = unsafe { libc::pthread_kill(thread.as_pthread_t(), libc::SIGTERM) };
            // ESRCH means the waiter has already exited. On any other error
            // detach: joining a waiter we couldn't wake could hang the host.
            if matches!(wake, 0 | libc::ESRCH) {
                thread.join().expect("signal thread");
            }
        }
    }
}
