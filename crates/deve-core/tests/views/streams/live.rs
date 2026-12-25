//! Followed views (P6 part 9, option C): the step a commit records and the one
//! a stream builds give the same pages. Two engines take the same deliveries,
//! reads, evictions and pages, and one of them records no step.

use super::*;
use deve_core::{CommandAnswer, Session};
use deve_ledger::store::{RequestStatus, StoreError, ViewUpdateFault, with_view_update_fault};
use deve_model::Target;
use deve_model::request::{Command, CommandBase, EditInput, Splice};
use std::path::Path;

/// One change a page offered, whole.
#[derive(Debug, Eq, PartialEq)]
enum Offer {
    Insert(u32, TextRun, String),
    Delete(u32, u32),
    Tree(TreeChange),
}

/// What a page did, without the generation, which each store draws.
#[derive(Debug, Eq, PartialEq)]
enum Did {
    Tip,
    TooLarge,
    Part(StreamOffset),
    Commit(u64, Frontier),
}

/// A stream, how far into the next commit it is, and what it has of it.
struct Follower {
    client: Client,
    offset: StreamOffset,
    read: Read,
}

impl Follower {
    fn open(e: &mut Engine, branch: BranchId, scope: Scope) -> Self {
        Self {
            client: Client::open(e, branch, scope),
            offset: StreamOffset::default(),
            read: Read::default(),
        }
    }

    /// One page of at most `size` scalars, deletes and tree changes: what was
    /// offered, as offered, and what the page did. The client applies a commit
    /// when its last page arrives.
    fn page(&mut self, e: &mut Engine, size: u32) -> (Vec<Offer>, Did) {
        self.page_within(e, size, NO_LIMIT)
    }

    fn page_within(&mut self, e: &mut Engine, size: u32, limit: StreamLimit) -> (Vec<Offer>, Did) {
        let mut offers = Vec::new();
        let mut left = size;
        let read = &mut self.read;
        let step = e.stream_page(
            self.client.branch,
            self.client.scope,
            self.client.position,
            self.offset,
            limit,
            &mut |change| {
                if left == 0 {
                    return Taken::Nothing;
                }
                match change {
                    StreamChange::Insert { pos, run, text } => {
                        offers.push(Offer::Insert(pos, run, text.to_owned()));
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
                        offers.push(Offer::Delete(pos, len));
                        left -= 1;
                        read.text.push(TextChange::Delete { pos, len });
                        Taken::All
                    }
                    StreamChange::Tree(change) => {
                        offers.push(Offer::Tree(change.clone()));
                        left -= 1;
                        read.tree.push(change.clone());
                        Taken::All
                    }
                }
            },
        );
        assert!(step.is_ok(), "a page failed: {step:?}");
        let step = step.unwrap();
        let did = match step {
            StreamStep::Tip => Did::Tip,
            StreamStep::TooLarge => Did::TooLarge,
            StreamStep::Part(next) => {
                self.offset = next;
                Did::Part(next)
            }
            StreamStep::Commit { position, version } => {
                assert_eq!(position.number, self.client.position.number + 1);
                self.client.position = position;
                self.client.version = version.clone();
                self.offset = StreamOffset::default();
                let mut read = std::mem::take(&mut self.read);
                read.text = joined(&read.text);
                self.client.apply(&read);
                Did::Commit(position.number, version)
            }
            other => panic!("{other:?}"),
        };
        (offers, did)
    }

    /// Pages to the tip, and gives the commits read.
    fn drain(&mut self, e: &mut Engine) -> usize {
        let mut pages = Pages::new(MOST_PAGES);
        let mut commits = 0;
        loop {
            match self.page(e, u32::MAX).1 {
                Did::Tip => return commits,
                Did::Commit(number, _) => {
                    commits += 1;
                    pages.follow(Some(&(number, StreamOffset::default())));
                }
                Did::Part(next) => pages.follow(Some(&(self.client.position.number, next))),
                Did::TooLarge => unreachable!("no limit"),
            }
        }
    }
}

struct Side {
    engine: Engine,
    streams: Vec<Follower>,
    _directory: tempfile::TempDir,
}

/// Two engines fed alike. The first records the steps of followed views, the
/// second builds every step.
struct Pair {
    sides: [Side; 2],
    /// Pages of the first side that found a recorded step, stream by stream.
    served: [u64; STREAMS],
}

#[derive(Clone, Copy, Debug)]
enum Act {
    /// A tip read of one stream's scope, which loads its live view.
    Read(usize),
    Page(usize, u32),
    /// A page of at most so many changes and bytes of text.
    Limited(usize, usize, u64),
    Drain(usize),
    EvictLive,
    /// Only the side that records nothing loses its live views, so that what
    /// the other reads from its own is held against another view.
    EvictBuiltLive,
    EvictCuts,
    /// The views of the next commit are not told of it.
    Skip,
}

const STREAMS: usize = 6;

impl Pair {
    fn new(w: &World, budget: u64, mark: u16) -> Self {
        let sides = [mark, 0].map(|mark| {
            let (directory, mut engine) = engine(budget);
            bootstrap(&mut engine, w);
            engine.test_set_mark_commits(mark);
            let doc = id(w, "c0");
            let streams = [MAIN, branch("B"), branch("C")]
                .into_iter()
                .flat_map(|b| [(b, Scope::Document(doc)), (b, Scope::Tree)])
                .map(|(b, s)| Follower::open(&mut engine, b, s))
                .collect();
            Side {
                engine,
                streams,
                _directory: directory,
            }
        });
        Self {
            sides,
            served: [0; STREAMS],
        }
    }

    fn deliver(&mut self, ops: &[&Signed]) -> Vec<Response> {
        let [a, b] = &mut self.sides;
        let responses = deliver(&mut a.engine, ops).responses;
        assert_eq!(responses, deliver(&mut b.engine, ops).responses);
        responses
    }

    /// The same page of one stream on both sides.
    fn page(&mut self, i: usize, size: u32, limit: StreamLimit) -> Did {
        let [a, b] = &mut self.sides;
        let before = a.engine.test_recorded_served();
        let recorded = a.streams[i].page_within(&mut a.engine, size, limit);
        self.served[i] += a.engine.test_recorded_served() - before;
        let built = b.streams[i].page_within(&mut b.engine, size, limit);
        assert_eq!(recorded, built, "stream {i}");
        recorded.1
    }

    fn drain(&mut self, i: usize) {
        let mut pages = Pages::new(MOST_PAGES);
        loop {
            let did = self.page(i, u32::MAX, NO_LIMIT);
            let stream = &self.sides[0].streams[i];
            match did {
                Did::Tip => return,
                Did::Commit(..) | Did::Part(_) => {
                    pages.follow(Some(&(stream.client.position.number, stream.offset)));
                }
                Did::TooLarge => unreachable!("no limit"),
            }
        }
    }

    fn act(&mut self, act: Act) {
        match act {
            Act::Page(i, size) => {
                self.page(i, size, NO_LIMIT);
            }
            Act::Limited(i, changes, text_bytes) => {
                let limit = StreamLimit {
                    changes,
                    text_bytes,
                };
                self.page(i, u32::MAX, limit);
            }
            Act::Drain(i) => self.drain(i),
            Act::Read(i) => {
                let loaded = self.sides.each_mut().map(|side| {
                    let client = &side.streams[i].client;
                    let (branch, scope) = (client.branch, client.scope);
                    side.engine
                        .view_get(branch, &At::Tip, scope, None, ALL)
                        .is_ok()
                });
                assert_eq!(loaded[0], loaded[1]);
            }
            Act::EvictLive => {
                for side in &mut self.sides {
                    side.engine.evict_live_views();
                }
            }
            Act::EvictBuiltLive => self.sides[1].engine.evict_live_views(),
            Act::EvictCuts => {
                for side in &mut self.sides {
                    side.engine.evict_stream_cuts();
                }
            }
            Act::Skip => {
                for side in &mut self.sides {
                    side.engine.test_skip_next_commit_info();
                }
            }
        }
    }

    /// Every stream is at the tip and its view is live: a commit records.
    fn follow_all(&mut self) {
        for i in 0..STREAMS {
            self.act(Act::Drain(i));
            self.act(Act::Read(i));
        }
    }

    /// One more commit on `MAIN` with every view live again. Gives the
    /// recorded steps each stream then finds.
    fn last_commit(&mut self, w: &World) -> [u64; STREAMS] {
        // An act may have left the next commit untold: the first of these
        // takes that, and the second shows the views the gap.
        for n in [900, 901] {
            let op = prepends(w, &mut self.sides[0].engine, 1, n).remove(0);
            self.deliver(&[&op]);
        }
        self.follow_all();
        let op = prepends(w, &mut self.sides[0].engine, 1, 902).remove(0);
        self.deliver(&[&op]);
        let before = self.served;
        for i in 0..STREAMS {
            self.drain(i);
        }
        std::array::from_fn(|i| self.served[i] - before[i])
    }

    /// Every stream reads to the tip and holds the state a snapshot gives.
    /// Returns the pages of each that found a recorded step.
    fn finish(mut self) -> [u64; STREAMS] {
        for i in 0..STREAMS {
            self.drain(i);
            for side in &mut self.sides {
                side.streams[i].client.check_state(&mut side.engine);
                let position = side.engine.delivery_position();
                assert_eq!(side.streams[i].client.position.number, position.number);
            }
        }
        assert_eq!(self.sides[1].engine.test_recorded_served(), 0);
        self.served
    }
}

fn act() -> impl Strategy<Value = Act> {
    prop_oneof![
        8 => (0..STREAMS, 1u32..6).prop_map(|(i, n)| Act::Page(i, n)),
        10 => (0..STREAMS).prop_map(Act::Drain),
        8 => (0..STREAMS).prop_map(Act::Read),
        2 => (0..STREAMS, 0usize..3, 0u64..8).prop_map(|(i, c, b)| Act::Limited(i, c, b)),
        1 => Just(Act::EvictLive),
        1 => Just(Act::EvictBuiltLive),
        1 => Just(Act::EvictCuts),
        1 => Just(Act::Skip),
    ]
}

/// Mostly budgets that keep steps, and some that keep few or none.
fn budgets() -> impl Strategy<Value = u64> {
    prop_oneof![
        1 => Just(0u64),
        1 => Just(3_000),
        2 => Just(8_000),
        4 => Just(u64::MAX),
    ]
}

/// A mark of 1 records nothing; 2 and 4 end while streams still follow.
fn marks() -> impl Strategy<Value = u16> {
    prop_oneof![
        1 => Just(1u16),
        1 => Just(2),
        2 => Just(4),
        4 => Just(256),
    ]
}

/// [`POOL`] with a few pairs exchanged, so that some ops wait and a later
/// commit wakes them.
fn order() -> impl Strategy<Value = Vec<usize>> {
    prop::collection::vec((0..POOL.len(), 0..POOL.len()), 0..8).prop_map(|swaps| {
        let mut order: Vec<_> = (0..POOL.len()).collect();
        for (a, b) in swaps {
            order.swap(a, b);
        }
        order
    })
}

/// An edit and whether it is made on the proposal `B`.
type BranchEdit = (Edit, bool);

/// The signed ops of generated edits of `c0` on `MAIN` and on `B`, as [`write`]
/// makes them on `MAIN` alone: `MAIN` goes on while the proposal does, so `B`
/// sees `MAIN` heads that none of its own ops covers.
fn write_on(w: &World, edits: &[BranchEdit]) -> Vec<Signed> {
    let doc = id(w, "c0");
    let (_directory, mut writer) = engine(u64::MAX);
    bootstrap(&mut writer, w);
    admit(&mut writer, &[w.get("g2"), w.get("c0")]);
    let template = w.get("tX").op.clone();
    let proposal = w.get("k1").op.clone();
    let mut made: Vec<(Signed, bool)> = Vec::new();
    // The ops visible on `MAIN` and on `B` that no later one names there.
    let mut heads = [Vec::<OpId>::new(), Vec::new()];
    for (n, &((back, kind, at, len), on_b)) in edits.iter().enumerate() {
        let visible: Vec<OpId> = made
            .iter()
            .filter(|(_, b)| on_b || !b)
            .map(|(op, _)| op.id)
            .collect();
        let parents: Frontier = match visible.len().checked_sub(1) {
            None => Frontier::root(),
            Some(last) if back > 0 => [visible[last.saturating_sub(back)]].into_iter().collect(),
            Some(_) => heads[usize::from(on_b)].iter().copied().collect(),
        };
        let side = if on_b { branch("B") } else { MAIN };
        let length = if parents.is_empty() {
            0
        } else {
            let view = writer.test_reader().text_view(doc, &parents, side);
            view.unwrap().unwrap().0.text().chars().count() as u32
        };
        let (mut op, signer) = if on_b {
            (proposal.clone(), "K")
        } else {
            (template.clone(), "D1")
        };
        op.intent = IntentId::from_u64(3000 + n as u64);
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
            _ => Payload::Insert {
                pos: u32::from(at) % (length + 1),
                text: "bé🐍\ny".chars().take(1 + usize::from(len) % 5).collect(),
            },
        };
        let op = signed(op, signer);
        if deliver(&mut writer, &[&op]).responses != [Response::New(State::Admitted)] {
            continue;
        }
        for (b, heads) in heads.iter_mut().enumerate() {
            if b == 1 || !on_b {
                heads.retain(|id| !parents.contains(id));
                heads.push(op.id);
            }
        }
        made.push((op, on_b));
    }
    made.into_iter().map(|(op, _)| op).collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    /// Fixture commits, some out of order, under reads, evictions and pages
    /// that stop inside a commit.
    #[test]
    fn recorded_steps_give_the_pages_built_ones_give(
        order in order(),
        turns in prop::collection::vec(
            (1usize..4, prop::collection::vec(act(), 0..12)),
            4..24,
        ),
        budget in budgets(),
        mark in marks(),
    ) {
        let w = World::build();
        let mut pair = Pair::new(&w, budget, mark);
        pair.deliver(&[w.get("c0"), w.get("t0")]);
        pair.follow_all();
        let mut rest = order.iter().map(|&i| w.get(POOL[i]));
        for (size, acts) in &turns {
            let chunk: Vec<_> = rest.by_ref().take(*size).collect();
            if !chunk.is_empty() {
                pair.deliver(&chunk);
            }
            for &act in acts {
                pair.act(act);
            }
        }
        let last = pair.last_commit(&w);
        if budget == u64::MAX && mark > 1 {
            // The streams of the document.
            prop_assert!(last[0] > 0 && last[2] > 0 && last[4] > 0, "{:?}", last);
        }
        pair.finish();
    }

    /// Generated concurrent edits of one document, on `MAIN` and a proposal.
    #[test]
    fn recorded_steps_follow_concurrent_proposals(
        edits in prop::collection::vec(
            ((0usize..5, 0u8..2, any::<u16>(), any::<u16>()), prop::bool::weighted(0.4)),
            1..30,
        ),
        per in 1usize..4,
        acts in prop::collection::vec(prop::collection::vec(act(), 0..12), 2..10),
        budget in budgets(),
        mark in marks(),
    ) {
        let w = World::build();
        let made = write_on(&w, &edits);
        let mut pair = Pair::new(&w, budget, mark);
        pair.deliver(&[w.get("g2"), w.get("c0")]);
        pair.follow_all();
        for (turn, chunk) in made.chunks(per).enumerate() {
            pair.deliver(&chunk.iter().collect::<Vec<_>>());
            for &act in &acts[turn % acts.len()] {
                pair.act(act);
            }
        }
        let last = pair.last_commit(&w);
        if budget == u64::MAX && mark > 1 {
            prop_assert!(last[0] > 0 && last[2] > 0 && last[4] > 0, "{:?}", last);
        }
        pair.finish();
    }
}

/// Every stream is followed and every view live, so recorded steps serve both
/// documents and trees, on `MAIN` and on proposals, when ops arrive in order
/// and when a late one wakes others.
#[test]
fn recorded_steps_serve_every_fixture_commit() {
    let w = World::build();
    for reversed in [false, true] {
        let mut pool = POOL.to_vec();
        if reversed {
            pool.reverse();
        }
        let mut pair = Pair::new(&w, u64::MAX, 256);
        pair.deliver(&[w.get("c0"), w.get("t0")]);
        for chunk in pool.chunks(2) {
            pair.follow_all();
            pair.deliver(&chunk.iter().map(|name| w.get(name)).collect::<Vec<_>>());
        }
        pair.last_commit(&w);
        let served = pair.finish();
        assert!(served.iter().all(|&n| n > 0), "{reversed}: {served:?}");
    }
}

/// A step of more scalars than one offer holds is offered in the same pieces.
#[test]
fn a_long_recorded_insert_is_offered_in_the_same_pieces() {
    let w = World::build();
    let mut pair = Pair::new(&w, u64::MAX, 256);
    pair.deliver(&[w.get("c0")]);
    pair.follow_all();
    let mut long = prepends(&w, &mut pair.sides[0].engine, 1, 0).remove(0).op;
    long.payload = Payload::Insert {
        pos: 0,
        text: "abé🐍".repeat(2_500),
    };
    pair.deliver(&[&signed(long, "D1")]);
    let served = pair.finish();
    assert!(served[0] > 0, "{served:?}");
}

/// A new generation: both engines refuse the old positions alike, and new
/// streams record again.
#[test]
fn a_new_generation_drops_the_recorded_steps() {
    let w = World::build();
    let mut pair = Pair::new(&w, u64::MAX, 256);
    pair.deliver(&[w.get("c0"), w.get("t0")]);
    pair.follow_all();
    let admitted = vec![Response::New(State::Admitted)];
    let first = prepends(&w, &mut pair.sides[0].engine, 1, 0).remove(0);
    assert_eq!(pair.deliver(&[&first]), admitted);
    let cuts = |e: &Engine| {
        let entries = e.test_cache_charges().entries;
        entries.iter().filter(|c| c.position.is_some()).count()
    };
    assert!(pair.sides[0].engine.test_marks() > 0 && cuts(&pair.sides[0].engine) > 0);
    for side in &mut pair.sides {
        side.engine.rebuild_derived().unwrap();
        assert_eq!((side.engine.test_marks(), cuts(&side.engine)), (0, 0));
        for stream in &side.streams {
            let client = &stream.client;
            let step = side.engine.stream_page(
                client.branch,
                client.scope,
                client.position,
                stream.offset,
                NO_LIMIT,
                &mut |_| Taken::All,
            );
            assert_eq!(
                step.unwrap(),
                StreamStep::Invalid(LiveCutInvalid::NewGeneration)
            );
        }
        for stream in &mut side.streams {
            let (branch, scope) = (stream.client.branch, stream.client.scope);
            *stream = Follower::open(&mut side.engine, branch, scope);
            // The text of `c0` was there before the stream was.
            assert_eq!(stream.client.text.len(), 0);
        }
    }
    // Followed again, an edit is recorded, and its page is the built one.
    pair.follow_all();
    let op = prepends(&w, &mut pair.sides[0].engine, 1, 1).remove(0);
    assert_eq!(pair.deliver(&[&op]), admitted);
    let before = pair.served;
    for i in 0..STREAMS {
        pair.drain(i);
    }
    assert!(pair.served[0] > before[0], "{:?}", pair.served);
}

/// A page past the first offer of a recorded insert, resumed when a later
/// commit has deleted all of it, gives what a built step gives.
#[test]
fn a_long_insert_is_resumed_after_its_deletion() {
    let w = World::build();
    let mut pair = Pair::new(&w, u64::MAX, 256);
    pair.deliver(&[w.get("c0")]);
    pair.follow_all();
    let mut long = prepends(&w, &mut pair.sides[0].engine, 1, 0).remove(0).op;
    long.payload = Payload::Insert {
        pos: 0,
        text: "ab\u{e9}\u{1f40d}".repeat(2_500),
    };
    let long = signed(long, "D1");
    pair.deliver(&[&long]);
    let stopped = StreamOffset {
        change: 0,
        scalars: 4_097,
    };
    assert_eq!(pair.page(0, 4_097, NO_LIMIT), Did::Part(stopped));
    let mut delete = w.get("tX").op.clone();
    delete.intent = IntentId::from_u64(5100);
    delete.parents = [long.id].into();
    delete.auth_deps = f(&w, ["c0"]);
    delete.payload = Payload::Delete {
        pos: 0,
        len: 10_000,
    };
    assert_eq!(
        pair.deliver(&[&signed(delete, "D1")]),
        vec![Response::New(State::Admitted)]
    );
    pair.drain(0);
    // Both pages of the insert and the page of the delete found a record.
    assert_eq!(pair.served[0], 3);
    pair.finish();
}

/// A tree head of a proposal can be in the past of another by a causal
/// dependency and not by a parent. Both stay in the tree's version, which is
/// `T`: a recorded step gives it as the commit's tip has it.
#[test]
fn a_recorded_tree_version_keeps_every_tree_head() {
    let w = World::build();
    let mut pair = Pair::new(&w, u64::MAX, 256);
    pair.deliver(&[w.get("g2"), w.get("c0")]);
    let tree = 1;
    let proposal_tree = 3;
    for i in [tree, proposal_tree] {
        pair.act(Act::Drain(i));
        pair.act(Act::Read(i));
    }
    let node = |signer: &str, on: &Signed, name: &str, after: Frontier, n: u64| {
        let mut op = on.op.clone();
        op.parents = f(&w, ["c0"]);
        op.auth_deps = after;
        op.intent = IntentId::from_u64(n);
        let Payload::Move(moved) = &mut op.payload else {
            panic!("{:?}", op.payload)
        };
        moved.name = name.into();
        signed(op, signer)
    };
    let main = node("D1", w.get("c0"), "main.md", Frontier::root(), 4001);
    let admitted = vec![Response::New(State::Admitted)];
    assert_eq!(pair.deliver(&[&main]), admitted);
    let mut template = w.get("c0").clone();
    template.op.branch = branch("B");
    template.op.signer = w.get("k1").op.signer;
    template.op.author = w.get("k1").op.author;
    template.op.grant = w.get("k1").op.grant;
    let past = [main.id, w.id("g2")].into();
    let hidden = node("K", &template, "proposal.md", past, 4002);
    assert_eq!(pair.deliver(&[&hidden]), admitted);
    for i in [tree, proposal_tree] {
        pair.act(Act::Drain(i));
    }
    assert_eq!(
        pair.sides[0].streams[proposal_tree].client.version,
        [main.id, hidden.id].into()
    );
    assert!(pair.finish()[proposal_tree] > 0);
}

/// A stream opened over a long document, of which every later commit
/// prepends: its client holds exactly the first `n` scalars.
fn check_start(client: &Client, e: &mut Engine, n: usize) {
    let Scope::Document(doc) = client.scope else {
        panic!("a document")
    };
    let page = document(e, MAIN, &At::Frontier(client.version.clone()), doc).1;
    let read: Vec<_> = client
        .text
        .iter()
        .map(|&(op, offset, ..)| (op, offset))
        .collect();
    assert_eq!(read, char_ids(&page)[..n]);
}

/// Bytes of the largest entry a stream has in the view cache.
fn largest_stream_entry(e: &Engine) -> u64 {
    e.test_cache_charges()
        .entries
        .iter()
        .filter(|entry| entry.position.is_some())
        .map(|entry| entry.bytes.unwrap())
        .max()
        .unwrap_or(0)
}

/// A replica of `c0` after this insert is far over this, and an entry's sets
/// of heads, each a tree of its own, are under it.
const NO_REPLICA: u64 = 4_096;

/// The document `c0` with 8,000 scalars, so that a replica of it shows.
fn long_document(w: &World, budget: u64) -> (tempfile::TempDir, Engine, Scope) {
    let (directory, mut e) = engine(budget);
    bootstrap(&mut e, w);
    admit_names(&mut e, w, &["c0"]);
    let mut long = w.get("tX").op.clone();
    long.parents = Frontier::root();
    long.auth_deps = f(w, ["c0"]);
    long.payload = Payload::Insert {
        pos: 0,
        text: "abcdefgh".repeat(1_000),
    };
    admit(&mut e, &[&signed(long, "D1")]);
    let scope = Scope::Document(id(w, "c0"));
    (directory, e, scope)
}

/// `n` inserts at the start of the document, each after the one before it.
fn prepends(w: &World, e: &mut Engine, n: u64, from: u64) -> Vec<Signed> {
    let doc = id(w, "c0");
    let mut parents = e
        .test_reader()
        .live_tip(&[(Target::Doc(doc), MAIN)])
        .unwrap()
        .heads[0]
        .clone();
    (from..from + n)
        .map(|i| {
            let mut op = w.get("tX").op.clone();
            op.intent = IntentId::from_u64(5000 + i);
            op.parents = parents.clone();
            op.auth_deps = f(w, ["c0"]);
            op.payload = Payload::Insert {
                pos: 0,
                text: "x".into(),
            };
            let op = signed(op, "D1");
            parents = [op.id].into();
            op
        })
        .collect()
}

fn read_tip(e: &mut Engine, scope: Scope) {
    e.view_get(MAIN, &At::Tip, scope, None, NonZeroUsize::MIN)
        .unwrap();
}

#[test]
fn a_stream_of_a_followed_view_holds_no_replica() {
    let w = World::build();
    let (_dir, mut e, scope) = long_document(&w, u64::MAX);
    let mut stream = Follower::open(&mut e, MAIN, scope);
    assert_eq!(stream.drain(&mut e), 0);
    read_tip(&mut e, scope);
    e.take_view_work();
    for op in prepends(&w, &mut e, 5, 0) {
        admit(&mut e, &[&op]);
        assert_eq!(stream.drain(&mut e), 1);
        assert!(largest_stream_entry(&e) < NO_REPLICA);
    }
    let work = e.take_view_work();
    assert_eq!((work.loads, work.scans), (0, 0), "{work:?}");
    assert_eq!(e.test_recorded_served(), 5);
    check_start(&stream.client, &mut e, 5);
}

/// A stream behind builds up to the recorded steps, with a replica, and drops
/// the replica there.
#[test]
fn a_stream_behind_drops_its_replica_at_the_recorded_steps() {
    let w = World::build();
    let (_dir, mut e, scope) = long_document(&w, u64::MAX);
    let mut stream = Follower::open(&mut e, MAIN, scope);
    for op in prepends(&w, &mut e, 2, 0) {
        admit(&mut e, &[&op]);
    }
    assert!(matches!(stream.page(&mut e, u32::MAX).1, Did::Commit(..)));
    assert!(largest_stream_entry(&e) > NO_REPLICA);
    read_tip(&mut e, scope);
    for op in prepends(&w, &mut e, 3, 2) {
        admit(&mut e, &[&op]);
    }
    e.take_view_work();
    assert_eq!(stream.drain(&mut e), 4);
    assert_eq!(e.test_recorded_served(), 3);
    assert!(largest_stream_entry(&e) < NO_REPLICA);
    assert_eq!(e.take_view_work().loads, 0);
    check_start(&stream.client, &mut e, 5);
}

/// Commits that leave the followed view alone record nothing: the stream
/// builds those steps, from the heads it carried over the recorded ones.
#[test]
fn heads_are_carried_over_recorded_steps() {
    let w = World::build();
    let (_dir, mut e, scope) = long_document(&w, u64::MAX);
    let mut stream = Follower::open(&mut e, MAIN, scope);
    assert_eq!(stream.drain(&mut e), 0);
    read_tip(&mut e, scope);
    e.take_view_work();
    let mut tree: Frontier = [w.id("c0")].into();
    let edits = prepends(&w, &mut e, 4, 0);
    for (n, op) in edits.iter().enumerate() {
        admit(&mut e, &[op]);
        // A commit of the tree alone, and one of another document.
        let mut node = w.get("c0").op.clone();
        node.intent = IntentId::from_u64(9000 + n as u64);
        node.parents = tree.clone();
        let Payload::Move(moved) = &mut node.payload else {
            panic!("{:?}", node.payload)
        };
        moved.name = format!("other-{n}.md");
        let node = signed(node, "D1");
        tree = [node.id].into();
        admit(&mut e, &[&node]);
        let mut text = w.get("tX").op.clone();
        text.target = Target::Doc(NodeId(node.id.0));
        text.parents = Frontier::root();
        text.auth_deps = [node.id].into();
        text.intent = IntentId::from_u64(9100 + n as u64);
        admit(&mut e, &[&signed(text, "D1")]);
        assert_eq!(stream.drain(&mut e), 3);
    }
    let work = e.take_view_work();
    assert_eq!((work.loads, work.scans), (0, 1), "{work:?}");
    check_start(&stream.client, &mut e, 4);
}

#[test]
fn a_mark_ends_at_its_256th_commit() {
    let w = World::build();
    let (_dir, mut e, scope) = long_document(&w, u64::MAX);
    let mut stream = Follower::open(&mut e, MAIN, scope);
    assert_eq!(stream.drain(&mut e), 0);
    read_tip(&mut e, scope);
    for op in prepends(&w, &mut e, 260, 0) {
        admit(&mut e, &[&op]);
    }
    let steps = e.test_cache_charges().entries;
    let steps = steps.iter().filter(|entry| entry.position.is_some());
    assert_eq!(steps.count(), 255);
    e.take_view_work();
    assert_eq!(stream.drain(&mut e), 260);
    assert_eq!(e.test_recorded_served(), 255);
    // The rest it builds, from one replay.
    assert_eq!(e.take_view_work().loads, 1);
    // Its pages marked the view again.
    for op in prepends(&w, &mut e, 1, 260) {
        admit(&mut e, &[&op]);
    }
    assert_eq!(stream.drain(&mut e), 1);
    assert_eq!(e.test_recorded_served(), 256);
}

/// A session of the host's key as one author. `g1` names two, so a grant of
/// its own binds `P`, and the session opens before `g1` (D69).
fn bound(e: &mut Engine, w: &World) -> Session {
    let mut own = w.get("g1").op.clone();
    own.intent = IntentId::from_u64(981);
    let author = w.get("tX").op.author;
    let Payload::Grant(grant) = &mut own.payload else {
        panic!("{:?}", own.payload)
    };
    grant.authors.retain(|entry| entry.actor == author);
    admit(e, &[&signed(own, "R")]);
    let session = e.open_session(key("D1")).unwrap();
    admit_names(e, w, &["g1"]);
    session
}

fn command(e: &mut Engine, session: &Session, n: u8, command: Command<'_>) -> Receipt {
    let author = session.author().unwrap();
    let request = RequestV1::command(repo("R1"), author, command).unwrap();
    let CommandAnswer::Settled(settled) = e.command(session, [n; 16], &request).unwrap() else {
        panic!("not settled")
    };
    command_receipt(settled)
}

/// Prepends `text` to `doc` by `doc.edit`.
fn edit(e: &mut Engine, session: &Session, n: u8, doc: NodeId, text: &str) {
    splice(e, session, n, doc, (0, 0), text);
}

/// Replaces `len` scalars at `pos` of `doc` with `text` by `doc.edit`, as the
/// intent `6000 + n`.
fn splice(
    e: &mut Engine,
    session: &Session,
    n: u8,
    doc: NodeId,
    (pos, len): (u32, u32),
    text: &str,
) {
    let version = e.stream_open(MAIN, Scope::Document(doc)).unwrap().1;
    let base = CommandBase {
        branch: MAIN,
        base: version,
        intent: IntentId::from_u64(6000 + u64::from(n)),
    };
    command(
        e,
        session,
        n,
        Command::DocEdit {
            doc,
            base,
            merge: false,
            input: EditInput::Splices(vec![Splice { pos, len, text }]),
        },
    );
}

/// A new, empty document.
fn new_document(e: &mut Engine, session: &Session, n: u8, name: &str) -> NodeId {
    let base = CommandBase {
        branch: MAIN,
        base: Frontier::root(),
        intent: IntentId::from_u64(7000 + u64::from(n)),
    };
    let receipt = command(
        e,
        session,
        n,
        Command::DocCreate {
            parent: NodeId::ROOT,
            base,
            name,
        },
    );
    NodeId(receipt.inline_ops[0].id.0)
}

/// A new document of 4,000 scalars.
fn created(e: &mut Engine, session: &Session, n: u8, name: &str) -> NodeId {
    let doc = new_document(e, session, n, name);
    edit(e, session, n + 100, doc, &"abcd".repeat(1_000));
    doc
}

#[test]
fn a_view_a_write_loads_again_is_recorded() {
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    let session = bound(&mut e, &w);
    let doc = created(&mut e, &session, 1, "a.md");
    let scope = Scope::Document(doc);
    let mut stream = Follower::open(&mut e, MAIN, scope);
    assert_eq!(stream.drain(&mut e), 0);
    e.evict_live_views();
    edit(&mut e, &session, 2, doc, "y");
    assert_eq!(stream.drain(&mut e), 1);
    assert_eq!(e.test_recorded_served(), 1);
}

/// The charge of the live view of each document, all of them resident.
fn live_charges(e: &Engine, docs: &[NodeId]) -> Vec<u64> {
    let entries = e.test_cache_charges().entries;
    docs.iter()
        .map(|&doc| {
            let live = entries.iter().find(|entry| {
                entry.scope == Scope::Document(doc)
                    && entry.position.is_none()
                    && entry.fixed.is_none()
            });
            live.expect("a live view").bytes.unwrap()
        })
        .collect()
}

/// An engine with three documents and room for two live views, no third, and
/// `slack` bytes; the first two loaded in that order.
fn three_documents(slack: u64) -> (tempfile::TempDir, Engine, Session, [NodeId; 3]) {
    let w = World::build();
    let build = |budget| {
        let (directory, mut e) = engine(budget);
        let session = bound(&mut e, &w);
        let docs = [("a.md", 1), ("b.md", 2), ("c.md", 3)]
            .map(|(name, n)| created(&mut e, &session, n, name));
        e.evict_live_views();
        (directory, e, session, docs)
    };
    let (_directory, mut e, _, docs) = build(u64::MAX);
    for doc in docs {
        read_tip(&mut e, Scope::Document(doc));
    }
    let charges = live_charges(&e, &docs);
    let (directory, mut e, session, docs) = build(charges[0] + charges[1] + charges[2] / 2 + slack);
    for doc in &docs[..2] {
        read_tip(&mut e, Scope::Document(*doc));
    }
    (directory, e, session, docs)
}

fn resident(e: &Engine, doc: NodeId) -> bool {
    e.test_cache_state(MAIN, Scope::Document(doc)).is_some()
}

#[test]
fn a_write_renews_the_view_it_reads_in_place() {
    let (_dir, mut e, session, [a, b, c]) = three_documents(0);
    edit(&mut e, &session, 4, a, "y");
    assert!(resident(&e, a) && resident(&e, b));
    read_tip(&mut e, Scope::Document(c));
    assert!(resident(&e, a), "the document being written stays");
    assert!(!resident(&e, b));
}

#[test]
fn a_stream_read_renews_the_live_view() {
    let w = World::build();
    let (_dir, mut e, _, [a, b, c]) = three_documents(0);
    let mut stream = Follower::open(&mut e, MAIN, Scope::Document(a));
    assert_eq!(stream.drain(&mut e), 0);
    // The other view is used since the stream's page at the tip.
    read_tip(&mut e, Scope::Document(b));
    // A signed entry: no command reads the view.
    let version = e.stream_open(MAIN, Scope::Document(a)).unwrap().1;
    let heads = e
        .test_reader()
        .live_tip(&[(Target::Doc(a), MAIN)])
        .unwrap()
        .heads[0]
        .clone();
    assert!(!version.is_empty());
    let mut op = w.get("tX").op.clone();
    op.target = Target::Doc(a);
    op.parents = heads;
    op.auth_deps = [OpId(a.0)].into();
    op.intent = IntentId::from_u64(8000);
    admit(&mut e, &[&signed(op, "D1")]);
    // The commit's one page and none at the tip, which renews the view too.
    assert!(matches!(stream.page(&mut e, u32::MAX).1, Did::Commit(..)));
    assert_eq!(e.test_recorded_served(), 1);
    read_tip(&mut e, Scope::Document(c));
    assert!(resident(&e, a), "the document being streamed stays");
    assert!(!resident(&e, b));
}

#[test]
fn a_page_at_the_tip_renews_the_live_view() {
    let (_dir, mut e, _, [a, b, c]) = three_documents(0);
    let mut stream = Follower::open(&mut e, MAIN, Scope::Document(a));
    assert_eq!(stream.drain(&mut e), 0);
    read_tip(&mut e, Scope::Document(c));
    assert!(resident(&e, a), "the document being followed stays");
    assert!(!resident(&e, b));
}

/// A tree stream holds no replica either: its pages renew the live tree of a
/// proposal.
#[test]
fn a_tree_stream_renews_the_live_tree_of_a_proposal() {
    let w = World::build();
    // Room for the proposal's tree beside the two, which grows with its op,
    // but not for it and all three.
    let (_dir, mut e, _, [a, b, c]) = three_documents(8_000);
    admit_names(&mut e, &w, &["g2", "c0"]);
    e.evict_live_views();
    let (proposal, tree) = (branch("B"), Scope::Tree);
    let mut stream = Follower::open(&mut e, proposal, tree);
    // The proposal's tree is the oldest entry, then `a`, then `b`.
    e.view_get(proposal, &At::Tip, tree, None, NonZeroUsize::MIN)
        .unwrap();
    for doc in [a, b] {
        read_tip(&mut e, Scope::Document(doc));
    }
    assert_eq!(stream.drain(&mut e), 0);
    // The documents are used since the stream's page at the tip.
    for doc in [a, b] {
        read_tip(&mut e, Scope::Document(doc));
    }
    let mut op = w.get("c0").op.clone();
    let k = &w.get("k1").op;
    (op.branch, op.signer, op.author, op.grant) = (proposal, k.signer, k.author, k.grant);
    op.parents = f(&w, ["c0"]);
    op.auth_deps = f(&w, ["g2"]);
    op.intent = IntentId::from_u64(8100);
    let Payload::Move(moved) = &mut op.payload else {
        panic!("{:?}", op.payload)
    };
    moved.name = "proposal.md".into();
    admit(&mut e, &[&signed(op, "K")]);
    assert!(matches!(stream.page(&mut e, u32::MAX).1, Did::Commit(..)));
    assert_eq!(e.test_recorded_served(), 1);
    read_tip(&mut e, Scope::Document(c));
    assert!(e.test_cache_state(proposal, tree).is_some());
    assert!(!resident(&e, a));
}

/// A commit whose information is lost leaves the live views behind: a follower
/// that finds the step another stream built takes its characters elsewhere.
#[test]
fn a_live_view_behind_the_step_is_not_read() {
    let w = World::build();
    let (_dir, mut e, scope) = long_document(&w, u64::MAX);
    let mut leader = Follower::open(&mut e, MAIN, scope);
    let mut follower = Follower::open(&mut e, MAIN, scope);
    assert_eq!(leader.drain(&mut e), 0);
    read_tip(&mut e, scope);
    let op = prepends(&w, &mut e, 1, 0).remove(0);
    e.test_skip_next_commit_info();
    admit(&mut e, &[&op]);
    assert_eq!(leader.drain(&mut e), 1);
    assert_eq!(follower.drain(&mut e), 1);
    assert_eq!(leader.client.text, follower.client.text);
    assert!(e.test_reader().initialized().unwrap());
}

/// A stream that still holds a replica when the live view is gone goes on by
/// that replica: it replays nothing.
#[test]
fn a_stream_advances_its_replica_when_the_live_view_is_gone() {
    let w = World::build();
    let (_dir, mut e, scope) = long_document(&w, u64::MAX);
    let mut stream = Follower::open(&mut e, MAIN, scope);
    for op in prepends(&w, &mut e, 2, 0) {
        admit(&mut e, &[&op]);
    }
    assert!(matches!(stream.page(&mut e, u32::MAX).1, Did::Commit(..)));
    read_tip(&mut e, scope);
    for op in prepends(&w, &mut e, 1, 2) {
        admit(&mut e, &[&op]);
    }
    assert!(matches!(stream.page(&mut e, u32::MAX).1, Did::Commit(..)));
    e.evict_live_views();
    e.take_view_work();
    assert!(matches!(stream.page(&mut e, u32::MAX).1, Did::Commit(..)));
    assert_eq!(e.take_view_work().loads, 0);
    assert_eq!(e.test_recorded_served(), 0);
    check_start(&stream.client, &mut e, 3);
}

/// A step another stream built is not one a commit recorded: the stream that
/// holds a replica goes on by it, and replays once in all.
#[test]
fn a_step_another_stream_built_costs_no_replica() {
    let w = World::build();
    let (_dir, mut e, scope) = long_document(&w, u64::MAX);
    read_tip(&mut e, scope);
    let mut behind = Follower::open(&mut e, MAIN, scope);
    let first = prepends(&w, &mut e, 1, 0).remove(0);
    admit(&mut e, &[&first]);
    let mut ahead = Follower::open(&mut e, MAIN, scope);
    // A commit that leaves the document alone, then an edit of it: no stream
    // has paged, so none is recorded.
    let mut node = w.get("c0").op.clone();
    node.intent = IntentId::from_u64(9000);
    node.parents = [w.id("c0")].into();
    let Payload::Move(moved) = &mut node.payload else {
        panic!("{:?}", node.payload)
    };
    moved.name = "other.md".into();
    admit(&mut e, &[&signed(node, "D1")]);
    let last = prepends(&w, &mut e, 1, 1).remove(0);
    admit(&mut e, &[&last]);
    e.take_view_work();
    assert!(matches!(ahead.page(&mut e, u32::MAX).1, Did::Commit(..)));
    assert_eq!(behind.drain(&mut e), 3);
    assert_eq!(e.take_view_work().loads, 1);
    assert_eq!(e.test_recorded_served(), 0);
    check_start(&behind.client, &mut e, 2);
}

/// The limit of a page is held against a recorded step as against a built one.
#[test]
fn a_recorded_step_counts_its_bytes() {
    let w = World::build();
    let (_dir, mut e, scope) = long_document(&w, u64::MAX);
    let mut stream = Follower::open(&mut e, MAIN, scope);
    assert_eq!(stream.drain(&mut e), 0);
    read_tip(&mut e, scope);
    for (n, text_bytes) in [(0, 6), (1, 5)] {
        let mut op = prepends(&w, &mut e, 1, n).remove(0).op;
        op.payload = Payload::Insert {
            pos: 0,
            text: "é🐍".into(),
        };
        admit(&mut e, &[&signed(op, "D1")]);
        let limit = StreamLimit {
            text_bytes,
            ..NO_LIMIT
        };
        let step = e
            .stream_page(
                MAIN,
                scope,
                stream.client.position,
                StreamOffset::default(),
                limit,
                &mut |_| Taken::All,
            )
            .unwrap();
        match step {
            StreamStep::Commit { position, .. } if text_bytes == 6 => {
                stream.client.position = position;
            }
            StreamStep::TooLarge if text_bytes == 5 => {}
            other => panic!("{text_bytes}: {other:?}"),
        }
    }
    assert_eq!(e.test_recorded_served(), 2);
}

/// The kernel gives one insert restored around a hidden character in two runs:
/// a recorded step joins them as a built one does.
#[test]
fn a_recorded_step_joins_the_runs_of_one_insert() {
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    let session = bound(&mut e, &w);
    let doc = new_document(&mut e, &session, 1, "a.md");
    let mut stream = Follower::open(&mut e, MAIN, Scope::Document(doc));
    edit(&mut e, &session, 7, doc, "abcdabcd");
    splice(&mut e, &session, 2, doc, (3, 0), "Z");
    splice(&mut e, &session, 3, doc, (3, 1), "");
    splice(&mut e, &session, 4, doc, (0, 6), "");
    assert_eq!(stream.drain(&mut e), 4);
    let base = CommandBase {
        branch: MAIN,
        base: stream.client.version.clone(),
        intent: IntentId::from_u64(6005),
    };
    let undo = Command::UndoIntent {
        base,
        target_author: session.author().unwrap(),
        target_intent: IntentId::from_u64(6004),
    };
    command(&mut e, &session, 5, undo);
    let served = e.test_recorded_served();
    let (offers, _) = stream.page(&mut e, u32::MAX);
    assert_eq!(e.test_recorded_served(), served + 1);
    let [Offer::Insert(0, run, text)] = offers.as_slice() else {
        panic!("{offers:?}")
    };
    assert_eq!((run.offset, run.len, text.as_str()), (0, 6, "abcdab"));
}

/// Pages of made-up branches of an idle document leave no more marks than the
/// cap, and a stream that keeps paging keeps its own.
#[test]
fn marks_are_capped_and_a_paging_stream_keeps_its_own() {
    // The streams the candidate limits let be open at once.
    const CAP: u128 = 96;
    let w = World::build();
    let (_dir, mut e, scope) = long_document(&w, u64::MAX);
    let mut stream = Follower::open(&mut e, MAIN, scope);
    assert_eq!(stream.drain(&mut e), 0);
    for n in 1..=2 * CAP + 8 {
        let mut other = Follower::open(&mut e, BranchId(n.to_be_bytes()), scope);
        assert_eq!(other.drain(&mut e), 0);
        if n % 16 == 0 {
            assert_eq!(stream.drain(&mut e), 0);
        }
    }
    assert_eq!(e.test_marks() as u128, CAP);
    read_tip(&mut e, scope);
    let op = prepends(&w, &mut e, 1, 0).remove(0);
    admit(&mut e, &[&op]);
    assert_eq!(stream.drain(&mut e), 1);
    assert_eq!(e.test_recorded_served(), 1);
}

/// What the cache charges for the document's entry at `position`: the live view
/// for `None`, a stream's entry at a commit otherwise.
fn charge_at(e: &Engine, position: Option<u64>) -> u64 {
    let entries = e.test_cache_charges().entries;
    let entry = entries.iter().find(|entry| {
        matches!(entry.scope, Scope::Document(_))
            && entry.position == position
            && entry.fixed.is_none()
    });
    entry.expect("an entry").bytes.unwrap()
}

/// A replica a stream holds where a commit records its step goes then: near a
/// full budget it would push out the live view the step is read from.
#[test]
fn a_recorded_step_drops_the_replica_held_at_its_position() {
    let w = World::build();
    // A stream with its replica at the tip, then the live view loaded.
    let prepare = |budget| {
        let (directory, mut e, scope) = long_document(&w, budget);
        let mut stream = Follower::open(&mut e, MAIN, scope);
        let op = prepends(&w, &mut e, 1, 0).remove(0);
        admit(&mut e, &[&op]);
        assert_eq!(stream.drain(&mut e), 1);
        read_tip(&mut e, scope);
        let next = prepends(&w, &mut e, 1, 1).remove(0);
        (directory, e, scope, stream, next)
    };
    let (_directory, mut e, _, stream, next) = prepare(u64::MAX);
    let at = Some(stream.client.position.number);
    let replica = charge_at(&e, at);
    admit(&mut e, &[&next]);
    let live = charge_at(&e, None);
    // Room for the live view and the replica, so none for a step beside both.
    let (_directory, mut e, scope, mut stream, next) = prepare(live + replica);
    assert_eq!(charge_at(&e, at), replica);
    admit(&mut e, &[&next]);
    assert!(
        e.test_cache_state(MAIN, scope).is_some(),
        "the live view stays"
    );
    e.take_view_work();
    assert_eq!(stream.drain(&mut e), 1);
    assert_eq!(e.test_recorded_served(), 1);
    assert_eq!(e.take_view_work().loads, 0);
}

/// The replica goes before the commit holds the cache to its budget: the live
/// view, the older of the two, would be the one to leave.
#[test]
fn a_recorded_step_drops_the_replica_before_the_budget_is_held() {
    let w = World::build();
    // The live view, then a stream that builds its own replica.
    let prepare = |budget| {
        let (directory, mut e, scope) = long_document(&w, budget);
        read_tip(&mut e, scope);
        let mut stream = Follower::open(&mut e, MAIN, scope);
        let op = prepends(&w, &mut e, 1, 0).remove(0);
        admit(&mut e, &[&op]);
        // The commit's one page and no page at the tip, which would use the
        // live view after the replica.
        assert!(matches!(stream.page(&mut e, u32::MAX).1, Did::Commit(..)));
        (directory, e, scope, stream)
    };
    let (_directory, e, ..) = prepare(u64::MAX);
    let held = u64::try_from(e.test_cache_charges().charged).unwrap();
    let (_directory, mut e, scope, mut stream) = prepare(held);
    // Past 8,192 stored characters the live view takes another block.
    let mut long = prepends(&w, &mut e, 1, 1).remove(0).op;
    long.payload = Payload::Insert {
        pos: 0,
        text: "y".repeat(512),
    };
    admit(&mut e, &[&signed(long, "D1")]);
    assert!(
        e.test_cache_state(MAIN, scope).is_some(),
        "the live view stays"
    );
    e.take_view_work();
    assert_eq!(stream.drain(&mut e), 1);
    let loads = e.take_view_work().loads;
    assert_eq!((loads, e.test_recorded_served()), (0, 1));
}

/// One replay needs a replica the cache can keep. An empty document is given
/// 64 KiB at once, and its commit is paged by 16 KiB. At a budget of exactly the
/// live view after it, the step sends that view away and the replica does not
/// fit beside the step, so each page loads the document again.
#[test]
fn a_replica_that_cannot_be_kept_is_loaded_for_each_part() {
    let w = World::build();
    let prepare = |budget| {
        let (directory, mut e) = engine(budget);
        bootstrap(&mut e, &w);
        admit_names(&mut e, &w, &["c0"]);
        let scope = Scope::Document(id(&w, "c0"));
        read_tip(&mut e, scope);
        let mut stream = Follower::open(&mut e, MAIN, scope);
        assert_eq!(stream.drain(&mut e), 0);
        let mut long = w.get("tX").op.clone();
        long.parents = Frontier::root();
        long.auth_deps = f(&w, ["c0"]);
        long.payload = Payload::Insert {
            pos: 0,
            text: "x".repeat(64 << 10),
        };
        admit(&mut e, &[&signed(long, "D1")]);
        (directory, e, scope, stream)
    };
    let (_directory, e, scope, _) = prepare(u64::MAX);
    let live = e.test_cache_charges().entries;
    let live = live
        .iter()
        .find(|c| c.position.is_none() && c.scope == scope)
        .and_then(|c| c.bytes)
        .expect("the live view");
    for (budget, loads) in [(live, 4), (4 * live, 0)] {
        let (_directory, mut e, _, mut stream) = prepare(budget);
        e.take_view_work();
        let mut pages = Pages::new(MOST_PAGES);
        let mut parts = 0;
        loop {
            parts += 1;
            match stream.page(&mut e, 16 << 10).1 {
                Did::Part(next) => pages.follow(Some(&next)),
                Did::Commit(..) => break,
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(
            (parts, e.take_view_work().loads),
            (4, loads),
            "budget {budget}"
        );
    }
}

/// Where the commit's own trim sends the live view away all the same, the
/// stream keeps its replica and goes on by it.
#[test]
fn a_replica_stays_where_the_live_view_leaves_all_the_same() {
    let w = World::build();
    let prepare = |budget| {
        let (directory, mut e, scope) = long_document(&w, budget);
        read_tip(&mut e, scope);
        let mut stream = Follower::open(&mut e, MAIN, scope);
        let op = prepends(&w, &mut e, 1, 0).remove(0);
        admit(&mut e, &[&op]);
        assert_eq!(stream.drain(&mut e), 1);
        // A proposal's view of the document, newer than `MAIN`'s.
        e.view_get(branch("B"), &At::Tip, scope, None, NonZeroUsize::MIN)
            .unwrap();
        (directory, e, scope, stream)
    };
    let (_directory, e, ..) = prepare(u64::MAX);
    let held = u64::try_from(e.test_cache_charges().charged).unwrap();
    let (_directory, mut e, scope, mut stream) = prepare(held);
    // Both views grow by more than the replica holds.
    let mut long = prepends(&w, &mut e, 1, 1).remove(0).op;
    long.payload = Payload::Insert {
        pos: 0,
        text: "y".repeat(8_192),
    };
    admit(&mut e, &[&signed(long, "D1")]);
    assert!(e.test_cache_state(MAIN, scope).is_none(), "the view left");
    e.take_view_work();
    assert_eq!(stream.drain(&mut e), 1);
    assert_eq!(e.take_view_work().loads, 0);
}

/// A tree step is kept only beside the live tree it was made from.
#[test]
fn a_tree_step_is_not_kept_without_its_live_tree() {
    let w = World::build();
    let (proposal, tree) = (branch("B"), Scope::Tree);
    let prepare = |budget| {
        let (directory, mut e) = engine(budget);
        bootstrap(&mut e, &w);
        let mut stream = Follower::open(&mut e, proposal, tree);
        e.view_get(proposal, &At::Tip, tree, None, NonZeroUsize::MIN)
            .unwrap();
        assert_eq!(stream.drain(&mut e), 0);
        (directory, e, stream)
    };
    let of_the_proposal = |e: &Engine| {
        let entries = e.test_cache_charges().entries;
        let of_it = entries.iter().filter(|c| c.branch == proposal);
        of_it
            .map(|c| (c.position, c.bytes.unwrap()))
            .collect::<Vec<_>>()
    };
    let (_directory, e, _) = prepare(u64::MAX);
    let [(None, empty)] = of_the_proposal(&e)[..] else {
        panic!("{:?}", of_the_proposal(&e))
    };
    // Room for the empty tree and not for it with a node.
    let (_directory, mut e, mut stream) = prepare(empty);
    admit_names(&mut e, &w, &["c0"]);
    assert_eq!(of_the_proposal(&e), []);
    assert_eq!(stream.drain(&mut e), 1);
}

/// A step is charged from a size it was made with: a page walks no list.
#[test]
fn a_page_of_a_tree_step_does_not_walk_its_list() {
    const NAMES: u64 = 16;
    let w = World::build();
    let (_dir, mut e) = engine(u64::MAX);
    bootstrap(&mut e, &w);
    admit_names(&mut e, &w, &["c0"]);
    let mut stream = Follower::open(&mut e, MAIN, Scope::Tree);
    e.view_get(MAIN, &At::Tip, Scope::Tree, None, NonZeroUsize::MIN)
        .unwrap();
    assert_eq!(stream.drain(&mut e), 0);
    let mut tree: Frontier = [w.id("c0")].into();
    let nodes: Vec<_> = (0..NAMES)
        .map(|n| {
            let mut node = w.get("c0").op.clone();
            node.intent = IntentId::from_u64(9200 + n);
            node.parents = tree.clone();
            let Payload::Move(moved) = &mut node.payload else {
                panic!("{:?}", node.payload)
            };
            moved.name = format!("n{n}.md");
            let node = signed(node, "D1");
            tree = [node.id].into();
            node
        })
        .collect();
    e.test_take_charged_changes();
    admit(&mut e, &nodes.iter().collect::<Vec<_>>());
    let mut pages = Pages::new(MOST_PAGES);
    let mut count = 0;
    loop {
        count += 1;
        match stream.page(&mut e, 1).1 {
            Did::Part(next) => pages.follow(Some(&next)),
            Did::Commit(..) => break,
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(count, NAMES);
    assert_eq!(e.test_take_charged_changes(), NAMES);
}

/// A stream that reads its characters from another's replica finds it at
/// once, however many cuts lie before it.
#[test]
fn a_replica_is_found_past_the_cuts_before_it() {
    const BEHIND: u64 = 8;
    let w = World::build();
    let (_dir, mut e, scope) = long_document(&w, u64::MAX);
    read_tip(&mut e, scope);
    let mut leader = Follower::open(&mut e, MAIN, scope);
    let mut follower = Follower::open(&mut e, MAIN, scope);
    assert_eq!(leader.drain(&mut e), 0);
    assert_eq!(follower.drain(&mut e), 0);
    let mut long = prepends(&w, &mut e, 1, 0).remove(0).op;
    long.payload = Payload::Insert {
        pos: 0,
        text: "y".repeat(16),
    };
    admit(&mut e, &[&signed(long, "D1")]);
    assert_eq!(leader.drain(&mut e), 1);
    e.evict_live_views();
    for op in prepends(&w, &mut e, BEHIND, 1) {
        admit(&mut e, &[&op]);
        assert_eq!(leader.drain(&mut e), 1);
    }
    e.test_take_stream_visits();
    e.take_view_work();
    let mut pages = Pages::new(MOST_PAGES);
    let mut count = 0;
    loop {
        count += 1;
        match follower.page(&mut e, 1).1 {
            Did::Part(next) => pages.follow(Some(&next)),
            Did::Commit(..) => break,
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(count, 16);
    assert_eq!(e.take_view_work().loads, 0);
    assert!(e.test_take_stream_visits() <= count);
}

/// Where the maintenance of a later scope fails, after the tree was done, no
/// step and no mark stay, with either class of error.
#[test]
fn a_later_scope_that_fails_leaves_no_step_and_no_mark() {
    for io in [true, false] {
        let w = World::build();
        let (directory, mut e, scope) = long_document(&w, u64::MAX);
        let mut tree = Follower::open(&mut e, MAIN, Scope::Tree);
        let mut text = Follower::open(&mut e, MAIN, scope);
        e.view_get(MAIN, &At::Tip, Scope::Tree, None, NonZeroUsize::MIN)
            .unwrap();
        read_tip(&mut e, scope);
        assert_eq!((tree.drain(&mut e), text.drain(&mut e)), (0, 0));
        assert_eq!(e.test_marks(), 2);
        let mut node = w.get("c0").op.clone();
        node.intent = IntentId::from_u64(9300);
        node.parents = [w.id("c0")].into();
        let Payload::Move(moved) = &mut node.payload else {
            panic!("{:?}", node.payload)
        };
        moved.name = "other.md".into();
        let node = signed(node, "D1");
        let op = prepends(&w, &mut e, 1, 0).remove(0);
        let ops = [&node, &op];
        let at = e.delivery_position();
        let reader = e.test_reader();
        let events = [Scope::Tree, scope].map(|of| e.subscribe(MAIN, of).unwrap());
        let settle = |e: &mut Engine| {
            e.settle_command(request(1), repo("R1"), [1; 32], CLOCK, |_| {
                Ok(plan(&ops, None))
            })
            .map(|_| ())
        };
        // The tree is the first scope: its update is done and its record kept
        // before the document's update, the second entry, and record.
        if io {
            let fault = ViewUpdateFault::Io;
            let settled = with_view_update_fault(2, fault, || settle(&mut e));
            assert!(matches!(settled, Err(StoreError::Io(_))), "{settled:?}");
        } else {
            e.test_spoil_next_record();
            let settled = settle(&mut e);
            assert!(
                matches!(settled, Err(StoreError::StoreCorrupt("stream run"))),
                "{settled:?}"
            );
        }
        assert_eq!(e.test_marks(), 0);
        assert!(e.test_cache_charges().entries.is_empty());
        assert_eq!(e.delivery_position(), at);
        assert!(matches!(
            reader.initialized(),
            Err(StoreError::StoreStopped)
        ));
        for of in &events {
            assert!(of.try_recv().is_err(), "an event of the commit");
        }
        e.close().unwrap();
        the_commit_stands(directory.path(), &ops.map(|op| op.id));
    }
}

/// A reopened store has the receipt of the command whose commit answered an
/// error, and a resend gets it without the command being prepared again.
fn the_commit_stands(directory: &Path, ops: &[OpId]) {
    let store = Store::open(directory, repo("R1"), Options::default(), CLOCK).unwrap();
    let mut reopened = view_engine(store, directory, 0).unwrap();
    let RequestStatus::Receipt(stored) = reopened.request_status(request(1), [1; 32]).unwrap()
    else {
        panic!("no receipt of the committed command")
    };
    let resent = reopened
        .settle_command::<Plan<'_>>(request(1), repo("R1"), [1; 32], CLOCK, |_| {
            panic!("a committed command was prepared again")
        })
        .unwrap();
    assert_eq!(command_receipt(resent), stored);
    let stored: Vec<_> = stored.inline_ops.iter().map(|o| o.id).collect();
    assert_eq!(stored, ops);
}

#[test]
fn a_reported_run_the_view_does_not_hold_fails_the_commit() {
    a_run_the_view_does_not_hold(Engine::test_spoil_next_update);
}

#[test]
fn an_unwatched_update_still_validates_its_runs() {
    let w = World::build();
    let (directory, mut e, scope) = long_document(&w, u64::MAX);
    read_tip(&mut e, scope);
    let reader = e.test_reader();
    let op = prepends(&w, &mut e, 1, 0).remove(0);
    let ops = [&op];
    let at = e.delivery_position();
    e.test_spoil_next_update();
    let settled = e.settle_command(request(1), repo("R1"), [1; 32], CLOCK, |_| {
        Ok(plan(&ops, None))
    });
    assert!(matches!(
        settled,
        Err(StoreError::StoreCorrupt("stream run"))
    ));
    assert_eq!(e.delivery_position(), at);
    assert!(matches!(
        reader.initialized(),
        Err(StoreError::StoreStopped)
    ));
    e.close().unwrap();
    the_commit_stands(directory.path(), &[op.id]);
}

#[test]
fn a_recorded_run_the_view_does_not_hold_fails_the_commit() {
    a_run_the_view_does_not_hold(Engine::test_spoil_next_record);
}

/// A run the live view does not hold, as the update reports it or as a step
/// records it, is corruption found after the commit: the call answers
/// `StoreCorrupt`, no event of the commit is published, the handle stops, and
/// the commit stands.
fn a_run_the_view_does_not_hold(spoil: fn(&mut Engine)) {
    let w = World::build();
    let (directory, mut e, scope) = long_document(&w, u64::MAX);
    let mut stream = Follower::open(&mut e, MAIN, scope);
    assert_eq!(stream.drain(&mut e), 0);
    read_tip(&mut e, scope);
    let events = e.subscribe(MAIN, scope).unwrap();
    let reader = e.test_reader();
    let op = prepends(&w, &mut e, 1, 0).remove(0);
    let ops = [&op];
    let at = e.delivery_position();
    spoil(&mut e);
    let settled = e.settle_command(request(1), repo("R1"), [1; 32], CLOCK, |_| {
        Ok(plan(&ops, None))
    });
    assert!(
        matches!(settled, Err(StoreError::StoreCorrupt("stream run"))),
        "{:?}",
        settled.map(|_| ())
    );
    assert!(events.try_recv().is_err(), "an event of the commit");
    assert_eq!(e.delivery_position(), at, "a position no view holds");
    assert!(matches!(
        reader.initialized(),
        Err(StoreError::StoreStopped)
    ));
    let step = e.stream_page(
        MAIN,
        scope,
        stream.client.position,
        stream.offset,
        NO_LIMIT,
        &mut |_| Taken::All,
    );
    assert!(matches!(step, Err(StoreError::StoreStopped)), "{step:?}");
    e.close().unwrap();

    the_commit_stands(directory.path(), &[op.id]);
}

/// The commits of a mark are those that admit to the document, the ones to
/// `MAIN` for a proposal too, whether or not the view is resident.
#[test]
fn a_mark_counts_main_commits_and_commits_without_a_view() {
    let w = World::build();
    let (_dir, mut e, scope) = long_document(&w, u64::MAX);
    e.test_set_mark_commits(3);
    let mut stream = Follower::open(&mut e, branch("B"), scope);
    assert_eq!(stream.drain(&mut e), 0);
    let read_proposal = |e: &mut Engine| {
        e.view_get(branch("B"), &At::Tip, scope, None, NonZeroUsize::MIN)
            .unwrap();
    };
    // Two commits with no view of `B`: the third ends the mark.
    for op in prepends(&w, &mut e, 2, 0) {
        admit(&mut e, &[&op]);
    }
    read_proposal(&mut e);
    for op in prepends(&w, &mut e, 1, 2) {
        admit(&mut e, &[&op]);
    }
    assert_eq!(stream.drain(&mut e), 3);
    assert_eq!(e.test_recorded_served(), 0);
    // Its pages marked the view again.
    for op in prepends(&w, &mut e, 1, 3) {
        admit(&mut e, &[&op]);
    }
    assert_eq!(stream.drain(&mut e), 1);
    assert_eq!(e.test_recorded_served(), 1);
}
