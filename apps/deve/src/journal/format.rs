//! The bytes and the names of `journal/` and `rejected/` (S2 §1.8 and §6.2; P7,
//! "Encodings"). Integers are big-endian, and every file ends with the SHA-256 of all
//! bytes before it. Files are written and read as streams.

use super::step::Unsendable;
use deve_ledger::store::codec::RequestKey;
use deve_model::{
    RepoId, SignerKey,
    request::{CommandV1, RequestForm, RequestV1, request_digest},
    wire::decode_assembled,
};
use sha2::{Digest, Sha256};
use std::{
    ffi::{CStr, CString},
    fmt,
    io::{self, Read, Write},
};

const VERSION: u16 = 1;

/// The most bytes of each field that has a length. A longer one is not ours, however long
/// the file is: nothing is allocated for it.
pub(super) mod most {
    /// A path of the system, by the larger of its limits (Linux).
    pub const INSTANCE: u64 = 4096;
    /// A method's name.
    pub const METHOD: u64 = 64;
    /// An ID, or the name of an alias.
    pub const TARGET: u64 = REQUEST;
    /// What a user names is one argument, or a list of them. The system bounds those far
    /// below this, also in the encoded spelling.
    pub const INPUT: u64 = REQUEST;
    /// A canonical request, by the largest limit that a host can have.
    pub const REQUEST: u64 = 16 * 1024 * 1024;
    /// A list of ops. A request that names them holds no more.
    pub const OPS: u64 = REQUEST;
}

/// A writer that hashes what passes through it.
#[derive(Debug)]
pub(super) struct Hashed<W> {
    inner: W,
    hash: Sha256,
}

impl<W> Hashed<W> {
    pub(super) fn new(inner: W) -> Self {
        Self {
            inner,
            hash: Sha256::new(),
        }
    }
}

impl<W: Write> Hashed<W> {
    pub(super) fn version(&mut self) -> io::Result<()> {
        self.write_all(&VERSION.to_be_bytes())
    }

    pub(super) fn length(&mut self, length: usize) -> io::Result<()> {
        let length = u32::try_from(length).map_err(io::Error::other)?;
        self.write_all(&length.to_be_bytes())
    }

    pub(super) fn blob(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.length(bytes.len())?;
        self.write_all(bytes)
    }

    /// The tag of an option, and then what `write` writes of its value.
    pub(super) fn option<T>(
        &mut self,
        value: Option<T>,
        write: impl FnOnce(&mut Self, T) -> io::Result<()>,
    ) -> io::Result<()> {
        self.write_all(&[value.is_some().into()])?;
        value.map_or(Ok(()), |value| write(self, value))
    }

    /// Write the checksum, and give it back with the writer.
    pub(super) fn finish(mut self) -> io::Result<(W, [u8; 32])> {
        let checksum: [u8; 32] = self.hash.finalize().into();
        self.inner.write_all(&checksum)?;
        self.inner.flush()?;
        Ok((self.inner, checksum))
    }
}

impl<W: Write> Write for Hashed<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(bytes)?;
        self.hash.update(&bytes[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// A file that does not hold what its name promises.
#[derive(Debug)]
pub(super) enum ReadError {
    Corrupt,
    Io(io::Error),
}

impl From<io::Error> for ReadError {
    fn from(error: io::Error) -> Self {
        // The lengths are checked against the file's own, so an early end is a file
        // that was cut short meanwhile, which nothing of ours does.
        match error.kind() {
            io::ErrorKind::UnexpectedEof => Self::Corrupt,
            _ => Self::Io(error),
        }
    }
}

/// Reads fields in order, never beyond the `left` bytes that the file has.
pub(super) struct Fields<R> {
    from: R,
    left: u64,
    hash: Sha256,
}

impl<R: Read> Fields<R> {
    pub(super) fn new(from: R, length: u64) -> Self {
        Self {
            from,
            left: length,
            hash: Sha256::new(),
        }
    }

    fn spend(&mut self, n: u64) -> Result<(), ReadError> {
        self.left = self.left.checked_sub(n).ok_or(ReadError::Corrupt)?;
        Ok(())
    }

    pub(super) fn fixed<const N: usize>(&mut self) -> Result<[u8; N], ReadError> {
        self.spend(N as u64)?;
        let mut field = [0; N];
        self.from.read_exact(&mut field)?;
        self.hash.update(field);
        Ok(field)
    }

    pub(super) fn version(&mut self) -> Result<(), ReadError> {
        match u16::from_be_bytes(self.fixed()?) {
            VERSION => Ok(()),
            _ => Err(ReadError::Corrupt),
        }
    }

    /// A length or a count, whose items have `size` bytes each and `most` in all.
    pub(super) fn length(&mut self, size: u64, most: u64) -> Result<usize, ReadError> {
        let n = u32::from_be_bytes(self.fixed()?);
        if u64::from(n) * size > most.min(self.left) {
            return Err(ReadError::Corrupt);
        }
        usize::try_from(n).map_err(|_| ReadError::Corrupt)
    }

    pub(super) fn blob(&mut self, most: u64) -> Result<Vec<u8>, ReadError> {
        let length = self.length(1, most)?;
        self.spend(length as u64)?;
        let mut field = vec![0; length];
        self.from.read_exact(&mut field)?;
        self.hash.update(&field);
        Ok(field)
    }

    fn text(&mut self, most: u64) -> Result<String, ReadError> {
        String::from_utf8(self.blob(most)?).map_err(|_| ReadError::Corrupt)
    }

    pub(super) fn option<T>(
        &mut self,
        read: impl FnOnce(&mut Self) -> Result<T, ReadError>,
    ) -> Result<Option<T>, ReadError> {
        match self.fixed()? {
            [0] => Ok(None),
            [1] => read(self).map(Some),
            [_] => Err(ReadError::Corrupt),
        }
    }

    /// Read the checksum, which must be right and the file's end. Gives it back.
    pub(super) fn finish(mut self) -> Result<[u8; 32], ReadError> {
        let expected: [u8; 32] = std::mem::take(&mut self.hash).finalize().into();
        let checksum = self.fixed()?;
        if checksum != expected || self.left != 0 {
            return Err(ReadError::Corrupt);
        }
        Ok(checksum)
    }
}

/// What a command names, resolved to an ID (S2 §1.8, `target`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Target {
    /// The kind of thing.
    pub kind: TargetKind,
    /// Its ID, or an alias's name.
    pub id: Vec<u8>,
}

/// The kinds of targets, with their codes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum TargetKind {
    /// A document.
    Document = 0x01,
    /// A node.
    Node = 0x02,
    /// The parent of a create.
    Parent = 0x03,
    /// The key that a grant is for.
    Grantee = 0x04,
    /// A grant.
    Grant = 0x05,
    /// A device's key.
    Device = 0x06,
    /// A branch alias.
    Alias = 0x07,
}

impl TargetKind {
    const ALL: [Self; 7] = [
        Self::Document,
        Self::Node,
        Self::Parent,
        Self::Grantee,
        Self::Grant,
        Self::Device,
        Self::Alias,
    ];
}

/// The fields of an entry before its request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Head {
    /// The creation order; the file name decides between equals.
    pub seq: u64,
    /// The repository.
    pub repo: RepoId,
    /// The store's path.
    pub instance: Vec<u8>,
    /// The command's method.
    pub method: String,
    /// What it writes to.
    pub target: Option<Target>,
    /// How its user named that, or the argument that names the action.
    pub input: Option<String>,
    /// The request's identity.
    pub key: RequestKey,
    /// The request's digest.
    pub digest: [u8; 32],
    /// The local time in seconds since 1970, if the clock was usable.
    pub created: Option<u64>,
}

impl Head {
    pub(super) fn read(fields: &mut Fields<impl Read>) -> Result<Self, ReadError> {
        fields.version()?;
        Ok(Self {
            seq: u64::from_be_bytes(fields.fixed()?),
            repo: RepoId(fields.fixed()?),
            instance: fields.blob(most::INSTANCE)?,
            method: fields.text(most::METHOD)?,
            target: fields.option(|fields| {
                let [code] = fields.fixed()?;
                let kind = TargetKind::ALL.into_iter().find(|&kind| kind as u8 == code);
                Ok(Target {
                    kind: kind.ok_or(ReadError::Corrupt)?,
                    id: fields.blob(most::TARGET)?,
                })
            })?,
            input: fields.option(|fields| fields.text(most::INPUT))?,
            key: RequestKey {
                creating_key: SignerKey(fields.fixed()?),
                request_id: fields.fixed()?,
            },
            digest: fields.fixed()?,
            created: fields.option(|fields| Ok(u64::from_be_bytes(fields.fixed()?)))?,
        })
    }

    fn write(&self, out: &mut Hashed<impl Write>) -> io::Result<()> {
        out.version()?;
        out.write_all(&self.seq.to_be_bytes())?;
        out.write_all(&self.repo.0)?;
        out.blob(&self.instance)?;
        out.blob(self.method.as_bytes())?;
        out.option(self.target.as_ref(), |out, target| {
            out.write_all(&[target.kind as u8])?;
            out.blob(&target.id)
        })?;
        out.option(self.input.as_ref(), |out, input| out.blob(input.as_bytes()))?;
        out.write_all(&self.key.creating_key.0)?;
        out.write_all(&self.key.request_id)?;
        out.write_all(&self.digest)?;
        out.option(self.created, |out, created| {
            out.write_all(&created.to_be_bytes())
        })
    }
}

/// A whole entry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    /// The fields before the request.
    pub head: Head,
    /// The canonical request (S2 §1.4).
    pub request: Vec<u8>,
}

impl Entry {
    pub(super) fn write<W: Write>(&self, out: W) -> io::Result<W> {
        let mut out = Hashed::new(out);
        self.head.write(&mut out)?;
        out.blob(&self.request)?;
        Ok(out.finish()?.0)
    }

    /// The length of what [`write`](Self::write) writes.
    pub(super) fn length(&self) -> io::Result<usize> {
        let mut head = Hashed::new(Vec::new());
        self.head.write(&mut head)?;
        let (head_and_checksum, _) = head.finish()?;
        Ok(head_and_checksum.len() + 4 + self.request.len())
    }

    /// Read a file of `length` bytes that is named for `key`, with every check of
    /// integrity (S2 §1.8, "The checks").
    pub(super) fn read(from: impl Read, length: u64, key: RequestKey) -> Result<Self, ReadError> {
        let mut fields = Fields::new(from, length);
        let head = Head::read(&mut fields)?;
        let request = fields.blob(most::REQUEST)?;
        fields.finish()?;
        let entry = Self { head, request };
        if entry.head.key != key || !entry.holds_its_request() {
            return Err(ReadError::Corrupt);
        }
        Ok(entry)
    }

    /// Whether a file of this entry can be read back.
    pub(super) fn within_bounds(&self) -> bool {
        let head = &self.head;
        let target = head.target.as_ref().map_or(0, |target| target.id.len());
        let input = head.input.as_ref().map_or(0, String::len);
        [
            (head.instance.len(), most::INSTANCE),
            (head.method.len(), most::METHOD),
            (target, most::TARGET),
            (input, most::INPUT),
            (self.request.len(), most::REQUEST),
        ]
        .iter()
        .all(|&(length, most)| length as u64 <= most)
    }

    /// Whether `request` is canonical and the one that `repo` and `digest` name.
    pub(super) fn holds_its_request(&self) -> bool {
        decode(&self.request).is_some_and(|(repo, _)| repo == self.head.repo)
            && request_digest(&self.request) == self.head.digest
    }

    /// The request, as a call carries it.
    ///
    /// # Panics
    /// If the entry was neither checked nor published.
    pub fn form(&self) -> Form<'_> {
        decode(&self.request).expect("a canonical request").1
    }

    /// Whether it was made for this repository at this store path.
    pub fn belongs_to(&self, repo: RepoId, instance: &[u8]) -> Result<(), Unsendable> {
        if self.head.repo == repo && self.head.instance == instance {
            Ok(())
        } else {
            Err(Unsendable::Instance)
        }
    }
}

/// A request without its repository.
#[derive(Debug)]
pub enum Form<'a> {
    /// A command, which the host signs.
    Command(CommandV1<'a>),
    /// The frames of a signed entry, at least one.
    Entry(Vec<&'a [u8]>),
}

/// The repository and the form of a canonical request.
fn decode(request: &[u8]) -> Option<(RepoId, Form<'_>)> {
    // A command is decoded without the field bounds: a request that the host refuses for
    // them is still the one that was made. The form follows `version` and `repo`.
    if request.get(34) == Some(&1) {
        let request = RequestV1::decode_command(request).ok()?;
        let RequestForm::Command(command) = request.form else {
            unreachable!("decoded as a command")
        };
        return Some((request.repo, Form::Command(command)));
    }
    let mut frames = Vec::new();
    let repo = decode_assembled(request, true, &mut frames).ok()?.repo;
    Some((repo, Form::Entry(frames)))
}

/// The receipt of a rejection, as the host gives it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Rejection {
    /// The receipt's fingerprint, to which its pages are bound.
    pub fingerprint: [u8; 32],
    /// The recorded code.
    pub code: String,
    /// The failing op: its index, and its ID when it has one.
    pub failing: Option<(u32, Option<[u8; 32]>)>,
    /// The detail's type.
    pub detail_tag: u16,
    /// The detail's length.
    pub detail_bytes: u64,
    /// The detail, when the receipt has it inline.
    pub detail: Option<Vec<u8>>,
}

impl Rejection {
    /// The outcome of a rejected record, up to the detail's own bytes.
    pub(super) fn write(&self, out: &mut Hashed<impl Write>) -> io::Result<()> {
        out.write_all(&[1])?;
        out.write_all(&self.fingerprint)?;
        out.blob(self.code.as_bytes())?;
        out.option(self.failing, |out, (index, op)| {
            out.write_all(&index.to_be_bytes())?;
            out.option(op, |out, op| out.write_all(&op))
        })?;
        out.write_all(&self.detail_tag.to_be_bytes())?;
        out.write_all(&self.detail_bytes.to_be_bytes())
    }
}

/// The outcome of a rejected record for `RequestConflict`, which has no receipt.
pub(super) const CONFLICT: [u8; 1] = [2];

/// Lowercase hex.
pub(super) struct Hex<'a>(pub &'a [u8]);

impl fmt::Display for Hex<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let canonical = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    if text.len() != 2 * N || !text.bytes().all(canonical) {
        return None;
    }
    let mut out = [0; N];
    for (byte, pair) in out.iter_mut().zip(text.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

/// An entry's `ID`: its file name without the suffix (P7, "Other rules").
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EntryId(pub RequestKey);

impl fmt::Display for EntryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let RequestKey {
            creating_key,
            request_id,
        } = &self.0;
        write!(f, "{}-{}", Hex(&creating_key.0), Hex(request_id))
    }
}

impl EntryId {
    /// The ID with this spelling, which is the only one it has.
    pub fn parse(text: &str) -> Option<Self> {
        let (key, id) = text.split_once('-')?;
        Some(Self(RequestKey {
            creating_key: SignerKey(unhex(key)?),
            request_id: unhex(id)?,
        }))
    }
}

/// The names that a file in `journal/` or `rejected/` can have.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Name {
    /// `<ID>.req`
    Entry(EntryId),
    /// `<ID>-<checksum hex>.rej`
    Record(EntryId, [u8; 32]),
    /// `<hex>.cut`
    Cut([u8; 32]),
    /// `<hex>-<cut hex>.cut-<k>`
    Batch([u8; 32], [u8; 32], u32),
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Entry(id) => write!(f, "{id}.req"),
            Self::Record(id, checksum) => write!(f, "{id}-{}.rej", Hex(checksum)),
            Self::Cut(action) => write!(f, "{}.cut", Hex(action)),
            Self::Batch(action, cut, k) => {
                write!(f, "{}-{}.cut-{k}", Hex(action), Hex(cut))
            }
        }
    }
}

impl Name {
    pub(super) fn parse(name: &CStr) -> Option<Self> {
        let text = name.to_str().ok()?;
        let (stem, suffix) = text.split_once('.')?;
        let name = match (suffix, stem.split_once('-')) {
            ("req", _) => Self::Entry(EntryId::parse(stem)?),
            ("rej", _) => {
                let (id, checksum) = stem.rsplit_once('-')?;
                Self::Record(EntryId::parse(id)?, unhex(checksum)?)
            }
            ("cut", None) => Self::Cut(unhex(stem)?),
            (_, Some((action, cut))) => {
                let k = suffix.strip_prefix("cut-")?.parse().ok()?;
                Self::Batch(unhex(action)?, unhex(cut)?, k)
            }
            _ => return None,
        };
        // A number has one spelling, too: no sign and no leading zero.
        (name.to_string() == text).then_some(name)
    }

    pub(super) fn file(&self) -> CString {
        CString::new(self.to_string()).expect("hex and ASCII")
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{command, entry, signed};
    use super::*;

    fn bytes(entry: &Entry) -> Vec<u8> {
        entry.write(Vec::new()).unwrap()
    }

    fn read(bytes: &[u8], key: RequestKey) -> Result<Entry, ReadError> {
        Entry::read(bytes, bytes.len() as u64, key)
    }

    /// The fields of S2 §1.8's table, put together by hand.
    #[test]
    fn an_entry_has_the_bytes_of_the_table() {
        let mut entry = entry(7, command());
        let hex = |entry: &Entry| Hex(&bytes(entry)).to_string();
        let blob = |bytes: &[u8]| format!("{:08x}{}", bytes.len(), Hex(bytes));
        let fields = |entry: &Entry, target: &str, input: &str, created: &str| {
            let head = &entry.head;
            [
                "0001",
                &format!("{:016x}", head.seq),
                &Hex(&head.repo.0).to_string(),
                &blob(b"/store"),
                &blob(b"doc.edit"),
                target,
                input,
                &Hex(&head.key.creating_key.0).to_string(),
                &Hex(&head.key.request_id).to_string(),
                &Hex(&head.digest).to_string(),
                created,
                &blob(&entry.request),
            ]
            .concat()
        };
        let with_checksum = |fields: String| {
            let raw: Vec<u8> = (0..fields.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&fields[at..at + 2], 16).unwrap())
                .collect();
            format!("{fields}{}", Hex(&Sha256::digest(raw)))
        };
        let target = format!("0101{}", blob(&[3; 32]));
        let input = format!("01{}", blob(b"/a%20b"));
        let expected = fields(&entry, &target, &input, "0100000000693c0000");
        assert_eq!(hex(&entry), with_checksum(expected));
        (entry.head.target, entry.head.input, entry.head.created) = (None, None, None);
        let expected = fields(&entry, "00", "00", "00");
        assert_eq!(hex(&entry), with_checksum(expected));
    }

    #[test]
    fn an_entry_reads_back_and_its_head_alone_does_too() {
        for request in [command(), signed()] {
            let entry = entry(u64::MAX, request);
            let bytes = bytes(&entry);
            assert_eq!(read(&bytes, entry.head.key).unwrap(), entry);
            assert_eq!(entry.length().unwrap(), bytes.len());
            let head = Head::read(&mut Fields::new(&bytes[..], bytes.len() as u64)).unwrap();
            assert_eq!(head, entry.head);
        }
    }

    #[test]
    fn a_changed_byte_a_missing_one_and_one_too_many_are_corrupt() {
        let entry = entry(1, signed());
        let bytes = bytes(&entry);
        let corrupt = |bytes: &[u8]| {
            assert!(matches!(
                read(bytes, entry.head.key),
                Err(ReadError::Corrupt)
            ));
        };
        for at in 0..bytes.len() {
            let mut changed = bytes.clone();
            changed[at] ^= 1;
            corrupt(&changed);
            // A length that promises more than the file has is not believed.
            changed[at] = 0xff;
            if changed != bytes {
                corrupt(&changed);
            }
            corrupt(&bytes[..at]);
        }
        corrupt(&[&bytes[..], &[0]].concat());
    }

    /// `bytes` with another checksum, so that only what was changed before is wrong.
    fn sealed(mut bytes: Vec<u8>) -> Vec<u8> {
        bytes.truncate(bytes.len() - 32);
        let checksum = Sha256::digest(&bytes);
        bytes.extend_from_slice(&checksum);
        bytes
    }

    #[test]
    fn an_unknown_version_is_corrupt_although_its_checksum_holds() {
        let entry = entry(1, command());
        let mut bytes = bytes(&entry);
        assert!(read(&sealed(bytes.clone()), entry.head.key).is_ok());
        for version in [0_u16, 2, 0x0100] {
            bytes[..2].copy_from_slice(&version.to_be_bytes());
            let bytes = sealed(bytes.clone());
            assert!(matches!(
                read(&bytes, entry.head.key),
                Err(ReadError::Corrupt)
            ));
            let mut fields = Fields::new(&bytes[..], bytes.len() as u64);
            assert!(matches!(Head::read(&mut fields), Err(ReadError::Corrupt)));
        }
    }

    /// A length over its field's bound ends the reading at once, although the file has as
    /// many bytes. What is read is all zeros after the length.
    #[test]
    fn a_length_over_its_bound_is_never_allocated() {
        struct Counted<'a>(io::Chain<&'a [u8], io::Repeat>, usize);
        impl Read for Counted<'_> {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                let n = self.0.read(out)?;
                self.1 += n;
                Ok(n)
            }
        }
        let entry = entry(1, command());
        let bytes = bytes(&entry);
        let head = &entry.head;
        let instance = 2 + 8 + 32;
        let method = instance + 4 + head.instance.len();
        let target = method + 4 + head.method.len() + 2;
        let input = target + 4 + 32 + 1;
        let request = bytes.len() - 32 - entry.request.len() - 4;
        for (at, most) in [
            (instance, most::INSTANCE),
            (method, most::METHOD),
            (target, most::TARGET),
            (input, most::INPUT),
            (request, most::REQUEST),
        ] {
            let length = u32::try_from(most + 1).unwrap().to_be_bytes();
            let start = [&bytes[..at], &length].concat();
            let mut from = Counted(start.chain(io::repeat(0)), 0);
            let result = Entry::read(&mut from, u64::from(u32::MAX), head.key);
            assert!(matches!(result, Err(ReadError::Corrupt)), "{at}");
            assert_eq!(from.1, start.len(), "nothing after the length is read");
        }
        let mut long = entry.clone();
        assert!(long.within_bounds());
        let hosts = deve_protocol::limits::HostLimits::default();
        assert_eq!(most::REQUEST, u64::from(hosts.wire.request_bytes));
        long.head.method = "m".repeat(most::METHOD as usize + 1);
        assert!(!long.within_bounds());
    }

    /// Each is whole and its checksum holds, so only the check named finds it.
    #[test]
    fn a_whole_entry_with_the_wrong_identity_is_corrupt() {
        let good = entry(1, command());
        let key = good.head.key;
        let corrupt = |entry: Entry, key| {
            let result = read(&bytes(&entry), key);
            assert!(matches!(result, Err(ReadError::Corrupt)), "{result:?}");
        };
        let mut name = key;
        name.request_id[0] ^= 1;
        corrupt(good.clone(), name);
        let mut other_id = good.clone();
        other_id.head.key.request_id[15] ^= 1;
        corrupt(other_id, key);
        let mut other_key = good.clone();
        other_key.head.key.creating_key.0[0] ^= 1;
        corrupt(other_key, key);
        let mut digest = good.clone();
        digest.head.digest[0] ^= 1;
        corrupt(digest, key);
        let mut repo = good.clone();
        repo.head.repo.0[0] ^= 1;
        corrupt(repo, key);
        for request in [vec![], good.request[1..].to_vec(), {
            let mut request = good.request.clone();
            request.push(0);
            request
        }] {
            let mut entry = good.clone();
            entry.head.digest = request_digest(&request);
            entry.request = request;
            corrupt(entry, key);
        }
    }

    /// The host refuses it for its field, but it is what was made, and not damaged.
    #[test]
    fn a_request_beyond_a_field_bound_is_not_corrupt() {
        use deve_model::{ActorId, NodeId, request::Command};
        let good = entry(1, command());
        let long = "n".repeat(4096);
        let request = RequestV1::command(
            good.head.repo,
            ActorId([4; 32]),
            Command::TreeRename {
                node: NodeId::ROOT,
                base: super::super::fixtures::base(),
                name: &long,
            },
        )
        .unwrap();
        let mut entry = good;
        entry.head.digest = request.digest();
        entry.request = request.encode();
        let bytes = bytes(&entry);
        assert_eq!(read(&bytes, entry.head.key).unwrap(), entry);
    }

    #[test]
    fn names_have_one_spelling() {
        let id = EntryId(entry(1, command()).head.key);
        let names = [
            Name::Entry(id),
            Name::Record(id, [0xab; 32]),
            Name::Cut([1; 32]),
            Name::Batch([1; 32], [2; 32], 1),
            Name::Batch([1; 32], [2; 32], u32::MAX),
        ];
        for name in names {
            assert_eq!(Name::parse(&name.file()), Some(name));
            let text = name.to_string();
            assert_eq!(
                Name::parse(&CString::new(text.to_uppercase()).unwrap()),
                None
            );
            for bad in [
                format!(".{text}"),
                format!("{text}x"),
                format!("0{text}"),
                text.replace('.', ".."),
            ] {
                assert_eq!(Name::parse(&CString::new(bad).unwrap()), None);
            }
        }
        assert_eq!(names[1].to_string().len(), 166, "the longest name");
        let batch = Name::Batch([1; 32], [2; 32], 1).to_string();
        for number in ["01", "+1", "", "4294967296"] {
            let name = batch.replace("cut-1", &format!("cut-{number}"));
            assert_eq!(Name::parse(&CString::new(name).unwrap()), None);
        }
        for text in ["", ".", "a.req", ".0123456789abcdef.tmp", "\u{e9}.cut"] {
            assert_eq!(Name::parse(&CString::new(text).unwrap()), None);
        }
        assert_eq!(EntryId::parse(&id.to_string()), Some(id));
        assert_eq!(EntryId::parse(&format!("{id}.req")), None);
    }
}
