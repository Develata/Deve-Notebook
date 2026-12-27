//! The cut file of `revoke device --batch` and the records of its batches (S2 §6.2).
//!
//! The cut file is the action. It is there from before the first batch is sent until the
//! action ends, and its lock is held by the one run that continues it.

use super::{
    Folder, Journal,
    files::{self, Opened, Publication},
    format::{Fields, Hashed, Name, ReadError, most},
};
use crate::key_file::in_time;
use deve_local::{key_file::Refused, state::StateError};
use deve_model::{Frontier, IntentId, OpId, RepoId, RevocationReason, SignerKey};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, BufReader, BufWriter, Read, Write},
    path::PathBuf,
    time::Instant,
};

fn checkpoint(_stage: &str) {
    #[cfg(test)]
    crate::test_support::checkpoint(_stage);
    #[cfg(feature = "testkit")]
    crate::steps::reached(_stage);
}

/// Why a run cannot begin or continue an action.
#[derive(Debug, thiserror::Error)]
pub enum CutError {
    /// Another run continues it.
    #[error("RequestInFlight: {}", path.display())]
    InFlight {
        /// The cut file.
        path: PathBuf,
    },
    /// The file is damaged or of another action, or a batch record is missing.
    #[error("JournalCorrupt: {}", path.display())]
    Corrupt {
        /// The file.
        path: PathBuf,
    },
    /// The time ran out before the file had its name.
    #[error("the time ran out")]
    Deadline,
    /// A file or a directory could not be used.
    #[error(transparent)]
    State(#[from] StateError),
}

/// What a device revocation in batches keeps of its beginning.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Cut {
    /// The repository.
    pub repo: RepoId,
    /// The store's path.
    pub instance: Vec<u8>,
    /// The device whose grants are revoked.
    pub device: SignerKey,
    /// The key under which every batch is sent.
    pub creating_key: SignerKey,
    /// The governance heads at which the grants to revoke are read.
    pub heads: Frontier,
    /// The action's intent.
    pub intent: IntentId,
    /// The reason.
    pub reason: RevocationReason,
}

/// What is kept of a batch from before it is sent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Batch {
    /// Its request ID.
    pub request_id: [u8; 16],
    /// Its request's digest.
    pub digest: [u8; 32],
    /// The grants it revokes, in order.
    pub grants: Vec<OpId>,
    /// The last revocation of the batch before it, on which it chains.
    pub start: Option<OpId>,
    /// Its own last revocation.
    pub end: OpId,
}

/// S1's codes.
const REASONS: [(u8, RevocationReason); 2] = [
    (0x01, RevocationReason::Revoked),
    (0x02, RevocationReason::LeaseExpired),
];

/// The hex of a cut file's name, as bytes (P7, "Encodings").
fn action(repo: RepoId, instance: &[u8], device: SignerKey) -> [u8; 32] {
    let hash = Sha256::new()
        .chain_update(repo.0)
        .chain_update(instance)
        .chain_update(device.0);
    hash.finalize().into()
}

fn ops<R: Read>(fields: &mut Fields<R>) -> Result<Vec<OpId>, ReadError> {
    let count = fields.length(32, most::OPS)?;
    (0..count).map(|_| Ok(OpId(fields.fixed()?))).collect()
}

impl Cut {
    fn write<W: Write>(&self, out: W) -> io::Result<(W, [u8; 32])> {
        let mut out = Hashed::new(out);
        out.version()?;
        out.write_all(&self.repo.0)?;
        out.blob(&self.instance)?;
        out.write_all(&self.device.0)?;
        out.write_all(&self.creating_key.0)?;
        out.length(self.heads.len())?;
        for head in self.heads.iter() {
            out.write_all(&head.0)?;
        }
        out.write_all(&self.intent.0)?;
        let code = REASONS.iter().find(|(_, reason)| *reason == self.reason);
        out.write_all(&[code.expect("every reason has a code").0])?;
        out.finish()
    }

    fn read(from: impl Read, length: u64) -> Result<(Self, [u8; 32]), ReadError> {
        let mut fields = Fields::new(from, length);
        fields.version()?;
        let repo = RepoId(fields.fixed()?);
        let instance = fields.blob(most::INSTANCE)?;
        let device = SignerKey(fields.fixed()?);
        let creating_key = SignerKey(fields.fixed()?);
        let heads = ops(&mut fields)?;
        if !heads.is_sorted_by(|a, b| a < b) {
            return Err(ReadError::Corrupt);
        }
        let intent = IntentId(fields.fixed()?);
        let [code] = fields.fixed()?;
        let reason = REASONS.into_iter().find(|&(of, _)| of == code);
        let cut = Self {
            repo,
            instance,
            device,
            creating_key,
            heads: heads.into_iter().collect(),
            intent,
            reason: reason.ok_or(ReadError::Corrupt)?.1,
        };
        Ok((cut, fields.finish()?))
    }
}

impl Batch {
    fn write<W: Write>(&self, k: u32, out: W) -> io::Result<W> {
        let mut out = Hashed::new(out);
        out.version()?;
        out.write_all(&k.to_be_bytes())?;
        out.write_all(&self.request_id)?;
        out.write_all(&self.digest)?;
        out.length(self.grants.len())?;
        for grant in &self.grants {
            out.write_all(&grant.0)?;
        }
        out.option(self.start, |out, start| out.write_all(&start.0))?;
        out.write_all(&self.end.0)?;
        Ok(out.finish()?.0)
    }

    fn read(from: impl Read, length: u64, k: u32) -> Result<Self, ReadError> {
        let mut fields = Fields::new(from, length);
        fields.version()?;
        if u32::from_be_bytes(fields.fixed()?) != k {
            return Err(ReadError::Corrupt);
        }
        let batch = Self {
            request_id: fields.fixed()?,
            digest: fields.fixed()?,
            grants: ops(&mut fields)?,
            start: fields.option(|fields| Ok(OpId(fields.fixed()?)))?,
            end: OpId(fields.fixed()?),
        };
        fields.finish()?;
        Ok(batch)
    }
}

/// The one run that continues an action. Dropping it releases the cut file's lock and
/// leaves the action to be resumed.
#[derive(Debug)]
pub struct CutRun {
    /// The directory in which it holds the lock. Every record goes there.
    folder: Folder,
    cut: Cut,
    action: [u8; 32],
    checksum: [u8; 32],
    batches: Vec<Batch>,
    _lock: Opened,
}

impl Journal<'_> {
    /// Begin an action: publish its cut file, and hold its lock. It is not published any
    /// more once the time is over.
    pub fn begin_cut(&self, cut: Cut, until: Option<Instant>) -> Result<CutRun, CutError> {
        let action = action(cut.repo, &cut.instance, cut.device);
        let name = Name::Cut(action);
        let write = || -> io::Result<_> {
            let out = BufWriter::new(Publication::create(&self.entries.directory)?);
            let (out, checksum) = cut.write(out)?;
            let mut publication = out.into_inner()?;
            publication.sync()?;
            in_time(until)?;
            Ok((publication.link(&name.file())?, checksum))
        };
        let (lock, checksum) = write().map_err(|error| match error.kind() {
            // Another run began the same action since this one looked for it.
            io::ErrorKind::AlreadyExists => CutError::InFlight {
                path: self.entries.at(&name),
            },
            _ => unpublished(&self.entries, &name, error),
        })?;
        checkpoint("cut-linked");
        self.entries.sync()?;
        checkpoint("cut-synced");
        let run = CutRun {
            folder: self.entries.again()?,
            cut,
            action,
            checksum,
            batches: Vec::new(),
            _lock: lock,
        };
        // It has none yet, so whatever is there is another's that ended.
        run.remove_batches(|_| true)?;
        Ok(run)
    }

    /// Continue the action of this device at this instance, or `None` if there is none.
    /// `reason` is this invocation's, which must be the action's.
    pub fn resume_cut(
        &self,
        repo: RepoId,
        instance: &[u8],
        device: SignerKey,
        reason: RevocationReason,
    ) -> Result<Option<CutRun>, CutError> {
        let action = action(repo, instance, device);
        let name = Name::Cut(action);
        let folder = self.entries.again()?;
        let path = || folder.at(&name);
        let opened = files::open_to_lock(&folder.directory, &name.file());
        let Some(file) = opened.map_err(unread(&folder, &name))? else {
            return Ok(None);
        };
        if !files::try_lock(&file).map_err(folder.failed(&name))? {
            return Err(CutError::InFlight { path: path() });
        }
        let there = files::leads_to(&folder.directory, &name.file(), &file);
        if !there.map_err(folder.failed(&name))? {
            // Its run ended the action meanwhile.
            return Ok(None);
        }
        // Whoever published it may have died before this.
        folder.sync()?;
        let (cut, checksum) = checked(&folder, &name, &file, |from, length| {
            Cut::read(from, length)
        })?;
        if cut.repo != repo
            || cut.instance != instance
            || cut.device != device
            || cut.reason != reason
        {
            return Err(CutError::Corrupt { path: path() });
        }
        let mut run = CutRun {
            folder,
            cut,
            action,
            checksum,
            batches: Vec::new(),
            _lock: file,
        };
        run.remove_batches(|cut| cut != checksum)?;
        run.read_batches()?;
        Ok(Some(run))
    }
}

fn checked<T>(
    folder: &Folder,
    name: &Name,
    file: &File,
    read: impl FnOnce(BufReader<&File>, u64) -> Result<T, ReadError>,
) -> Result<T, CutError> {
    let length = file.metadata().map_err(folder.failed(name))?.len();
    read(BufReader::new(file), length).map_err(unread(folder, name))
}

fn unread(folder: &Folder, name: &Name) -> impl FnOnce(ReadError) -> CutError {
    move |error| match error {
        ReadError::Corrupt => CutError::Corrupt {
            path: folder.at(name),
        },
        ReadError::Io(error) => folder.unread(name, error).into(),
    }
}

/// Why a file did not get its name.
fn unpublished(folder: &Folder, name: &Name, error: io::Error) -> CutError {
    match Refused::of(&error) {
        Some(Refused::Time) => CutError::Deadline,
        _ => folder.failed(name)(error).into(),
    }
}

impl CutRun {
    /// The action.
    pub fn cut(&self) -> &Cut {
        &self.cut
    }

    /// Its recorded batches, in order.
    pub fn batches(&self) -> &[Batch] {
        &self.batches
    }

    /// The cut file. Whoever removes it ends the action by hand.
    pub fn path(&self) -> PathBuf {
        self.folder.at(&Name::Cut(self.action))
    }

    fn name(&self, k: u32) -> Name {
        Name::Batch(self.action, self.checksum, k)
    }

    /// Whether a batch goes on where the last one ended. The first has no start: it chains
    /// on the cut's heads.
    fn follows(&self, batch: &Batch) -> bool {
        batch.start == self.batches.last().map(|last| last.end)
    }

    /// Record the next batch, before it is sent.
    ///
    /// It is not recorded any more once the time is over.
    ///
    /// # Panics
    /// If it does not start where the last one ended. Nobody could resume the action then.
    pub fn record(&mut self, batch: Batch, until: Option<Instant>) -> Result<(), CutError> {
        assert!(self.follows(&batch), "not the next batch");
        let folder = &self.folder;
        let k = u32::try_from(self.batches.len() + 1).expect("each batch revokes a grant");
        let name = self.name(k);
        let write = || -> io::Result<_> {
            let out = BufWriter::new(Publication::create(&folder.directory)?);
            let mut publication = batch.write(k, out)?.into_inner()?;
            publication.sync()?;
            in_time(until)?;
            publication.link(&name.file())
        };
        write().map_err(|error| unpublished(folder, &name, error))?;
        checkpoint("batch-linked");
        folder.sync()?;
        checkpoint("batch-synced");
        self.batches.push(batch);
        Ok(())
    }

    /// End the action, after its last batch or a rejected one. The cut file goes first:
    /// a record without it is a leftover, never a state to resume.
    pub fn end(self) -> Result<(), CutError> {
        let (folder, name) = (&self.folder, Name::Cut(self.action));
        files::unlink(&folder.directory, &name.file()).map_err(folder.failed(&name))?;
        checkpoint("cut-removed");
        folder.sync()?;
        checkpoint("cut-gone");
        // By now another run may have begun a new action, whose records these are not.
        self.remove_batches(|cut| cut == self.checksum)
    }

    /// The names of the action's batch records that `which` picks by their cut.
    fn records(&self, which: impl Fn([u8; 32]) -> bool) -> Result<Vec<Name>, StateError> {
        let names = self.folder.names()?;
        let ours = |name: &Name| matches!(*name, Name::Batch(action, cut, _) if action == self.action && which(cut));
        Ok(names
            .iter()
            .filter_map(|name| Name::parse(name))
            .filter(ours)
            .collect())
    }

    fn remove_batches(&self, which: impl Fn([u8; 32]) -> bool) -> Result<(), CutError> {
        let folder = &self.folder;
        for name in self.records(which)? {
            files::unlink(&folder.directory, &name.file()).map_err(folder.failed(&name))?;
            checkpoint("batch-removed");
        }
        Ok(())
    }

    fn read_batches(&mut self) -> Result<(), CutError> {
        let count = self.records(|cut| cut == self.checksum)?.len();
        let count = u32::try_from(count).expect("their numbers are distinct");
        // As many records as there are, numbered from 1, leave no gap.
        for k in 1..=count {
            let name = self.name(k);
            let folder = &self.folder;
            let corrupt = || CutError::Corrupt {
                path: folder.at(&name),
            };
            let file = files::open(&folder.directory, &name.file());
            let file = file.map_err(unread(folder, &name))?.ok_or_else(corrupt)?;
            let batch = checked(folder, &name, &file, |from, length| {
                Batch::read(from, length, k)
            })?;
            if !self.follows(&batch) {
                return Err(corrupt());
            }
            self.batches.push(batch);
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::super::{
        fixtures::{KEY, REPO, STORE, Setup, id},
        format::Hex,
    };
    use super::*;
    use crate::test_support::{
        self, forget_synced, is_durably_gone, killed_at_every_checkpoint, observed, worker,
    };
    use std::{fs, path::Path};

    const DEVICE: SignerKey = SignerKey([8; 32]);
    const REASON: RevocationReason = RevocationReason::LeaseExpired;

    fn cut() -> Cut {
        Cut {
            repo: REPO,
            instance: STORE.to_vec(),
            device: DEVICE,
            creating_key: KEY,
            heads: [OpId([3; 32]), OpId([4; 32])].into(),
            intent: IntentId([5; 16]),
            reason: REASON,
        }
    }

    fn batch(k: u8) -> Batch {
        Batch {
            request_id: id(k).0.request_id,
            digest: [k; 32],
            grants: vec![OpId([k; 32]), OpId([k + 100; 32])],
            start: (k > 1).then(|| OpId([k + 199; 32])),
            end: OpId([k + 200; 32]),
        }
    }

    fn resume(journal: &Journal<'_>) -> Result<Option<CutRun>, CutError> {
        journal.resume_cut(REPO, STORE, DEVICE, REASON)
    }

    fn is_durable(setup: &Setup, name: &str, wrote: bool) -> bool {
        let path = setup.root.path("journal").join(name);
        test_support::is_durable(&setup.path, &path, wrote)
    }

    fn cut_name(cut: &Cut) -> String {
        let hash = Sha256::digest([&cut.repo.0[..], &cut.instance, &cut.device.0].concat());
        format!("{}.cut", Hex(&hash))
    }

    #[test]
    fn the_files_have_the_bytes_of_the_table() {
        let setup = Setup::new();
        let journal = setup.journal();
        let mut run = journal.begin_cut(cut(), None).unwrap();
        run.record(batch(1), None).unwrap();
        run.record(batch(2), None).unwrap();
        let sealed = |fields: Vec<u8>| {
            let checksum = Sha256::digest(&fields);
            (
                [&fields[..], &checksum].concat(),
                Hex(&checksum).to_string(),
            )
        };
        let (expected, cut_hex) = sealed(
            [
                &[0, 1][..],
                &REPO.0,
                &[0, 0, 0, 6],
                b"/store",
                &DEVICE.0,
                &KEY.0,
                &[0, 0, 0, 2],
                &[3; 32],
                &[4; 32],
                &[5; 16],
                &[2],
            ]
            .concat(),
        );
        let name = cut_name(&cut());
        let read = |name: &str| fs::read(setup.root.path("journal").join(name)).unwrap();
        assert_eq!(read(&name), expected);
        let stem = name.strip_suffix(".cut").unwrap();
        let record = |k: u8, start: &[u8]| {
            let fields = [
                &[0, 1, 0, 0, 0, k][..],
                &[k; 16],
                &[k; 32],
                &[0, 0, 0, 2],
                &[k; 32],
                &[k + 100; 32],
                start,
                &[k + 200; 32],
            ];
            sealed(fields.concat()).0
        };
        let first = format!("{stem}-{cut_hex}.cut-1");
        let second = format!("{stem}-{cut_hex}.cut-2");
        assert_eq!(read(&first), record(1, &[0]));
        assert_eq!(read(&second), record(2, &[&[1][..], &[201; 32]].concat()));
        assert_eq!(setup.files("journal"), [first, second, name]);
    }

    #[test]
    fn one_run_continues_an_action() {
        let setup = Setup::new();
        let journal = setup.journal();
        assert!(resume(&journal).unwrap().is_none());
        let mut run = journal.begin_cut(cut(), None).unwrap();
        for k in 1..=12 {
            run.record(batch(k), None).unwrap();
        }
        let in_flight = |result: Result<(), CutError>| {
            assert!(
                matches!(result, Err(CutError::InFlight { .. })),
                "{result:?}"
            );
        };
        in_flight(resume(&journal).map(drop));
        in_flight(journal.begin_cut(cut(), None).map(drop));
        drop(run);
        let run = resume(&journal).unwrap().unwrap();
        assert_eq!(run.cut(), &cut());
        let batches: Vec<_> = (1..=12).map(batch).collect();
        assert_eq!(run.batches(), batches, "in the order of their numbers");
        in_flight(resume(&journal).map(drop));
        run.end().unwrap();
        assert_eq!(setup.files("journal"), [""; 0]);
        assert!(resume(&journal).unwrap().is_none());
    }

    /// D116: neither file gets its name once the time is over, and nothing of it stays.
    #[test]
    fn nothing_is_recorded_after_the_time() {
        let setup = Setup::new();
        let journal = setup.journal();
        let over = Some(Instant::now());
        let begun = journal.begin_cut(cut(), over).map(drop);
        assert!(matches!(begun, Err(CutError::Deadline)), "{begun:?}");
        assert_eq!(setup.files("journal"), [""; 0]);

        let mut run = journal.begin_cut(cut(), None).unwrap();
        let recorded = run.record(batch(1), over);
        assert!(matches!(recorded, Err(CutError::Deadline)), "{recorded:?}");
        assert_eq!(setup.files("journal"), [cut_name(&cut())]);
        assert!(run.batches().is_empty());
        run.record(batch(1), None).unwrap();
    }

    /// Each file is durable before its action goes on, and the cut file's end before the
    /// first record goes.
    #[test]
    fn every_step_of_an_action_is_durable() {
        let setup = Setup::new();
        let journal = setup.journal();
        let mut run = journal.begin_cut(cut(), None).unwrap();
        assert!(is_durable(&setup, &cut_name(&cut()), true));
        run.record(batch(1), None).unwrap();
        let record = setup.files("journal")[0].clone();
        assert!(record.ends_with(".cut-1") && is_durable(&setup, &record, true));
        drop(run);

        forget_synced();
        let root = deve_local::state::StateRoot::open(&setup.path.join("root")).unwrap();
        let journal = Journal::open(&root).unwrap();
        let run = resume(&journal).unwrap().unwrap();
        assert!(is_durable(&setup, &cut_name(&cut()), false), "resumed");
        let path = setup.root.path("journal").join(cut_name(&cut()));
        let ends = move |stage: &str| {
            if stage == "batch-removed" {
                assert!(is_durably_gone(&path));
            }
        };
        observed(ends, || run.end()).unwrap();
        assert_eq!(setup.files("journal"), [""; 0]);
    }

    /// Once the cut file is gone, a new action of the device can begin beside its end.
    #[test]
    fn an_ending_action_leaves_the_next_one_alone() {
        for at in ["cut-removed", "cut-gone"] {
            let setup = Setup::new();
            let journal = setup.journal();
            let mut run = journal.begin_cut(cut(), None).unwrap();
            run.record(batch(1), None).unwrap();
            let next = Cut {
                intent: IntentId([6; 16]),
                ..cut()
            };
            // Its first batch chains on nothing.
            let first = Batch {
                start: None,
                ..batch(3)
            };
            let (scratch, new) = (setup.path.clone(), next.clone());
            let new_batch = first.clone();
            let begins = move |stage: &str| {
                if stage == at {
                    let setup = Setup::at(&scratch);
                    let journal = setup.journal();
                    let mut run = journal.begin_cut(new.clone(), None).unwrap();
                    run.record(new_batch.clone(), None).unwrap();
                }
            };
            observed(begins, || run.end()).unwrap();
            let run = resume(&journal).unwrap().unwrap();
            assert_eq!((run.cut(), run.batches()), (&next, &[first][..]), "{at}");
        }
    }

    #[test]
    fn a_run_removes_the_records_of_ended_actions_and_no_others() {
        let setup = Setup::new();
        let journal = setup.journal();
        let stem = cut_name(&cut());
        let stem = stem.strip_suffix(".cut").unwrap();
        let old = format!("{stem}-{}.cut-1", "ab".repeat(32));
        let others = format!("{0}-{0}.cut-1", "ab".repeat(32));
        let write = |name: &str| fs::write(setup.root.path("journal").join(name), []).unwrap();
        write(&old);
        write(&others);
        let mut run = journal.begin_cut(cut(), None).unwrap();
        run.record(batch(1), None).unwrap();
        assert!(!setup.files("journal").contains(&old));
        drop(run);
        write(&old);
        let run = resume(&journal).unwrap().unwrap();
        assert_eq!(run.batches(), [batch(1)]);
        assert!(!setup.files("journal").contains(&old));
        run.end().unwrap();
        assert_eq!(setup.files("journal"), [others]);
    }

    #[test]
    fn a_damaged_or_foreign_file_is_refused() {
        let setup = Setup::new();
        let journal = setup.journal();
        let path = |name: &str| setup.root.path("journal").join(name);
        let mut run = journal.begin_cut(cut(), None).unwrap();
        for k in 1..=3 {
            run.record(batch(k), None).unwrap();
        }
        drop(run);
        let corrupt = |name: &str| match resume(&journal) {
            Err(CutError::Corrupt { path: at }) => assert_eq!(at, path(name)),
            other => panic!("{name}: {other:?}"),
        };
        let files = setup.files("journal");
        let [first, second, _, cut_file] = &files[..] else {
            panic!("{files:?}")
        };
        for name in [cut_file, first] {
            let bytes = fs::read(path(name)).unwrap();
            for at in 0..bytes.len() {
                let mut changed = bytes.clone();
                changed[at] ^= 1;
                fs::write(path(name), changed).unwrap();
                // With another checksum the records are another cut's. They stay.
                corrupt(name);
            }
            fs::write(path(name), &bytes[1..]).unwrap();
            corrupt(name);
            fs::write(path(name), bytes).unwrap();
        }
        assert_eq!(resume(&journal).unwrap().unwrap().batches().len(), 3);

        // Another reason, and the file of another action under this one's name.
        let other = journal.resume_cut(REPO, STORE, DEVICE, RevocationReason::Revoked);
        assert!(matches!(other, Err(CutError::Corrupt { .. })));
        let bytes = fs::read(path(second)).unwrap();
        fs::write(path(second), fs::read(path(first)).unwrap()).unwrap();
        corrupt(second);
        fs::write(path(second), bytes).unwrap();
        let moved = Cut {
            instance: b"/moved".to_vec(),
            ..cut()
        };
        let own = journal.begin_cut(moved.clone(), None).unwrap();
        assert_eq!(resume(&journal).unwrap().unwrap().cut(), &cut());
        drop(own);
        let bytes = fs::read(path(cut_file)).unwrap();
        fs::copy(path(&cut_name(&moved)), path(cut_file)).unwrap();
        corrupt(cut_file);
        fs::write(path(cut_file), bytes).unwrap();

        // A whole record that does not start where the one before it ended, or a first one
        // that starts somewhere.
        for (k, name, start) in [
            (1, first, Some(OpId([200; 32]))),
            (2, second, None),
            (2, second, Some(OpId([202; 32]))),
        ] {
            let bytes = fs::read(path(name)).unwrap();
            let other = Batch { start, ..batch(k) };
            fs::write(path(name), other.write(k.into(), Vec::new()).unwrap()).unwrap();
            corrupt(name);
            fs::write(path(name), bytes).unwrap();
        }
        assert_eq!(resume(&journal).unwrap().unwrap().batches().len(), 3);

        // A gap in the numbers. The missing one is named.
        fs::remove_file(path(second)).unwrap();
        corrupt(second);
    }

    /// A record that nobody could go on from is not written.
    #[test]
    fn a_batch_starts_where_the_last_one_ended() {
        for (recorded, start) in [
            (0, Some(OpId([200; 32]))),
            (1, None),
            (1, Some(OpId([202; 32]))),
        ] {
            let setup = Setup::new();
            let journal = setup.journal();
            let mut run = journal.begin_cut(cut(), None).unwrap();
            for k in 1..=recorded {
                run.record(batch(k), None).unwrap();
            }
            let files = setup.files("journal");
            let next = Batch {
                start,
                ..batch(recorded + 1)
            };
            let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run.record(next, None).map(drop)
            }));
            assert!(refused.is_err());
            assert_eq!(setup.files("journal"), files);
        }
    }

    /// The lock is on a file of one directory, and the records go there too, wherever the
    /// path leads by then.
    #[test]
    fn a_run_keeps_the_directory_that_it_locked() {
        let setup = Setup::new();
        let journal = setup.journal();
        let mut run = journal.begin_cut(cut(), None).unwrap();
        let (here, there) = (setup.root.path("journal"), setup.root.path("moved"));
        fs::rename(&here, &there).unwrap();
        let other = setup.journal();
        run.record(batch(1), None).unwrap();
        assert_eq!(setup.files("journal"), [""; 0]);
        assert_eq!(setup.files("moved").len(), 2);
        drop(other);
        run.end().unwrap();
        assert_eq!(setup.files("moved"), [""; 0]);
    }

    fn act(scratch: &Path) {
        let setup = Setup::at(scratch);
        let journal = setup.journal();
        let mut run = match resume(&journal).unwrap() {
            Some(run) => run,
            None => journal.begin_cut(cut(), None).unwrap(),
        };
        for k in run.batches().len() as u8 + 1..=2 {
            run.record(batch(k), None).unwrap();
        }
        run.end().unwrap();
    }

    /// Wherever a run dies, the next one finds the whole action or none of it.
    #[test]
    fn a_killed_run() {
        if let Some((scratch, _)) = worker() {
            return act(&scratch);
        }
        killed_at_every_checkpoint(
            "journal::cut::tests::a_killed_run",
            |_| {},
            act,
            |scratch, stage| {
                let setup = Setup::at(scratch);
                let journal = setup.journal();
                let there = setup.files("journal").contains(&cut_name(&cut()));
                let run = resume(&journal).unwrap();
                assert_eq!(run.is_some(), there, "{stage}");
                if let Some(run) = run {
                    let recorded = run.batches().len() as u8;
                    let expected: Vec<_> = (1..=recorded).map(batch).collect();
                    assert_eq!(run.batches(), expected, "{stage}");
                }
                if ["cut-removed", "cut-gone", "batch-removed"].contains(&stage) {
                    assert!(!there, "an ended action never comes back: {stage}");
                }
                act(scratch);
                // The next publisher, here of another action, removes what is left over.
                act(scratch);
                assert_eq!(setup.files("journal"), [""; 0], "{stage}");
            },
        );
    }
}
