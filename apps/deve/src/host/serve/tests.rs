//! Two real processes with real stores and one connection between them. A
//! test takes every step itself, so it can say what a process has seen.
use super::*;
use crate::{
    device::{DeviceKey, KeyStore, sync::Channel},
    host::{
        Config, Hooks, size,
        suspects::File,
        sync::{
            harness::{
                frame, insertion,
                membership::{grant, revoke},
                run,
                support::{self, World},
            },
            resources::early::Contact,
        },
    },
};
use deve_ledger::store::{Limits, Options, Store};
use deve_local::{endpoint, key_file};
use deve_model::SignerKey;
use std::{
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

const LAST: u64 = 4;

struct Side {
    process: Process,
    listener: UnixListener,
    store: PathBuf,
    clock: Arc<AtomicU64>,
    stop: Option<oneshot::Sender<()>>,
    root: tempfile::TempDir,
}

/// The two grants, a third of the root and one document. Both ends have it.
fn begin(store: &Path, keys: [SignerKey; 2], ends: u64, options: Options<'static>) {
    let w = World::build();
    let descriptor = deve_ledger::Descriptor {
        root_key: support::key("R"),
        nonce: [0; 16],
    };
    let clock = || Some(1);
    std::fs::create_dir(store).unwrap();
    let mut db = Store::create(store, &descriptor, support::repo("R1"), options, &clock).unwrap();
    for data in [
        grant(keys[0], 1, 0).1,
        grant(keys[1], 2, ends).1,
        frame(w.get("g1")),
        frame(w.get("c0")),
    ] {
        db.deliver(&data, &clock).unwrap();
    }
    db.close().unwrap();
}

/// What a process does not do itself: wait for a point, or fail a store.
#[derive(Default)]
struct Watch {
    failed: AtomicBool,
    hold: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
}
impl Hooks for Watch {
    fn instance_failed(&self, _: StoreError) {
        self.failed.store(true, Ordering::Release);
    }
    fn reached(&self, point: Point) {
        if point == Point::Opening
            && let Some(gate) = self.hold.lock().unwrap().take()
        {
            gate.recv().unwrap();
        }
    }
}

use std::path::Path;
impl Side {
    fn new(root: tempfile::TempDir, tune: impl FnOnce(&mut Config), hooks: Arc<Watch>) -> Self {
        let path = root.path().canonicalize().unwrap();
        let runtime = path.join("run");
        std::fs::create_dir(&runtime).unwrap();
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut config = Config::device(path.join("device"));
        config.runtime_dir = Some(runtime.clone());
        config.grace = Duration::ZERO;
        config.quiet = Duration::ZERO;
        tune(&mut config);
        let lock = key_file::Directory::open_private(&config.device_dir).unwrap();
        let name = endpoint::SocketName::of(&lock).unwrap();
        let device = DeviceKey::open(&config.device_dir).unwrap();
        let dir = Arc::new(endpoint::check(&runtime, key_file::uid()).unwrap());
        let suspects = File::open(lock);
        let log = Log::process(&dir, &name, &suspects).unwrap();
        let clock = Arc::new(AtomicU64::new(1));
        let now = clock.clone();
        let admission = server::Admission::new(config.limits.clone()).unwrap();
        let open = Open {
            suspects,
            budgets: size::Budgets::new(&config).unwrap(),
            config,
            device,
            dir,
            clock: Arc::new(move || Some(now.load(Ordering::Acquire))),
            options: Options::default(),
            peers: true,
            hooks,
            anchor_clock: std::time::Instant::now,
            wrap_signer: None,
            tune_engine: None,
            scope: None,
            opening_scope: None,
        };
        let (stop, stopped) = oneshot::channel();
        Self {
            process: Process::new(
                open,
                admission,
                log,
                |_| Ok(key_file::uid()),
                crate::host::os_challenge,
                stopped,
            ),
            listener: UnixListener::bind(path.join("ipc")).unwrap(),
            store: path.join("store"),
            clock,
            stop: Some(stop),
            root,
        }
    }
    fn key(&self) -> SignerKey {
        self.process.open.device.public_key()
    }
    fn rows(&self) -> usize {
        self.process.parked.rows()
    }
    fn open(&self) -> bool {
        !self.process.instances.is_empty() || !self.process.changes.is_empty()
    }
    /// A look at whatever is ready. It waits for nothing.
    async fn look(&mut self) -> Option<Wake> {
        self.process.orders().unwrap();
        let deadline = self.process.table.deadline().map(Instant::from_std);
        let mut wait = pin!(self.process.wait(&self.listener, deadline));
        poll_fn(|cx| {
            Poll::Ready(match wait.as_mut().poll(cx) {
                Poll::Ready(wake) => Some(wake),
                Poll::Pending => None,
            })
        })
        .await
    }
    /// Someone else's lease for the store at `path`.
    fn ask(&mut self, path: &Path) -> oneshot::Receiver<Queue> {
        let (tx, rx) = oneshot::channel();
        let target = Repository {
            store: path.to_path_buf(),
            repo: support::repo("R1"),
            descriptor: None,
        };
        self.process
            .wait_for(Arc::from(path), target, Request::Hold(tx));
        rx
    }
    /// The listener of 5-5b will do this for whoever names the store.
    fn meet(&mut self, queue: Queue, io: UnixStream, expected: Option<SignerKey>) {
        let device = self.process.open.device.clone();
        let instance = self.process.holder(&queue).unwrap();
        let sync = instance.worker.sync.clone().unwrap();
        instance.peers.spawn_local(async move {
            let contact = Contact {
                trace: &|_, _| true,
                key: &device,
                expected,
                channel: Channel::Direct([1; 32]),
            };
            let end = sync.connect(&queue, io, contact, Default::default(), |_, _| {});
            Some((end.await.ok()??, queue))
        });
    }
}

struct Pair([Side; 2]);
impl Pair {
    /// Two processes whose stores are closed. `ends` is the second grant's.
    fn new(ends: u64, tune: impl Fn(&mut Config)) -> Self {
        Self::watched(ends, tune, Default::default())
    }
    fn watched(ends: u64, tune: impl Fn(&mut Config), hooks: Arc<Watch>) -> Self {
        let roots = [(); 2].map(|()| tempfile::tempdir_in("/tmp").unwrap());
        let keys = roots.each_ref().map(|root| {
            let device = DeviceKey::open_or_create(&root.path().join("device")).unwrap();
            device.public_key()
        });
        for root in &roots {
            begin(&root.path().join("store"), keys, ends, Options::default());
        }
        let mut hooks = [hooks, Arc::default()].into_iter();
        Self(roots.map(|root| Side::new(root, &tune, hooks.next().unwrap())))
    }
    async fn turn(&mut self) {
        let mut quiet = true;
        for side in &mut self.0 {
            if let Some(wake) = side.look().await {
                side.process.handle(wake);
                quiet = false;
            }
        }
        // The runtime is never idle: a paused clock moves only by our hand.
        tokio::task::yield_now().await;
        if quiet {
            std::thread::sleep(Duration::from_micros(20));
        }
    }
    async fn until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let start = std::time::Instant::now();
        while !done(self) {
            assert!(start.elapsed() < Duration::from_secs(30), "never: {what}");
            self.turn().await;
        }
    }
    /// The clock jumps, and both processes work at every second.
    async fn pass(&mut self, seconds: u64) {
        tokio::time::pause();
        for _ in 0..seconds {
            tokio::time::advance(Duration::from_secs(1)).await;
            for _ in 0..64 {
                self.turn().await;
            }
        }
        tokio::time::resume();
    }
    async fn hold(&mut self, i: usize) -> Queue {
        let path = self.0[i].store.clone();
        self.hold_at(i, &path).await
    }
    async fn hold_at(&mut self, i: usize, path: &Path) -> Queue {
        let mut asked = self.0[i].ask(path);
        let mut held = None;
        self.until("a lease", |_| {
            held = asked.try_recv().ok();
            held.is_some()
        })
        .await;
        held.unwrap()
    }
    /// Connect the first to the second. Neither has a lease besides.
    async fn meet(&mut self) {
        let paths = self.0.each_ref().map(|s| s.store.clone());
        self.meet_at(paths).await
    }
    async fn meet_at(&mut self, [a, b]: [PathBuf; 2]) {
        let [a, b] = [self.hold_at(0, &a).await, self.hold_at(1, &b).await];
        let (x, y) = UnixStream::pair().unwrap();
        let key = self.0[1].key();
        self.0[0].meet(a, x, Some(key));
        self.0[1].meet(b, y, None);
    }
    /// ... and wait until both are at rest and both stores closed.
    async fn rest(&mut self) {
        self.until("two stores closed behind two peers", |p| {
            p.0.iter().all(|s| s.rows() == 1 && !s.open())
        })
        .await;
    }
    async fn number(&mut self, i: usize) -> u64 {
        at(&self.hold(i).await)
    }
    async fn reaches(&mut self, i: usize, number: u64) {
        let queue = self.hold(i).await;
        self.until("the other end has it", |_| at(&queue) == number)
            .await;
    }
}
fn at(queue: &Queue) -> u64 {
    queue.position.borrow().number
}
/// The writer answers. No process has had a look meanwhile.
fn answer<T>(mut rx: oneshot::Receiver<T>) -> T {
    for _ in 0..200_000 {
        match rx.try_recv() {
            Ok(value) => return value,
            Err(oneshot::error::TryRecvError::Empty) => {
                std::thread::sleep(Duration::from_micros(50))
            }
            Err(e) => panic!("{e}"),
        }
    }
    panic!("no answer")
}
/// How many ops became final.
fn commit(queue: &Queue, data: Vec<u8>) -> u64 {
    let before = at(queue);
    answer(queue.visit(&Default::default(), false, move |engine| {
        engine.deliver_product_slice(&[&data], Default::default(), &|| Some(1))?;
        Ok(())
    }));
    at(queue) - before
}
fn edit(queue: &Queue, n: u64) {
    let data = frame(&insertion(&World::build(), n, n.to_string()));
    assert_eq!(commit(queue, data), 1);
}
/// Write into a store that no process has open.
fn deliver(store: &Path, data: Vec<u8>) -> u64 {
    let clock = || Some(1);
    let mut db = Store::open(store, support::repo("R1"), Options::default(), &clock).unwrap();
    db.deliver(&data, &clock).unwrap();
    let number = db
        .reader()
        .at_cut(|v| v.delivery_position())
        .unwrap()
        .number;
    db.close().unwrap();
    number
}

/// Nothing says that anybody rests, and the connection outlives both clocks
/// of silence. An edit at either end then goes over the same connection.
#[test]
fn both_ends_rest_and_both_stores_close() {
    run(async {
        let mut pair = Pair::new(0, |_| {});
        pair.meet().await;
        pair.rest().await;
        pair.pass(70).await;
        assert_eq!(pair.0.each_ref().map(|s| s.rows()), [1, 1]);
        assert!(pair.0.iter().all(|s| !s.open()));
        for (n, from) in [(1, 0), (2, 1), (3, 0)] {
            let queue = pair.hold(from).await;
            edit(&queue, 100 + n);
            drop(queue);
            pair.reaches(1 - from, LAST + n).await;
            pair.rest().await;
        }
    })
}

#[test]
fn one_end_rests_and_the_other_does_not_notice() {
    run(async {
        let mut pair = Pair::new(0, |_| {});
        let [a, b] = [pair.hold(0).await, pair.hold(1).await];
        // Only the first end may rest.
        let awake = pair.hold(1).await;
        let (x, y) = UnixStream::pair().unwrap();
        let key = pair.0[1].key();
        pair.0[0].meet(a, x, Some(key));
        pair.0[1].meet(b, y, None);
        pair.rest_of(0).await;
        pair.pass(35).await;
        assert_eq!(pair.0[0].rows(), 1);
        assert!(!pair.0[0].open());
        edit(&awake, 101);
        pair.reaches(0, LAST + 1).await;
        pair.rest_of(0).await;
    })
}
impl Pair {
    async fn rest_of(&mut self, i: usize) {
        self.until("this store closed behind its peer", |p| {
            p.0[i].rows() == 1 && !p.0[i].open()
        })
        .await;
    }
}

// Four places compare. In each of the next four tests only one of them can
// see the difference, and the test looks before any other had its turn.

#[test]
fn the_first_look_is_when_a_session_comes_to_rest() {
    run(async {
        let mut pair = Pair::new(0, |_| {});
        let open = pair.hold(0).await;
        pair.meet().await;
        let (peer, queue) = loop {
            pair.0[1].process.orders().unwrap();
            if let Some(wake) = pair.0[1].look().await {
                pair.0[1].process.handle(wake);
            }
            match pair.0[0].look().await {
                Some(Wake::Rested(peer, queue)) => break (peer, queue),
                Some(wake) => pair.0[0].process.handle(wake),
                None => tokio::task::yield_now().await,
            }
        };
        edit(&open, 101);
        // Its ring finds nobody.
        while let Some(wake) = pair.0[0].look().await {
            pair.0[0].process.handle(wake);
        }
        assert_eq!(pair.0[0].rows(), 0);
        pair.0[0].process.rest(peer, queue);
        assert_eq!(pair.0[0].rows(), 0, "the commit in between is lost");
        pair.reaches(1, LAST + 1).await;
    })
}

#[test]
fn the_second_look_is_after_a_commit() {
    run(async {
        let mut pair = Pair::new(0, |_| {});
        pair.meet().await;
        pair.rest().await;
        let open = pair.hold(0).await;
        assert_eq!(pair.0[0].rows(), 1);
        edit(&open, 101);
        pair.reaches(1, LAST + 1).await;
        pair.until("at rest beside a lease", |p| p.0[0].rows() == 1)
            .await;
        assert!(pair.0[0].open());
    })
}

/// The first process opens its store. Look right after that.
async fn reopened(pair: &mut Pair) -> (Queue, usize) {
    let path = pair.0[0].store.clone();
    let mut asked = pair.0[0].ask(&path);
    loop {
        let side = &mut pair.0[0];
        match side.look().await {
            Some(wake @ Wake::Finished(Change::Opened(..))) => {
                side.process.handle(wake);
                let rows = side.rows();
                side.process.orders().unwrap();
                return (asked.try_recv().unwrap(), rows);
            }
            Some(wake) => side.process.handle(wake),
            None => tokio::task::yield_now().await,
        }
    }
}

#[test]
fn the_third_look_is_after_an_opening() {
    run(async {
        let mut pair = Pair::new(0, |_| {});
        pair.meet().await;
        pair.rest().await;
        let (queue, rows) = reopened(&mut pair).await;
        assert_eq!(rows, 1, "nothing has changed");
        drop(queue);
        pair.rest().await;
        let edit = frame(&insertion(&World::build(), 101, "x".into()));
        assert_eq!(deliver(&pair.0[0].store, edit), LAST + 1);
        let (_queue, rows) = reopened(&mut pair).await;
        assert_eq!(rows, 0, "a change while the store was closed");
        pair.reaches(1, LAST + 1).await;
    })
}

#[test]
fn the_last_look_is_before_the_store_closes() {
    run(async {
        let mut pair = Pair::new(0, |_| {});
        pair.meet().await;
        pair.rest().await;
        let queue = pair.hold(0).await;
        edit(&queue, 101);
        drop(queue);
        let side = &mut pair.0[0];
        // The commit and the return of its lease wait together. The writer
        // gives back the lease of the opening in its own time, so that one
        // may stand before it. No lease is left once the table has a deadline.
        while side.process.table.deadline().is_none() {
            let Some(wake @ Wake::Released(_)) = side.look().await else {
                panic!("the leases come first")
            };
            side.process.handle(wake);
        }
        side.process.orders().unwrap();
        assert_eq!(side.rows(), 0, "the store closes and loses the wake");
        assert!(!side.process.instances.is_empty());
        pair.reaches(1, LAST + 1).await;
        pair.rest().await;
    })
}

/// A backup is put back and another edit made: the same number, not the same
/// text. The peer is asked nothing and told nothing. It has to compare anew.
#[test]
fn the_same_number_with_another_history_ends_the_connection() {
    run(async {
        let mut pair = Pair::new(0, |_| {});
        let store = pair.0[0].store.clone();
        let copy = pair.0[0].root.path().join("copy");
        copy_tree(&store, &copy);
        let queue = pair.hold(0).await;
        edit(&queue, 101);
        drop(queue);
        pair.meet().await;
        pair.reaches(1, LAST + 1).await;
        pair.rest().await;
        std::fs::remove_dir_all(&store).unwrap();
        copy_tree(&copy, &store);
        let other = frame(&insertion(&World::build(), 102, "y".into()));
        assert_eq!(deliver(&store, other), LAST + 1);
        let (_queue, rows) = reopened(&mut pair).await;
        assert_eq!(rows, 0, "only the number was compared");
        pair.until("both ends let go", |p| {
            p.0.iter()
                .all(|s| s.rows() == 0 && s.process.parked.is_empty())
        })
        .await;
        assert_eq!(pair.number(1).await, LAST + 1);
    })
}
fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).unwrap();
        }
    }
}

/// What a limit held back is admitted by the opening itself.
#[test]
fn a_raised_limit_wakes_at_the_opening() {
    run(async {
        let mut pair = Pair::new(0, |_| {});
        let small = Options {
            limits: Limits::uniform(3),
            ..Default::default()
        };
        let keys = pair.0.each_ref().map(|s| s.key());
        for side in &mut pair.0 {
            std::fs::remove_dir_all(&side.store).unwrap();
            begin(&side.store, keys, 0, small);
            side.process.open.options = small;
        }
        let queue = pair.hold(0).await;
        let long = frame(&insertion(&World::build(), 101, "abcdef".into()));
        assert_eq!(commit(&queue, long), 0);
        drop(queue);
        pair.meet().await;
        pair.rest().await;
        for side in &mut pair.0 {
            side.process.open.options = Options::default();
        }
        let (queue, rows) = reopened(&mut pair).await;
        assert_eq!(at(&queue), LAST + 1, "the opening has admitted it");
        assert_eq!(rows, 0);
        pair.reaches(1, LAST + 1).await;
    })
}

/// The commit is on disk, and the store stops before it can say so.
#[test]
fn a_store_that_fails_ends_its_peers_at_rest() {
    run(async {
        let watch = Arc::new(Watch::default());
        let mut pair = Pair::watched(0, |_| {}, watch.clone());
        pair.meet().await;
        pair.rest().await;
        let queue = pair.hold(0).await;
        let data = frame(&insertion(&World::build(), 101, "x".into()));
        drop(queue.visit(&Default::default(), false, move |engine| {
            engine.deliver_product_slice(&[&data], Default::default(), &|| Some(1))?;
            Err::<(), _>(StoreError::StoreCorrupt("view after a commit"))
        }));
        pair.until("the first end lets go", |p| {
            p.0[0].process.parked.is_empty()
        })
        .await;
        assert_eq!(at(&queue), LAST, "nothing was published");
        drop(queue);
        pair.until("the failure is known", |_| {
            watch.failed.load(Ordering::Acquire)
        })
        .await;
        pair.until("the other end has noticed", |p| {
            p.0[1].process.parked.is_empty()
        })
        .await;
        assert_eq!(pair.number(1).await, LAST);
    })
}

/// The failure of a store that is already closing has no other messenger.
#[test]
fn a_store_that_fails_while_closing_ends_its_peers_at_rest() {
    run(async {
        let mut pair = Pair::new(0, |_| {});
        pair.meet().await;
        pair.rest().await;
        drop(pair.hold(0).await);
        pair.until("the store is closing", |p| {
            !p.0[0].process.changes.is_empty()
        })
        .await;
        let process = &mut pair.0[0].process;
        let Change::Closed(key, mut closed) = process.changes.join_next().await.unwrap().unwrap()
        else {
            panic!("a close")
        };
        closed.result = Err(StoreError::StoreCorrupt("close"));
        process.handle(Wake::Finished(Change::Closed(key, closed)));
        pair.until("both ends let go", |p| {
            p.0.iter().all(|s| s.process.parked.is_empty())
        })
        .await;
    })
}

/// A peer has a lease and is on its way back when its store fails. It must
/// not go on with the next opening, whose lease it does not have.
#[test]
fn a_woken_peer_does_not_survive_its_opening() {
    run(async {
        let mut pair = Pair::new(0, |_| {});
        pair.meet().await;
        pair.rest().await;
        let queue = pair.hold(0).await;
        edit(&queue, 101);
        let side = &mut pair.0[0];
        let woken = loop {
            match side.look().await {
                Some(wake @ Wake::Back(Back::Woken(..))) => break wake,
                Some(wake) => side.process.handle(wake),
                None => tokio::task::yield_now().await,
            }
        };
        drop(queue.visit(&Default::default(), false, |_| {
            Err::<(), _>(StoreError::StoreCorrupt("a later fault"))
        }));
        drop(queue);
        pair.until("the store has failed", |p| !p.0[0].open()).await;
        let queue = pair.hold(0).await;
        pair.0[0].process.handle(woken);
        assert!(
            pair.0[0]
                .process
                .instances
                .values()
                .all(|i| i.peers.is_empty())
        );
        drop(queue);
        pair.until("its lease was not taken for one of the next", |p| {
            !p.0[0].open()
        })
        .await;
        // And the connection has gone with it.
        pair.until("both ends let go", |p| {
            p.0.iter().all(|s| s.process.parked.is_empty())
        })
        .await;
        pair.meet().await;
        pair.reaches(1, LAST + 1).await;
    })
}

/// The other end is there and says nothing, not even to a ping.
#[test]
fn a_silent_peer_does_not_stay() {
    run(async {
        let mut pair = Pair::new(0, |_| {});
        pair.meet().await;
        pair.rest().await;
        let queue = pair.hold(1).await;
        edit(&queue, 101);
        let side = &mut pair.0[1];
        let _stopped = loop {
            match side.look().await {
                Some(wake @ Wake::Back(Back::Woken(..))) => break wake,
                Some(wake) => side.process.handle(wake),
                None => tokio::task::yield_now().await,
            }
        };
        // The silence began earlier, while the clock still ran by itself.
        pair.pass(15).await;
        assert_eq!(pair.0[0].rows(), 1);
        pair.pass(16).await;
        assert!(pair.0[0].process.parked.is_empty());
    })
}

/// Two rows are allowed. The peer that rests longest is told.
#[test]
fn the_oldest_at_rest_makes_room() {
    run(async {
        let mut pair = Pair::new(0, |_| {});
        pair.0[0].process.parked.limit = 2;
        let mut paths = vec![pair.0.each_ref().map(|s| s.store.clone())];
        for name in ["second", "third"] {
            let next = pair.0.each_ref().map(|side| {
                let next = side.root.path().canonicalize().unwrap().join(name);
                copy_tree(&side.store, &next);
                next
            });
            paths.push(next);
        }
        for (i, paths) in paths.iter().enumerate() {
            pair.meet_at(paths.clone()).await;
            pair.until("the newest are at rest at both ends", |p| {
                p.0.iter().all(|s| {
                    let count = (i + 1).min(2);
                    s.rows() == count && !s.open() && s.process.parked.tasks() == count
                })
            })
            .await;
        }
        for [near, far] in &paths[1..] {
            let queue = pair.hold_at(0, near).await;
            edit(&queue, 101);
            let far = pair.hold_at(1, far).await;
            pair.until("this one is still served", |_| at(&far) == LAST + 1)
                .await;
        }
    })
}

#[test]
fn a_withdrawn_right_lets_nothing_out() {
    run(async {
        for waiting in [false, true] {
            let mut pair = Pair::new(0, |_| {});
            pair.meet().await;
            pair.rest().await;
            let queue = pair.hold(0).await;
            let (id, _) = grant(pair.0[1].key(), 2, 0);
            // A withdrawal whose past is not here yet moves no position.
            let past = if waiting { grant(id_key(), 9, 0).0 } else { id };
            let (_, data) = revoke(id, past);
            assert_eq!(commit(&queue, data), u64::from(!waiting));
            if !waiting {
                edit(&queue, 101);
            }
            pair.until("both ends let go", |p| {
                p.0.iter().all(|s| s.process.parked.is_empty())
            })
            .await;
            assert_eq!(pair.number(1).await, LAST);
        }
    })
}
fn id_key() -> SignerKey {
    support::key("D4")
}

#[test]
fn a_right_that_has_ended_lets_nothing_out() {
    run(async {
        let mut pair = Pair::new(1000, |_| {});
        pair.meet().await;
        pair.rest().await;
        pair.0[0].clock.store(1000, Ordering::Release);
        let queue = pair.hold(0).await;
        edit(&queue, 101);
        pair.until("both ends let go", |p| {
            p.0.iter().all(|s| s.process.parked.is_empty())
        })
        .await;
        assert_eq!(pair.number(1).await, LAST);
        // Without a commit the clock alone ends it, at the next ping.
        let mut pair = Pair::new(1000, |_| {});
        pair.meet().await;
        pair.rest().await;
        pair.0[0].clock.store(1000, Ordering::Release);
        pair.pass(11).await;
        assert!(pair.0.iter().all(|s| s.process.parked.is_empty()));
    })
}

/// All places are at work. A peer that wakes keeps its connection and its
/// lease, and gets the first place that is given back.
#[test]
fn a_wake_waits_for_a_place() {
    run(async {
        let mut pair = Pair::new(0, |config| {
            config.memory = Some(size::Allowance {
                bytes: 128_000_000,
                source: "test",
                below_min: false,
            });
        });
        pair.meet().await;
        pair.rest().await;
        let queue = pair.hold(0).await;
        let busy = pair.0[0].process.holder(&queue).unwrap();
        let busy = busy.worker.sync.as_ref().unwrap().occupy();
        edit(&queue, 101);
        drop(queue);
        pair.pass(40).await;
        assert!(pair.0[0].open(), "the wake holds its store");
        assert_eq!(pair.0[1].rows(), 1, "the other end is still answered");
        assert_eq!(pair.number(1).await, LAST);
        drop(busy);
        pair.reaches(1, LAST + 1).await;
        pair.rest().await;
    })
}

/// A repair outlasts the clock of the other end. That connection is lost.
/// The opening is not, and is not tried again.
#[test]
fn an_opening_longer_than_the_clocks_loses_only_the_connection() {
    run(async {
        let watch = Arc::new(Watch::default());
        let mut pair = Pair::watched(0, |_| {}, watch.clone());
        pair.meet().await;
        pair.rest().await;
        let (repaired, gate) = std::sync::mpsc::channel();
        *watch.hold.lock().unwrap() = Some(gate);
        let queue = pair.hold(1).await;
        edit(&queue, 101);
        pair.until("the first store is being opened", |p| {
            p.0[0].rows() == 0 && p.0[0].open()
        })
        .await;
        pair.pass(35).await;
        assert!(pair.0[0].open());
        repaired.send(()).unwrap();
        pair.until("the opening goes on, and closes unused", |p| !p.0[0].open())
            .await;
        assert_eq!(pair.number(0).await, LAST);
        // Both ends are free for a new connection.
        pair.meet().await;
        pair.reaches(0, LAST + 1).await;
    })
}

/// One store may be open. Its only lease is of a peer that has everything:
/// that one gives way at once. A peer whose word needs the store then waits
/// its turn, and is told.
#[test]
fn a_newcomer_puts_a_peer_with_everything_to_rest() {
    run(async {
        let mut pair = Pair::new(0, |config| {
            config.quiet = Duration::from_secs(3600);
            config.memory = Some(size::Allowance {
                bytes: 128_000_000,
                source: "test",
                below_min: false,
            });
        });
        let other = pair.0[0].root.path().canonicalize().unwrap().join("other");
        copy_tree(&pair.0[0].store, &other);
        pair.meet().await;
        let queue = pair.hold_at(0, &other).await;
        assert_eq!(pair.0[0].rows(), 1);
        assert_eq!(pair.0[1].rows(), 0, "the other end works on");
        assert_eq!(pair.0[0].process.instances.len(), 1);
        let far = pair.hold(1).await;
        edit(&far, 101);
        pair.pass(6).await;
        assert!(pair.0[0].process.parked.is_empty(), "five seconds are over");
        drop(queue);
        pair.until("the busy end is reported", |p| {
            p.0[1]
                .process
                .instances
                .values()
                .all(|i| i.peers.is_empty())
        })
        .await;
    })
}

/// No client is left, and no store is open. The process stays for a device
/// at rest, and goes when that one has gone.
#[test]
fn an_unused_process_stays_for_a_peer_at_rest() {
    run(async {
        let mut pair = Pair::new(0, |config| {
            config.spawned = true;
            config.idle = Duration::from_secs(20);
        });
        pair.meet().await;
        pair.rest().await;
        tokio::time::pause();
        let Pair([mut a, mut b]) = pair;
        let stop = b.stop.take().unwrap();
        let first = tokio::task::spawn_local(async move {
            let Side {
                process, listener, ..
            } = &mut a;
            let end = Rc::new(listener.local_addr().unwrap());
            let listener = std::mem::replace(
                listener,
                UnixListener::bind(end.as_pathname().unwrap().with_extension("spare")).unwrap(),
            );
            process.run(listener).await
        });
        let second = tokio::task::spawn_local(async move {
            let Side {
                process, listener, ..
            } = &mut b;
            let end = Rc::new(listener.local_addr().unwrap());
            let listener = std::mem::replace(
                listener,
                UnixListener::bind(end.as_pathname().unwrap().with_extension("spare")).unwrap(),
            );
            process.run(listener).await
        });
        let pass = async |seconds| {
            for _ in 0..seconds {
                tokio::time::advance(Duration::from_secs(1)).await;
                for _ in 0..32 {
                    tokio::task::yield_now().await;
                }
            }
        };
        pass(35).await;
        assert!(!first.is_finished());
        stop.send(()).unwrap();
        pass(1).await;
        assert!(second.is_finished(), "a stop waits for nobody at rest");
        pass(22).await;
        assert!(first.is_finished());
    })
}
