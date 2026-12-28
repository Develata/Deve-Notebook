//! Randomised schedules for one document, from real files to ledger
//! versions. Only a later outside overwrite or removal releases a
//! save. Faults and simulated power loss use the publishing test disk.
mod editors;
use super::{
    Result,
    binding::Bound,
    bridge::Writer,
    files::{
        Files, Kind,
        faults::{Bytes, Faults, Power},
    },
    intake::{self, Limits, Saved, Taken},
    publish::{self, Displaced, Inspection, restart},
    state::{self, Snapshot},
    tests::{admit, fixture},
};
use crate::{Engine, support::World};
use deve_ledger::store::{self, folder::*};
use deve_model::{BranchId, DocId, Frontier, IntentId, NodeId, Payload, Target};
use editors::Outside;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    rc::Rc,
    time::Duration,
};

const P: &str = "notes.md";
// Intentionally ahead of the physical wall clock. Save times created
// by the outside writers are old enough to cache on the next look.
const T0: u64 = 4_102_444_800_000;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn words(&mut self) -> String {
        (0..36)
            .map(|i| {
                if i % 7 == 6 {
                    ' '
                } else {
                    (b'a' + self.below(26) as u8) as char
                }
            })
            .collect()
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

fn doc(w: &World) -> DocId {
    NodeId(w.id("c0").0)
}
fn heads(e: &Engine, d: DocId) -> Frontier {
    e.reader()
        .at_cut(|c| c.heads(Target::Doc(d), BranchId::MAIN))
        .unwrap()
}
fn main_text(e: &Engine, d: DocId) -> String {
    intake::text(e.reader(), d, &heads(e, d), BranchId::MAIN).unwrap()
}
fn app(e: &mut Engine, w: &World, n: u64, rng: &mut Rng) -> String {
    let d = doc(w);
    let now = main_text(e, d);
    // Only at a line's start, so that no passage is ever split.
    let starts: Vec<usize> = std::iter::once(0)
        .chain(
            now.chars()
                .enumerate()
                .filter(|(_, c)| *c == '\n')
                .map(|(i, _)| i + 1),
        )
        .collect();
    let mut op = w.get("t0").op.clone();
    op.intent = IntentId::from_u64(50_000 + n);
    op.parents = heads(e, d);
    op.auth_deps = Frontier::root();
    let text = if rng.chance(50) {
        format!("(a{n})")
    } else {
        format!("(a{n} {})\n", rng.words())
    };
    op.payload = Payload::Insert {
        pos: starts[rng.below(starts.len())] as u32,
        text: text.clone(),
    };
    admit(e, &op, "D1");
    text
}

// Remember the exact content of every ledger version verified as a
// visit or a candidate, even after it leaves the bounded visit list.
type Entered = BTreeMap<(BranchId, Frontier), String>;

fn collect(e: &Engine, id: Token, d: DocId, seen: &mut Entered) {
    let mut found: Vec<(BranchId, Version)> = vec![];
    e.reader()
        .folder(|v| {
            if let Some(r) = v.get::<Record>((id, d))?
                && let Some(x) = r.doc
            {
                found.extend(
                    x.history
                        .visits
                        .last()
                        .map(|v| (BranchId::MAIN, v.version.clone())),
                );
            }
            v.visit::<Old>(&id, |_, o| {
                found.extend(
                    o.history
                        .visits
                        .last()
                        .map(|v| (BranchId::MAIN, v.version.clone())),
                );
                Ok(true)
            })?;
            v.visit::<Candidate>(&[], |b, c| {
                found.push((b, c.version));
                Ok(true)
            })
        })
        .unwrap();
    for (branch, version) in found {
        let text = seen
            .entry((branch, version.heads.clone()))
            .or_insert_with(|| intake::text(e.reader(), d, &version.heads, branch).unwrap());
        assert_eq!(
            Fingerprint::of(text.as_bytes()),
            version.text,
            "a row names a text that its heads do not have"
        );
    }
}

struct Scheduled<'a> {
    e: &'a mut Engine,
    fs: &'a Faults,
    w: &'a World,
    id: Token,
    entered: &'a mut Entered,
    passages: &'a mut Vec<(u64, String)>,
    inject: Option<(usize, u64, Rng)>,
}
impl Writer for Scheduled<'_> {
    fn reader(&self) -> &store::Reader {
        self.e.reader()
    }
    fn run<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&mut Engine) -> store::Result<T> + Send + 'static,
    ) -> store::Result<T> {
        if let Some((n, number, mut rng)) = self.inject.take() {
            if n == 0 {
                let t = app(self.e, self.w, number, &mut rng);
                self.passages.push((number, t));
            } else {
                self.inject = Some((n - 1, number, rng));
            }
        }
        let (e, id, w, entered) = (&mut *self.e, self.id, self.w, &mut *self.entered);
        self.fs
            .call("tx", Path::new(""), || {
                let r = work(e);
                collect(e, id, doc(w), entered);
                Ok(r)
            })
            .map_err(|_| store::StoreError::StoreStopped)?
    }
}

fn old_rows(e: &impl Writer, id: Token) -> Vec<Displaced> {
    let mut out = vec![];
    e.reader()
        .folder(|v| {
            v.visit::<Old>(&id, |(_, name), row| {
                out.push(Displaced { name, row });
                Ok(true)
            })
        })
        .unwrap();
    out
}

// The order of the spec. An open publish ends, the old files, then P,
// then what is pending.
fn pass(
    active: &mut Bound<'_, Faults>,
    e: &mut Scheduled<'_>,
    store: &Path,
    now: u64,
) -> Result<()> {
    let d = doc(e.w);
    let fs = active.fs;
    let p = Path::new(P);
    let snap = Snapshot::read(e, active.id, d)?;
    if let Some(open) = snap.open.clone() {
        restart::settle(fs, p, &open)?;
        let here = publish::stat(fs, p)?
            .filter(|s| s.kind == Kind::File)
            .map(|_| p);
        let change = restart::end_open(fs, snap, here, Some(now))?;
        state::commit(e, active.id, &active.row, vec![change])?;
    }
    restart::tidy(active, e)?;
    for item in old_rows(e, active.id) {
        if let Inspection::Changed(sample) = item.retire(active, e, Some(now))? {
            let saved = Saved {
                looked: Some(now),
                node: d,
                old: Some(item.name),
                path: item.path(),
                seen: sample.seen,
                quiet: Duration::from_secs(60),
            };
            let got = active.take_save(e, store, &saved, Limits::default())?;
            assert!(!matches!(got, Taken::Keep(..) | Taken::Wait(_)), "{got:?}");
            Displaced::read(e, active.id, item.name)?.retire(active, e, Some(now))?;
        }
    }
    let at = publish::stat(fs, p)?;
    let snap = Snapshot::read(e, active.id, d)?;
    if let (Some(seen), Some(record)) = (at, snap.record.as_ref())
        && (record.file != seen.id
            || record.doc.as_ref().unwrap().read != Some(publish::attributes(seen)))
    {
        let saved = Saved {
            looked: Some(now),
            node: d,
            old: None,
            path: P.into(),
            seen,
            quiet: Duration::from_secs(60),
        };
        let got = active.take_save(e, store, &saved, Limits::default())?;
        assert!(!matches!(got, Taken::Keep(..) | Taken::Wait(_)), "{got:?}");
    }
    let heads = heads(e.e, d);
    let text = intake::text(e.reader(), d, &heads, BranchId::MAIN).unwrap();
    let snap = Snapshot::read(e, active.id, d)?;
    let observed = snap
        .record
        .as_ref()
        .map(|r| r.doc.as_ref().unwrap().observed);
    if observed != Some(Fingerprint::of(text.as_bytes())) || at.is_none() {
        let place = Place {
            parent: NodeId::ROOT,
            name: P.into(),
        };
        let target = publish::Target {
            node: d,
            path: P.into(),
            to: Destination {
                at: place.clone(),
                chosen_for: place,
            },
            missing: at.is_none(),
        };
        let mut batch = active.batch(e, store)?;
        batch.stage(e, target, heads, &text, Some(now))?;
        if let Some((_, err)) = batch.publish(e, || Some(now))?.pop() {
            return Err(err);
        }
    }
    Ok(())
}

fn texts(root: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for dir in [root.to_path_buf(), root.join(".deve/old")] {
        for f in std::fs::read_dir(dir).unwrap() {
            let f = f.unwrap();
            if f.file_type().unwrap().is_file() {
                out.extend(String::from_utf8(std::fs::read(f.path()).unwrap()).ok());
            }
        }
    }
    out
}

// Draw the call number independently of the call count. Faults and
// saves can land on the same call or miss the pass altogether.
fn arm(
    fs: &Faults,
    rng: &mut Rng,
    outside: &Rc<RefCell<Outside>>,
) -> (&'static str, Option<Power>) {
    let mut fault = "none";
    let mut power = None;
    let at = Some(1 + rng.below(75));
    match rng.below(8) {
        0 => {
            fs.fail.set(at);
            fault = "before"
        }
        1 => {
            fs.fail_after.set(at);
            fault = "after"
        }
        2 => {
            fs.stop.set(at);
            fault = "kill"
        }
        3 => {
            fs.stop.set(at);
            fault = "power";
            power = Some(Power {
                keep: rng.below(4),
                bytes: [Bytes::Empty, Bytes::Half, Bytes::All][rng.below(3)],
            });
        }
        _ => {}
    }
    if rng.chance(60) {
        let o = outside.clone();
        fs.before_call.replace(Some((
            1 + rng.below(75),
            Box::new(move || o.borrow_mut().act()),
        )));
    }
    (fault, power)
}

const QUIET: usize = 12;

fn walk(seed: u64, way: Strategy, ask: bool) -> std::result::Result<(), String> {
    let mut rng = Rng(seed);
    let (dir, mut e, w) = fixture();
    let mut fs = Faults::new();
    fs.cannot_ask = !ask;
    let fs = fs;
    let d = doc(&w);
    admit(&mut e, &w.get("c0").op, "D1");
    let mut op = w.get("t0").op.clone();
    op.payload = Payload::Insert {
        pos: 0,
        text: "first line of the note\nsecond line, with words\nthird line\nthe end\n".into(),
    };
    admit(&mut e, &op, "D1");
    let mut entered = Entered::new();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    // Even without a forced denial the mapping trial can fail on overlayfs.
    assert!(ask || !active.row.can_ask);
    let ask = active.row.can_ask;
    let mut row = active.row.clone();
    row.strategy = way;
    active.set(&mut e, row).unwrap();
    let id = active.id;
    let root = fs.location().unwrap();
    let outside = Rc::new(RefCell::new(Outside::new(&root, seed)));
    let mut now = T0;
    let steps = 10 + rng.below(10);
    let mut number = 0;
    let mut passages = Vec::new();
    let mut trail: Vec<String> = vec![];
    for step in 0..steps + QUIET {
        let calm = step >= steps;
        now += 31_000;
        if calm {
            outside.borrow_mut().release();
            now += 700_000;
        } else {
            outside.borrow_mut().step(ask, rng.below(3));
            if rng.chance(40) {
                number += 1;
                let t = app(&mut e, &w, number, &mut rng);
                trail.push(format!("app {t:?}"));
                passages.push((number, t));
            }
        }
        fs.calls.borrow_mut().clear();
        let (fault, power) = if calm {
            ("none", None)
        } else {
            arm(&fs, &mut rng, &outside)
        };
        let inject = if !calm && rng.chance(20) {
            number += 1;
            Some((rng.below(6), number, Rng(rng.next())))
        } else {
            None
        };
        trail.push(format!(
            "-- step {step} {fault} at {:?} hook {:?} power {power:?}",
            fs.fail.get().or(fs.fail_after.get()).or(fs.stop.get()),
            fs.before_call.borrow().as_ref().map(|h| h.0)
        ));
        let mut sched = Scheduled {
            e: &mut e,
            fs: &fs,
            w: &w,
            id,
            entered: &mut entered,
            passages: &mut passages,
            inject,
        };
        let ran = catch_unwind(AssertUnwindSafe(|| {
            pass(&mut active, &mut sched, dir.path(), now)
        }));
        let calls = fs.calls.borrow().len();
        trail.append(&mut outside.borrow_mut().log);
        fs.fail.set(None);
        fs.fail_after.set(None);
        let stopped = fs.stop.take();
        fs.before_call.take();
        match ran {
            Ok(result) => {
                let what = match &result {
                    Ok(()) => "ok".into(),
                    Err(x) => format!("{x:?}"),
                };
                trail.push(format!("   {calls} calls: {what}"));
                if step + 1 == steps + QUIET && result.is_err() {
                    return Err(format!(
                        "seed {seed} {way:?}: final quiet pass failed\n{}",
                        trail.join("\n")
                    ));
                }
                if e.reader().folder(|v| v.get::<Folder>(id)).unwrap().unwrap() != active.row {
                    // A job that worked and reported a failure.
                    drop(active);
                    active = Bound::start(&fs, &mut e, |_| {}).unwrap();
                }
            }
            Err(panic) => {
                let message = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                if stopped != Some(calls) || !message.starts_with("stopped after ") {
                    return Err(format!(
                        "seed {seed} {way:?} ask {ask}: panic {message}\n{}",
                        trail.join("\n")
                    ));
                }
                trail.push(format!("   {message} at {calls}"));
                drop(active);
                if let Some(power) = power {
                    outside.borrow_mut().release();
                    fs.power(power);
                }
                active = Bound::start(&fs, &mut e, |_| {}).unwrap();
            }
        }
        assert_eq!(
            active.row.halt, None,
            "seed {seed} {way:?}, step {step}: {trail:?}"
        );
        collect(&e, id, d, &mut entered);
        let disk = texts(&root);
        for text in &outside.borrow().live {
            if !disk.contains(text) && !entered.values().any(|t| t == text) {
                return Err(format!(
                    "seed {seed} {way:?} ask {ask} step {step}: LOST {text:?}\n{}",
                    trail.join("\n")
                ));
            }
        }
    }
    let end = main_text(&e, d);
    let file = std::fs::read_to_string(root.join(P)).unwrap();
    let rows = old_rows(&e, id).len();
    let snap = Snapshot::read(&e, id, d).unwrap();
    let left: Vec<_> = [".deve/new", ".deve/old"]
        .iter()
        .flat_map(|p| fs.list(Path::new(p)).unwrap())
        .collect();
    if file != end || rows != 0 || snap.open.is_some() || !left.is_empty() {
        return Err(format!(
            "seed {seed} {way:?} ask {ask}: NO REST file {file:?} main {end:?} rows {rows} left {left:?}\n{}",
            trail.join("\n")
        ));
    }
    if matches!(seed, 19 | 2006) {
        let named = marked_passages(&e, d);
        for (n, text) in passages {
            let passage = text.trim_end();
            if !end.contains(passage) && !outside.borrow().deleted.contains(&n) {
                assert!(
                    named.iter().any(|s| s.contains(passage)),
                    "seed {seed} {way:?}: lost {passage} without a mark, {end:?}, {named:?}"
                );
            }
        }
    }
    let record = snap.record.unwrap().doc.unwrap();
    assert_eq!(record.observed, Fingerprint::of(end.as_bytes()));
    for ((branch, version), verified) in entered {
        assert_eq!(
            intake::text(e.reader(), d, &version, branch).unwrap(),
            verified
        );
    }
    e.store.test_audit_primary().unwrap();
    drop(active);
    Ok(())
}

// Read the actual marked range at its own cut, even after
// another edit or a restart.
fn marked_passages(e: &Engine, d: DocId) -> Vec<String> {
    let mut marks = Vec::new();
    e.reader()
        .folder(|v| {
            v.visit::<Mark>(&d.0, |_, m| {
                marks.push(m);
                Ok(true)
            })
        })
        .unwrap();
    marks
        .into_iter()
        .map(|m| {
            intake::text(e.reader(), d, &m.heads, BranchId::MAIN)
                .unwrap()
                .chars()
                .skip(m.range.start as usize)
                .take((m.range.end - m.range.start) as usize)
                .collect()
        })
        .collect()
}

fn run(seed: u64) {
    for way in [Strategy::Exchange, Strategy::TwoRenames] {
        eprintln!("folder save walk: seed {seed}, {way:?}");
        if let Err(why) = walk(seed, way, seed.is_multiple_of(2)) {
            panic!("{why}");
        }
    }
}

#[test]
fn app_passage_in_walk_19() {
    run(19);
}

#[test]
fn app_passage_in_walk_2006() {
    run(2006);
}

#[test]
fn every_outside_save_has_a_file_or_a_verified_version() {
    for seed in [5001, 5006, 5008] {
        run(seed);
    }
}

#[test]
#[ignore = "long randomized schedules, release only"]
fn folder_save_walk() {
    // The schedules share nothing. On a real disk nearly all their time
    // is spent waiting for its flushes, see docs/work/3-build.md.
    let next = std::sync::atomic::AtomicU64::new(1);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if seed > 5_120 {
                        break;
                    }
                    run(seed);
                }
            });
        }
    });
}
