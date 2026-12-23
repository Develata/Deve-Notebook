//! The small common header fields used by K6 and M7 (redb 5.0.0).

use anyhow::{Result, ensure};
use std::io::Read;
use std::path::Path;

pub(super) const MAGIC: &[u8] = b"redb\x1a\x0a\xa9\x0d\x0a";

pub(crate) struct Header {
    pub page_size: u64,
    pub recovery_required: bool,
    pub two_phase_commit: bool,
}

pub(crate) fn read(path: &Path) -> Result<Header> {
    // redb 5.0.0 tree_store/page_store/header.rs: magic, GOD_BYTE_OFFSET
    // and PAGE_SIZE_OFFSET. Only inspect a locked-out disposable copy.
    let mut bytes = [0; 16];
    std::fs::File::open(path)?.read_exact(&mut bytes)?;
    ensure!(bytes.starts_with(MAGIC), "invalid redb magic");
    let size = u32::from_le_bytes(bytes[12..16].try_into()?);
    ensure!(
        size.is_power_of_two() && size >= 512,
        "invalid redb page size"
    );
    Ok(Header {
        page_size: size.into(),
        recovery_required: bytes[9] & 2 != 0,
        two_phase_commit: bytes[9] & 4 != 0,
    })
}
