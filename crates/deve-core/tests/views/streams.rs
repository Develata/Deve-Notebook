//! Streams over the delivery log (P6 part 7b). What a stream reads page by page
//! is compared with the events `Engine::subscribe` reports from the live views,
//! and the state it builds with a snapshot at the version it was given.

mod live;
mod net;

use super::*;
use deve_core::Subscription;
use deve_core::{
    CommitEvent, Node, StreamChange, StreamLimit, StreamOffset, StreamStep, Taken, TextChange,
    TextRun, TreeChange, ViewDelta, WideScope,
};
use deve_ledger::store::{
    DeliveryBudget, DeliveryPosition, ErrorClass, LiveCutInvalid, StoreError, ViewUpdateFault,
    ViewUpdatePoint, with_view_update_fault,
};
use deve_model::ActorId;
use deve_model::IntentKey;
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

const NO_LIMIT: StreamLimit = StreamLimit {
    changes: usize::MAX,
    text_bytes: u64::MAX,
};

type Scalar = (OpId, u32, char, ActorId);

/// Joins adjacent inserts of one op, as the pages of one run arrive apart.
fn joined(edits: &[TextChange]) -> Vec<TextChange> {
    let mut out: Vec<TextChange> = Vec::new();
    for edit in edits {
        if let Some(TextChange::Insert { pos, run, text }) = out.last_mut()
            && let TextChange::Insert {
                pos: next_pos,
                run: next,
                text: more,
            } = edit
            && run.op == next.op
            && run.offset + run.len == next.offset
            && *pos + run.len == *next_pos
        {
            run.len += next.len;
            text.push_str(more);
            continue;
        }
        out.push(edit.clone());
    }
    out
}

/// The version of `scope` as a walk of the history derives it from `version`.
fn walked(e: &Engine, branch: BranchId, scope: Scope, version: &Frontier) -> Frontier {
    let docs = match scope {
        Scope::Tree => BTreeSet::new(),
        Scope::Document(doc) => BTreeSet::from([doc]),
    };
    let at = At::Frontier(version.clone());
    e.scope_version(branch, &at, WideScope::Docs(&docs))
        .unwrap()
}

/// The changes of one commit, as a stream read them.
#[derive(Debug, Default, Eq, PartialEq)]
struct Read {
    text: Vec<TextChange>,
    tree: Vec<TreeChange>,
}

/// A client of one stream: the state it has built and where it stands.
struct Client {
    branch: BranchId,
    scope: Scope,
    position: DeliveryPosition,
    version: Frontier,
    text: Vec<Scalar>,
    tree: BTreeMap<NodeId, Node>,
}

impl Client {
    fn open(e: &mut Engine, branch: BranchId, scope: Scope) -> Self {
        let (position, version) = e.stream_open(branch, scope).unwrap();
        Self {
            branch,
            scope,
            position,
            version,
            text: Vec::new(),
            tree: BTreeMap::new(),
        }
    }

    /// One page of at most `size` scalars, deletes and tree changes.
    fn page(
        &self,
        e: &mut Engine,
        offset: StreamOffset,
        size: u32,
        read: &mut Read,
    ) -> deve_ledger::store::Result<StreamStep> {
        let mut left = size;
        e.stream_page(
            self.branch,
            self.scope,
            self.position,
            offset,
            NO_LIMIT,
            &mut |change| {
                if left == 0 {
                    return Taken::Nothing;
                }
                match change {
                    StreamChange::Insert { pos, run, text } => {
                        let n = run.len.min(left);
                        left -= n;
                        read.text.push(TextChange::Insert {
                            pos,
                            run: TextRun { len: n, ..run },
                            text: text.chars().take(n as usize).collect(),
                        });
                        if n == run.len {
                            Taken::All
                        } else {
                            Taken::Scalars(n)
                        }
                    }
                    StreamChange::Delete { pos, len } => {
                        left -= 1;
                        read.text.push(TextChange::Delete { pos, len });
                        Taken::All
                    }
                    StreamChange::Tree(change) => {
                        left -= 1;
                        read.tree.push(change.clone());
                        Taken::All
                    }
                }
            },
        )
    }

    /// The next commit, page by page, or `None` at the tip. `between` runs
    /// before each page.
    fn commit(
        &mut self,
        e: &mut Engine,
        size: u32,
        between: &mut dyn FnMut(&mut Engine),
    ) -> Option<Read> {
        let mut offset = StreamOffset::default();
        let mut pages = Pages::new(MOST_PAGES);
        let mut read = Read::default();
        loop {
            between(e);
            match self.page(e, offset, size, &mut read).unwrap() {
                StreamStep::Tip => {
                    assert_eq!(offset, StreamOffset::default());
                    return None;
                }
                StreamStep::Part(next) => {
                    pages.follow(Some(&next));
                    offset = next;
                }
                StreamStep::Commit { position, version } => {
                    assert_eq!(position.number, self.position.number + 1);
                    self.position = position;
                    self.version = version;
                    read.text = joined(&read.text);
                    return Some(read);
                }
                other => panic!("{other:?}"),
            }
        }
    }

    /// Applies what a commit changed, as a client does.
    fn apply(&mut self, read: &Read) {
        for edit in &read.text {
            match edit {
                TextChange::Insert { pos, run, text } => {
                    assert_eq!(text.chars().count(), run.len as usize);
                    let pos = *pos as usize;
                    self.text.splice(
                        pos..pos,
                        text.chars()
                            .enumerate()
                            .map(|(i, ch)| (run.op, run.offset + i as u32, ch, run.author)),
                    );
                }
                TextChange::Delete { pos, len } => {
                    self.text.drain(*pos as usize..(*pos + *len) as usize);
                }
            }
        }
        for change in &read.tree {
            assert_eq!(self.tree.remove(&change.id), change.before);
            if let Some(after) = &change.after {
                self.tree.insert(change.id, after.clone());
            }
        }
    }

    /// Against a snapshot read at the stream's version, not through the stream.
    fn check_state(&self, e: &mut Engine) {
        if self.version.is_empty() {
            assert!(self.text.is_empty() && self.tree.is_empty());
            return;
        }
        let at = At::Frontier(self.version.clone());
        match self.scope {
            Scope::Document(doc) => {
                let page = document(e, self.branch, &at, doc).1;
                let expected: Vec<_> = char_ids(&page)
                    .into_iter()
                    .zip(page.text.chars())
                    .zip(
                        page.runs
                            .iter()
                            .flat_map(|r| std::iter::repeat_n(r.author, r.len as usize)),
                    )
                    .map(|(((op, offset), ch), author)| (op, offset, ch, author))
                    .collect();
                assert_eq!(self.text, expected, "{:?}", self.branch);
            }
            Scope::Tree => {
                let page = e
                    .view_get(self.branch, &at, Scope::Tree, None, ALL)
                    .unwrap();
                let SnapshotPage::Tree(items) = page.items else {
                    panic!("tree page")
                };
                let expected: BTreeMap<_, _> = items.into_iter().map(|n| (n.id, n)).collect();
                assert_eq!(self.tree, expected, "{:?}", self.branch);
            }
        }
    }

    /// Against the event of the commit just read.
    fn check_event(&self, event: &CommitEvent, read: &Read) {
        let view = event
            .views
            .iter()
            .find(|v| v.branch == self.branch && v.scope == self.scope)
            .expect("a view for every subscription");
        match &view.delta {
            ViewDelta::Text(edits) => assert_eq!(read.text, joined(edits), "{:?}", self.branch),
            ViewDelta::Tree(changes) => assert_eq!(&read.tree, changes, "{:?}", self.branch),
        }
        assert_eq!(
            self.version, view.version,
            "{:?} {:?}",
            self.branch, self.scope
        );
    }
}

/// Six streams over the deliveries of one engine, lagging and evicting as told.
struct Follow {
    engine: Engine,
    subscriptions: Vec<Subscription>,
    clients: Vec<Client>,
    events: BTreeMap<u64, Arc<CommitEvent>>,
    cuts: Vec<(BranchId, Scope, DeliveryPosition, Frontier)>,
    evict: Vec<bool>,
    pages: usize,
    size: u32,
    /// Commits read that changed something in their scope.
    changed: usize,
    _directory: tempfile::TempDir,
}

impl Follow {
    fn new(world: &World, budget: u64, evict: &[bool], size: u32) -> Self {
        let (directory, mut engine) = engine(budget);
        bootstrap(&mut engine, world);
        let doc = id(world, "c0");
        let keys: Vec<_> = [MAIN, branch("B"), branch("C")]
            .into_iter()
            .flat_map(|b| [(b, Scope::Document(doc)), (b, Scope::Tree)])
            .collect();
        let subscriptions = keys
            .iter()
            .map(|&(b, s)| engine.subscribe(b, s).unwrap())
            .collect();
        let clients: Vec<_> = keys
            .iter()
            .map(|&(b, s)| Client::open(&mut engine, b, s))
            .collect();
        let tip = engine.delivery_position();
        assert!(clients.iter().all(|c| c.position == tip));
        Self {
            engine,
            subscriptions,
            clients,
            events: BTreeMap::new(),
            cuts: Vec::new(),
            evict: evict.to_vec(),
            pages: 0,
            size,
            changed: 0,
            _directory: directory,
        }
    }

    /// One delivery, and so at most one commit.
    fn deliver(&mut self, ops: &[&Signed]) {
        deliver(&mut self.engine, ops);
        for subscription in &self.subscriptions {
            while let Ok(event) = subscription.try_recv() {
                self.events.insert(event.position.number, event);
            }
        }
    }

    /// Every stream reads up to the tip.
    fn drain(&mut self) {
        let reader = self.engine.test_reader();
        let Self {
            engine,
            clients,
            events,
            cuts,
            evict,
            pages,
            size,
            changed,
            ..
        } = self;
        for client in clients {
            let mut commits = Pages::new(MOST_PAGES);
            let mut at = client.position;
            while let Some(read) = client.commit(engine, *size, &mut |e| {
                if evict[*pages % evict.len()] {
                    e.evict_stream_cuts();
                }
                *pages += 1;
            }) {
                // The ledger gives the admissions the event names, in order.
                let commit = reader.delivery_commit(at).unwrap().unwrap().unwrap();
                at = client.position;
                assert_eq!(
                    commit.admissions,
                    events[&client.position.number].admissions
                );
                commits.follow(Some(&client.position.number));
                *changed += usize::from(read != Read::default());
                client.check_event(&events[&client.position.number], &read);
                client.apply(&read);
                client.check_state(engine);
                let held = engine.test_cache_charges();
                assert!(held.charged <= u128::from(held.budget), "{held:?}");
                cuts.push((
                    client.branch,
                    client.scope,
                    client.position,
                    client.version.clone(),
                ));
            }
            assert_eq!(client.position, engine.delivery_position());
            // The version a stream has is the one its history gives.
            assert_eq!(
                walked(engine, client.branch, client.scope, &client.version),
                client.version
            );
            // A stream opened now stands where this one has got to.
            let opened = engine.stream_open(client.branch, client.scope).unwrap();
            assert_eq!(
                opened,
                (client.position, client.version.clone()),
                "{:?} {:?}",
                client.branch,
                client.scope
            );
        }
    }

    /// A resumed stream is given the version the stream had there.
    fn resume_everywhere(&mut self) {
        self.engine.evict_stream_cuts();
        for (b, scope, position, version) in &self.cuts {
            let resumed = self.engine.stream_resume(*b, *scope, *position).unwrap();
            assert_eq!(resumed.as_ref(), Ok(version));
            // So a page may read at it as it is, whatever was committed since.
            assert_eq!(&walked(&self.engine, *b, *scope, version), version);
        }
    }
}

/// Fixture ops the random deliveries draw on: inserts, deletes, undos,
/// reverts and moves, on `MAIN` and two proposals.
const POOL: [&str; 29] = [
    "c0", "t0", "tX", "g2", "g3", "k1", "uP", "uA", "m1", "g7", "e1", "e1b", "s1", "s2", "s3",
    "k2", "k3", "k4", "v1", "u", "w", "su", "tm", "m2", "m3", "tu", "uRoot", "x8", "x8d",
];

/// Drives the streams over commits drawn from [`POOL`] and gives how many
/// commits changed something a stream saw.
fn follow(
    budget: u64,
    commits: &[Vec<usize>],
    drain: &[bool],
    evict: &[bool],
    size: u32,
) -> (usize, u64) {
    let w = World::build();
    let mut run = Follow::new(&w, budget, evict, size);
    let all: Vec<usize> = (0..POOL.len()).collect();
    let chunks = commits.iter().map(Vec::as_slice).chain(all.chunks(3));
    for (step, chunk) in chunks.enumerate() {
        let ops: Vec<_> = chunk.iter().map(|&i| w.get(POOL[i])).collect();
        run.deliver(&ops);
        if drain[step % drain.len()] {
            run.drain();
        }
    }
    run.drain();
    let scans = run.engine.take_view_work().scans;
    run.resume_everywhere();
    (run.changed, scans)
}

/// One random edit of the document: how far back its parents are, what it
/// does, and two numbers placing it.
type Edit = (usize, u8, u16, u16);

/// The signed ops of generated edits of the document `c0`, concurrent ones
/// included, written one by one against an engine of their own.
fn write(w: &World, edits: &[Edit]) -> Vec<Signed> {
    let doc = id(w, "c0");
    let (_directory, mut writer) = engine(u64::MAX);
    bootstrap(&mut writer, w);
    admit(&mut writer, &[w.get("c0")]);
    let template = w.get("tX").op.clone();
    let author = template.author;
    let mut made: Vec<Signed> = Vec::new();
    // The ops no later op names as a parent.
    let mut heads = Vec::<OpId>::new();
    for (n, &(back, kind, at, len)) in edits.iter().enumerate() {
        // Parents: the heads, or one op a few back, which makes this one
        // concurrent with those after it.
        let parents: Frontier = match made.len().checked_sub(1) {
            None => Frontier::root(),
            Some(last) if back > 0 => [made[last.saturating_sub(back)].id].into_iter().collect(),
            Some(_) => heads.iter().copied().collect(),
        };
        let length = if parents.is_empty() {
            0
        } else {
            let reader = writer.test_reader();
            let view = reader.text_view(doc, &parents, MAIN).unwrap();
            view.unwrap().0.text().chars().count() as u32
        };
        let mut op = template.clone();
        op.intent = IntentId::from_u64(2000 + n as u64);
        op.auth_deps = f(w, ["c0"]);
        op.parents = parents.clone();
        op.payload = match kind {
            1 if length > 0 => {
                let pos = u32::from(at) % length;
                Payload::Delete {
                    pos,
                    len: 1 + u32::from(len) % (length - pos),
                }
            }
            2 if n > 0 => Payload::Undo {
                target: IntentKey {
                    author,
                    intent: IntentId::from_u64(2000 + u64::from(at) % n as u64),
                },
            },
            _ => Payload::Insert {
                pos: u32::from(at) % (length + 1),
                text: "aé🐍\nz".chars().take(1 + usize::from(len) % 5).collect(),
            },
        };
        let op = signed(op, "D1");
        // An undo with nothing left to undo is refused.
        if deliver(&mut writer, &[&op]).responses != [Response::New(State::Admitted)] {
            continue;
        }
        heads.retain(|id| !parents.contains(id));
        heads.push(op.id);
        made.push(op);
    }
    made
}

/// Drives the streams over generated edits, `per` of them to a commit.
/// Returns the commits that changed something a stream saw.
fn follow_edits(budget: u64, edits: &[Edit], per: usize, evict: &[bool], size: u32) -> usize {
    let w = World::build();
    let made = write(&w, edits);
    let mut run = Follow::new(&w, budget, evict, size);
    run.deliver(&[w.get("c0")]);
    for chunk in made.chunks(per) {
        run.deliver(&chunk.iter().collect::<Vec<_>>());
        run.drain();
    }
    run.resume_everywhere();
    run.changed
}

#[test]
fn streams_follow_every_fixture_commit() {
    let one_each: Vec<_> = (0..POOL.len()).map(|i| vec![i]).collect();
    let mut scans = Vec::new();
    for budget in [0, 6_000, u64::MAX] {
        let (changed, kept) = follow(budget, &one_each, &[true], &[false], 1);
        assert!(changed > 20);
        scans.push(kept);
        assert!(follow(budget, &one_each, &[false, false, false, true], &[true], 3).0 > 20);
        // From the end, ops wait and a later commit wakes them.
        let reversed: Vec<_> = one_each.iter().rev().cloned().collect();
        follow(budget, &reversed, &[true], &[false], 2);
        // An insert and what removes it, in one commit.
        let all = vec![(0..POOL.len()).collect()];
        follow(budget, &all, &[true], &[false, true], 2);
    }
    // The middle budget keeps some of what the streams build, and not all.
    assert!(scans[0] > scans[1] && scans[1] > scans[2], "{scans:?}");
}

#[test]
fn a_commits_runs_are_offered_joined() {
    // An insert into the middle of another splits it inside the replica. After
    // that second insert is deleted, deleting all of the first and undoing it
    // gives the kernel two adjacent runs of one op.
    let w = World::build();
    let edits: [Edit; 5] = [
        (0, 0, 0, 2),
        (0, 0, 2, 0),
        (0, 1, 2, 0),
        (0, 1, 0, 2),
        (0, 2, 3, 0),
    ];
    // Rebuilt for every page, the list and its offsets are still the same.
    for (budget, evict) in [(0, false), (u64::MAX, true), (0, true)] {
        follow_edits(budget, &edits, 1, &[evict], 1);
    }
    let ops = write(&w, &edits);
    let (_dir, mut e) = engine(u64::MAX);
    bootstrap(&mut e, &w);
    admit_names(&mut e, &w, &["c0"]);
    let mut client = Client::open(&mut e, MAIN, Scope::Document(id(&w, "c0")));
    for op in &ops {
        admit(&mut e, &[op]);
    }
    let tip = e.delivery_position().number;
    while client.position.number + 1 < tip {
        client.commit(&mut e, u32::MAX, &mut |_| {}).unwrap();
    }
    // The last commit, as the stream offers it, before any client joins it.
    let mut offered = Vec::new();
    let step = e
        .stream_page(
            MAIN,
            client.scope,
            client.position,
            StreamOffset::default(),
            NO_LIMIT,
            &mut |change| {
                let StreamChange::Insert { pos, run, .. } = change else {
                    panic!("{change:?}")
                };
                offered.push((pos, run.offset, run.len));
                Taken::All
            },
        )
        .unwrap();
    assert!(matches!(step, StreamStep::Commit { .. }), "{step:?}");
    assert_eq!(offered, [(0, 0, 3)]);
}

#[test]
fn streams_follow_a_long_run_of_concurrent_edits() {
    // A fixed scatter of parents, kinds and positions.
    let edits: Vec<Edit> = (0u32..60)
        .map(|n| {
            let h = n.wrapping_add(1).wrapping_mul(2_654_435_761);
            (
                (h >> 24) as usize % 5,
                ((h >> 16) % 3) as u8,
                (h >> 4) as u16,
                (h >> 11) as u16,
            )
        })
        .collect();
    for budget in [0, u64::MAX] {
        assert!(follow_edits(budget, &edits, 3, &[false, false, true], 2) > 30);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]
    #[test]
    fn streams_follow_random_commits(
        commits in prop::collection::vec(prop::collection::vec(0usize..POOL.len(), 1..6), 1..14),
        drain in prop::collection::vec(any::<bool>(), 1..6),
        evict in prop::collection::vec(any::<bool>(), 1..7),
        size in 1u32..6,
    ) {
        for budget in [0, 6_000, u64::MAX] {
            follow(budget, &commits, &drain, &evict, size);
        }
    }

    /// The list a commit reads as does not depend on how its view was built:
    /// the streams' views and the live ones hold the same edits split
    /// differently.
    #[test]
    fn streams_follow_concurrent_edits(
        edits in prop::collection::vec((0usize..5, 0u8..3, any::<u16>(), any::<u16>()), 1..30),
        per in 1usize..5,
        evict in prop::collection::vec(prop::bool::weighted(0.3), 1..9),
        size in 1u32..5,
    ) {
        for budget in [0, u64::MAX] {
            follow_edits(budget, &edits, per, &evict, size);
        }
    }
}

/// An engine with the document `c0` and one open stream of it, two commits
/// behind: two inserts, one of several scalars, then a grant and a delete.
fn behind() -> (tempfile::TempDir, Engine, Client) {
    let w = World::build();
    let (directory, mut e) = engine(u64::MAX);
    bootstrap(&mut e, &w);
    admit_names(&mut e, &w, &["c0"]);
    let client = Client::open(&mut e, MAIN, Scope::Document(id(&w, "c0")));
    admit_names(&mut e, &w, &["t0", "tX"]);
    admit_names(&mut e, &w, &["g7", "e1"]);
    (directory, e, client)
}

#[test]
fn an_evicted_entry_costs_one_scan_and_changes_nothing() {
    // Kept: one scan for the whole stream.
    let (_dir, mut e, mut client) = behind();
    e.evict_stream_cuts();
    e.take_view_work();
    let first = client.commit(&mut e, 1, &mut |_| {}).unwrap();
    let second = client.commit(&mut e, 1, &mut |_| {}).unwrap();
    assert!(client.commit(&mut e, 1, &mut |_| {}).is_none());
    assert_eq!(e.take_view_work().scans, 1);
    assert!(first.text.len() > 1, "{first:?}");

    // Evicted between two pages of the first commit.
    let (_dir, mut e, mut client) = behind();
    e.evict_stream_cuts();
    e.take_view_work();
    let mut page = 0;
    let split = client
        .commit(&mut e, 1, &mut |e| {
            page += 1;
            if page == 2 {
                e.evict_stream_cuts();
            }
        })
        .unwrap();
    assert!(page > 1);
    assert_eq!(split, first);
    assert_eq!(client.commit(&mut e, 1, &mut |_| {}).unwrap(), second);
    assert_eq!(e.take_view_work().scans, 2);

    // Evicted between the two commits.
    let (_dir, mut e, mut client) = behind();
    e.evict_stream_cuts();
    e.take_view_work();
    assert_eq!(client.commit(&mut e, 1, &mut |_| {}).unwrap(), first);
    e.evict_stream_cuts();
    assert_eq!(client.commit(&mut e, 1, &mut |_| {}).unwrap(), second);
    assert_eq!(e.take_view_work().scans, 2);
}

#[test]
fn a_second_stream_at_a_position_scans_no_delivery_rows_again() {
    let (_dir, mut e, mut client) = behind();
    let position = client.position;
    e.take_view_work();
    let first = client.commit(&mut e, 2, &mut |_| {}).unwrap();
    assert_eq!(e.take_view_work().scans, 1);
    client.position = position;
    assert_eq!(client.commit(&mut e, 2, &mut |_| {}).unwrap(), first);
    assert_eq!(e.take_view_work().scans, 0);
}

#[test]
fn a_page_that_fails_ends_like_any_read() {
    let faults = [
        (ViewUpdatePoint::Entry(1), ViewUpdateFault::Io),
        (ViewUpdatePoint::LiveCut, ViewUpdateFault::Io),
        (ViewUpdatePoint::Entry(1), ViewUpdateFault::Corrupt),
        (ViewUpdatePoint::Entry(1), ViewUpdateFault::RedbCorrupt),
    ];
    for (point, fault) in faults {
        let (_dir, mut e, mut client) = behind();
        let mut read = Read::default();
        let result = with_view_update_fault(point, fault, || {
            client.page(&mut e, StreamOffset::default(), 1, &mut read)
        });
        assert!(read.text.is_empty());
        let reader = e.test_reader();
        match fault {
            ViewUpdateFault::Io => {
                assert!(matches!(result, Err(StoreError::Io(_))), "{result:?}");
                assert!(reader.initialized().unwrap());
                assert!(client.commit(&mut e, 1, &mut |_| {}).is_some());
            }
            // Corruption found by any read stops the store.
            ViewUpdateFault::Corrupt | ViewUpdateFault::RedbCorrupt => {
                let error = result.unwrap_err();
                assert_eq!(error.class(), ErrorClass::Corrupt, "{error:?}");
                assert!(matches!(
                    reader.initialized(),
                    Err(StoreError::StoreStopped)
                ));
            }
        }
    }
}

#[test]
fn a_page_offers_nothing_over_its_limit_and_stays_put() {
    let (_dir, mut e, client) = behind();
    let limits = [
        StreamLimit {
            changes: 1,
            ..NO_LIMIT
        },
        StreamLimit {
            text_bytes: 1,
            ..NO_LIMIT
        },
    ];
    for limit in limits {
        let step = e
            .stream_page(
                MAIN,
                client.scope,
                client.position,
                StreamOffset::default(),
                limit,
                &mut |change| panic!("{change:?}"),
            )
            .unwrap();
        assert_eq!(step, StreamStep::TooLarge);
        let kept = e.test_cache_charges().entries;
        assert!(
            kept.iter().all(|entry| entry.position.is_none()),
            "{kept:?}"
        );
    }
    let start = StreamOffset::default();
    let step = client.page(&mut e, start, 0, &mut Read::default()).unwrap();
    assert_eq!(step, StreamStep::Part(start));
}

#[test]
fn a_position_the_log_cannot_serve_resets_the_stream() {
    let (_dir, mut e, mut client) = behind();
    let scope = client.scope;
    let at = client.position;
    let tip = e.delivery_position();
    assert_eq!(tip.number, at.number + 2);
    let cases = [
        (
            DeliveryPosition {
                fingerprint: tip.fingerprint,
                ..at
            },
            LiveCutInvalid::PrefixMismatch,
        ),
        (
            DeliveryPosition {
                number: tip.number + 1,
                ..tip
            },
            LiveCutInvalid::AheadOfHead,
        ),
    ];
    for (position, reason) in cases {
        client.position = position;
        let step = client.page(&mut e, StreamOffset::default(), 1, &mut Read::default());
        assert_eq!(step.unwrap(), StreamStep::Invalid(reason));
        assert_eq!(e.stream_resume(MAIN, scope, position).unwrap(), Err(reason));
    }
    client.position = tip;
    assert!(client.commit(&mut e, 1, &mut |_| {}).is_none());
}

#[test]
fn a_commit_the_delivery_log_does_not_keep_resets_a_stream_behind_it() {
    // A row over its own budget is abbreviated; one over the whole log's
    // budget is written and evicted in one transaction.
    let budgets = [
        DeliveryBudget {
            row_bytes: 150,
            ..Default::default()
        },
        DeliveryBudget {
            total_bytes: 180,
            ..Default::default()
        },
    ];
    for delivery in budgets {
        let w = World::build();
        let directory = tempfile::tempdir().unwrap();
        let options = Options {
            delivery,
            ..Options::default()
        };
        let store =
            Store::create(directory.path(), &descriptor(), repo("R1"), options, CLOCK).unwrap();
        let mut e = view_engine(store, directory.path(), u64::MAX).unwrap();
        bootstrap(&mut e, &w);
        admit_names(&mut e, &w, &["c0"]);
        let scope = Scope::Document(id(&w, "c0"));
        let client = Client::open(&mut e, MAIN, scope);
        let events = e.subscribe(MAIN, scope).unwrap();
        e.view_get(MAIN, &At::Tip, scope, None, ALL).unwrap();
        // A page at the tip: the commit records its step, and the log's
        // refusal stands all the same.
        let at_tip = client.page(&mut e, StreamOffset::default(), 1, &mut Read::default());
        assert_eq!(at_tip.unwrap(), StreamStep::Tip);
        admit_names(&mut e, &w, &["t0", "tX", "m1"]);
        // The resident views still get the whole event.
        assert!(!events.try_recv().unwrap().reset);
        let step = client.page(&mut e, StreamOffset::default(), 1, &mut Read::default());
        assert_eq!(step.unwrap(), StreamStep::Invalid(LiveCutInvalid::Evicted));
    }
}

#[test]
fn a_stream_replays_what_the_live_views_missed() {
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    bootstrap(&mut e, &w);
    admit_names(&mut e, &w, &["c0"]);
    let scope = Scope::Document(id(&w, "c0"));
    let events = e.subscribe(MAIN, scope).unwrap();
    e.view_get(MAIN, &At::Tip, scope, None, ALL).unwrap();
    let mut client = Client::open(&mut e, MAIN, scope);
    // The engine loses one commit's information: its views stand behind the
    // log until the next commit, which resets them.
    e.test_skip_next_commit_info();
    admit_names(&mut e, &w, &["t0"]);
    assert!(events.try_recv().is_err());
    let read = client.commit(&mut e, 1, &mut |_| {}).unwrap();
    client.apply(&read);
    client.check_state(&mut e);
    admit_names(&mut e, &w, &["tX"]);
    assert!(events.try_recv().unwrap().reset);
    let read = client.commit(&mut e, 1, &mut |_| {}).unwrap();
    client.apply(&read);
    client.check_state(&mut e);
    assert_eq!(client.text.len(), 3);
}

#[test]
fn an_offset_no_page_gave_is_refused_and_stops_nothing() {
    let (_dir, mut e, mut client) = behind();
    let past = [
        StreamOffset {
            change: 9,
            scalars: 0,
        },
        StreamOffset {
            change: 2,
            scalars: 0,
        },
        StreamOffset {
            change: 2,
            scalars: 1,
        },
        StreamOffset {
            change: 0,
            scalars: 2,
        },
    ];
    // The first refusal builds the commit's list; the others replay nothing.
    client
        .page(&mut e, past[0], 9, &mut Read::default())
        .unwrap();
    e.take_view_work();
    for offset in past {
        let step = client.page(&mut e, offset, 9, &mut Read::default());
        assert_eq!(step.unwrap(), StreamStep::BadOffset, "{offset:?}");
    }
    assert_eq!(e.take_view_work().loads, 0);
    // The second commit's one change is a delete: it has no scalars to skip,
    // and it is the last.
    client.commit(&mut e, 9, &mut |_| {}).unwrap();
    for (change, scalars) in [(0, 1), (1, 0)] {
        let offset = StreamOffset { change, scalars };
        let step = client.page(&mut e, offset, 9, &mut Read::default());
        assert_eq!(step.unwrap(), StreamStep::BadOffset, "{offset:?}");
    }
    assert!(e.test_reader().initialized().unwrap());
    assert!(client.commit(&mut e, 9, &mut |_| {}).is_some());
}

#[test]
fn a_long_insert_is_offered_in_bounded_pieces() {
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    bootstrap(&mut e, &w);
    admit_names(&mut e, &w, &["c0"]);
    let client = Client::open(&mut e, MAIN, Scope::Document(id(&w, "c0")));
    let long: String = "abcdé".repeat(2_000);
    let mut op = w.get("tX").op.clone();
    op.parents = Frontier::root();
    op.auth_deps = f(&w, ["c0"]);
    op.payload = Payload::Insert {
        pos: 0,
        text: long.clone(),
    };
    admit(&mut e, &[&signed(op, "D1")]);
    let mut pieces = Vec::new();
    let step = e
        .stream_page(
            MAIN,
            client.scope,
            client.position,
            StreamOffset::default(),
            NO_LIMIT,
            &mut |change| {
                let StreamChange::Insert { pos, run, text } = change else {
                    panic!("{change:?}")
                };
                assert_eq!((pos, text.chars().count()), (run.offset, run.len as usize));
                pieces.push(text.to_owned());
                Taken::All
            },
        )
        .unwrap();
    assert!(matches!(step, StreamStep::Commit { .. }), "{step:?}");
    assert_eq!(pieces.len(), 3);
    assert!(pieces.iter().all(|p| p.chars().count() <= 4096));
    assert_eq!(pieces.concat(), long);
    let mut client = client;
    let at = client.position;
    for size in [1_000, 4_096, 5_000] {
        client.position = at;
        let read = client
            .commit(&mut e, size, &mut |e| e.evict_stream_cuts())
            .unwrap();
        let [TextChange::Insert { text, .. }] = &read.text[..] else {
            panic!("{size}: {:?}", read.text.len())
        };
        assert_eq!(text, &long, "{size}");
    }
}

#[test]
fn a_reopened_engine_opens_streams_at_its_log() {
    let (directory, e, client) = behind();
    let tip = e.delivery_position();
    let version = e.stream_open(MAIN, client.scope).unwrap().1;
    e.close().unwrap();
    let store = Store::open(directory.path(), repo("R1"), Options::default(), CLOCK).unwrap();
    let e = view_engine(store, directory.path(), 0).unwrap();
    assert_eq!(
        e.delivery_position(),
        e.test_reader().live_tip(&[]).unwrap().position
    );
    assert_eq!(e.delivery_position().number, tip.number);
    assert_eq!(e.stream_open(MAIN, client.scope).unwrap().1, version);
}

/// Takes each stream to the tip, and compares the version it holds, the one
/// an open gives and the one a resume gives with the version of a read.
fn check_versions(e: &mut Engine, clients: &mut [Client]) {
    for client in clients {
        while client.commit(e, u32::MAX, &mut |_| {}).is_some() {}
        let (b, scope) = (client.branch, client.scope);
        let read = e.view_get(b, &At::Tip, scope, None, ALL).unwrap().version;
        assert_eq!(client.version, read, "commit on {b:?} {scope:?}");
        let opened = e.stream_open(b, scope).unwrap().1;
        assert_eq!(opened, read, "open on {b:?} {scope:?}");
        let resumed = e.stream_resume(b, scope, client.position).unwrap();
        assert_eq!(resumed, Ok(read), "resume on {b:?} {scope:?}");
    }
}

/// The tree's version is `T`, its heads along the tree's own parents (S2
/// §5.3): a head that another names only in `auth_deps` stays one, for a
/// stream as for a read.
#[test]
fn a_tree_stream_gives_the_version_a_read_gives() {
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    bootstrap(&mut e, &w);
    admit_names(&mut e, &w, &["g2", "c0"]);
    // A node made as `c0` is, on `parents`, with `after` as its dependencies.
    let node = |proposal: bool, parents: OpId, after: Frontier, n: u64| {
        let mut op = w.get("c0").op.clone();
        op.parents = [parents].into();
        op.auth_deps = after;
        op.intent = IntentId::from_u64(n);
        if proposal {
            let delegated = &w.get("k1").op;
            op.branch = branch("B");
            op.signer = delegated.signer;
            op.author = delegated.author;
            op.grant = delegated.grant;
        }
        let Payload::Move(moved) = &mut op.payload else {
            panic!("{:?}", op.payload)
        };
        moved.name = format!("{n}.md");
        signed(op, if proposal { "K" } else { "D1" })
    };
    let (c0, g2) = (w.id("c0"), w.id("g2"));
    let first = node(false, c0, Frontier::root(), 4001);
    // Beside `first` in the tree, after it in the ledger.
    let second = node(false, c0, [first.id].into(), 4002);
    let hidden = node(true, c0, [first.id, g2].into(), 4003);
    // Over `second`, so `second` is no head of the proposal.
    let over = node(true, second.id, [g2].into(), 4004);
    let branches = [MAIN, branch("B")];
    let mut clients = branches.map(|b| Client::open(&mut e, b, Scope::Tree));
    for op in [&first, &second, &hidden, &over] {
        admit(&mut e, &[op]);
        check_versions(&mut e, &mut clients);
    }
    assert_eq!(clients[0].version, [first.id, second.id].into());
    assert_eq!(clients[1].version, [first.id, hidden.id, over.id].into());
}

/// Three siblings on each DAG, the third naming the first only in `auth_deps`,
/// then an op past the other two (`commands/control/branches.rs`). The tree
/// keeps all the heads, the document's version does not.
#[test]
fn streams_give_the_versions_of_reads_over_three_siblings() {
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    bootstrap(&mut e, &w);
    admit_names(&mut e, &w, &["c0", "m1", "t0"]);
    let doc = Scope::Document(id(&w, "c0"));
    let mut clients = [Scope::Tree, doc].map(|s| Client::open(&mut e, MAIN, s));
    let mut text = w.get("tX").op.clone();
    let mut tree = w.get("m2").op.clone();
    // In turns: the text ops at even places, the tree ops at odd ones.
    let mut ids: Vec<OpId> = Vec::new();
    for n in 0..4u64 {
        text.intent = IntentId::from_u64(90 + n);
        tree.intent = text.intent;
        if n == 2 {
            text.auth_deps = [ids[0]].into();
            tree.auth_deps = [ids[1]].into();
        }
        if n == 3 {
            text.parents = [ids[2], ids[4]].into();
            tree.parents = [ids[3], ids[5]].into();
        }
        for op in [&text, &tree] {
            let op = signed(op.clone(), "D1");
            admit(&mut e, &[&op]);
            ids.push(op.id);
            check_versions(&mut e, &mut clients);
        }
    }
    assert!(clients[0].version.contains(&ids[1]));
    assert!(!clients[1].version.contains(&ids[0]));
}

/// N4: the position and the heads come from one read transaction. A document's
/// reduction is a second read, which admitted ops never change.
#[test]
fn a_stream_opens_at_one_read_of_the_log() {
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    bootstrap(&mut e, &w);
    let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for (scope, most) in [(Scope::Tree, 1), (Scope::Document(id(&w, "c0")), 2)] {
        let counted = reads.clone();
        reads.store(0, std::sync::atomic::Ordering::Relaxed);
        let observe = move |point, _| {
            if point == deve_core::Point::ReaderSnapshot {
                counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        };
        let opened = deve_core::with_point_observer(observe, || e.stream_open(MAIN, scope));
        assert_eq!(opened.unwrap().0, e.delivery_position());
        assert_eq!(
            reads.load(std::sync::atomic::Ordering::Relaxed),
            most,
            "{scope:?}"
        );
    }
}

/// A follower brings a replica to a position whose tree step another has
/// built and passed: the replica at the step's end is the other's, so the
/// step serves this one too and its changes are not built again.
#[test]
fn a_second_tree_follower_uses_the_kept_step() {
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    bootstrap(&mut e, &w);
    let mut behind = Client::open(&mut e, MAIN, Scope::Tree);
    admit_names(&mut e, &w, &["c0"]);
    let mut ahead = Client::open(&mut e, MAIN, Scope::Tree);
    admit_names(&mut e, &w, &["m1"]);
    let built = ahead.commit(&mut e, 8, &mut |_| {}).unwrap();
    behind.commit(&mut e, 8, &mut |_| {}).unwrap();
    e.test_take_charged_changes();
    assert_eq!(behind.commit(&mut e, 8, &mut |_| {}).unwrap(), built);
    assert!(!built.tree.is_empty(), "{built:?}");
    assert_eq!(e.test_take_charged_changes(), 0);
}
