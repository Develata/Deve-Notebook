//! The import frame file: signed frames (`u32 body_len ‖ body ‖
//! signature`, §A.3) concatenated, one section per import trace. Each
//! section's byte range and frame count are recorded in the setup metadata;
//! a frame is self-delimiting, so a reader needs nothing else.
//!
//! The measured process reads a section in fixed-size chunks
//! ([`ChunkReader`]): it never holds the file, or a whole section, in
//! memory.

use anyhow::{Context, Result, bail};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Appends frames to a new frame file and tracks the offset.
pub struct FrameWriter {
    out: BufWriter<File>,
    offset: u64,
}

impl FrameWriter {
    /// Creates the file at `path`, which must not exist.
    pub fn create(path: &Path) -> Result<Self> {
        let f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .with_context(|| format!("creating {} (it must not exist)", path.display()))?;
        Ok(Self {
            out: BufWriter::new(f),
            offset: 0,
        })
    }

    /// The offset the next frame will start at.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// Appends one frame.
    pub fn push(&mut self, frame: &[u8]) -> Result<()> {
        self.out.write_all(frame)?;
        self.offset += frame.len() as u64;
        Ok(())
    }

    /// Flushes and syncs the file.
    pub fn finish(self) -> Result<()> {
        let f = self.out.into_inner().map_err(|e| e.into_error())?;
        f.sync_all()?;
        Ok(())
    }
}

/// A file's `(device, inode)` on Unix: which file was opened, whatever its
/// path; `None` elsewhere.
pub fn file_id(m: &std::fs::Metadata) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some((m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = m;
        None
    }
}

/// Reads the frames of one section, `[offset, offset + len)`, in chunks of
/// at most `chunk_frames` frames. Memory: a 256 KiB read buffer and one chunk.
pub struct ChunkReader {
    /// The opened file's `(device, inode)` (Unix).
    pub id: Option<(u64, u64)>,
    file: BufReader<File>,
    remaining: u64,
    chunk_frames: usize,
    buf: Vec<u8>,
}

impl ChunkReader {
    /// A reader of the section of `path` at `offset` with `len` bytes.
    pub fn open(path: &Path, offset: u64, len: u64, chunk_frames: usize) -> Result<Self> {
        let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let id = file_id(&file.metadata()?);
        file.seek(SeekFrom::Start(offset))?;
        Ok(Self {
            id,
            file: BufReader::with_capacity(256 * 1024, file),
            remaining: len,
            chunk_frames: chunk_frames.max(1),
            buf: Vec::new(),
        })
    }

    /// The next chunk of frames, or `None` at the end of the section.
    ///
    /// # Errors
    ///
    /// I/O errors, and a section that ends inside a frame.
    pub fn next_chunk(&mut self) -> Result<Option<Vec<Vec<u8>>>> {
        let mut chunk = Vec::new();
        while chunk.len() < self.chunk_frames && self.remaining > 0 {
            let mut len = [0u8; 4];
            self.file.read_exact(&mut len)?;
            let body = u64::from(u32::from_be_bytes(len));
            let total = 4 + body + 64;
            if total > self.remaining {
                bail!("the frame file section ends inside a frame");
            }
            self.buf.clear();
            self.buf.extend_from_slice(&len);
            self.buf.resize(total as usize, 0);
            self.file.read_exact(&mut self.buf[4..])?;
            self.remaining -= total;
            chunk.push(self.buf.clone());
        }
        Ok((!chunk.is_empty()).then_some(chunk))
    }
}
