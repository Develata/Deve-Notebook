//! The cut file of `revoke device --batch` and the records of its batches (S2 §6.2).
//!
//! The cut file is the action. It is there from before the first batch is sent until the
//! action ends, and its lock is held by the one run that continues it.

use super::{
    Journal,
    files::{self, Opened, Publication},
    format::{Fields, Hashed, Name, ReadError},
};
use crate::state::StateError;
#[cfg(test)]
use crate::test_support::checkpoint;
use deve_model::{Frontier, IntentId, OpId, RepoId, RevocationReason, SignerKey};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, BufReader, BufWriter, Read, Write},
    path::PathBuf,
};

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
    let count = fields.length(32)?;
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
        let instance = fields.blob()?;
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
    cut: Cut,
    action: [u8; 32],
    checksum: [u8; 32],
    batches: Vec<Batch>,
    _lock: Opened,
}

impl Journal<'_> {
    /// Begin an action: publish its cut file, and hold its lock.
    pub fn begin_cut(&self, cut: Cut) -> Result<CutRun, CutError> {
        let action = action(cut.repo, &cut.instance, cut.device);
        let name = Name::Cut(action);
        let write = || -> io::Result<_> {
            let out = BufWriter::new(Publication::create(&self.entries)?);
            let (out, checksum) = cut.write(out)?;
            let mut publication = out.into_inner()?;
            publication.sync()?;
            Ok((publication.link(&name.file())?, checksum))
        };
        let (lock, checksum) = write().map_err(|error| match error.kind() {
            // Another run began the same action since this one looked for it.
            io::ErrorKind::AlreadyExists => CutError::InFlight {
                path: self.path(&name),
            },
            _ => self.failed(&name)(error).into(),
        })?;
        self.sync()?;
        let run = CutRun {
            cut,
            action,
            checksum,
            batches: Vec::new(),
            _lock: lock,
        };
        // It has none yet, so whatever is there is another's that ended.
        run.remove_batches(self, |_| true)?;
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
        let path = || self.path(&name);
        let opened =
            files::open_to_lock(&self.entries, &name.file()).map_err(self.failed(&name))?;
        let Some(file) = opened else {
            return Ok(None);
        };
        if !files::try_lock(&file).map_err(self.failed(&name))? {
            return Err(CutError::InFlight { path: path() });
        }
        let there = files::leads_to(&self.entries, &name.file(), &file);
        if !there.map_err(self.failed(&name))? {
            // Its run ended the action meanwhile.
            return Ok(None);
        }
        // Whoever published it may have died before this.
        self.sync()?;
        let (cut, checksum) = self.checked(&name, &file, |from, length| Cut::read(from, length))?;
        if cut.repo != repo
            || cut.instance != instance
            || cut.device != device
            || cut.reason != reason
        {
            return Err(CutError::Corrupt { path: path() });
        }
        let mut run = CutRun {
            cut,
            action,
            checksum,
            batches: Vec::new(),
            _lock: file,
        };
        run.remove_batches(self, |cut| cut != checksum)?;
        run.read_batches(self)?;
        Ok(Some(run))
    }

    fn checked<T>(
        &self,
        name: &Name,
        file: &File,
        read: impl FnOnce(BufReader<&File>, u64) -> Result<T, ReadError>,
    ) -> Result<T, CutError> {
        let metadata = file.metadata().map_err(self.failed(name))?;
        let result = match metadata.is_file() {
            true => read(BufReader::new(file), metadata.len()),
            false => Err(ReadError::Corrupt),
        };
        result.map_err(|error| match error {
            ReadError::Corrupt => CutError::Corrupt {
                path: self.path(name),
            },
            ReadError::Io(error) => self.failed(name)(error).into(),
        })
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

    fn name(&self, k: u32) -> Name {
        Name::Batch(self.action, self.checksum, k)
    }

    /// Record the next batch, before it is sent.
    pub fn record(&mut self, journal: &Journal<'_>, batch: Batch) -> Result<(), CutError> {
        let k = u32::try_from(self.batches.len() + 1).expect("each batch revokes a grant");
        let name = self.name(k);
        let write = || -> io::Result<_> {
            let out = BufWriter::new(Publication::create(&journal.entries)?);
            let mut publication = batch.write(k, out)?.into_inner()?;
            publication.sync()?;
            publication.link(&name.file())
        };
        write().map_err(journal.failed(&name))?;
        journal.sync()?;
        self.batches.push(batch);
        Ok(())
    }

    /// End the action, after its last batch or a rejected one. The cut file goes first:
    /// a record without it is a leftover, never a state to resume.
    pub fn end(self, journal: &Journal<'_>) -> Result<(), CutError> {
        let name = Name::Cut(self.action);
        files::unlink(&journal.entries, &name.file()).map_err(journal.failed(&name))?;
        #[cfg(test)]
        checkpoint("cut-removed");
        journal.sync()?;
        #[cfg(test)]
        checkpoint("cut-gone");
        // By now another run may have begun a new action, whose records these are not.
        self.remove_batches(journal, |cut| cut == self.checksum)
    }

    /// The names of the action's batch records that `which` picks by their cut.
    fn records(
        &self,
        journal: &Journal<'_>,
        which: impl Fn([u8; 32]) -> bool,
    ) -> Result<Vec<Name>, StateError> {
        let names = journal.names()?;
        let ours = |name: &Name| matches!(*name, Name::Batch(action, cut, _) if action == self.action && which(cut));
        Ok(names
            .iter()
            .filter_map(|name| Name::parse(name))
            .filter(ours)
            .collect())
    }

    fn remove_batches(
        &self,
        journal: &Journal<'_>,
        which: impl Fn([u8; 32]) -> bool,
    ) -> Result<(), CutError> {
        for name in self.records(journal, which)? {
            files::unlink(&journal.entries, &name.file()).map_err(journal.failed(&name))?;
            #[cfg(test)]
            checkpoint("batch-removed");
        }
        Ok(())
    }

    fn read_batches(&mut self, journal: &Journal<'_>) -> Result<(), CutError> {
        let count = self.records(journal, |cut| cut == self.checksum)?.len();
        let count = u32::try_from(count).expect("their numbers are distinct");
        // As many records as there are, numbered from 1, leave no gap.
        for k in 1..=count {
            let name = self.name(k);
            let file =
                files::open(&journal.entries, &name.file()).map_err(journal.failed(&name))?;
            let Some(file) = file else {
                let path = journal.path(&name);
                return Err(CutError::Corrupt { path });
            };
            let batch =
                journal.checked(&name, &file, |from, length| Batch::read(from, length, k))?;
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
        self, forget_synced_names, is_durably_gone, killed_at_every_checkpoint, observed, worker,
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
        let mut run = journal.begin_cut(cut()).unwrap();
        run.record(&journal, batch(1)).unwrap();
        run.record(&journal, batch(2)).unwrap();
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
        let mut run = journal.begin_cut(cut()).unwrap();
        for k in 1..=12 {
            run.record(&journal, batch(k)).unwrap();
        }
        let in_flight = |result: Result<(), CutError>| {
            assert!(
                matches!(result, Err(CutError::InFlight { .. })),
                "{result:?}"
            );
        };
        in_flight(resume(&journal).map(drop));
        in_flight(journal.begin_cut(cut()).map(drop));
        drop(run);
        let run = resume(&journal).unwrap().unwrap();
        assert_eq!(run.cut(), &cut());
        let batches: Vec<_> = (1..=12).map(batch).collect();
        assert_eq!(run.batches(), batches, "in the order of their numbers");
        in_flight(resume(&journal).map(drop));
        run.end(&journal).unwrap();
        assert_eq!(setup.files("journal"), [""; 0]);
        assert!(resume(&journal).unwrap().is_none());
    }

    /// Each file is durable before its action goes on, and the cut file's end before the
    /// first record goes.
    #[test]
    fn every_step_of_an_action_is_durable() {
        let setup = Setup::new();
        let journal = setup.journal();
        let mut run = journal.begin_cut(cut()).unwrap();
        assert!(is_durable(&setup, &cut_name(&cut()), true));
        run.record(&journal, batch(1)).unwrap();
        let record = setup.files("journal")[0].clone();
        assert!(record.ends_with(".cut-1") && is_durable(&setup, &record, true));
        drop(run);

        forget_synced_names();
        let root = crate::state::StateRoot::open(&setup.path.join("root")).unwrap();
        let journal = Journal::open(&root).unwrap();
        let run = resume(&journal).unwrap().unwrap();
        assert!(is_durable(&setup, &cut_name(&cut()), false), "resumed");
        let path = setup.root.path("journal").join(cut_name(&cut()));
        let ends = move |stage: &str| {
            if stage == "batch-removed" {
                assert!(is_durably_gone(&path));
            }
        };
        observed(ends, || run.end(&journal)).unwrap();
        assert_eq!(setup.files("journal"), [""; 0]);
    }

    /// Once the cut file is gone, a new action of the device can begin beside its end.
    #[test]
    fn an_ending_action_leaves_the_next_one_alone() {
        for at in ["cut-removed", "cut-gone"] {
            let setup = Setup::new();
            let journal = setup.journal();
            let mut run = journal.begin_cut(cut()).unwrap();
            run.record(&journal, batch(1)).unwrap();
            let next = Cut {
                intent: IntentId([6; 16]),
                ..cut()
            };
            let (scratch, new) = (setup.path.clone(), next.clone());
            let begins = move |stage: &str| {
                if stage == at {
                    let setup = Setup::at(&scratch);
                    let journal = setup.journal();
                    let mut run = journal.begin_cut(new.clone()).unwrap();
                    run.record(&journal, batch(3)).unwrap();
                }
            };
            observed(begins, || run.end(&journal)).unwrap();
            let run = resume(&journal).unwrap().unwrap();
            assert_eq!((run.cut(), run.batches()), (&next, &[batch(3)][..]), "{at}");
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
        let mut run = journal.begin_cut(cut()).unwrap();
        run.record(&journal, batch(1)).unwrap();
        assert!(!setup.files("journal").contains(&old));
        drop(run);
        write(&old);
        let run = resume(&journal).unwrap().unwrap();
        assert_eq!(run.batches(), [batch(1)]);
        assert!(!setup.files("journal").contains(&old));
        run.end(&journal).unwrap();
        assert_eq!(setup.files("journal"), [others]);
    }

    #[test]
    fn a_damaged_or_foreign_file_is_refused() {
        let setup = Setup::new();
        let journal = setup.journal();
        let path = |name: &str| setup.root.path("journal").join(name);
        let mut run = journal.begin_cut(cut()).unwrap();
        for k in 1..=3 {
            run.record(&journal, batch(k)).unwrap();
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
        let own = journal.begin_cut(moved.clone()).unwrap();
        assert_eq!(resume(&journal).unwrap().unwrap().cut(), &cut());
        drop(own);
        let bytes = fs::read(path(cut_file)).unwrap();
        fs::copy(path(&cut_name(&moved)), path(cut_file)).unwrap();
        corrupt(cut_file);
        fs::write(path(cut_file), bytes).unwrap();

        // A gap in the numbers. The missing one is named.
        fs::remove_file(path(second)).unwrap();
        corrupt(second);
    }

    fn act(scratch: &Path) {
        let setup = Setup::at(scratch);
        let journal = setup.journal();
        let mut run = match resume(&journal).unwrap() {
            Some(run) => run,
            None => journal.begin_cut(cut()).unwrap(),
        };
        for k in run.batches().len() as u8 + 1..=2 {
            run.record(&journal, batch(k)).unwrap();
        }
        run.end(&journal).unwrap();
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
