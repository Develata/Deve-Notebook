//! Device-local primary data for the Markdown folder. The layout, including
//! the examples exercised by the codec tests, is in docs/work/3-publish.md.
//! No path here is used to find an op or a node in the ledger.

mod codec;
mod forget;
mod tables;
#[cfg(feature = "testkit")]
pub(in crate::store) use codec::TABLES;
pub use forget::Inventory;
#[cfg(feature = "testkit")]
pub(in crate::store) use tables::raw_change;
pub use tables::{Changes, View};

/// A folder value and its associated, fixed-width key.
pub trait Row: codec::Stored {}

use deve_model::{ActorId, DocId, Frontier, IntentKey, NodeId};

/// Random folder ID or private file name, with no path syntax.
pub type Token = [u8; 16];

/// A single spelling in a particular parent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Place {
    /// Directory node.
    pub parent: NodeId,
    /// Name in this parent.
    pub name: String,
}

/// Native timestamps can precede the epoch.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Time {
    /// Whole Unix seconds, rounded down.
    pub seconds: i64,
    /// Fraction within the second.
    pub nanos: u32,
}

/// Identity on the folder's own volume.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileId {
    /// Device-local inode.
    pub inode: u64,
    /// Absent if unavailable.
    pub birth: Option<Time>,
}

/// A hint that a file still has the contents we read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Attributes {
    /// Size in bytes.
    pub size: u64,
    /// Last modification.
    pub modified: Time,
    /// Last status change.
    pub changed: Time,
}

/// Byte equality, also for data that is not text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Fingerprint {
    /// SHA-256.
    pub hash: [u8; 32],
    /// Byte count.
    pub len: u64,
}

impl Fingerprint {
    /// Fingerprint a bounded stream without allocating a second copy of a
    /// document already held in memory. The caller checks file stability.
    pub fn stream(mut input: impl std::io::Read) -> std::io::Result<Self> {
        use sha2::{Digest, Sha256};
        let mut digest = Sha256::new();
        let len = std::io::copy(&mut input, &mut digest)?;
        Ok(Self {
            hash: digest.finalize().into(),
            len,
        })
    }

    /// Hash without any encoding or line-ending conversion.
    pub fn of(bytes: &[u8]) -> Self {
        use sha2::{Digest, Sha256};
        Self {
            hash: Sha256::digest(bytes).into(),
            len: bytes.len() as u64,
        }
    }
}

/// A version on the branch fixed by its enclosing row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Version {
    /// Operation heads.
    pub heads: Frontier,
    /// Text of those heads.
    pub text: Fingerprint,
}

/// One version actually held at the document path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Visit {
    /// Version on MAIN, possibly behind its current heads.
    pub version: Version,
    /// True for a save, false for a publish.
    pub save: bool,
}

/// Old files remember the history as it was at displacement.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct History {
    /// Oldest dropped version, once the list overflows.
    pub witness: Option<Visit>,
    /// Oldest first. The last entry names N.
    pub visits: Vec<Visit>,
}

/// The result of the filesystem trial.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Strategy {
    /// Atomic swap.
    Exchange = 1,
    /// Two exclusive renames with a durable gap.
    TwoRenames,
    /// Reserved for Windows.
    ReplaceFile,
}

/// A halt applies to the whole folder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Halt {
    /// Lost or changed root or binding.
    Folder = 1,
    /// The disappearance threshold was reached.
    ManyMissing,
    /// A scan exceeds the transaction limit.
    ManyNames,
    /// Run mismatch.
    Restored,
    /// Someone else wrote a reserved name.
    Occupied,
}

/// A durable answer survives an interrupted scan.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Answer {
    /// No answer pending.
    #[default]
    None = 0,
    /// Resume from the files.
    Files,
    /// Restore from the notebook.
    Notebook,
}

/// One row per attached or detached folder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Folder {
    /// At most one row is attached.
    pub attached: bool,
    /// Absolute native path.
    pub path: Vec<u8>,
    /// Directory at attach or explicit move.
    pub root: FileId,
    /// How to replace a file.
    pub strategy: Strategy,
    /// Open-descriptor and mapping probe succeeded.
    pub can_ask: bool,
    /// Identities survived both renames.
    pub identity: bool,
    /// External editor actor of the local device.
    pub author: ActorId,
    /// Durable stop, if any.
    pub halt: Option<Halt>,
    /// Scan still to be completed.
    pub answer: Answer,
    /// Last run found on disk.
    pub run: Token,
    /// Also valid between the two transactions of startup.
    pub next: Option<Token>,
}

/// Why a document cannot take its saved bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PauseCode {
    /// Ill-formed text.
    NotUtf8 = 1,
    /// Exceeds the single-copy limit.
    FileTooLarge,
    /// Aggregate limit reached.
    KeptFull,
    /// Too many ops or line-ending changes.
    TooManyChanges,
    /// Too many heads in the base.
    BaseNotRepresentable,
    /// The transaction would hold.
    CapacityExceeded,
}

/// A paused document cannot be published over.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Pause {
    /// Why the document stopped.
    pub code: PauseCode,
    /// An old file needs explicit resumption.
    pub old: bool,
    /// Which bytes were kept, if any.
    pub copied: Option<Fingerprint>,
    /// Unix milliseconds.
    pub since: Option<u64>,
}

/// Fields specific to a document.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Document {
    /// Known choices for a save's base.
    pub history: History,
    /// Actual last bytes. May differ from N after a candidate.
    pub observed: Fingerprint,
    /// Absent when the file still needs to be read.
    pub read: Option<Attributes>,
    /// Trouble at P or in a displaced file.
    pub pause: Option<Pause>,
    /// Unix milliseconds of last publication, for pacing.
    pub published: Option<u64>,
}

/// Record of a node in a particular folder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Record {
    /// Current spelling on disk.
    pub at: Place,
    /// Ledger place for which the spelling was selected.
    pub chosen_for: Option<Place>,
    /// Identity at the last look.
    pub file: FileId,
    /// Only a deletion by a scan is reversible by a scan.
    pub gone: bool,
    /// First absence in the current sequence, in Unix milliseconds.
    pub missing: Option<u64>,
    /// Beginning of presence for the ten-minute comparison.
    pub present: Option<u64>,
    /// When a scan put it into the trash.
    pub trashed: Option<u64>,
    /// Pending decision on this document.
    pub answer: Answer,
    /// Absent for a directory.
    pub doc: Option<Box<Document>>,
}

/// A name chosen before entering the filesystem.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Destination {
    /// New path component and parent.
    pub at: Place,
    /// Ledger place when the job was decided.
    pub chosen_for: Place,
}

/// A durable intention, completed or reconciled by the next scan.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Publish {
    /// Stage is durable. Its name moves from new/ to old/.
    Write {
        /// Target in the tree.
        to: Destination,
        /// Staged name.
        stage: Token,
        /// Extra name for the two-rename strategy.
        old: Option<Token>,
        /// Identity for an interrupted swap.
        file: FileId,
        /// Version we wrote, even if MAIN moves.
        version: Version,
    },
    /// A move, optionally through old/.
    Rename {
        /// Target in the tree.
        to: Destination,
        /// Intermediate name for a cycle.
        via: Option<Token>,
    },
    /// Move a document into old/.
    Remove(Token),
    /// Try to remove a directory if empty.
    RemoveDir,
}

/// Only this row can authorize retirement of a displaced file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Old {
    /// The owning document.
    pub doc: DocId,
    /// What the writer could have read.
    pub history: History,
    /// A whole text already accounted for.
    pub expected: Fingerprint,
    /// The other possible text after an interruption.
    pub also: Option<Fingerprint>,
    /// Displacement time in Unix milliseconds.
    pub since: Option<u64>,
}

/// One proposal per uncertain save.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Candidate {
    /// The owning document.
    pub doc: DocId,
    /// N at save time.
    pub base: Frontier,
    /// Version on the proposal branch.
    pub version: Version,
    /// What prevented entry on MAIN.
    pub reason: Reason,
    /// Unix milliseconds.
    pub time: Option<u64>,
}

/// Why a save was asked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    /// Different possible edits.
    NoSingleBase = 1,
    /// A concurrent change mattered.
    Conflict,
    /// Sliding changes the result.
    AmbiguousSlide,
    /// Would duplicate an insertion.
    StandsTwice,
    /// Beyond the retained visits.
    OldVersionUnknown,
    /// Apparently incomplete write.
    CutShort,
    /// Comparison budget exhausted.
    TooMuchWork,
    /// The user chose the notebook.
    Restored,
}

/// Reason for a mark.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// Content retained in the merge.
    Kept = 1,
    /// Removed content from a publish.
    TakenBack,
    /// Removed content from another save.
    SavedOver,
    /// Changed range also touched on MAIN.
    Overlap,
    /// Possibly different file after a rename.
    OtherFile,
}

/// A local note about an edit or a pairing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Mark {
    /// What should be reviewed.
    pub kind: Kind,
    /// Identifies the save's op chain.
    pub intent: Option<IntentKey>,
    /// Version containing the text to display.
    pub heads: Frontier,
    /// Half-open scalar range.
    pub range: std::ops::Range<u64>,
}

/// Exact bytes, including invalid UTF-8.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Kept(pub Vec<u8>);

/// A decision made on the writer's cut.
pub enum Write<P, T> {
    /// Drop any prepared changes, e.g. on a stale read.
    Skip(T),
    /// Only local data changes. No request, commit number or delivery.
    Rows(T),
    /// Admit all the frames in the same commit as the local changes.
    Entry {
        /// A host-signed plan built on this cut.
        plan: P,
        /// Remaining byte budget after reserving space for indexes.
        frame_budget: u64,
        /// The result on success.
        value: T,
    },
}

/// The outcome of a folder job. Only Done can have changed anything.
#[derive(Debug)]
pub enum Outcome<T> {
    /// A completed decision, with first admissions (including wakeups).
    Done(T, Option<crate::store::CommitInfo>),
    /// Failed before invoking the signer.
    NoSpace,
    /// No partial entry is kept.
    SignerFailed(crate::store::DeviceSignError),
    /// Judgment of a planned frame, e.g. CapacityExceeded.
    Rejected(String),
}
