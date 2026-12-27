//! One scan finishes interrupted publishes before reading displaced
//! files, then public files, then publishing. A path with a pending read
//! is not a target for this round.
use super::*;
use crate::folder::{
    files::Kind,
    intake::{Limits, Saved, Taken},
    names,
    publish::{Batch, Displaced, Inspection, Inventory},
    scan::{Catalog, Options, Report},
    state::Snapshot,
};
use deve_model::{BranchId, Target};

pub(super) struct Cycle<'a, 'b, F: Files, W: Writer> {
    pub bound: &'a mut Bound<'b, F>,
    pub writer: &'a mut W,
    pub store: &'a Path,
    pub plan: &'a mut Schedule,
    pub time: Clock,
    pub full: bool,
    pub force: bool,
    pub paths: &'a BTreeSet<PathBuf>,
}

impl<F: Files, W: Writer> Cycle<'_, '_, F, W> {
    pub fn run(&mut self) -> Result<()> {
        let limit = names::NAMES_PER_SCAN;
        #[cfg(feature = "testkit")]
        let limit = if crate::folder::probe::at("NameLimit").is_err() {
            2
        } else {
            limit
        };
        // A partial name pass can change which binding a rule covers.
        let known = std::mem::take(&mut self.plan.exclusions_known);
        let mut report = self.bound.scan_names(
            self.writer,
            self.store,
            Options {
                now: self.time.wall,
                full: self.full,
                again: &self.plan.reread,
                limit,
            },
        )?;
        self.plan.warning = match report.ignore.take() {
            Some(e @ Error::Ignore { .. }) => Some(e),
            Some(error) => {
                // No names were visited. Keep the previous classification.
                self.plan.exclusions_known = known;
                return self.publish_only(report, error);
            }
            None => None,
        };
        self.plan.reread.clear();
        let prior = std::mem::take(&mut self.plan.blocked);
        self.plan.blocked = std::mem::take(&mut report.blocked)
            .into_iter()
            .map(|(path, code)| {
                let since = prior
                    .get(&path)
                    .filter(|(last, _)| *last == code)
                    .and_then(|(_, since)| *since)
                    .or(self.time.wall);
                (path, (code, since))
            })
            .collect();
        self.plan.pace.wake = None;
        self.plan.pace.begin_pass();
        let waiting = std::mem::take(&mut self.plan.waiting);
        let now = self.time.now;
        self.plan.revisit = report.deferred || report.revisit;
        if report.revisit {
            self.plan.pace.wait(now.saturating_add(1_000));
        }
        for (&node, &seen) in &report.busy {
            self.plan.waiting.insert(node, self.time.wall);
            self.plan.reread.insert(node);
            self.plan.pace.disturbed(node, seen, now);
        }
        if report.deferred {
            self.plan.pace.wait(now);
            return Ok(());
        }
        let files = Catalog::load(self.writer.reader(), self.bound.id)?;
        let paths = files.paths();
        let inventory = Inventory::load(self.bound.fs, self.writer, self.bound.id)?;
        self.plan.largest = inventory.largest;
        let mut retrying = BTreeSet::new();
        // An initial mkdir or publish can fail before it has a
        // record. Its retry deadline matters just as much.
        let blocked: Vec<_> = self.plan.pace.blocked.keys().copied().collect();
        for node in blocked {
            // A rule taking effect or going away is not a retry of
            // the previous failure. Never mask it with an old code.
            if self.plan.pace.blocked[&node].code == Code::Ignored
                || report.problems.get(&node) == Some(&Code::Ignored)
            {
                continue;
            }
            let named = paths
                .get(&node)
                .is_some_and(|path| self.paths.contains(path));
            if !self.plan.pace.retry(node, now, self.force || named) {
                retrying.insert(node);
                report
                    .problems
                    .insert(node, self.plan.pace.blocked[&node].code);
            }
        }
        for (&node, names) in inventory.documents() {
            if report.stopped(node) {
                continue;
            }
            for &name in names {
                if let Err(e) = self.displaced(node, name, report.old_save) {
                    self.problem(&mut report, node, e)?;
                    break;
                }
            }
        }
        let live = super::super::scan::Tree::load(self.writer.reader())?.live;
        for (&node, path) in &paths {
            let info = &files.rows[&node];
            if info.kind != deve_model::NodeKind::Doc
                || !live.contains(&node)
                || report.problems.contains_key(&node)
                || report.missing.contains(&node)
                || self.plan.waiting.contains_key(&node)
                || report.fill.contains(&node)
            {
                continue;
            }
            let result = (|| {
                let seen = self.bound.fs.stat(path)?;
                if seen.kind != Kind::File {
                    return Err(Error::Code(Code::PathBlocked));
                }
                let verified = report.checked.get(&node).copied().or(info.read);
                if verified != Some(publish::attributes(seen))
                    || info.file != seen.id
                    || info.pause.is_some()
                    || info.answer != Answer::None
                {
                    self.intake(node, None, path.clone(), seen.into())?;
                }
                Ok(())
            })();
            if let Err(e) = result {
                self.problem(&mut report, node, e)?;
            }
        }
        for &id in &report.missing {
            let row = files.rows.get(&id);
            let remaining = row
                .and_then(|r| r.missing)
                .zip(self.time.wall)
                .map_or(10_000, |(at, wall)| {
                    10_000u64.saturating_sub(wall.saturating_sub(at))
                });
            // Once a directory's own interval has elapsed its live
            // children decide. An ignored child can stay forever.
            if remaining == 0 && row.is_some_and(|r| r.kind == deve_model::NodeKind::Dir) {
                continue;
            }
            self.plan.waiting.insert(id, self.time.wall);
            self.plan
                .pace
                .wait(now.saturating_add(remaining.max(1_000)));
        }
        let targets = self
            .bound
            .project_names(self.writer, &mut report, self.time.wall)?;
        // Removal made an old file after this round's intake.
        // Explicit scans must include that file, even with no event.
        if !report.retired.is_empty() {
            self.plan.revisit = true;
            self.plan.pace.wait(now);
        }
        self.send(targets, &mut report)?;
        // Projecting a directory may have just excluded a waiting child.
        retrying.retain(|id| report.problems.get(id) != Some(&Code::Ignored));
        for (&node, &code) in &report.problems {
            if retrying.contains(&node) {
                continue;
            }
            let issue =
                self.plan
                    .pace
                    .fail(node, code, report.system.get(&node).copied(), self.time);
            if let Some((why, since)) = files.rows.get(&node).and_then(|row| row.pause)
                && why == code
            {
                issue.since = since.or(issue.since);
            }
            if code == Code::FolderIo
                && let Some(path) = paths.get(&node)
            {
                issue.missing = matches!(publish::stat(self.bound.fs, path), Ok(None));
            }
        }
        self.plan
            .pace
            .blocked
            .retain(|id, _| report.problems.contains_key(id));
        self.plan.waiting.retain(|id, since| {
            if let Some(&Some(start)) = waiting.get(id) {
                *since = Some(start);
            }
            !report.problems.contains_key(id)
        });
        self.plan
            .pace
            .finish_pass(&live, &retrying, &report.missing);
        self.plan.last_scan = self.time.wall;
        self.plan.exclusions_known = true;
        Ok(())
    }

    // No listing, recovery of names or intake while the exclusion
    // file is unreadable. Leave the previous scan time untouched.
    // The next retry still has to account for every outside save.
    fn publish_only(&mut self, mut report: Report, why: Error) -> Result<()> {
        self.plan.warning = None;
        let cause = self
            .plan
            .blocked
            .entry(PathBuf::from(".deveignore"))
            .or_insert((why.code(), self.time.wall));
        if cause.0 != why.code() {
            *cause = (why.code(), self.time.wall);
        }
        // Frozen and active records have the same on-disk representation.
        // Before the first good scan there is no safe subset to publish.
        if !self.plan.exclusions_known {
            return Err(why);
        }
        let mut targets = self
            .bound
            .project_names(self.writer, &mut report, self.time.wall)?;
        targets.retain(|t| {
            // Preserve exclusions established by the last good scan.
            self.plan
                .pace
                .blocked
                .get(&t.node)
                .is_none_or(|b| b.code != Code::Ignored)
        });
        self.plan.waiting.clear();
        self.send(targets, &mut report)?;
        for (&node, &code) in &report.problems {
            self.plan
                .pace
                .fail(node, code, report.system.get(&node).copied(), self.time);
        }
        Err(why)
    }

    fn problem(&mut self, report: &mut Report, node: NodeId, e: Error) -> Result<()> {
        if matches!(
            e,
            Error::Store(_) | Error::Code(Code::FolderHalted | Code::FolderRestored)
        ) {
            return Err(e);
        }
        if matches!(e, Error::Stale) {
            self.plan.waiting.insert(node, self.time.wall);
            self.plan.pace.wait(self.time.now.saturating_add(1_000));
        } else {
            report.fault(node, e)?;
        }
        Ok(())
    }

    fn displaced(
        &mut self,
        node: NodeId,
        name: Token,
        old_save: Option<(Token, publish::Sample)>,
    ) -> Result<()> {
        #[cfg(feature = "testkit")]
        crate::folder::probe::at("OldFile")?;
        let item = Displaced::read(self.writer, self.bound.id, name)?;
        let result = match old_save {
            Some((key, sample)) if key == name => Inspection::Changed(sample),
            _ => item.retire(self.bound, self.writer, self.time.wall)?,
        };
        match result {
            Inspection::Changed(sample) => {
                self.intake(node, Some(name), item.path(), sample)?;
                self.plan.pace.wait(self.time.now.saturating_add(1_000));
            }
            Inspection::Waiting { timed } => {
                let delay = if timed {
                    item.row.since.zip(self.time.wall).map_or(1_000, |(t, n)| {
                        600_000u64
                            .saturating_sub(n.saturating_sub(t))
                            .clamp(1_000, 30_000)
                    })
                } else {
                    1_000
                };
                self.plan.pace.wait(self.time.now.saturating_add(delay));
            }
            Inspection::Retire(_) => self.plan.pace.settled(node, Some(name)),
        }
        Ok(())
    }

    fn intake(
        &mut self,
        node: NodeId,
        old: Option<Token>,
        path: PathBuf,
        sample: publish::Sample,
    ) -> Result<()> {
        let quiet = self.plan.pace.quiet(node, old, sample, self.time.now);
        let seen = sample.seen;
        let saved = Saved {
            looked: self.time.wall,
            node,
            old,
            path,
            seen,
            quiet,
        };
        let limit = crate::folder::intake::LONG;
        let result = if sample.held && quiet < limit {
            Taken::Wait(limit - quiet)
        } else {
            self.bound
                .observe(self.writer, self.store, &saved, Limits::default())?
        };
        match result {
            Taken::Wait(d) => {
                self.plan.waiting.insert(node, self.time.wall);
                self.plan
                    .pace
                    .wait(self.time.now.saturating_add(d.as_millis() as u64));
            }
            Taken::Paused(code) | Taken::Keep(code, _) => return Err(Error::Code(code)),
            Taken::Edited | Taken::Asked | Taken::Recorded => {
                if matches!(result, Taken::Asked) {
                    self.plan.candidates += 1;
                }
                self.plan.pace.settled(node, old);
            }
        }
        Ok(())
    }

    fn send(&mut self, targets: Vec<publish::Target>, report: &mut Report) -> Result<()> {
        let mut items = targets.into_iter().peekable();
        let now = self.time.now;
        while items.peek().is_some() {
            let mut errors = Vec::new();
            let mut staged = Vec::new();
            let id = self.bound.id;
            let mut batch = self.bound.batch(self.writer, self.store)?;
            for target in items.by_ref().take(publish::GROUP) {
                let doc = target.node;
                if self.plan.waiting.contains_key(&doc) || report.problems.contains_key(&doc) {
                    continue;
                }
                match stage(
                    self.writer,
                    id,
                    &mut batch,
                    target,
                    self.time,
                    &mut self.plan.pace,
                ) {
                    Ok(Stage::Ready) => staged.push(doc),
                    Ok(Stage::Current) => self.plan.pace.done(doc),
                    Ok(Stage::Later) => {
                        self.plan.waiting.insert(doc, self.time.wall);
                    }
                    Err(e) => errors.push((doc, e)),
                }
            }
            for (node, error) in batch.publish(self.writer, || self.time.wall)? {
                // A racing save or two different spellings on this
                // volume can occupy an apparently free path at Swap.
                // Settle and choose again before answering the scan.
                let error = match error {
                    Error::Io(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Error::Stale,
                    error => error,
                };
                errors.push((node, error));
            }
            if !staged.is_empty() {
                self.plan.revisit = true;
                self.plan.pace.wait(now);
                for id in staged {
                    if !errors.iter().any(|(failed, _)| *failed == id) {
                        self.plan.pace.done(id);
                    }
                }
            }
            for (id, e) in errors {
                self.problem(report, id, e)?;
            }
        }
        Ok(())
    }
}

enum Stage {
    Current,
    Later,
    Ready,
}

fn stage<F: Files>(
    writer: &mut impl Writer,
    id: Token,
    batch: &mut Batch<'_, F>,
    target: publish::Target,
    time: Clock,
    pace: &mut pace::Pace,
) -> Result<Stage> {
    let node = target.node;
    let heads = writer
        .reader()
        .at_cut(|cut| cut.heads(Target::Doc(node), BranchId::MAIN))?;
    if !target.missing
        && let Some(record) = Snapshot::read(writer, id, node)?.record
        && let Some(doc) = record.doc
        && doc
            .history
            .visits
            .last()
            .is_some_and(|v| v.version.heads == heads && v.version.text == doc.observed)
        && record.chosen_for.as_ref() == Some(&target.to.chosen_for)
    {
        return Ok(Stage::Current);
    }
    // Intake also sends a notice. A scan must not wait for a quiet
    // period on a document whose file is already current.
    if !target.missing && !pace.can_publish(node, time.now) {
        return Ok(Stage::Later);
    }
    let text = super::super::intake::text(writer.reader(), node, &heads, BranchId::MAIN)?;
    batch.stage(writer, target, heads, &text, time.wall)?;
    Ok(Stage::Ready)
}
