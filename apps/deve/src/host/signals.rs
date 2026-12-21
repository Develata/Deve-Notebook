//! Only the dedicated host process uses this waiter.
use super::Stop;
use std::{io, mem::MaybeUninit, os::unix::thread::JoinHandleExt, ptr, thread};
use tokio::sync::oneshot;

pub(super) struct Waiter {
    set: libc::sigset_t,
    previous: libc::sigset_t,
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
    let mut set = MaybeUninit::uninit();
    let mut previous = MaybeUninit::uninit();
    // SAFETY: sigemptyset and pthread_sigmask initialize their out parameters
    // on success. The signal numbers are valid and both sets live through the calls.
    #[allow(unsafe_code)]
    let (set, previous) = unsafe {
        if libc::sigemptyset(set.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        let mut set = set.assume_init();
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            if libc::sigaddset(&mut set, signal) != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        check(libc::pthread_sigmask(
            libc::SIG_BLOCK,
            &set,
            previous.as_mut_ptr(),
        ))?;
        (set, previous.assume_init())
    };
    let mut waiter = Waiter {
        set,
        previous,
        thread: None,
    };
    let (tx, rx) = oneshot::channel();
    waiter.thread = Some(
        thread::Builder::new()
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
            })?,
    );
    Ok((rx, Some(waiter)))
}

impl Drop for Waiter {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            // SAFETY: the joinable thread ID remains owned until join. Wake
            // a pending sigwait on idle exit or failed publication.
            #[allow(unsafe_code)]
            unsafe {
                libc::pthread_kill(thread.as_pthread_t(), libc::SIGTERM);
            }
            thread.join().expect("signal thread");
        }
        // A second stop signal that came while the host was draining is still
        // pending, since every thread blocks it. Restoring the mask would
        // deliver it with its default action and end a clean exit with a
        // death by signal. Consume what is pending first.
        // SAFETY: the sets are valid and live through the calls. sigwait on a
        // set with a pending member returns at once, and previous was saved on
        // this same calling thread.
        #[allow(unsafe_code)]
        unsafe {
            loop {
                let mut pending = MaybeUninit::uninit();
                if libc::sigpending(pending.as_mut_ptr()) != 0 {
                    break;
                }
                let pending = pending.assume_init();
                if ![libc::SIGTERM, libc::SIGINT, libc::SIGHUP]
                    .into_iter()
                    .any(|signal| libc::sigismember(&pending, signal) == 1)
                {
                    break;
                }
                let mut signal = 0;
                libc::sigwait(&self.set, &mut signal);
            }
            libc::pthread_sigmask(libc::SIG_SETMASK, &self.previous, ptr::null_mut());
        }
    }
}
