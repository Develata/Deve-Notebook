//! Streams over the delivery log (P6 part 7b): where the log stands (N3), the
//! cut a stream opens at (N4) and pages of the changes after a position (N5).
//!
//! A subscription holds a position and an offset into the commit after it.
//! Everything else a page needs is in the view cache, by (branch, scope,
//! position), or is read again: the scope's heads by one scan of the delivery
//! rows, its view by a replay. At a view budget of 0 every page does both.
//!
//! A page marks its view, and a commit that updates a marked view keeps here
//! the step it made (part 9, option C). Its characters are read from the live
//! view, so a stream that follows one holds no replica of its own. A page
//! gives the same bytes whichever way its step was made.

use crate::events::{Recorded, RecordedDelta, RunEdit, RunEdits, TreeChange, tree_changes};
use crate::read::Scope;
use crate::version::{self, ViewTarget};
use crate::{Engine, TextRun};
use deve_ledger::store::{
    DeliveryHeads, DeliveryPosition, ErrorClass, LiveCutInvalid, Result, StoreError, TextView,
    TreeView, frontier_heap_bytes,
};
use deve_model::{BranchId, Frontier, Target};

/// Where a stream has got to in the commit after its position: a change of
/// that commit's list, and the scalars already taken of it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct StreamOffset {
    /// Changes of the list taken in full.
    pub change: usize,
    /// Scalars taken of the next one, an insert.
    pub scalars: u32,
}

/// The most one commit may change in a stream's scope.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StreamLimit {
    /// Entries of the commit's list.
    pub changes: usize,
    /// UTF-8 bytes of the text its inserts carry.
    pub text_bytes: u64,
}

/// The most scalars of an insert offered at once, so that a page's work does
/// not grow with the insert it stops inside.
const OFFER: u32 = 4096;

/// One change offered to a page. Positions are sequential: each counts after
/// the changes before it.
#[derive(Debug)]
pub enum StreamChange<'a> {
    /// The next piece of a run of inserted or restored scalars.
    Insert {
        /// Position in the text.
        pos: u32,
        /// Their identities.
        run: TextRun,
        /// The scalars.
        text: &'a str,
    },
    /// A run of removed scalars.
    Delete {
        /// Position in the text.
        pos: u32,
        /// Number of scalars.
        len: u32,
    },
    /// A change of one node's placement, in ascending node ID.
    Tree(&'a TreeChange),
}

/// What a page took of the change offered to it. Anything but all of it ends
/// the page, and as many scalars as were offered is all of it. A page that can
/// take nothing of its first change never advances.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Taken {
    /// All of it.
    All,
    /// The first scalars of an insert.
    Scalars(u32),
    /// Nothing.
    Nothing,
}

/// What one page did. A page covers at most one commit.
#[derive(Debug, Eq, PartialEq)]
pub enum StreamStep {
    /// Nothing follows the position yet.
    Tip,
    /// The delivery log cannot serve the position: the stream is reset.
    Invalid(LiveCutInvalid),
    /// The commit after the position changes the scope more than the limit
    /// allows. Nothing was offered.
    TooLarge,
    /// The offset names no place in the commit's list: no page gave it.
    BadOffset,
    /// The page is full. The commit goes on from here.
    Part(StreamOffset),
    /// The commit is finished, or changes nothing in the scope. The stream now
    /// stands at `position`, where the scope's version is `version`.
    Commit {
        /// The next position.
        position: DeliveryPosition,
        /// `heads_L(D ∪ T)` for a document, `T` for the tree.
        version: Frontier,
    },
}

/// A view of a stream's scope.
pub(crate) enum CutView {
    Text(Box<TextView>),
    Tree(Box<TreeView>),
}

impl CutView {
    fn charge(&self) -> Option<u64> {
        match self {
            Self::Text(view) => view.charge(),
            Self::Tree(view) => view.charge(),
        }
    }
}

/// The changes one commit makes in a scope. It is a function of the log and
/// the commit: a view rebuilt between two pages gives the same list. A text
/// list holds identities only; its characters are read from a view.
enum Changes {
    Text { runs: Vec<RunEdit>, bytes: u64 },
    Tree(Vec<TreeChange>),
}

impl Changes {
    fn len(&self) -> usize {
        match self {
            Self::Text { runs, .. } => runs.len(),
            Self::Tree(list) => list.len(),
        }
    }

    fn bytes(&self) -> u64 {
        match self {
            Self::Text { bytes, .. } => *bytes,
            Self::Tree(_) => 0,
        }
    }

    /// Whether a page can have left off at `at`: at the start, or inside the
    /// list, with scalars taken only of an insert that has more.
    fn holds(&self, at: StreamOffset) -> bool {
        if at.change >= self.len() {
            return at == StreamOffset::default();
        }
        match self {
            Self::Text { runs, .. } => match runs[at.change] {
                RunEdit::Insert { len, .. } => at.scalars < len,
                RunEdit::Delete { .. } => at.scalars == 0,
            },
            Self::Tree(_) => at.scalars == 0,
        }
    }

    fn charge(&self) -> u64 {
        #[cfg(feature = "testkit")]
        WALKED.set(WALKED.get() + self.len() as u64);
        let bytes = match self {
            Self::Text { runs, .. } => runs.capacity() * size_of::<RunEdit>(),
            Self::Tree(list) => {
                let names = list.iter().flat_map(|c| [&c.before, &c.after]);
                list.capacity() * size_of::<TreeChange>()
                    + names.flatten().map(|n| n.name.capacity()).sum::<usize>()
            }
        };
        bytes as u64
    }
}

#[cfg(feature = "testkit")]
thread_local! {
    static WALKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The commit after a position.
struct Step {
    next: DeliveryPosition,
    version: Frontier,
    /// The scope's own heads after it: what its view is loaded at.
    heads: Frontier,
    changes: Changes,
    /// Whether a commit recorded it: only then does a stream that holds a
    /// replica drop it for this step.
    recorded: bool,
    /// The bytes of its lists and sets, taken once: a page walks none of them.
    held: u64,
}

impl Step {
    fn new(
        next: DeliveryPosition,
        version: Frontier,
        heads: Frontier,
        changes: Changes,
        recorded: bool,
    ) -> Self {
        let ids = |f: &Frontier| frontier_heap_bytes(f) as u64;
        let held = ids(&version) + ids(&heads) + changes.charge();
        Self {
            next,
            version,
            heads,
            changes,
            recorded,
            held,
        }
    }
}

/// What the cache keeps of one scope at one delivery position.
pub(crate) struct Cut {
    pub(crate) position: DeliveryPosition,
    /// The visible heads of the scope's groups here.
    heads: Option<DeliveryHeads>,
    /// The scope's view here.
    pub(crate) view: Option<CutView>,
    /// The commit after this position.
    step: Option<Step>,
}

impl Cut {
    pub(crate) fn new(position: DeliveryPosition) -> Self {
        Self {
            position,
            heads: None,
            view: None,
            step: None,
        }
    }

    /// The scope's version at `next`, if the step kept here ends there.
    pub(crate) fn version_at(&self, next: DeliveryPosition) -> Option<&Frontier> {
        let step = self.step.as_ref().filter(|step| step.next == next)?;
        Some(&step.version)
    }

    /// Keeps what `other`, of the same position, has and this does not.
    pub(crate) fn fill(&mut self, other: Self) {
        self.heads = self.heads.take().or(other.heads);
        self.view = self.view.take().or(other.view);
        self.step = self.step.take().or(other.step);
    }

    /// Estimated bytes, or `None` when the view cannot say.
    pub(crate) fn charge(&self) -> Option<u64> {
        let heads = self.heads.as_ref().map_or(0, |h| h.heap_bytes() as u64);
        let step = self.step.as_ref().map_or(0, |s| s.held);
        let view = match &self.view {
            Some(view) => view.charge()?,
            None => 0,
        };
        (size_of::<Self>() as u64)
            .checked_add(heads)?
            .checked_add(step)?
            .checked_add(view)
    }
}

/// The delivery groups a scope follows, its own first.
fn groups(branch: BranchId, scope: Scope) -> Vec<(Target, BranchId)> {
    match scope {
        Scope::Tree => vec![(Target::Tree, branch)],
        Scope::Document(doc) => vec![(Target::Doc(doc), branch), (Target::Tree, branch)],
    }
}

/// Joins adjacent inserts of one op into maximal runs, so that how a replica
/// happens to hold them does not show. Deletes arrive joined from the
/// reporting, op by op.
fn join(edits: Vec<RunEdit>) -> Vec<RunEdit> {
    let mut joined: Vec<RunEdit> = Vec::with_capacity(edits.len());
    for edit in edits {
        if let Some(RunEdit::Insert {
            pos,
            op,
            offset,
            len,
        }) = joined.last_mut()
            && let RunEdit::Insert {
                pos: next_pos,
                op: next_op,
                offset: next_offset,
                len: more,
            } = edit
            && *op == next_op
            && *offset + *len == next_offset
            && *pos + *len == next_pos
        {
            *len += more;
            continue;
        }
        joined.push(edit);
    }
    joined.shrink_to_fit();
    joined
}

fn missing() -> StoreError {
    StoreError::StoreCorrupt("stream run")
}

fn text_bytes(view: &TextView, runs: &[RunEdit]) -> Result<u64> {
    let mut bytes = 0u64;
    for run in runs {
        if let RunEdit::Insert {
            op, offset, len, ..
        } = *run
        {
            let (_, chars) = view.text_of(op, offset, len).ok_or_else(missing)?;
            bytes = bytes.saturating_add(chars.map(|c| c.len_utf8() as u64).sum());
        }
    }
    Ok(bytes)
}

/// Offers the changes of `step` until the page is full, from an offset its
/// list holds.
fn emit(
    step: &Step,
    view: Option<&TextView>,
    mut at: StreamOffset,
    sink: &mut dyn FnMut(StreamChange<'_>) -> Taken,
) -> Result<StreamStep> {
    while at.change < step.changes.len() {
        let taken = match &step.changes {
            Changes::Tree(list) => sink(StreamChange::Tree(&list[at.change])) == Taken::All,
            Changes::Text { runs, .. } => match runs[at.change] {
                RunEdit::Delete { pos, len } => {
                    sink(StreamChange::Delete { pos, len }) == Taken::All
                }
                RunEdit::Insert {
                    pos,
                    op,
                    offset,
                    len,
                } => {
                    let piece = (len - at.scalars).min(OFFER);
                    let view = view.ok_or_else(missing)?;
                    let (author, chars) = view
                        .text_of(op, offset + at.scalars, piece)
                        .ok_or_else(missing)?;
                    let text: String = chars.collect();
                    let run = TextRun {
                        op,
                        offset: offset + at.scalars,
                        len: piece,
                        author,
                    };
                    let taken = match sink(StreamChange::Insert {
                        pos: pos + at.scalars,
                        run,
                        text: &text,
                    }) {
                        Taken::All => piece,
                        Taken::Scalars(n) => n.min(piece),
                        Taken::Nothing => 0,
                    };
                    at.scalars += taken;
                    if taken == piece && at.scalars < len {
                        continue;
                    }
                    taken == piece
                }
            },
        };
        if !taken {
            return Ok(StreamStep::Part(at));
        }
        at = StreamOffset {
            change: at.change + 1,
            scalars: 0,
        };
    }
    Ok(StreamStep::Commit {
        position: step.next,
        version: step.version.clone(),
    })
}

impl Engine {
    /// N3: the delivery position of the last commit whose views are updated,
    /// the raise at open included.
    pub fn delivery_position(&self) -> DeliveryPosition {
        self.views.tip()
    }

    /// N4: the cut a stream of `scope` opens at: the latest position and the
    /// scope's version there.
    pub fn stream_open(
        &self,
        branch: BranchId,
        scope: Scope,
    ) -> Result<(DeliveryPosition, Frontier)> {
        // A proposal's groups come merged with `MAIN`'s by the parents' cover.
        let heads = self.reader.delivery_tip_heads(&groups(branch, scope))?;
        Ok((heads.position(), self.version_of(scope, &heads)?))
    }

    /// The scope's version at a position a client resumes from, or why the
    /// delivery log cannot serve it.
    pub fn stream_resume(
        &mut self,
        branch: BranchId,
        scope: Scope,
        at: DeliveryPosition,
    ) -> Result<std::result::Result<Frontier, LiveCutInvalid>> {
        if let Err(reason) = self.reader.live_cut(at, &[])? {
            return Ok(Err(reason));
        }
        let key = (scope.target(), branch);
        let mut cut = self.views.take_cut(key, at).unwrap_or_else(|| Cut::new(at));
        let heads = match cut.heads.take() {
            Some(heads) => heads,
            None => match self.scan(branch, scope, at)? {
                Ok(heads) => heads,
                Err(reason) => return Ok(Err(reason)),
            },
        };
        let version = self.version_of(scope, &heads)?;
        cut.heads = Some(heads);
        self.views.put_cut(key, cut);
        Ok(Ok(version))
    }

    /// The scope's version at `next`, for the `commit.end` of a commit whose
    /// changes a stream has had. It is the kept step's, so a stream that
    /// another has overtaken scans no delivery rows for it: it reads the one
    /// row that checks `next`. With no step it is what [Self::stream_resume]
    /// reads.
    pub fn stream_version(
        &mut self,
        branch: BranchId,
        scope: Scope,
        next: DeliveryPosition,
    ) -> Result<std::result::Result<Frontier, LiveCutInvalid>> {
        // The log first: what the cache holds never outlives its position.
        if let Err(reason) = self.reader.live_cut(next, &[])? {
            return Ok(Err(reason));
        }
        match self.views.step_version((scope.target(), branch), next) {
            Some(version) => Ok(Ok(version.clone())),
            None => self.stream_resume(branch, scope, next),
        }
    }

    /// N5: offers `sink` the changes of the commit after `at`, from `offset`,
    /// until it has taken them all or the page is full. A failure ends the call
    /// like any read's: the store goes on unless it is corrupt.
    pub fn stream_page(
        &mut self,
        branch: BranchId,
        scope: Scope,
        at: DeliveryPosition,
        offset: StreamOffset,
        limit: StreamLimit,
        sink: &mut dyn FnMut(StreamChange<'_>) -> Taken,
    ) -> Result<StreamStep> {
        let result = self.page(branch, scope, at, offset, limit, sink);
        // Some of it is found outside a read, which would have stopped.
        if let Err(error) = &result
            && error.class() == ErrorClass::Corrupt
        {
            self.reader.stop_after_commit_error(error);
        }
        result
    }

    fn page(
        &mut self,
        branch: BranchId,
        scope: Scope,
        at: DeliveryPosition,
        offset: StreamOffset,
        limit: StreamLimit,
        sink: &mut dyn FnMut(StreamChange<'_>) -> Taken,
    ) -> Result<StreamStep> {
        // The log first: what the cache holds never outlives its position. A
        // position it serves has the whole row of the commit after it.
        let tip = match self.reader.live_cut(at, &[])? {
            Err(reason) => return Ok(StreamStep::Invalid(reason)),
            Ok(cut) => cut.high_water == at.number,
        };
        let key = (scope.target(), branch);
        // Every page keeps the mark: the commits after it record their steps.
        self.views.follow(key);
        if tip {
            // Followed, and so in use: the view is what the next commit
            // records from.
            self.views.renew_live(key);
            return Ok(StreamStep::Tip);
        }
        let mut here = self.views.take_cut(key, at).unwrap_or_else(|| Cut::new(at));
        // A step a commit recorded lies beside the replica that brought the
        // stream here. The live view serves its characters, so the replica
        // goes. Without one the replica is advanced, as if no step were kept.
        // So it is for a step another stream built: the commits after it may
        // have recorded none, and the replica is what reads them.
        if here.view.is_some()
            && let Some(step) = &here.step
        {
            // A tree's step holds its changes: the replica another follower
            // left at its end is all this one needs beside it.
            let tree = matches!(step.changes, Changes::Tree(_));
            if step.recorded && self.views.live_holds(key, step.next)
                || tree && self.views.cut_holds_view(key, step.next.number)
            {
                here.view = None;
            } else {
                here.step = None;
            }
        }
        let mut next = None;
        if here.step.is_none() {
            next = match self.build_step(branch, scope, &mut here)? {
                Ok(next) => Some(next),
                Err(reason) => return Ok(StreamStep::Invalid(reason)),
            };
        }
        let step = here.step.as_ref().expect("the step was built");
        #[cfg(feature = "testkit")]
        if next.is_none() && step.recorded {
            self.recorded_served += 1;
        }
        if step.changes.len() > limit.changes || step.changes.bytes() > limit.text_bytes {
            // The stream ends here; what was built for it is not kept.
            return Ok(StreamStep::TooLarge);
        }
        // A kept step: the stream's heads go on by its commit, as a built
        // step's do, so the next one costs no scan of the delivery rows.
        if next.is_none()
            && let Some(mut heads) = here.heads.take()
        {
            match self.reader.advance_delivery(&mut heads)? {
                Ok(Some(_)) => {
                    let heads = Some(heads);
                    next = Some(Cut {
                        heads,
                        ..Cut::new(step.next)
                    });
                }
                Ok(None) => return Err(StoreError::StoreCorrupt("delivery tip")),
                Err(reason) => return Ok(StreamStep::Invalid(reason)),
            }
        }
        // A stream that holds no replica goes on by the live view, a tree
        // stream too: the pages renew it as the writes do.
        if next.as_ref().is_none_or(|cut| cut.view.is_none()) {
            self.views.renew_live(key);
        }
        let outcome = if !step.changes.holds(offset) {
            StreamStep::BadOffset
        } else {
            let mut view = None;
            if let (ViewTarget::Doc(_), false) = (key.0, step.changes.len() == 0) {
                // Any view of the document that holds the commit will do.
                let held = next.as_ref().and_then(|cut: &Cut| cut.view.as_ref());
                view = match held {
                    Some(CutView::Text(view)) => Some(&**view),
                    _ => {
                        let live = self.views.live_text(key, step.next);
                        live.or_else(|| self.views.stream_text(key, step.next.number))
                    }
                };
                if view.is_none() {
                    let mut cut = next.take().unwrap_or_else(|| Cut::new(step.next));
                    cut.view = Some(self.load_view(key, &step.heads)?);
                    next = Some(cut);
                    view = match next.as_ref().and_then(|cut| cut.view.as_ref()) {
                        Some(CutView::Text(view)) => Some(&**view),
                        _ => None,
                    };
                }
            }
            emit(step, view, offset, sink)?
        };
        self.views.put_cut(key, here);
        if let Some(next) = next {
            self.views.put_cut(key, next);
        }
        Ok(outcome)
    }

    /// Keeps the step a commit recorded for a followed view as the stream's
    /// entry at the position before it. A step whose view is not there is not
    /// kept, and the cache may have no room for one: the stream builds it. An
    /// error ends the commit as an error of the update does; a run the view
    /// does not hold is corruption.
    pub(crate) fn keep_step(&mut self, record: Recorded) -> Result<()> {
        let key = (record.scope.target(), record.branch);
        // The cache may have dropped the view the commit updated: then there
        // is nothing to read the step from, and the cut stays as it is.
        if !self.views.live_holds(key, record.next) {
            return Ok(());
        }
        let changes = match record.delta {
            RecordedDelta::Text(runs) => {
                let runs = join(runs);
                #[cfg(feature = "testkit")]
                let runs = self.test_spoiled(runs);
                let view = self.views.live_text(key, record.next).ok_or_else(missing)?;
                let bytes = text_bytes(view, &runs)?;
                Changes::Text { runs, bytes }
            }
            RecordedDelta::Tree(list) => Changes::Tree(list),
        };
        // The tree's tip is its heads as they are, and a stream's version is
        // their maximal members. A document's tip already is, and one head is.
        let step = Step::new(record.next, record.version, record.heads, changes, true);
        // The live view serves this step's characters. A replica a stream held
        // here left in the commit's update, before its trim.
        let mut cut = Cut::new(record.at);
        cut.step = Some(step);
        self.views.put_cut(key, cut);
        Ok(())
    }

    /// Testkit: drops every stream entry of the view cache.
    #[cfg(feature = "testkit")]
    pub fn evict_stream_cuts(&mut self) {
        self.views.evict_cuts();
    }

    /// Testkit: drops every live view of the cache but the `MAIN` tree.
    #[cfg(feature = "testkit")]
    pub fn evict_live_views(&mut self) {
        self.views.evict_live();
    }

    /// Testkit: the commits at which a mark set from now on ends. At 0 no
    /// commit records a step.
    #[cfg(feature = "testkit")]
    pub fn test_set_mark_commits(&mut self, commits: u16) {
        self.views.set_mark_commits(commits);
    }

    /// Testkit: the next update of a document view reports a run it does not
    /// hold.
    #[cfg(feature = "testkit")]
    pub fn test_spoil_next_update(&mut self) {
        self.views.spoil_update = true;
    }

    /// Testkit: the next recorded document step names a run no view holds.
    #[cfg(feature = "testkit")]
    pub fn test_spoil_next_record(&mut self) {
        self.spoil_record = true;
    }

    #[cfg(feature = "testkit")]
    fn test_spoiled(&mut self, mut runs: Vec<RunEdit>) -> Vec<RunEdit> {
        if std::mem::take(&mut self.spoil_record) {
            runs.push(RunEdit::Insert {
                pos: 0,
                op: deve_model::OpId([0xff; 32]),
                offset: 0,
                len: 1,
            });
        }
        runs
    }

    /// Testkit: the marks held.
    #[cfg(feature = "testkit")]
    pub fn test_marks(&self) -> usize {
        self.views.marks()
    }

    /// Testkit: changes walked to charge steps since last taken.
    #[cfg(feature = "testkit")]
    pub fn test_take_charged_changes(&self) -> u64 {
        WALKED.replace(0)
    }

    /// Testkit: cache entries looked at for a stream's replica since last taken.
    #[cfg(feature = "testkit")]
    pub fn test_take_stream_visits(&self) -> u64 {
        self.views.take_visits()
    }

    /// Testkit: pages that found a step a commit recorded.
    #[cfg(feature = "testkit")]
    pub fn test_recorded_served(&self) -> u64 {
        self.recorded_served
    }

    /// The scope's visible heads at `at`, read from the delivery rows after it.
    fn scan(
        &mut self,
        branch: BranchId,
        scope: Scope,
        at: DeliveryPosition,
    ) -> Result<std::result::Result<DeliveryHeads, LiveCutInvalid>> {
        self.views.count_scan();
        self.reader.delivery_heads(at, &groups(branch, scope))
    }

    /// A scope's version from the visible heads of its groups (S2 §5.3): the
    /// tree's are its version, `T`; a document's is `heads_L(D ∪ T)`.
    /// Covering between admitted ops does not change, so the current cut
    /// answers for a past position.
    fn version_of(&self, scope: Scope, heads: &DeliveryHeads) -> Result<Frontier> {
        if let Scope::Tree = scope {
            return Ok(heads.heads()[0].clone());
        }
        let union: Frontier = heads
            .heads()
            .iter()
            .flat_map(|group| group.iter().copied())
            .collect();
        self.reader.at_cut(|cut| version::maximal(&cut, &union))
    }

    fn load_view(&mut self, key: (ViewTarget, BranchId), heads: &Frontier) -> Result<CutView> {
        let views = &mut self.views;
        self.reader.at_cut(|cut| views.load_cut(&cut, key, heads))
    }

    /// Computes the commit after `here`, and gives what stands after it.
    fn build_step(
        &mut self,
        branch: BranchId,
        scope: Scope,
        here: &mut Cut,
    ) -> Result<std::result::Result<Cut, LiveCutInvalid>> {
        let at = here.position;
        let key = (scope.target(), branch);
        let mut heads = match here.heads.take() {
            Some(heads) => heads,
            None => match self.scan(branch, scope, at)? {
                Ok(heads) => heads,
                Err(reason) => return Ok(Err(reason)),
            },
        };
        let before = heads.heads()[0].clone();
        let tip = StoreError::StoreCorrupt("delivery tip");
        let commit = match self.reader.delivery_commit(at)? {
            Ok(Some(commit)) => commit,
            Ok(None) => return Err(tip),
            Err(reason) => return Ok(Err(reason)),
        };
        match self.reader.advance_delivery(&mut heads)? {
            Ok(Some(_)) => {}
            Ok(None) => return Err(tip),
            Err(reason) => return Ok(Err(reason)),
        }
        let target = key.0.target();
        let touched = commit
            .admissions
            .iter()
            .any(|a| a.target == target && (a.branch == branch || a.branch == BranchId::MAIN));
        // A commit that leaves the scope alone leaves its view as it is.
        let mut view = here.view.take();
        let changes = match key.0 {
            ViewTarget::Doc(_) if touched => {
                let mut text = match view {
                    Some(CutView::Text(text)) => text,
                    _ => match self.load_view(key, &before)? {
                        CutView::Text(text) => text,
                        CutView::Tree(_) => return Err(missing()),
                    },
                };
                let mut edits = RunEdits::default();
                if !self.reader.update_text(&mut text, &commit, &mut edits)? {
                    return Ok(Err(LiveCutInvalid::Evicted));
                }
                let runs = join(edits.into_runs());
                let bytes = text_bytes(&text, &runs)?;
                view = Some(CutView::Text(text));
                Changes::Text { runs, bytes }
            }
            ViewTarget::Doc(_) => Changes::Text {
                runs: Vec::new(),
                bytes: 0,
            },
            ViewTarget::Tree if touched => {
                let mut tree = match view {
                    Some(CutView::Tree(tree)) => tree,
                    _ => match self.load_view(key, &before)? {
                        CutView::Tree(tree) => tree,
                        CutView::Text(_) => return Err(missing()),
                    },
                };
                let old = tree.nodes();
                if !self.reader.update_tree(&mut tree, &commit)? {
                    return Ok(Err(LiveCutInvalid::Evicted));
                }
                let list = self
                    .reader
                    .at_cut(|cut| tree_changes(&cut, old, tree.nodes()))?;
                view = Some(CutView::Tree(tree));
                Changes::Tree(list)
            }
            ViewTarget::Tree => Changes::Tree(Vec::new()),
        };
        let next = commit.position();
        let version = self.version_of(scope, &heads)?;
        let own = heads.heads()[0].clone();
        here.step = Some(Step::new(next, version, own, changes, false));
        Ok(Ok(Cut {
            position: next,
            heads: Some(heads),
            view,
            step: None,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::OpId;

    /// What a stream's entry holds beside its view: each set of heads is a
    /// tree of its own, with room for eleven names.
    #[test]
    fn a_cut_is_charged_for_the_nodes_its_sets_hold() {
        let position = DeliveryPosition {
            generation: [0; 16],
            number: 0,
            fingerprint: [0; 32],
        };
        let one = Frontier::from([OpId([1; 32])]);
        let mut cut = Cut::new(position);
        let bare = cut.charge().unwrap();
        let changes = Changes::Tree(Vec::new());
        cut.step = Some(Step::new(position, one.clone(), one, changes, false));
        assert!(cut.charge().unwrap() >= bare + 2 * 11 * 32);
    }
}
