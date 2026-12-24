//! For tests only, behind `testkit`: the steps of a command on its files. A test stops or
//! kills the command there, or changes something under it. No product build has them.

use std::{
    cell::RefCell,
    fs::File,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::Path,
};

type Observer = Box<dyn Fn(&str)>;

thread_local! {
    static OBSERVER: RefCell<Option<Observer>> = const { RefCell::new(None) };
}

/// Run `observer` at every step that this thread takes from now on.
#[doc(hidden)]
pub fn observe(observer: impl Fn(&str) + 'static) {
    OBSERVER.set(Some(Box::new(observer)));
}

/// From now on every fsync of what this process has open at `path` fails, as if its device
/// were gone: each such descriptor leads to the null device, which takes every write and
/// refuses to make one durable.
#[doc(hidden)]
pub fn break_syncs(path: &Path) {
    lead_to_null(path, true);
}

/// The same for every write.
#[doc(hidden)]
pub fn break_writes(path: &Path) {
    lead_to_null(path, false);
}

fn lead_to_null(path: &Path, writes: bool) {
    let named = path.metadata().expect("something is there");
    let null = File::options().read(true).write(writes).open("/dev/null");
    let null = null.expect("every system has it");
    let mut found = 0;
    for fd in 3..1024 {
        // SAFETY: `fstat` checks the descriptor and fills the zeroed struct. `dup2` and
        // `fcntl` take plain numbers. The descriptor stays its owner's to close.
        #[allow(unsafe_code)]
        unsafe {
            let mut open: libc::stat = std::mem::zeroed();
            if libc::fstat(fd, &mut open) != 0
                || (open.st_dev as u64, open.st_ino) != (named.dev(), named.ino())
            {
                continue;
            }
            assert_eq!(libc::dup2(null.as_raw_fd(), fd), fd);
            assert_eq!(libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC), 0);
        }
        found += 1;
    }
    assert!(found > 0, "nobody has it open");
}

pub(crate) fn reached(step: &str) {
    OBSERVER.with_borrow(|observer| {
        if let Some(observer) = observer {
            observer(step);
        }
    });
}
