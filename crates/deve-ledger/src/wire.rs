//! The primitives of `docs/work/1b-b5.md` §A.1: a writer for the canonical
//! encoding, and a bounds-checked reader that enforces the decoder
//! obligations (raw set order, lengths before allocation).

use crate::error::{Error, Malformed};

/// Appends primitives in their canonical form: big-endian fixed-width
/// integers, `u32`-prefixed strings and lists, `u8` option bytes.
pub(crate) struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    pub(crate) fn with_capacity(capacity: usize) -> Self {
        Self {
            buf: Vec::with_capacity(capacity),
        }
    }

    pub(crate) fn reuse(mut buf: Vec<u8>, capacity: usize) -> Self {
        buf.clear();
        buf.reserve(capacity);
        Self { buf }
    }

    pub(crate) fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub(crate) fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub(crate) fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub(crate) fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub(crate) fn bytes(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
    }

    /// A `u32` count or byte length.
    ///
    /// # Panics
    ///
    /// If `n > u32::MAX`. No op within the 1 MiB body bound comes near it.
    pub(crate) fn count(&mut self, n: usize) {
        let n = u32::try_from(n).expect("a list or string over u32::MAX cannot be encoded");
        self.u32(n);
    }

    /// `str`: the byte length, then the UTF-8 bytes.
    pub(crate) fn str(&mut self, s: &str) {
        self.count(s.len());
        self.bytes(s.as_bytes());
    }

    /// `option<bytes[N]>`: `0`, or `1` and the bytes.
    pub(crate) fn option<const N: usize>(&mut self, v: Option<&[u8; N]>) {
        match v {
            None => self.u8(0),
            Some(b) => {
                self.u8(1);
                self.bytes(b);
            }
        }
    }

    /// `list<bytes[N]>` in the order given. A `set` is canonical only when
    /// the caller's order is strictly increasing; the writer does not sort.
    pub(crate) fn ids<'a, const N: usize>(
        &mut self,
        ids: impl ExactSizeIterator<Item = &'a [u8; N]>,
    ) {
        self.count(ids.len());
        for id in ids {
            self.bytes(id);
        }
    }

    pub(crate) fn finish(self) -> Vec<u8> {
        self.buf
    }

    #[cfg(feature = "store")]
    pub(crate) fn as_slice(&self) -> &[u8] {
        &self.buf
    }
}

/// Reads primitives from a byte string, failing with the field being read.
///
/// **Invariant:** `rest` is the unread suffix of the input. Every read
/// compares its width with `rest.len()` before slicing, so a read never
/// panics, and every declared length or count is compared with the
/// remaining bytes and its field bound before anything is allocated
/// (§A.1, "Lengths before allocation").
pub(crate) struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub(crate) fn new(input: &'a [u8]) -> Self {
        Self { rest: input }
    }

    /// Takes the next `n` bytes, or fails with `field` if fewer remain.
    pub(crate) fn take(&mut self, n: usize, field: Malformed) -> Result<&'a [u8], Error> {
        if n > self.rest.len() {
            return Err(field.into());
        }
        let (head, tail) = self.rest.split_at(n);
        self.rest = tail;
        Ok(head)
    }

    pub(crate) fn array<const N: usize>(&mut self, field: Malformed) -> Result<[u8; N], Error> {
        let (head, tail) = self.rest.split_first_chunk::<N>().ok_or(field)?;
        self.rest = tail;
        Ok(*head)
    }

    pub(crate) fn u8(&mut self, field: Malformed) -> Result<u8, Error> {
        Ok(self.array::<1>(field)?[0])
    }

    pub(crate) fn u16(&mut self, field: Malformed) -> Result<u16, Error> {
        Ok(u16::from_be_bytes(self.array(field)?))
    }

    pub(crate) fn u32(&mut self, field: Malformed) -> Result<u32, Error> {
        Ok(u32::from_be_bytes(self.array(field)?))
    }

    pub(crate) fn u64(&mut self, field: Malformed) -> Result<u64, Error> {
        Ok(u64::from_be_bytes(self.array(field)?))
    }

    /// A flag: `0` or `1`; any other byte is invalid (§A.1).
    pub(crate) fn flag(&mut self, field: Malformed) -> Result<bool, Error> {
        match self.u8(field)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(field.into()),
        }
    }

    /// `option<bytes[N]>`: `0`, or `1` and the bytes; any other byte is
    /// invalid (§A.1).
    pub(crate) fn option<const N: usize>(
        &mut self,
        field: Malformed,
    ) -> Result<Option<[u8; N]>, Error> {
        if self.flag(field)? {
            Ok(Some(self.array(field)?))
        } else {
            Ok(None)
        }
    }

    /// A `u32` count of records at least `min_width` bytes wide.
    ///
    /// **Postcondition:** `count * min_width <= remaining`, checked as
    /// `count <= remaining / min_width` so it cannot overflow. A caller may
    /// therefore allocate `count` records: the body bounds the allocation.
    pub(crate) fn count(&mut self, min_width: usize, field: Malformed) -> Result<usize, Error> {
        debug_assert!(min_width > 0);
        let count = usize::try_from(self.u32(field)?).map_err(|_| field)?;
        if count > self.rest.len() / min_width {
            return Err(field.into());
        }
        Ok(count)
    }

    /// `str` with an upper bound of `max` bytes. The length is checked
    /// against the bound and the remaining bytes, then the bytes against
    /// UTF-8 (Rust's check rejects overlong forms and surrogates), and only
    /// then is the string allocated.
    pub(crate) fn str(&mut self, max: usize, field: Malformed) -> Result<String, Error> {
        let len = usize::try_from(self.u32(field)?).map_err(|_| field)?;
        if len > max {
            return Err(field.into());
        }
        let bytes = self.take(len, field)?;
        let s = core::str::from_utf8(bytes).map_err(|_| field)?;
        Ok(s.to_owned())
    }

    /// `set<bytes[N]>`: a count, then IDs strictly increasing as raw byte
    /// strings (§A.1, "Raw byte order"). A count that does not fit fails
    /// with `field`; an order violation fails with `unordered`.
    ///
    /// The order is checked on the input slice before any collection is
    /// built, so a set that would sort or deduplicate to a valid one is
    /// still rejected.
    pub(crate) fn id_set<const N: usize>(
        &mut self,
        field: Malformed,
        unordered: Error,
    ) -> Result<Vec<[u8; N]>, Error> {
        let count = self.count(N, field)?;
        // `count * N <= remaining` by `count`'s postcondition.
        let raw = self.take(count * N, field)?;
        let (chunks, rest) = raw.as_chunks::<N>();
        debug_assert!(rest.is_empty());
        if chunks.windows(2).any(|w| w[0] >= w[1]) {
            return Err(unordered);
        }
        Ok(chunks.to_vec())
    }

    /// Fails with `Malformed{trailing}` unless every byte was read.
    pub(crate) fn finish(self) -> Result<(), Error> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(Malformed::Trailing.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_rejects_without_allocating() {
        let input = [0xff, 0xff, 0xff, 0xff, 1, 2, 3];
        let mut r = Reader::new(&input);
        assert_eq!(
            r.count(32, Malformed::Parents),
            Err(Malformed::Parents.into())
        );
    }

    #[test]
    fn id_set_checks_raw_order() {
        let mut w = Writer::with_capacity(16);
        w.ids([&[2u8; 2], &[1u8; 2]].into_iter());
        let bytes = w.finish();
        let mut r = Reader::new(&bytes);
        assert_eq!(
            r.id_set::<2>(Malformed::Parents, Error::InvalidRevert),
            Err(Error::InvalidRevert)
        );
    }

    #[test]
    fn flag_and_option_bytes() {
        assert_eq!(
            Reader::new(&[2]).flag(Malformed::Main),
            Err(Malformed::Main.into())
        );
        assert_eq!(
            Reader::new(&[2]).option::<1>(Malformed::Grant),
            Err(Malformed::Grant.into())
        );
        assert_eq!(
            Reader::new(&[1, 9]).option::<1>(Malformed::Grant),
            Ok(Some([9]))
        );
    }
}
