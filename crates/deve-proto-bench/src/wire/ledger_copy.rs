//! Copy a stopped, private input before starting a timed wire run.
//! The source and the destination belong to distinct layouts.

use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

// How many new bytes this loop writes between successful data syncs.
// This is not a cap on page cache, other I/O or the whole cgroup.
const BATCH: u64 = 8 << 20;

pub(super) fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let mut source = File::open(from)?;
    let meta = source.metadata()?;
    let mut dest = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)?;
    transfer(&mut source, &mut dest, meta.len(), File::sync_data)?;
    if source.metadata()?.len() != meta.len() || dest.metadata()?.len() != meta.len() {
        return Err(io::Error::other("ledger size changed during copy"));
    }
    dest.set_permissions(meta.permissions())
}

fn transfer<W: Write>(
    source: &mut impl Read,
    dest: &mut W,
    mut left: u64,
    mut sync: impl FnMut(&W) -> io::Result<()>,
) -> io::Result<()> {
    while left > 0 {
        let bytes = left.min(BATCH);
        if io::copy(&mut source.by_ref().take(bytes), dest)? != bytes {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        sync(dest)?;
        left -= bytes;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{BATCH, transfer};
    use std::io::{self, Cursor, ErrorKind, Read};

    #[test]
    fn existing_destination_is_never_replaced() {
        let source =
            std::env::temp_dir().join(format!("deve-wire-{}.copy-test", std::process::id()));
        let mut f = std::fs::File::create_new(&source).unwrap();
        std::io::Write::write_all(&mut f, b"kept").unwrap();
        drop(f);
        let error = super::copy(&source, &source).unwrap_err();
        let bytes = std::fs::read(&source).unwrap();
        std::fs::remove_file(source).unwrap();
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert_eq!(bytes, b"kept");
    }

    #[test]
    fn data_and_checkpoints_include_the_last_partial_batch() {
        let mut bytes = vec![0x3c; (2 * BATCH) as usize + 1];
        bytes[BATCH as usize] = 83;
        bytes[2 * BATCH as usize] = 217;
        for len in [0, 1, BATCH - 1, BATCH, BATCH + 1, 2 * BATCH, 2 * BATCH + 1] {
            let mut source = Cursor::new(&bytes[..len as usize]);
            let mut dest = Vec::new();
            let mut sizes = Vec::new();
            transfer(&mut source, &mut dest, len, |f| {
                sizes.push(f.len() as u64);
                Ok(())
            })
            .unwrap();
            assert_eq!(dest, bytes[..len as usize]);
            assert_eq!(source.position(), len);
            let expected = (1..=len.div_ceil(BATCH))
                .map(|i| (i * BATCH).min(len))
                .collect::<Vec<_>>();
            assert_eq!(sizes, expected);
        }
    }

    #[test]
    fn short_source_and_failed_sync_stop_the_copy() {
        let short = transfer(&mut &[1][..], &mut io::sink(), 2, |_| panic!()).unwrap_err();
        assert_eq!(short.kind(), ErrorKind::UnexpectedEof);
        let mut r = io::repeat(17).take(3 * BATCH + 1);
        let mut syncs = 0;
        let error = transfer(&mut r, &mut io::sink(), 3 * BATCH + 1, |_| {
            syncs += 1;
            if syncs == 2 {
                return Err(ErrorKind::StorageFull.into());
            }
            Ok(())
        })
        .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::StorageFull);
        assert_eq!(r.limit(), BATCH + 1);
    }
}
