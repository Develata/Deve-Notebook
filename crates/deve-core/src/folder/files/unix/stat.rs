//! Read attributes from the entry itself, never from the target of a link.
//! Linux's mount ID also distinguishes a bind mount on the same device.
use std::ffi::CStr;
use std::fs::File;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::AsRawFd;

use super::{FileId, Kind, Stat, Time, check};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Volume(u64, Option<u64>);

pub(super) fn of(f: &File) -> io::Result<(Volume, Stat)> {
    info(f, None)
}

pub(super) fn at(f: &File, name: &CStr) -> io::Result<(Volume, Stat)> {
    info(f, Some(name))
}

fn kind(mode: libc::mode_t) -> Kind {
    match mode & libc::S_IFMT {
        libc::S_IFREG => Kind::File,
        libc::S_IFDIR => Kind::Directory,
        _ => Kind::Blocked,
    }
}

fn ours(uid: libc::uid_t) -> bool {
    // SAFETY: geteuid takes no arguments and always succeeds.
    uid == unsafe { libc::geteuid() }
}

#[cfg(target_os = "macos")]
fn info(f: &File, name: Option<&CStr>) -> io::Result<(Volume, Stat)> {
    let mut out = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: the fd and any path stay live. On success the entire
    // stat result has been written to the provided storage.
    let s = unsafe {
        check(match name {
            Some(p) => libc::fstatat(
                f.as_raw_fd(),
                p.as_ptr(),
                out.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            ),
            None => libc::fstat(f.as_raw_fd(), out.as_mut_ptr()),
        })?;
        out.assume_init()
    };
    let time = |seconds, nanos: i64| Time {
        seconds,
        nanos: nanos as u32,
    };
    let birth = time(s.st_birthtime, s.st_birthtime_nsec);
    Ok((
        Volume(s.st_dev as u64, None),
        Stat {
            id: FileId {
                inode: s.st_ino,
                birth: (birth.seconds != 0 || birth.nanos != 0).then_some(birth),
            },
            kind: kind(s.st_mode),
            size: s.st_size as u64,
            mtime: time(s.st_mtime, s.st_mtime_nsec),
            ctime: time(s.st_ctime, s.st_ctime_nsec),
            links: u64::from(s.st_nlink),
            mode: u32::from(s.st_mode & 0o777),
            ours: ours(s.st_uid),
        },
    ))
}

#[cfg(target_os = "linux")]
fn info(f: &File, name: Option<&CStr>) -> io::Result<(Volume, Stat)> {
    let mut out = MaybeUninit::<libc::statx>::uninit();
    let mask = libc::STATX_BASIC_STATS | libc::STATX_BTIME | libc::STATX_MNT_ID;
    // SAFETY: Linux accepts an empty path for the supplied live fd
    // with AT_EMPTY_PATH. The output is initialized on success only.
    let s = unsafe {
        check(libc::statx(
            f.as_raw_fd(),
            name.unwrap_or(c"").as_ptr(),
            libc::AT_EMPTY_PATH | libc::AT_SYMLINK_NOFOLLOW,
            mask,
            out.as_mut_ptr(),
        ))?;
        out.assume_init()
    };
    let time = |t: libc::statx_timestamp| Time {
        seconds: t.tv_sec,
        nanos: t.tv_nsec,
    };
    let dev = (u64::from(s.stx_dev_major) << 32) | u64::from(s.stx_dev_minor);
    let mount = (s.stx_mask & libc::STATX_MNT_ID != 0).then_some(s.stx_mnt_id);
    Ok((
        Volume(dev, mount),
        Stat {
            id: FileId {
                inode: s.stx_ino,
                birth: (s.stx_mask & libc::STATX_BTIME != 0).then(|| time(s.stx_btime)),
            },
            kind: kind(s.stx_mode.into()),
            size: s.stx_size,
            mtime: time(s.stx_mtime),
            ctime: time(s.stx_ctime),
            links: u64::from(s.stx_nlink),
            mode: u32::from(s.stx_mode & 0o777),
            ours: ours(s.stx_uid),
        },
    ))
}
