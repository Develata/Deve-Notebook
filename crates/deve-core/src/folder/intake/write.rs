//! Revalidate at the writer cut. One save has one intent, however many
//! frames, including a branch that exists only through its frames.
use super::*;
use crate::{command, folder::jobs};
use deve_ledger::store::{
    CommandCut, FramePlan,
    folder::{Changes, View, Write},
};
use deve_model::{IntentId, IntentKey, Target};

pub(super) struct Pending {
    id: Token,
    folder: Folder,
    file: Source,
    decision: Decision,
    fingerprint: Fingerprint,
    free: u64,
    limits: Limits,
    #[cfg(feature = "testkit")]
    exhausted: bool,
    branch: BranchId,
    intent: IntentId,
}

type Job<'a> = store::Result<Write<command::Plan<'a>, Result<Taken>>>;

impl Pending {
    pub fn new(
        binding: &Bound<'_, impl Files>,
        file: Source,
        decision: Decision,
        fingerprint: Fingerprint,
        free: u64,
        limits: Limits,
    ) -> Result<Self> {
        let branch = if matches!(decision.choice, Choice::Ask { .. }) {
            let id = BranchId(binding.fs.token()?);
            if id == BranchId::MAIN {
                return Err(Error::Stale);
            }
            id
        } else {
            BranchId::MAIN
        };
        let intent = IntentId(binding.fs.token()?);
        Ok(Self {
            id: binding.id,
            folder: binding.row.clone(),
            file,
            decision,
            fingerprint,
            free,
            limits,
            #[cfg(feature = "testkit")]
            exhausted: crate::folder::probe::at("Capacity").is_err(),
            branch,
            intent,
        })
    }

    pub fn apply(self, writer: &mut impl Writer, draft: String) -> Result<Taken> {
        writer.run(move |engine| {
            let now = (engine.clock)();
            let entry = jobs::Entry {
                signer: &*engine.signer,
                repo: engine.reader.repo(),
                now,
            };
            let outcome = engine.store.write_folder(&|| now, |cut, view, changes| {
                self.prepare(entry, cut, view, changes, &draft)
            })?;
            Ok(match jobs::finish(engine, outcome)? {
                Err(Error::Code(code)) if limited(code) => {
                    Ok(Taken::Keep(code, Some(draft.into_bytes())))
                }
                result => result,
            })
        })?
    }

    fn prepare<'a>(
        self,
        entry: jobs::Entry<'a>,
        cut: CommandCut<'_>,
        view: &View,
        writes: &mut Changes,
        draft: &'a str,
    ) -> Job<'a> {
        let doc = self.file.before.node;
        let target = Target::Doc(doc);
        if view.get::<Folder>(self.id)?.as_ref() != Some(&self.folder)
            || !self.file.current(view, self.id)?
            || cut.heads(target, BranchId::MAIN)? != self.decision.main
        {
            return Ok(Write::Skip(Err(Error::Stale)));
        }
        let (parents, script, delta, reason, mut pending) = match self.decision.choice {
            Choice::Known(version) => {
                self.file
                    .remember(self.id, writes, self.fingerprint, version, false)?;
                return Ok(Write::Rows(Ok(Taken::Recorded)));
            }
            Choice::Ask { reason, script } => {
                if view.get::<Candidate>(self.branch)?.is_some()
                    || cut.heads(target, self.branch)? != self.decision.main
                {
                    return Ok(Write::Skip(Err(Error::Stale)));
                }
                let n = self.file.history().visits.last().expect("nonempty history");
                (
                    n.version.heads.clone(),
                    script,
                    Vec::new(),
                    Some(reason),
                    Vec::new(),
                )
            }
            Choice::Edit {
                parents,
                script,
                delta,
                marks,
            } => (parents, script, delta, None, marks),
        };
        let by = match entry.signing(&cut, &self.folder, self.intent, self.branch)? {
            Ok(by) => by,
            Err(e) => return Ok(Write::Skip(Err(e))),
        };
        let save = command::FolderSave {
            doc,
            parents: parents.clone(),
            script: &script,
            draft,
            delta: &delta,
            max_ops: self.limits.ops,
            body: self.limits.body,
        };
        #[cfg(feature = "testkit")]
        if self.exhausted {
            return Ok(Write::Skip(Err(Error::Code(Code::CapacityExceeded))));
        }
        let (plan, heads) = match save.prepare(&cut, by)? {
            Ok(value) => value,
            Err(code) => return Ok(Write::Skip(Err(Error::Code(code)))),
        };
        let Some(frame_budget) = jobs::frame_budget(self.free, plan.frame_count()) else {
            return Ok(Write::Skip(Err(Error::Code(Code::LowSpace))));
        };
        let version = Version {
            heads,
            text: self.fingerprint,
        };
        let taken = if let Some(reason) = reason {
            writes.set(
                self.branch,
                &Candidate {
                    doc,
                    base: parents,
                    version,
                    reason,
                    time: entry.now,
                },
            )?;
            self.file
                .remember(self.id, writes, self.fingerprint, None, false)?;
            Taken::Asked(self.branch)
        } else {
            for mark in &mut pending {
                mark.intent = Some(IntentKey {
                    author: by.author,
                    intent: self.intent,
                });
            }
            marks(view, writes, doc, &pending)?;
            self.file
                .remember(self.id, writes, self.fingerprint, Some(version), true)?;
            Taken::Edited
        };
        Ok(Write::Entry {
            plan,
            frame_budget,
            value: Ok(taken),
        })
    }
}

pub(super) const MARK_LIMIT: usize = 1_000;

pub(in crate::folder) fn marks(
    view: &View,
    writes: &mut Changes,
    doc: DocId,
    pending: &[Mark],
) -> store::Result<()> {
    if pending.is_empty() {
        return Ok(());
    }
    let mut old = Vec::new();
    view.visit::<Mark>(&doc.0, |(_, n), _| {
        old.push(n);
        Ok(true)
    })?;
    let mut last = old.last().copied().unwrap_or(0);
    let fresh = &pending[pending.len().saturating_sub(MARK_LIMIT)..];
    for &remove in old
        .iter()
        .take((old.len() + fresh.len()).saturating_sub(MARK_LIMIT))
    {
        writes.remove::<Mark>((doc, remove));
    }
    for mark in fresh {
        last = last
            .checked_add(1)
            .ok_or(store::StoreError::FolderRefused("mark counter"))?;
        writes.set((doc, last), mark)?;
    }
    Ok(())
}
