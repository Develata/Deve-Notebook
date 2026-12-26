//! Decisions for the Markdown folder.
pub(super) mod base;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod files;
mod names;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod trials;

type Digest = [u8; 32];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Time {
    seconds: i64,
    nanos: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct FileId {
    inode: u64,
    birth: Option<Time>,
}

impl FileId {
    fn matches(self, now: Self) -> bool {
        self.inode == now.inode
            && matches!((self.birth, now.birth),
            (Some(old), Some(new)) if old == new || cfg!(target_os = "macos") && new < old)
    }
}
