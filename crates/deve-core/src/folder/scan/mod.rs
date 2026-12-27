//! The whole-folder name pass. File reads and the choice of pairings
//! end before one atomic writer job. The text pass follows that job.
mod attach;
pub use attach::Preview;
mod catalog;
mod commit;
mod incoming;
mod missing;
mod outgoing;
mod preview;
mod restart;
mod tree;
mod walk;
use super::{
    Code, Error, FileId, Result, Time,
    binding::{self, Bound},
    bridge::Writer,
    files::{Files, Move, Stat},
    intake, names, publish,
    state::{self, Change, Snapshot},
};
pub(super) use catalog::Catalog;
use catalog::Info;
use commit::Plan;
use deve_ledger::store::{
    self,
    folder::{
        Answer, Attributes, Destination, Document, Fingerprint, Folder, Halt, Kind, Mark, Old,
        Place, Publish, Record, Token, Version,
    },
};
use deve_model::{BranchId, Frontier, NodeId, NodeKind, Target};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};
pub(super) use tree::Tree;
use walk::Walk;

const CORRUPT: Error = Error::Code(Code::FolderCorrupt);
const BLOCKED: Error = Error::Code(Code::PathBlocked);
const WINDOW: u64 = 600_000;

#[derive(Clone, Copy)]
pub(super) struct Options<'a> {
    pub now: Option<u64>,
    pub full: bool,
    pub again: &'a BTreeSet<NodeId>,
    pub limit: usize,
}

#[derive(Default)]
pub(super) struct Report {
    // An invalid line is a warning. Failure to read the rules
    // leaves only publication at previously bound paths.
    pub ignore: Option<Error>,
    // Looking for the last unanswered edit can change ctime. Pass
    // that one observation on to intake instead of probing twice.
    pub old_save: Option<(Token, publish::Sample)>,
    pub problems: BTreeMap<NodeId, Code>,
    pub system: BTreeMap<NodeId, i32>,
    pub blocked: BTreeMap<PathBuf, Code>,
    // A matching hash can settle the current pass without making
    // young attributes a substitute for a read on the next scan.
    pub checked: BTreeMap<NodeId, Attributes>,
    pub busy: BTreeMap<NodeId, Stat>,
    pub revisit: bool,
    pub missing: BTreeSet<NodeId>,
    pub fill: BTreeSet<NodeId>,
    pub deferred: bool,
    pub retired: BTreeSet<NodeId>,
    restricted: Option<Vec<publish::Target>>,
}

impl Report {
    fn freeze(&mut self, tree: &Tree, catalog: &Catalog, rules: &names::spelling::Rules) {
        self.problems
            .extend(tree.hidden.iter().map(|&node| (node, Code::Ignored)));
        for (&node, info) in &catalog.rows {
            if let Ok(path) = catalog.path(&info.at)
                && rules.ignored(&path, info.kind == NodeKind::Dir)
            {
                self.problems.insert(node, Code::Ignored);
            }
        }
    }
}

impl Report {
    pub(super) fn fault(&mut self, node: NodeId, error: Error) -> Result<()> {
        if matches!(error, Error::Store(_)) {
            return Err(error);
        }
        if let Error::Io(ref e) = error
            && let Some(number) = e.raw_os_error()
        {
            self.system.insert(node, number);
        }
        self.problems.insert(node, error.code());
        Ok(())
    }
    pub(super) fn stopped(&self, node: NodeId) -> bool {
        self.problems.contains_key(&node) || self.busy.contains_key(&node)
    }
}

impl<F: Files> Bound<'_, F> {
    fn pair(
        &self,
        catalog: &Catalog,
        rules: &names::spelling::Rules,
        report: &mut Report,
        options: Options<'_>,
    ) -> Result<(Walk, Vec<names::Record>, names::Pairs)> {
        let at = catalog.locations(report);
        let frozen = report.problems.keys().copied().collect();
        let input = walk::Input {
            rules,
            catalog,
            at,
            frozen,
            options,
        };
        let mut first = input.walk(self.fs)?;
        #[cfg(feature = "testkit")]
        crate::folder::probe::at("BetweenLooks")?;
        let mut second = input.walk(self.fs)?;
        if first.blocked != second.blocked || first.paths != second.paths {
            return Err(Error::Stale);
        }
        // A write in place is not a name change. Reserve the slot but
        // use neither observation for a decision by text. A different
        // entry, identity or directory time still invalidates the pair.
        for (i, (a, b)) in first.stats.iter().zip(&second.stats).enumerate() {
            let entry = &mut first.listing.entries[i];
            let next = &mut second.listing.entries[i];
            if a == b
                && entry.hash == next.hash
                && !first.changing.contains(&i)
                && !second.changing.contains(&i)
            {
                continue;
            }
            if entry.kind != NodeKind::Doc || next.kind != NodeKind::Doc || a.id != b.id {
                return Err(Error::Stale);
            }
            entry.hash = None;
            next.hash = None;
            second.changing.insert(i);
            second.unfit.insert(i, Code::FolderIo);
        }
        let recs = catalog.records(&input.frozen);
        let pairs = first
            .listing
            .pair(&second.listing, &recs, self.row.identity)
            .ok_or(Error::Stale)?;
        report.revisit = !second.changing.is_empty();
        for &i in &second.changing {
            if let Some(r) = pairs.owner[i] {
                report.busy.insert(recs[r].node, second.stats[i]);
            }
            // Without reliable identities a second file with the
            // previous text could otherwise steal this record while
            // the evidence at its home is incomplete.
            if !self.row.identity
                && let Some(&node) = input.at.get(&second.paths[i])
            {
                report.busy.insert(node, second.stats[i]);
            }
        }
        // A save in place can replace an exclusion without changing
        // a directory time or even the size of the rules file.
        if Fingerprint::of(&walk::read_rules(self.fs)?) != rules.source {
            return Err(Error::Stale);
        }
        Ok((second, recs, pairs))
    }

    pub fn scan_names(
        &mut self,
        writer: &mut impl Writer,
        store: &Path,
        options: Options<'_>,
    ) -> Result<Report> {
        self.verify(writer)?;
        let mut report = Report::default();
        let mut catalog = Catalog::load(writer.reader(), self.id)?;
        let tree = Tree::load(writer.reader())?;
        let rules = match walk::rules(self.fs) {
            Ok(rules) => rules,
            Err(e) => {
                report.ignore = Some(e);
                report.restricted = Some(Report::unchanged(&tree, &catalog));
                return Ok(report);
            }
        };
        report.ignore = rules.bad.map(|(code, line)| Error::Ignore { code, line });
        report.freeze(&tree, &catalog, &rules);
        restart::begin(self, writer, &mut catalog, &mut report, options.now)?;
        let (mut second, recs, pairs) = self.pair(&catalog, &rules, &mut report, options)?;
        let mut scan = incoming::Pass {
            fs: self.fs,
            folder: &self.row,
            id: self.id,
            reader: writer.reader(),
            tree: &tree,
            catalog: &catalog,
            recs: &recs,
            pairs: &pairs,
            walk: &second,
            now: options.now,
            plan: Plan::new(&tree),
            report: &mut report,
        };
        let counts = scan.prepare()?;
        let plan = scan.plan;
        report.blocked.extend(std::mem::take(&mut second.blocked));
        let portion = match counts.portion(options.limit) {
            Ok(part) => part,
            Err(why) => {
                let mut row = self.row.clone();
                row.halt = Some(match why {
                    names::Halt::Folder => Halt::Folder,
                    names::Halt::ManyNames => Halt::ManyNames,
                    names::Halt::ManyMissing => Halt::ManyMissing,
                });
                self.set(writer, row)?;
                return Err(Error::Code(Code::FolderHalted));
            }
        };
        self.verify(writer)?;
        let retiring = self.row.answer != Answer::None
            && recs.iter().enumerate().any(|(i, r)| {
                r.kind == NodeKind::Doc
                    && !r.gone
                    && !tree.live.contains(&r.node)
                    && pairs.at[i].is_some()
            });
        // A first publish can have a public file but no record yet.
        // Only the folder can remember its answer through that gap.
        let unrecorded = report
            .busy
            .keys()
            .any(|id| catalog.opens.contains_key(id) && !catalog.rows.contains_key(id));
        let answer = if portion.keep_answer
            || unrecorded
            || retiring
            || (self.row.answer != Answer::None
                && catalog.awaiting_answer(self, writer, options.now, &mut report)?)
        {
            self.row.answer
        } else {
            Answer::None
        };
        match plan.apply(self, writer, store, options.limit, answer, options.now) {
            Err(Error::Code(code @ (Code::FolderAuthorMissing | Code::ClockUnavailable))) => {
                report.without_author(code, &catalog, &tree, &second, &recs, &pairs);
                return Ok(report);
            }
            result => result?,
        }
        #[cfg(feature = "testkit")]
        {
            crate::folder::probe::at("AfterNames")?;
            if portion.deferred {
                crate::folder::probe::at("Portion")?;
            }
        }
        report.deferred = portion.deferred;
        publish::restart::tidy(self, writer)?;
        Ok(report)
    }
}

#[cfg(test)]
pub(super) mod tests;
