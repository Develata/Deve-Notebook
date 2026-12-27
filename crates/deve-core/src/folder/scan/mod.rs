//! The whole-folder name pass. File reads and the choice of pairings
//! end before one atomic writer job. The text pass follows that job.
mod catalog;
mod commit;
mod incoming;
mod missing;
mod outgoing;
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
use tree::Tree;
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
    pub problems: BTreeMap<NodeId, Code>,
    pub blocked: BTreeMap<PathBuf, Code>,
    pub recent: BTreeSet<NodeId>,
    pub missing: BTreeSet<NodeId>,
    pub fill: BTreeSet<NodeId>,
    pub deferred: bool,
    pub retired: BTreeSet<NodeId>,
}

impl Report {
    fn fault(&mut self, node: NodeId, error: Error) -> Result<()> {
        if matches!(error, Error::Store(_)) {
            return Err(error);
        }
        self.problems.insert(node, error.code());
        Ok(())
    }
    fn stopped(&self, node: NodeId) -> bool {
        self.problems.contains_key(&node)
    }
}

impl<F: Files> Bound<'_, F> {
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
        let rules = walk::rules(self.fs)?;
        let mut frozen = tree.hidden.clone();
        for (&node, info) in &catalog.rows {
            if let Ok(path) = catalog.path(&info.at)
                && rules.ignored(&path, info.kind == NodeKind::Dir)
            {
                frozen.insert(node);
            }
        }
        for &node in &frozen {
            report.problems.insert(node, Code::Ignored);
        }
        restart::begin(self, writer, &mut catalog, &mut report, options.now)?;
        let at = catalog.locations(&mut report);
        frozen.extend(report.problems.keys().copied());
        let input = walk::Input {
            rules: &rules,
            catalog: &catalog,
            at,
            frozen,
            options,
        };
        let first = input.walk(self.fs)?;
        let mut second = input.walk(self.fs)?;
        if first.blocked != second.blocked || first.stats != second.stats {
            return Err(Error::Stale);
        }
        let recs = catalog.records(&input.frozen);
        let pairs = first
            .listing
            .pair(&second.listing, &recs, self.row.identity)
            .ok_or(Error::Stale)?;
        drop(first);
        report.recent = std::mem::take(&mut second.recent);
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
        report.blocked.extend(second.blocked);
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
        let answer = if portion.keep_answer
            || retiring
            || (self.row.answer != Answer::None
                && catalog.awaiting_answer(self, writer, options.now)?)
        {
            self.row.answer
        } else {
            Answer::None
        };
        plan.apply(self, writer, store, options.limit, answer, options.now)?;
        report.deferred = portion.deferred;
        publish::restart::tidy(self, writer)?;
        Ok(report)
    }
}

#[cfg(test)]
mod tests;
