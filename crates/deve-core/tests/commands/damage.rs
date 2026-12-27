//! D119. Compare each completed answer against the corresponding sound one.
use super::*;
use deve_ledger::store::{
    DeliverySlice, ErrorClass, StoreError,
    damage::{Damage, trace},
    with_repair_observer,
};
use std::{
    fs,
    io::{Seek, SeekFrom, Write},
    num::NonZeroUsize,
    path::Path,
};

const BLOCK: usize = 4096;
const TABLES: &[&str] = &[
    "meta",
    "ops",
    "dag_log",
    "pending_frames",
    "requests",
    "request_chunks",
    "rejected_seen",
    "aliases",
    "heights",
    "history_order",
    "intents",
    "docs",
    "waiting",
    "grants_by_grantee",
    "revocations_by_grant",
    "control_levels",
    "heads",
    "counters",
    "delivery",
    "claim_ops",
    "reach_L_op",
    "reach_R_op",
    "reach_L_node",
    "reach_R_node",
    "reach_L_chain",
    "reach_R_chain",
    "reach_L_revoke",
];
type Rows = Vec<Vec<(Vec<u8>, Vec<u8>)>>;
type Result<T> = std::result::Result<T, StoreError>;

fn open(dir: &Path) -> Result<Engine> {
    let mut store = trace(&[], || {
        Store::open(dir, repo("R1"), Options::default(), CLOCK)
    })
    .0?;
    // Use the product queries, with no test oracle intervening.
    store.set_shadow_oracle(false);
    Engine::new(
        store,
        dir,
        0,
        Box::new(Signer("K")),
        Box::new(|| Some(1000)),
    )
}

fn dump(e: &mut Engine) -> Rows {
    TABLES
        .iter()
        .map(|t| e.test_store().table_rows(t).unwrap())
        .collect()
}

// Preserve each successful result before any later error. The checked
// projections below all succeed on the sound store.
type Check = Box<dyn Fn(&mut Engine) -> Result<()>>;
fn expect<T: std::fmt::Debug + Eq + 'static>(
    sound: &mut Engine,
    ask: impl Fn(&mut Engine) -> Result<T> + 'static,
) -> Check {
    let expected = ask(sound).unwrap();
    Box::new(move |e| {
        assert_eq!(ask(e)?, expected);
        Ok(())
    })
}

fn read<T>(answer: std::result::Result<T, deve_core::ReadError>) -> Result<T> {
    answer.map_err(|e| match e {
        deve_core::ReadError::Store(e) => e,
        other => panic!("wrong read error: {other:?}"),
    })
}

fn questions(e: &mut Engine, doc: NodeId) -> Vec<Check> {
    const ALL: NonZeroUsize = NonZeroUsize::MAX;
    let mut checks = vec![
        expect(e, move |e| {
            read(e.view_get(MAIN, &At::Tip, Scope::Document(doc), None, ALL))
        }),
        expect(e, |e| {
            read(e.tree_list(MAIN, &At::Tip, NodeId::ROOT, None, ALL))
        }),
        expect(e, |e| read(e.identity_grants(&At::Tip, None, None, ALL))),
        expect(e, move |e| {
            read(e.history_list(MAIN, &At::Tip, doc, Default::default(), None, ALL))
        }),
    ];
    for &table in TABLES {
        checks.push(expect(e, move |e| e.test_store().table_rows(table)));
    }
    checks
}

fn write(e: &mut Engine, frame: &[u8]) -> Result<DeliverySlice> {
    e.deliver_product_slice(&[frame], DeliverySliceLimits::default(), CLOCK)
}

struct Image {
    ledger: Vec<u8>,
    sums: Vec<u8>,
}

impl Image {
    fn take(db: &Db) -> Self {
        let dir = db.0.path();
        Self {
            ledger: fs::read(dir.join("ledger.redb")).unwrap(),
            sums: fs::read(dir.join("ledger.sums")).unwrap(),
        }
    }

    fn copy(&self) -> Db {
        let db = Db(tempfile::tempdir().unwrap());
        fs::write(db.0.path().join("ledger.redb"), &self.ledger).unwrap();
        fs::write(db.0.path().join("ledger.sums"), &self.sums).unwrap();
        db
    }
}

struct Case {
    before: Vec<u8>,
    live: Vec<u8>,
    image: Image,
    old: Rows,
    current: Rows,
    after: Rows,
    reads: Vec<Check>,
    frame: Vec<u8>,
    ack: DeliverySlice,
    receipt: Receipt,
}

impl Case {
    fn build() -> Self {
        let db = Db::host();
        let mut e = db.engine();
        let made = committed(&mut e, 10, &create("damage test"));
        let doc = NodeId(made.inline_ops[0].id.0);
        let mut tip = next(&e, &create("damage test"), &made);
        let mut edit = |e: &mut Engine, n: u8, text: &str| {
            let r = request(Command::DocEdit {
                doc,
                base: CommandBase {
                    base: tip.clone(),
                    ..base(n.into())
                },
                merge: true,
                input: request::EditInput::Splices(vec![request::Splice {
                    pos: 0,
                    len: 0,
                    text,
                }]),
            });
            let sent = committed(e, n, &r);
            tip = next(e, &r, &sent);
            sent
        };
        let first = edit(&mut e, 11, "a").inline_ops[0].id;
        let old = dump(&mut e);
        let before = fs::read(db.0.path().join("ledger.redb")).unwrap();
        let receipt = edit(&mut e, 12, "b");
        let live = fs::read(db.0.path().join("ledger.redb")).unwrap();
        let mut frame = op(&e, first);
        frame.intent = IntentId::from_u64(555);
        frame.parents = [first].into();
        let frame = signed(&frame, "K");
        e.close().unwrap();
        let image = Image::take(&db);
        let mut sound = open(db.0.path()).unwrap();
        let current = dump(&mut sound);
        assert_ne!(current, old);
        let reads = questions(&mut sound, doc);
        let ack = write(&mut sound, &frame).unwrap();
        assert_eq!(ack.responses, [Response::New(State::Admitted)]);
        let after = dump(&mut sound);
        sound.close().unwrap();
        Self {
            before,
            live,
            image,
            old,
            current,
            after,
            reads,
            frame,
            ack,
            receipt,
        }
    }

    // One coherent version across all answers, even if the first open or
    // commit failed. Only without a table may it be the one before (D119),
    // and a store that reported damage left a table when it closed (D138).
    fn reopened(&self, dir: &Path, may_have_written: bool) {
        let mut allowed = vec![&self.current];
        let witnessed = dir.join("ledger.sums").exists();
        if !witnessed {
            allowed.push(&self.old);
        }
        if may_have_written {
            allowed.push(&self.after);
        }
        self.reopened_from(dir, &allowed, witnessed);
    }

    fn reopened_from(&self, dir: &Path, allowed: &[&Rows], witnessed: bool) {
        let mut refused = false;
        for _ in 0..2 {
            let mut e = match open(dir) {
                Ok(e) => e,
                Err(error) => {
                    assert_eq!(error.class(), ErrorClass::Corrupt, "{error:?}");
                    // Before D138 this open used the table up. The second
                    // one could then go back to the commit before.
                    assert_eq!(dir.join("ledger.sums").exists(), witnessed);
                    refused = true;
                    continue;
                }
            };
            assert!(!(witnessed && refused), "a refused store opened");
            let mut versions = allowed.to_vec();
            for (i, t) in TABLES.iter().enumerate() {
                match e.test_store().table_rows(t) {
                    Ok(rows) => {
                        versions.retain(|v| v[i] == rows);
                        assert!(!versions.is_empty(), "wrong rows in {t}");
                    }
                    Err(error) => {
                        assert_eq!(error.class(), ErrorClass::Corrupt, "{t}: {error:?}");
                        break;
                    }
                }
            }
            if let Err(error) = e.close() {
                assert_eq!(error.class(), ErrorClass::Corrupt, "{error:?}");
            }
            return;
        }
    }
}

#[test]
fn a_changed_receipt_is_never_returned_from_a_closed_store() {
    let db = Db::host();
    let mut engine = db.engine();
    let expected = committed(&mut engine, 17, &create("closed-store-test-document"));
    engine.close().unwrap();
    let path = db.0.path().join("ledger.redb");
    let mut bytes = fs::read(&path).unwrap();
    let offsets: Vec<_> = bytes
        .windows(expected.digest.len())
        .enumerate()
        .filter_map(|(i, b)| (b == expected.digest).then_some(i))
        .collect();
    assert!(!offsets.is_empty());
    for at in offsets {
        bytes[at] ^= 1;
    }
    fs::write(&path, bytes).unwrap();
    for _ in 0..2 {
        let result = Store::open(db.0.path(), repo("R1"), Options::default(), CLOCK)
            .and_then(|s| s.request_status(expected.key, expected.digest));
        match result {
            Ok(got) => assert_eq!(got, RequestStatus::Receipt(expected.clone())),
            Err(e) => assert_eq!(e.class(), ErrorClass::Corrupt, "{e:?}"),
        }
    }
}

#[test]
fn a_mismatched_closed_header_is_refused_twice() {
    let db = Db::host();
    let dir = db.0.path();
    let path = dir.join("ledger.redb");
    let mut bytes = fs::read(&path).unwrap();
    bytes[10] ^= 1;
    fs::write(path, bytes).unwrap();
    for _ in 0..2 {
        assert!(matches!(
            Store::open(dir, repo("R1"), Options::default(), CLOCK),
            Err(StoreError::StoreCorrupt(_))
        ));
        assert!(dir.join("ledger.sums").is_file());
    }
}

#[test]
fn each_header_bit_with_and_without_a_table() {
    let case = Case::build();
    for (ledger, table) in [
        (&case.image.ledger, true),
        (&case.image.ledger, false),
        (&case.live, false),
    ] {
        for bit in 0..32 * 8 {
            let mut bytes = ledger.clone();
            bytes[bit / 8] ^= 1 << (bit % 8);
            let db = case.image.copy();
            let dir = db.0.path();
            fs::write(dir.join("ledger.redb"), &bytes).unwrap();
            if table {
                for _ in 0..2 {
                    assert!(
                        matches!(open(dir), Err(StoreError::StoreCorrupt(_))),
                        "bit {bit}"
                    );
                    assert_eq!(fs::read(dir.join("ledger.sums")).unwrap(), case.image.sums);
                }
            } else {
                fs::remove_file(dir.join("ledger.sums")).unwrap();
                case.reopened(dir, false);
            }
        }
    }
}

fn repaired(dir: &Path) -> (Engine, bool) {
    use std::{cell::Cell, rc::Rc};
    let seen = Rc::new(Cell::new(false));
    let callback = seen.clone();
    let engine = with_repair_observer(move |_| callback.set(true), || open(dir)).unwrap();
    (engine, seen.get())
}

#[test]
fn a_damaged_unreadable_or_missing_table_costs_one_full_check() {
    let c = Case::build();
    assert_eq!(c.image.sums.len(), (c.image.ledger.len() / BLOCK + 1) * 16);
    for case in 0..7 {
        let db = c.image.copy();
        let dir = db.0.path();
        let table = dir.join("ledger.sums");
        let mut bytes = c.image.sums.clone();
        match case {
            0 => fs::remove_file(&table).unwrap(),
            1 | 2 | 6 => {
                let at = match case {
                    1 => 0,
                    2 => bytes.len() - 1,
                    _ => {
                        c.image
                            .ledger
                            .windows(c.receipt.digest.len())
                            .position(|b| b == c.receipt.digest)
                            .unwrap()
                            / BLOCK
                            * 16
                    }
                };
                bytes[at] ^= 1;
                fs::write(&table, bytes).unwrap();
            }
            3 => fs::write(&table, &bytes[..bytes.len() - 1]).unwrap(),
            4 => fs::write(&table, &bytes[..bytes.len() - 16]).unwrap(),
            #[cfg(unix)]
            5 => {
                use std::os::unix::fs::{PermissionsExt, symlink};
                fs::set_permissions(&table, fs::Permissions::from_mode(0o000)).unwrap();
                // The superuser can still read mode 000. An unreadable
                // symlink must be discarded too, without following it.
                if fs::File::open(&table).is_ok() {
                    fs::remove_file(&table).unwrap();
                    symlink("absent", &table).unwrap();
                }
            }
            _ => continue,
        }
        for expected in [true, false] {
            let (mut e, full) = repaired(dir);
            assert_eq!(full, expected, "case {case}");
            assert!(!table.exists());
            assert_eq!(dump(&mut e), c.current);
            e.close().unwrap();
            assert!(table.exists());
        }
    }
}

#[test]
fn a_whole_foreign_table_refuses_open_and_recovery_in_place() {
    use deve_ledger::store::{Point, with_point_observer};
    use std::{cell::OnceCell, rc::Rc};

    let c = Case::build();
    let db = c.image.copy();
    let mut e = open(db.0.path()).unwrap();
    assert_eq!(write(&mut e, &c.frame).unwrap(), c.ack);
    // Capture what the newly published table witnesses while the backend
    // still has the lock. Closing redb must leave that image unchanged.
    let published = Rc::new(OnceCell::new());
    let captured = published.clone();
    let path = db.0.path().join("ledger.redb");
    with_point_observer(
        move |point, _| {
            if point == Point::SumsPublishAfter {
                captured.set(fs::read(&path).unwrap()).unwrap();
            }
        },
        || e.close().unwrap(),
    );
    let newer = Image::take(&db);
    assert_eq!(published.get().unwrap(), &newer.ledger);
    let mut extended = c.image.ledger.clone();
    extended.extend([0; BLOCK]);
    // Wrong length, restored backup under a newer table, and the reverse:
    // a late write to the ledger after publication of the old table.
    for (foreign, left, sound, expected) in [
        (&extended, &c.image.sums, &c.image.ledger, &c.current),
        (&c.image.ledger, &newer.sums, &c.image.ledger, &c.current),
        (&newer.ledger, &c.image.sums, &newer.ledger, &c.after),
    ] {
        let db = c.image.copy();
        let dir = db.0.path();
        let path = dir.join("ledger.redb");
        fs::write(&path, foreign).unwrap();
        fs::write(dir.join("ledger.sums"), left).unwrap();
        for _ in 0..2 {
            assert!(matches!(open(dir), Err(StoreError::StoreCorrupt(_))));
            assert!(matches!(
                Store::recover_derived(dir, repo("R1"), Options::default()),
                Err(StoreError::StoreCorrupt(_))
            ));
            assert_eq!(&fs::read(&path).unwrap(), foreign);
            assert_eq!(&fs::read(dir.join("ledger.sums")).unwrap(), left);
        }
        fs::write(&path, sound).unwrap();
        fs::remove_file(dir.join("ledger.sums")).unwrap();
        let (mut e, full) = repaired(dir);
        assert!(full);
        assert_eq!(&dump(&mut e), expected);
        e.close().unwrap();
    }
}

#[test]
fn a_bad_page_and_table_never_seed_an_unverified_reopen() {
    let c = Case::build();
    let mut bytes = c.image.ledger.clone();
    let at = bytes
        .windows(c.receipt.digest.len())
        .position(|b| b == c.receipt.digest)
        .unwrap();
    bytes[at] ^= 1;
    for missing in [true, false] {
        let db = c.image.copy();
        let dir = db.0.path();
        fs::write(dir.join("ledger.redb"), &bytes).unwrap();
        let table = dir.join("ledger.sums");
        if missing {
            fs::remove_file(table).unwrap();
        } else {
            let mut sums = c.image.sums.clone();
            sums[at / BLOCK * 16] ^= 1;
            fs::write(table, sums).unwrap();
        }
        for _ in 0..2 {
            c.reopened_from(dir, &[&c.current, &c.old], false);
        }
    }
}

#[test]
fn an_interrupted_table_write_leaves_the_commit() {
    let case = Case::build();
    let db = case.image.copy();
    let dir = db.0.path();
    let mut e = open(dir).unwrap();
    assert_eq!(write(&mut e, &case.frame).unwrap(), case.ack);
    let temp = dir.join(".ledger.sums.tmp");
    fs::create_dir(&temp).unwrap();
    e.close().unwrap();
    assert!(!dir.join("ledger.sums").exists());
    fs::remove_dir(temp).unwrap();
    let (mut e, full) = repaired(dir);
    assert!(full);
    assert_eq!(dump(&mut e), case.after);
    e.close().unwrap();
}

// Fault the actual disk on one side or the other of open. A miss of the
// damaged block is legal. A successful read, write or reopen is compared
// immediately, including all tables after the write.
fn damage_case(late: bool) {
    let c = Case::build();
    let bytes = &c.image.ledger;
    let find = |needle: &[u8]| {
        bytes
            .windows(needle.len())
            .position(|b| b == needle)
            .unwrap()
    };
    let receipt = find(&c.receipt.digest);
    let id = c.receipt.inline_ops[0].id;
    let op = bytes
        .windows(id.0.len())
        .enumerate()
        .find_map(|(i, b)| (b == id.0 && i / BLOCK != receipt / BLOCK).then_some(i))
        .unwrap();
    for offset in [op, receipt] {
        let i = offset / BLOCK * BLOCK;
        assert!(i > 0);
        assert_ne!(Some(&bytes[i..i + BLOCK]), c.before.get(i..i + BLOCK));
    }
    let mut found = [0; 2];
    let mut runs = 0;
    // 0 unchanged, 1 flipped bit, 2 lost block. All nonempty singles/pairs.
    for faults in 1..9 {
        let inject = |dir: &Path| {
            let mut file = fs::File::options()
                .write(true)
                .open(dir.join("ledger.redb"))
                .unwrap();
            for (at, mode) in [(op, faults % 3), (receipt, faults / 3)] {
                let i = at / BLOCK * BLOCK;
                match mode {
                    0 => continue,
                    1 => {
                        file.seek(SeekFrom::Start(at as u64)).unwrap();
                        file.write_all(&[bytes[at] ^ 1]).unwrap();
                    }
                    _ => {
                        file.seek(SeekFrom::Start(i as u64)).unwrap();
                        file.write_all(c.before.get(i..i + BLOCK).unwrap_or(&[0; BLOCK]))
                            .unwrap();
                    }
                }
            }
        };
        // Give each question a fresh first chance. Also exercise a single
        // handle through a sequence of reads and a write.
        for first in 0..=c.reads.len() {
            runs += 1;
            let db = c.image.copy();
            let dir = db.0.path();
            if !late {
                inject(dir);
            }
            let mut wrote = false;
            let result = (|| -> Result<()> {
                let mut e = open(dir)?;
                if late {
                    inject(dir);
                }
                if first < c.reads.len() {
                    c.reads[first](&mut e)?;
                    if first == 0 {
                        for check in &c.reads[1..] {
                            check(&mut e)?;
                        }
                    } else {
                        return e.close();
                    }
                }
                wrote = true;
                assert_eq!(write(&mut e, &c.frame)?, c.ack);
                for (i, t) in TABLES.iter().enumerate() {
                    assert_eq!(
                        e.test_store().table_rows(t)?,
                        c.after[i],
                        "after write: {t}"
                    );
                }
                e.close()
            })();
            if let Err(error) = result {
                assert_eq!(
                    error.class(),
                    ErrorClass::Corrupt,
                    "fault {faults}, first {first}: {error:?}"
                );
                found[usize::from(faults == 2 || faults == 6 || faults == 8)] += 1;
            }
            // D138. The table is there again, also after a reported fault.
            assert!(dir.join("ledger.sums").exists());
            c.reopened(dir, wrote);
        }
    }
    eprintln!("after open {late}: {runs} cases, corruption signalled {found:?}");
    assert!(found.iter().all(|n| *n > 0));
}

#[test]
fn faults_at_rest() {
    damage_case(false)
}

#[test]
fn faults_after_open() {
    damage_case(true)
}

#[test]
fn faults_inside_a_transaction_losing_each_header_write() {
    let c = Case::build();
    let db = c.image.copy();
    let mut e = open(db.0.path()).unwrap();
    let (answer, trace_info) = trace(&[], || write(&mut e, &c.frame));
    assert_eq!(answer.unwrap(), c.ack);
    e.close().unwrap();
    assert!(!trace_info.headers.is_empty());
    eprintln!("transaction header writes: {:?}", trace_info.headers);
    for n in trace_info.headers {
        let db = c.image.copy();
        let dir = db.0.path();
        let mut e = open(dir).unwrap();
        let (answer, seen) = trace(&[(n, Damage::Lose)], || write(&mut e, &c.frame));
        assert_eq!(seen.hits, 1);
        assert!(seen.headers.contains(&n));
        let acknowledged = answer.is_ok();
        match answer {
            Ok(ack) => assert_eq!(ack, c.ack),
            Err(error) => {
                assert_eq!(error.class(), ErrorClass::Corrupt, "{error:?}");
                assert!(matches!(
                    e.test_store().initialized(),
                    Err(StoreError::StoreStopped)
                ));
            }
        }
        // Snapshot before shutdown can rewrite the header. Only the
        // previously committed version and the new one are candidates.
        let killed = Db(tempfile::tempdir().unwrap());
        fs::copy(dir.join("ledger.redb"), killed.0.path().join("ledger.redb")).unwrap();
        if let Err(error) = e.close() {
            assert_eq!(error.class(), ErrorClass::Corrupt, "{error:?}");
        }
        if seen.headers.len() == 1 {
            // No header naming this commit reached the captured file.
            c.reopened_from(killed.0.path(), &[&c.current], false);
        } else {
            c.reopened_from(killed.0.path(), &[&c.current, &c.after], false);
        }
        // D138. Whether the read of this run or the close met the old
        // header, a table is left, and it names the new one. An answer that
        // was given then rules out the commit before.
        assert!(dir.join("ledger.sums").exists());
        if acknowledged {
            c.reopened_from(dir, &[&c.after], true);
        } else {
            c.reopened_from(dir, &[&c.current, &c.after], true);
        }
    }
}

#[test]
fn faults_inside_a_transaction() {
    let c = Case::build();
    let run = |plan: &[(usize, Damage)]| {
        let db = c.image.copy();
        let dir = db.0.path();
        let mut e = open(dir).unwrap();
        let (result, seen) = trace(plan, || write(&mut e, &c.frame));
        let full = plan.iter().any(|(_, d)| matches!(d, Damage::Full));
        match result {
            Ok(ack) => {
                assert!(!full);
                assert_eq!(ack, c.ack);
                for (i, t) in TABLES.iter().enumerate() {
                    match e.test_store().table_rows(t) {
                        Ok(rows) => assert_eq!(rows, c.after[i], "after write: {t}"),
                        Err(error) => {
                            assert_eq!(error.class(), ErrorClass::Corrupt, "{t}: {error:?}");
                            break;
                        }
                    }
                }
            }
            Err(error) => {
                assert!(!plan.is_empty());
                if full {
                    assert_eq!(error.class(), ErrorClass::Other);
                    assert!(
                        matches!(&error, StoreError::Io(e) if e.kind() == std::io::ErrorKind::StorageFull),
                        "{error:?}"
                    );
                } else {
                    assert_eq!(error.class(), ErrorClass::Corrupt, "{error:?}");
                }
                assert!(matches!(
                    e.test_store().table_rows("ops"),
                    Err(StoreError::StoreStopped)
                ));
            }
        }
        if let Err(error) = e.close() {
            assert!(full || error.class() == ErrorClass::Corrupt, "{error:?}");
        }
        // A failed write leaves no table: nobody knows what the file holds.
        assert_eq!(dir.join("ledger.sums").exists(), !full);
        c.reopened(dir, true);
        seen
    };
    let trace = run(&[]);
    eprintln!("written and read back before sync: {:?}", trace.reread);
    assert!(trace.reread.len() >= 2);
    let mut paired = 0;
    for n in trace.reread {
        assert_eq!(run(&[(n, Damage::Flip(17))]).hits, 1);
        assert_eq!(run(&[(n, Damage::Lose)]).hits, 1);
        paired += usize::from(run(&[(n, Damage::Lose), (n + 1, Damage::Flip(32))]).hits == 2);
    }
    assert!(paired > 0);
    assert_eq!(run(&[(1, Damage::Full)]).hits, 1);
}

/// A store at rest, and commits for one session. The last is confirmed, and
/// then a block that it wrote is damaged.
struct Confirmed {
    image: Image,
    frames: Vec<Vec<u8>>,
    /// All tables after the last commit, and after the one before it.
    last: Rows,
    before: Rows,
}

/// The store is still open, and one byte of its file has changed.
struct Damaged {
    db: Db,
    engine: Engine,
    at: usize,
    byte: u8,
}

/// What a restart gives.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Restart {
    NoOpen,
    NoRead,
    NoClose,
    Last,
    Before,
}

impl Confirmed {
    fn build() -> Self {
        let db = Db::host();
        let mut e = db.engine();
        let made = committed(&mut e, 10, &create("damage test"));
        let doc = NodeId(made.inline_ops[0].id.0);
        let r = request(Command::DocEdit {
            doc,
            base: CommandBase {
                base: next(&e, &create("damage test"), &made),
                ..base(11)
            },
            merge: true,
            input: request::EditInput::Splices(vec![request::Splice {
                pos: 0,
                len: 0,
                text: "a",
            }]),
        });
        let first = committed(&mut e, 11, &r).inline_ops[0].id;
        let mut edit = op(&e, first);
        edit.parents = [first].into();
        let mut frames = (0..34).map(|i| {
            edit.intent = IntentId::from_u64(1000 + i);
            signed(&edit, "K")
        });
        // With fewer commits redb refuses here instead of going back, and
        // the test would show nothing.
        for frame in frames.by_ref().take(30) {
            write(&mut e, &frame).unwrap();
        }
        let frames: Vec<_> = frames.collect();
        e.close().unwrap();
        let image = Image::take(&db);
        let mut sound = open(db.0.path()).unwrap();
        let mut rows: Vec<_> = frames
            .iter()
            .map(|frame| {
                write(&mut sound, frame).unwrap();
                dump(&mut sound)
            })
            .collect();
        sound.close().unwrap();
        let (last, before) = (rows.pop().unwrap(), rows.pop().unwrap());
        assert_ne!(last, before);
        Self {
            image,
            frames,
            last,
            before,
        }
    }

    /// Damage the `n`th block that the last commit wrote. `None` past the end.
    fn damaged(&self, n: usize) -> Option<Damaged> {
        let db = self.image.copy();
        let path = db.0.path().join("ledger.redb");
        let mut engine = open(db.0.path()).unwrap();
        let mut before = vec![];
        for frame in &self.frames {
            before = fs::read(&path).unwrap();
            let ack = write(&mut engine, frame).unwrap();
            assert_eq!(ack.responses, [Response::New(State::Admitted)]);
        }
        let live = fs::read(&path).unwrap();
        let at = (1..live.len() / BLOCK)
            .filter_map(|b| (b * BLOCK..(b + 1) * BLOCK).find(|&i| before.get(i) != Some(&live[i])))
            .nth(n)?;
        Some(Damaged::new(db, engine, at, live[at]))
    }

    /// Open the store, read every table and close it.
    fn restart(&self, dir: &Path) -> Restart {
        let corrupt = |error: StoreError| {
            assert_eq!(error.class(), ErrorClass::Corrupt, "{error:?}");
        };
        let mut e = match open(dir) {
            Ok(e) => e,
            Err(error) => {
                corrupt(error);
                return Restart::NoOpen;
            }
        };
        let store = e.test_store();
        let rows: Result<Rows> = TABLES.iter().map(|t| store.table_rows(t)).collect();
        let closed = e.close();
        match (rows, closed) {
            (Err(error), _) => {
                corrupt(error);
                Restart::NoRead
            }
            (_, Err(error)) => {
                corrupt(error);
                Restart::NoClose
            }
            (Ok(rows), _) if rows == self.last => Restart::Last,
            (Ok(rows), _) if rows == self.before => Restart::Before,
            _ => panic!("neither the last commit nor the one before"),
        }
    }
}

impl Damaged {
    fn new(db: Db, engine: Engine, at: usize, byte: u8) -> Self {
        let damaged = Self {
            db,
            engine,
            at,
            byte,
        };
        damaged.set(byte ^ 1);
        damaged
    }

    fn dir(&self) -> &Path {
        self.db.0.path()
    }

    fn set(&self, byte: u8) {
        let mut file = fs::File::options()
            .write(true)
            .open(self.dir().join("ledger.redb"))
            .unwrap();
        file.seek(SeekFrom::Start(self.at as u64)).unwrap();
        file.write_all(&[byte]).unwrap();
    }

    /// Whether a read of the open store meets the damage.
    fn reported(&mut self) -> bool {
        let store = self.engine.test_store();
        let Some(error) = TABLES.iter().find_map(|t| store.table_rows(t).err()) else {
            return false;
        };
        assert!(
            matches!(error, StoreError::StoreCorrupt("changed ledger block")),
            "{error:?}"
        );
        true
    }

    fn close(self) -> Db {
        assert!(self.engine.close().is_err());
        self.db
    }
}

/// Neither the check nor a recovery nor a start gets past the table, or
/// takes it away.
fn stays_closed(dir: &Path) {
    const CHANGED: &str = "changed ledger block";
    let table = dir.join("ledger.sums");
    let mark = || (fs::read(&table).unwrap(), table.metadata().unwrap());
    let same = |a: &fs::Metadata, b: &fs::Metadata| a.modified().unwrap() == b.modified().unwrap();
    let (sums, meta) = mark();
    for _ in 0..2 {
        for error in [
            Store::check(dir, repo("R1"), |_| tempfile::tempfile()).err(),
            Store::recover_derived(dir, repo("R1"), Options::default()).err(),
            open(dir).err(),
        ] {
            assert!(
                matches!(error, Some(StoreError::StoreCorrupt(CHANGED))),
                "{error:?}"
            );
            let (now, at) = mark();
            assert!(now == sums && same(&at, &meta), "the table was taken away");
        }
    }
}

/// D138. The running store finds the damage itself. No restart may then come
/// back without the commit it had confirmed, and no check may pass.
#[test]
fn damage_the_store_reported_does_not_undo_a_confirmed_commit() {
    let c = Confirmed::build();
    let (mut silent, mut forced) = (0, vec![]);
    for n in 0.. {
        let Some(mut d) = c.damaged(n) else { break };
        if !d.reported() {
            silent += 1;
            continue;
        }
        let (at, byte) = (d.at, d.byte);
        let db = d.close();
        stays_closed(db.0.path());
        let left = Image::take(&db);
        // If the disk gives the right bytes again, nothing stays closed.
        let whole = left.copy();
        let mut bytes = left.ledger.clone();
        bytes[at] = byte;
        fs::write(whole.0.path().join("ledger.redb"), bytes).unwrap();
        assert_eq!(c.restart(whole.0.path()), Restart::Last);
        // The way out in the guide, and what it can cost. It also shows that
        // the table alone keeps the store from going back.
        let without = left.copy();
        fs::remove_file(without.0.path().join("ledger.sums")).unwrap();
        forced.push(c.restart(without.0.path()));
    }
    eprintln!(
        "{} reported and refused, {silent} not met by a read; without the table: {forced:?}",
        forced.len()
    );
    assert!(forced.contains(&Restart::Before));
}

/// D138. A store that opened, committed nothing and met damage. redb could
/// load its allocator state and start without that block (its walk over all
/// pages is a debug assertion). The table is compared first, so it does not.
#[test]
fn a_report_without_a_commit_keeps_the_store_closed_too() {
    let c = Confirmed::build();
    let mut reported = 0;
    for block in 1..c.image.ledger.len() / BLOCK {
        let db = c.image.copy();
        let engine = open(db.0.path()).unwrap();
        let at = block * BLOCK + 5;
        let mut d = Damaged::new(db, engine, at, c.image.ledger[at]);
        if d.reported() {
            reported += 1;
            stays_closed(d.close().0.path());
        }
    }
    eprintln!("{reported} blocks reported and refused");
    assert!(reported > 0);
}

/// D138. A fault met so early that the header is still the one of the clean
/// close. The table knows of it. So the next open refuses before it removes
/// the table, also if only another page is still damaged that redb would not
/// read at an open. It reads all of them only with its debug assertions.
#[test]
fn a_fault_early_in_an_open_is_remembered_by_the_table() {
    let c = Confirmed::build();
    let (mut early, mut left) = (0, None);
    for block in 1..c.image.ledger.len() / BLOCK {
        let db = c.image.copy();
        let dir = db.0.path();
        let mut bytes = c.image.ledger.clone();
        bytes[block * BLOCK + 5] ^= 1;
        fs::write(dir.join("ledger.redb"), &bytes).unwrap();
        if open(dir).is_ok() {
            continue;
        }
        // Bytes 0 to 4095 are as the clean close left them.
        if fs::read(dir.join("ledger.redb")).unwrap()[..BLOCK] == bytes[..BLOCK] {
            early += 1;
            left = Some((block, fs::read(dir.join("ledger.sums")).unwrap()));
        }
        stays_closed(dir);
    }
    eprintln!("{early} faults before redb wrote the header");
    let (met, sums) = left.unwrap();
    let mut unread = 0;
    for block in (1..c.image.ledger.len() / BLOCK).filter(|&b| b != met) {
        if sums[block * 16..][..16] == [0; 16] {
            continue;
        }
        let db = c.image.copy();
        let dir = db.0.path();
        let mut bytes = c.image.ledger.clone();
        bytes[block * BLOCK + 5] ^= 1;
        fs::write(dir.join("ledger.redb"), &bytes).unwrap();
        // With the table of a sound close redb may start here.
        unread += u32::from(open(dir).is_ok());
        fs::write(dir.join("ledger.redb"), &bytes).unwrap();
        fs::write(dir.join("ledger.sums"), &sums).unwrap();
        stays_closed(dir);
    }
    eprintln!("{unread} damaged blocks that an open alone does not meet");
    assert!(early > 0 && unread > 0);
}

/// The limit of D119 (3), not a promise of D138: a kill between the report
/// and the close, and a table that cannot be written. The next open is one
/// after a crash. It may go back by one commit.
#[test]
fn without_a_table_after_the_report_the_next_open_is_one_after_a_crash() {
    let c = Confirmed::build();
    let mut found = [vec![], vec![]];
    for n in 0.. {
        let Some(mut d) = c.damaged(n) else { break };
        if !d.reported() {
            continue;
        }
        let killed = Db(tempfile::tempdir().unwrap());
        for item in fs::read_dir(d.dir()).unwrap() {
            let item = item.unwrap();
            fs::copy(item.path(), killed.0.path().join(item.file_name())).unwrap();
        }
        let temp = d.dir().join(".ledger.sums.tmp");
        fs::create_dir(&temp).unwrap();
        let unwritten = d.close();
        fs::remove_dir(temp).unwrap();
        for (found, db) in found.iter_mut().zip([killed, unwritten]) {
            assert!(!db.0.path().join("ledger.sums").exists());
            found.push(c.restart(db.0.path()));
        }
    }
    eprintln!("after a kill and without a table: {found:?}");
    assert!(found[0].contains(&Restart::Before));
    assert_eq!(found[0], found[1]);
}
