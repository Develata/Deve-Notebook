//! Scratch experiment: damaged store files, three ways to read them.
use std::collections::BTreeMap;
use super::*;
use std::num::NonZeroUsize;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

const ALL: NonZeroUsize = NonZeroUsize::MAX;
const BLOCK: usize = 4096;
const TABLES: &[&str] = &[
    "ops", "dag_log", "pending_frames", "requests", "request_chunks", "rejected_seen", "aliases",
    "heights", "history_order", "intents", "docs", "waiting", "grants_by_grantee",
    "revocations_by_grant", "control_levels", "heads", "counters", "delivery", "claim_ops",
    "reach_L_op", "reach_R_op", "reach_L_node", "reach_R_node", "reach_L_chain", "reach_R_chain",
    "reach_L_revoke",
];

#[derive(Clone, Debug, PartialEq, Eq)]
enum Out {
    Answer(String),
    Error(String),
    Panic(String),
}

fn file(dir: &Path) -> PathBuf {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file())
        .max_by_key(|p| p.metadata().unwrap().len())
        .unwrap()
}

/// One store directory as it lay on disk at some moment.
#[derive(Clone)]
struct Image(Vec<(String, Vec<u8>)>);

impl Image {
    fn take(dir: &Path) -> Self {
        Self(
            std::fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap())
                .filter(|e| e.file_type().unwrap().is_file())
                .map(|e| {
                    (
                        e.file_name().into_string().unwrap(),
                        std::fs::read(e.path()).unwrap(),
                    )
                })
                .collect(),
        )
    }
    fn store(&mut self) -> &mut Vec<u8> {
        &mut self.0.iter_mut().max_by_key(|f| f.1.len()).unwrap().1
    }
    fn put(&self) -> Db {
        let db = Db(tempfile::tempdir().unwrap());
        for (name, bytes) in &self.0 {
            std::fs::write(db.0.path().join(name), bytes).unwrap();
        }
        db
    }
}

fn read<T: std::fmt::Debug>(r: Result<T, deve_core::ReadError>) -> Out {
    match r {
        Err(deve_core::ReadError::Store(e)) => Out::Error(format!("{e:?}")),
        other => Out::Answer(format!("{other:?}")),
    }
}

fn store<T: std::fmt::Debug>(r: Result<T, StoreError>) -> Out {
    match r {
        Err(e) => Out::Error(format!("{e:?}")),
        Ok(v) => Out::Answer(format!("{v:?}")),
    }
}
use deve_ledger::store::StoreError;

fn dump(e: &mut Engine) -> Vec<Out> {
    let mut all = Vec::new();
    for t in TABLES {
        all.push(store(e.test_store().table_rows(t)));
        if !matches!(all.last(), Some(Out::Answer(_))) { break; }
    }
    all
}

type Ask = Box<dyn Fn(&mut Engine) -> Vec<Out> + Send + Sync>;

/// The questions, the last of which writes.
fn asks(doc: NodeId, next: Vec<u8>) -> Vec<(String, Ask)> {
    let mut asks: Vec<(String, Ask)> = vec![
        ("text".into(), Box::new(move |e| vec![read(e.view_get(MAIN, &At::Tip, Scope::Document(doc), None, ALL))])),
        ("tree".into(), Box::new(|e| vec![read(e.tree_list(MAIN, &At::Tip, NodeId::ROOT, None, ALL))])),
        ("grants".into(), Box::new(|e| vec![read(e.identity_grants(&At::Tip, None, None, ALL))])),
        ("history".into(), Box::new(move |e| {
            vec![read(e.history_list(MAIN, &At::Tip, doc, deve_core::HistoryFilter::default(), None, ALL))]
        })),
    ];
    for t in TABLES {
        asks.push((format!("scan {t}"), Box::new(move |e| vec![store(e.test_store().table_rows(t))])));
    }
    asks.push(("write".into(), Box::new(move |e| {
        let mut all = vec![store(e.deliver_product_slice(&[&next], DeliverySliceLimits::default(), CLOCK))];
        if matches!(all[0], Out::Answer(_)) { all.extend(dump(e)); }
        all
    })));
    asks
}

fn engine(db: &Db) -> Result<Engine, Out> {
    let run = || {
        let s = Store::open(db.0.path(), repo("R1"), Options::default(), CLOCK)
            .map_err(|e| Out::Error(format!("open {e:?}")))?;
        let mut s = s;
        s.set_shadow_oracle(false);
        Engine::new(s, db.0.path(), 0, Box::new(Signer("K")), Box::new(|| Some(1000)))
            .map_err(|e| Out::Error(format!("open {e:?}")))
    };
    catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|p| Err(Out::Panic(text(p))))
}

fn text(p: Box<dyn std::any::Any + Send>) -> String {
    p.downcast_ref::<String>()
        .cloned()
        .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default()
}

/// Everything one fault was asked: each question on an instance of its own, then all of
/// them on one instance that goes on after an error, then the tables after a restart.
#[derive(Clone, PartialEq, Eq)]
struct Got {
    alone: Vec<Vec<Out>>,
    together: Vec<Vec<Out>>,
    restarted: Vec<Out>,
}

fn start(image: &Image, late: Option<&Image>) -> Result<(Db, Engine), (Db, Out)> {
    let db = image.put();
    let e = match engine(&db) {
        Ok(e) => e,
        Err(bad) => return Err((db, bad)),
    };
    if let Some(late) = late {
        use std::io::{Seek, SeekFrom, Write};
        let mut late = late.clone();
        let mut base = image.clone();
        let mut f = std::fs::OpenOptions::new().write(true).open(file(db.0.path())).unwrap();
        for (i, (a, b)) in base.store().chunks(BLOCK).zip(late.store().chunks(BLOCK)).enumerate() {
            if a == b { continue; }
            for (k, (a, b)) in a.iter().zip(b).enumerate() {
                if a != b {
                    // The changed byte alone: what the open wrote meanwhile stays.
                    f.seek(SeekFrom::Start((i * BLOCK + k) as u64)).unwrap();
                    f.write_all(&[*b]).unwrap();
                }
            }
        }
    }
    Ok((db, e))
}

fn put(e: &mut Engine, ask: &Ask) -> Vec<Out> {
    catch_unwind(AssertUnwindSafe(|| ask(e))).unwrap_or_else(|p| vec![Out::Panic(text(p))])
}

fn close(e: Engine) -> Option<Out> {
    match catch_unwind(AssertUnwindSafe(|| e.close())) {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(Out::Error(format!("close {e:?}"))),
        Err(p) => Some(Out::Panic(text(p))),
    }
}

fn restart(db: &Db) -> Vec<Out> {
    match engine(db) {
        Err(bad) => vec![bad],
        Ok(mut e) => {
            let out = catch_unwind(AssertUnwindSafe(|| dump(&mut e)))
                .unwrap_or_else(|p| vec![Out::Panic(text(p))]);
            let _ = close(e);
            out
        }
    }
}

fn answers(image: &Image, late: Option<&Image>, asks: &[(String, Ask)], write: bool) -> Got {
    let mut got = Got { alone: Vec::new(), together: Vec::new(), restarted: Vec::new() };
    for (_, ask) in asks {
        got.alone.push(match start(image, late) {
            Ok((db, mut e)) => {
                let mut out = put(&mut e, ask);
                out.extend(close(e));
                drop(db);
                out
            }
            Err((_, bad)) => vec![bad],
        });
    }
    match start(image, late) {
        // Refused: what does a second attempt say?
        Err((db, bad)) => {
            got.together.push(vec![bad]);
            got.restarted = restart(&db);
        }
        Ok((db, mut e)) => {
            for (i, (_, ask)) in asks.iter().enumerate() {
                if i + 1 == asks.len() && !write { break; }
                let out = put(&mut e, ask);
                let dead = out.iter().any(|o| matches!(o, Out::Panic(_)));
                got.together.push(out);
                if dead { break; }
            }
            let _ = close(e);
            got.restarted = restart(&db);
        }
    }
    got
}

#[derive(Default, Clone, Copy, Debug)]
struct Tally {
    faults: usize,
    sound: usize,
    error: usize,
    stale: usize,
    wrong: usize,
    /// Faults with a panic, whatever else they are.
    panicked: usize,
}

struct Case {
    asks: Vec<(String, Ask)>,
    /// Of the undamaged file, and of the file before its last commit: with the write, and
    /// without it.
    sound: [Got; 2],
    before: [Got; 2],
}

/// The first answer in `got` that `want` does not give there. Errors are not answers.
fn differs(got: &[Out], want: &[Out]) -> Option<usize> {
    got.iter().enumerate().position(|(i, g)| matches!(g, Out::Answer(_)) && want.get(i) != Some(g))
}

impl Case {
    /// Every answer that was given must be of one file: the undamaged one, or the one
    /// before the last commit. The file after a restart may lack the write only where the
    /// write was not answered.
    fn against(&self, got: &Got, want: &[Got; 2]) -> Option<String> {
        for (list, want, how) in [(&got.alone, &want[0].alone, "alone"), (&got.together, &want[0].together, "together")] {
            for (i, g) in list.iter().enumerate() {
                if let Some(at) = differs(g, &want[i]) {
                    return Some(format!("{} {how} {at}", self.asks[i].0));
                }
            }
        }
        let written = matches!(got.together.get(self.asks.len() - 1).and_then(|g| g.first()), Some(Out::Answer(_)));
        let with = differs(&got.restarted, &want[0].restarted);
        let without = differs(&got.restarted, &want[1].restarted);
        match (written, with, without) {
            (_, None, _) | (false, _, None) => None,
            (_, Some(at), _) => Some(format!("restarted {at}")),
        }
    }

    fn judge(&self, tally: &mut Tally, label: &str, got: &Got) {
        tally.faults += 1;
        let all = || got.alone.iter().chain(&got.together).flatten().chain(&got.restarted);
        let bad = all().find(|o| !matches!(o, Out::Answer(_)));
        tally.panicked += usize::from(all().any(|o| matches!(o, Out::Panic(_))));
        let what = match self.against(got, &self.sound) {
            None if bad.is_none() => { tally.sound += 1; return; }
            None => { tally.error += 1; format!("error {:?}", bad.unwrap()) }
            Some(at) => match self.against(got, &self.before) {
                None => { tally.stale += 1; format!("stale {at}; {bad:?}") }
                Some(old) => { tally.wrong += 1; format!("WRONG {at} / {old}; {bad:?}") }
            },
        };
        if std::env::var_os("DMG_SHOW").is_some() {
            println!("  {label} {}", what.chars().take(230).collect::<String>());
        }
    }
}

struct Built {
    doc: NodeId,
    u: OpId,
    i: OpId,
    /// Engine open before the last commit; after it; closed after it.
    images: Vec<(&'static str, Image, Image, Image)>,
    next: Vec<u8>,
}

fn build() -> Built {
    let db = Db::host();
    let mut e = db.engine();
    let mut n = 0u32;
    let mut go = |e: &mut Engine, r: &RequestV1<'_>| {
        n += 1;
        let session = e.open_session(key("K")).unwrap();
        let mut id = [7; 16];
        id[..4].copy_from_slice(&n.to_be_bytes());
        let got = receipt(run_in(e, &session, id, r));
        assert_eq!(got.state, ReceiptState::Committed, "{got:?}");
        let base = next(e, r, &got);
        (got.inline_ops[0].id, base)
    };
    let (t, mut tip) = go(&mut e, &create("x"));
    let doc = NodeId(t.0);
    for k in 0..150u64 {
        let dir = format!("dir {k}");
        let word = format!("word {k} ");
        let cmd = if k % 3 == 0 {
            Command::DirCreate { parent: NodeId::ROOT, base: CommandBase { base: tip.clone(), ..base(100 + k) }, name: &dir }
        } else {
            edit(doc, &tip, 100 + k, &word)
        };
        tip = go(&mut e, &request(cmd)).1;
    }
    let (u, b) = go(&mut e, &request(Command::DirCreate {
        parent: NodeId::ROOT, base: CommandBase { base: tip, ..base(900) }, name: "u",
    }));
    let (i, b) = go(&mut e, &request(edit(doc, &b, 901, "a")));
    let mut images = Vec::new();
    let u0 = Image::take(db.0.path());
    let (_, b) = go(&mut e, &request(edit(doc, &b, 902, "b")));
    let u1 = Image::take(db.0.path());
    drop(e);
    let c1 = Image::take(db.0.path());
    // The write question: an edit signed by hand, whose parent every image has.
    let e = db.engine();
    let mut op = self::op(&e, i);
    op.intent = IntentId::from_u64(9901);
    op.parents = [i].into();
    let next = signed(&op, "K");
    drop(e);
    let revocation = |e: &mut Engine| {
        let mut op = revoke(world().id("g1"));
        op.intent = IntentId::from_u64(9900);
        let got = deliver(e, &signed(&op, "R"));
        assert!(format!("{got:?}").contains("Admitted"), "{got:?}");
    };
    images.push(("edit-many", u0, u1, c1.clone()));
    for (name, first_edit, revokes) in [
        ("revoke-first", false, true), ("edit-first", false, false),
        ("revoke-second", true, true), ("edit-second", true, false),
    ] {
        let db = c1.put();
        let mut e = db.engine();
        let mut b = b.clone();
        if first_edit { b = go(&mut e, &request(edit(doc, &b, 903, "c"))).1; }
        let r0 = Image::take(db.0.path());
        if revokes { revocation(&mut e) } else { go(&mut e, &request(edit(doc, &b, 904, "d"))); }
        let r1 = Image::take(db.0.path());
        drop(e);
        images.push((name, r0, r1, Image::take(db.0.path())));
    }
    Built { doc, u, i, images, next }
}

fn edit<'a>(doc: NodeId, tip: &Frontier, intent: u64, text: &'a str) -> Command<'a> {
    Command::DocEdit {
        doc,
        base: CommandBase { base: tip.clone(), ..base(intent) },
        merge: true,
        input: request::EditInput::Splices(vec![request::Splice { pos: 0, len: 0, text }]),
    }
}

fn differing(a: &Image, b: &Image) -> Vec<usize> {
    let (mut a, mut b) = (a.clone(), b.clone());
    let (a, b) = (a.store(), b.store());
    (0..b.len() / BLOCK)
        .filter(|i| a.get(i * BLOCK..(i + 1) * BLOCK) != Some(&b[i * BLOCK..(i + 1) * BLOCK]))
        .collect()
}

fn lose(image: &Image, before: &Image, blocks: &[usize]) -> Image {
    let (mut image, mut before) = (image.clone(), before.clone());
    let old = before.store().clone();
    for &i in blocks {
        let r = i * BLOCK..(i + 1) * BLOCK;
        let bytes = old.get(r.clone()).map_or(vec![0; BLOCK], <[u8]>::to_vec);
        image.store()[r].copy_from_slice(&bytes);
    }
    image
}

#[test]
fn damage() {
    if std::env::var_os("DMG_SHOW").is_none() {
        std::panic::set_hook(Box::new(|_| {}));
    }
    let mode = std::env::var("DMG_MODE").unwrap_or_default();
    let b = build();
    let flips: usize = std::env::var("DMG_FLIPS").ok().and_then(|v| v.parse().ok()).unwrap_or(2);
    println!("mode {mode:?} {}", deve_ledger::store::dmg_mode());
    let only = std::env::var("DMG_ONLY").unwrap_or_default();
    for (name, u0, u1, c1) in &b.images {
        if !name.contains(only.as_str()) { continue; }
        let which = std::env::var("DMG_STATE").unwrap_or_default();
        for (state, image, lost_from, lost) in [
            ("clean ", c1, u0, differing(u0, u1).into_iter().filter(|i| !differing(u1, c1).contains(i)).collect::<Vec<_>>()),
            ("killed", u1, u0, differing(u0, u1)),
        ] {
            if !state.contains(which.as_str()) { continue; }
            let case = Case {
                asks: asks(b.doc, b.next.clone()),
                sound: [true, false].map(|w| answers(image, None, &asks(b.doc, b.next.clone()), w)),
                before: [true, false].map(|w| answers(u0, None, &asks(b.doc, b.next.clone()), w)),
            };
            assert!(case.sound[0].alone.iter().chain(&case.sound[0].together).flatten().chain(&case.sound[0].restarted)
                .all(|o| matches!(o, Out::Answer(_))), "the undamaged file gives an error");
            assert!(case.sound[0] == answers(image, None, &case.asks, true), "the answers do not repeat");
            assert!(case.sound[0].alone == case.sound[0].together, "the order of the questions matters");
            assert!(case.sound[0].restarted != case.sound[1].restarted, "the write changes nothing");
            assert!(case.against(&case.before[0], &case.sound).is_some(), "the last commit shows nowhere");
            for late in [false, true] {
                if late && state == "killed" { continue; }
                let ask = |bad: &Image| if late { answers(image, Some(bad), &case.asks, true) } else { answers(bad, None, &case.asks, true) };
                let when = if late { "while open" } else { "at rest   " };
                let skip = std::env::var("DMG_SKIP").unwrap_or_default();
                let just = std::env::var("DMG_JUST").unwrap_or_default();
                let run = |faults: &[(String, Image)]| {
                    let faults: Vec<_> = faults.iter()
                        .map(|(l, bad)| (format!("{name}/{}/{}/{}", state.trim(), when.trim(), l), bad))
                        .filter(|(l, _)| !skip.split(',').any(|s| s == l) && (just.is_empty() || just == *l))
                        .collect();
                    let next = std::sync::atomic::AtomicUsize::new(0);
                    let tally = std::sync::Mutex::new(Tally::default());
                    std::thread::scope(|s| {
                        for _ in 0..6 {
                            s.spawn(|| {
                                while let Some((label, bad)) = faults.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                                    if std::env::var_os("DMG_TRACE").is_some() { eprintln!("start {label}"); }
                                    let start = std::time::Instant::now();
                                    let got = ask(bad);
                                    if std::env::var_os("DMG_TRACE").is_some() { eprintln!("end {label}"); }
                                    if start.elapsed().as_secs() > 1 { println!("  {label} took {:?}", start.elapsed()); }
                                    case.judge(&mut tally.lock().unwrap(), label, &got);
                                }
                            });
                        }
                    });
                    tally.into_inner().unwrap()
                };
                let mut faults = Vec::new();
                let mut pairs = Vec::new();
                for (x, &a) in lost.iter().enumerate().filter(|l| *l.1 != 0) {
                    faults.push((format!("lost {a}"), lose(image, lost_from, &[a])));
                    for &b in &lost[x + 1..] {
                        pairs.push((format!("lost {a} {b}"), lose(image, lost_from, &[a, b])));
                    }
                }
                println!("{name:10} {state} {when} lost writes  {:?}", run(&faults));
                println!("{name:10} {state} {when} lost pairs   {:?}", run(&pairs));
                if lost.contains(&0) {
                    println!("{name:10} {state} {when} lost header  {:?}", run(&[("lost 0".into(), lose(image, lost_from, &[0]))]));
                }
                let mut seed = 0x9e37_79b9_7f4a_7c15u64;
                let mut faults = Vec::new();
                for i in 0..image.clone().store().len() / BLOCK {
                    for _ in 0..flips {
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        let mut bad = image.clone();
                        let at = i * BLOCK + (seed % if i == 0 { 320 } else { BLOCK as u64 }) as usize;
                        bad.store()[at] ^= 1 << (seed >> 61);
                        faults.push((format!("flip {at}"), bad));
                    }
                }
                println!("{name:10} {state} {when} flipped bits {:?}", run(&faults));
            }
        }
    }
    // R3-B1: two rows gone from a valid file
    let (_, _, _, c1) = &b.images[0];
    let sound = answers(c1, None, &asks(b.doc, b.next.clone()), true).alone;
    for (label, rows) in [
        ("heads(u)", vec!["heads"]),
        ("heads(u), reach_L_op(i)", vec!["heads", "reach_L_op"]),
    ] {
        let db = c1.put();
        let mut e = db.engine();
        for t in rows {
            let id = if t == "heads" { b.u } else { b.i };
            let key = e.test_store().table_rows(t).unwrap().into_iter().map(|r| r.0).find(|k| k.ends_with(&id.0)).unwrap();
            e.test_store().test_edit_raw_row(t, &key, None).unwrap();
        }
        e.close().unwrap();
        let got = answers(&Image::take(db.0.path()), None, &asks(b.doc, b.next.clone()), true).alone;
        println!("row loss {label}: text {}", match &got[0][0] {
            Out::Answer(_) if got[0] == sound[0] => "sound".into(),
            Out::Answer(_) => "WRONG".to_string(),
            bad => format!("{bad:?}"),
        });
    }
}

/// A page that the transaction wrote and reads again comes back changed.
#[test]
#[ignore]
fn inside() {
    use deve_ledger::store::backend::REREAD;
    std::panic::set_hook(Box::new(|_| {}));
    let b = build();
    println!("inside {}", deve_ledger::store::dmg_mode());
    let (_, _, _, c1) = b.images.iter().find(|i| i.0 == "edit-many").unwrap();
    let asks = asks(b.doc, b.next.clone());
    let write = &asks.last().unwrap().1;
    let run = |fault: Option<(usize, usize)>| {
        let (db, mut e) = start(c1, None).map_err(|(_, bad)| bad).unwrap();
        REREAD.with(|r| *r.borrow_mut() = (fault, Default::default(), 0));
        let got = put(&mut e, write);
        let n = REREAD.with(|r| std::mem::take(&mut *r.borrow_mut()).2);
        let closed = close(e);
        let after = match engine(&db) {
            Err(bad) => vec![bad],
            Ok(mut e) => catch_unwind(AssertUnwindSafe(|| dump(&mut e))).unwrap_or_else(|p| vec![Out::Panic(text(p))]),
        };
        (got, closed, after, n)
    };
    let (sound, _, sound_after, n) = run(None);
    let before = answers(c1, None, &asks, false).restarted;
    let mut tally = Tally::default();
    let mut kept = 0;
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    for i in 0..n {
        for _ in 0..4 {
            seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
            let (got, closed, after, _) = run(Some((i, seed as usize % 65536)));
            tally.faults += 1;
            let all = || got.iter().chain(&after).chain(&closed);
            let said = matches!(got[0], Out::Answer(_));
            let bad = all().any(|o| !matches!(o, Out::Answer(_)));
            tally.panicked += usize::from(all().any(|o| matches!(o, Out::Panic(_))));
            let wrong_after = differs(&after, &sound_after).is_some() && (said || differs(&after, &before).is_some());
            if differs(&got, &sound).is_some() || wrong_after {
                tally.wrong += 1;
                kept += usize::from(wrong_after);
            } else if bad { tally.error += 1 } else { tally.sound += 1 }
        }
    }
    println!("inside: {n} re-reads, {tally:?}, of the wrong ones {kept} stay wrong after a restart");
}

/// The table of the remembering disk is damaged itself, missing, or of another moment.
#[test]
#[ignore]
fn table() {
    std::panic::set_hook(Box::new(|_| {}));
    let b = build();
    println!("table {}", deve_ledger::store::dmg_mode());
    let asks = asks(b.doc, b.next.clone());
    let clean = |name: &str| b.images.iter().find(|i| i.0 == name).unwrap().3.clone();
    let (old, new) = (clean("edit-many"), clean("edit-first"));
    let at = |i: &Image| i.0.iter().position(|f| f.0 == "ledger.sums");
    let sound = answers(&new, None, &asks, true);
    let unwritten = answers(&new, None, &asks, false).restarted;
    let mut count = [0; 3];
    let mut judge = |label: String, image: &Image, may_fail: bool| {
        let got = answers(image, None, &asks, true);
        let same = got == sound;
        let wrong = got.alone.iter().zip(&sound.alone).chain(got.together.iter().zip(&sound.together))
            .any(|(g, s)| differs(g, s).is_some())
            || differs(&got.restarted, &sound.restarted).is_some() && differs(&got.restarted, &unwritten).is_some();
        count[if wrong { 2 } else if same { 0 } else { 1 }] += 1;
        if wrong || !same && !may_fail { println!("  {label}: wrong {wrong}, same {same}"); }
    };
    let mut without = new.clone();
    if let Some(i) = at(&new) {
        let len = new.0[i].1.len();
        for k in 0..64 {
            let mut bad = new.clone();
            bad.0[i].1[k * len / 64] ^= 1 << (k % 8);
            judge(format!("flip {k}"), &bad, false);
            // And a page of the file with it.
            let page = 1 + k * (new.clone().store().len() / BLOCK - 1) / 64;
            bad.store()[page * BLOCK + 40] ^= 4;
            judge(format!("flip {k} and page {page}"), &bad, true);
        }
        let mut bad = new.clone();
        bad.0[i].1.truncate(len / 2);
        judge("half".into(), &bad, false);
        let mut bad = new.clone();
        bad.0[i] = old.0[at(&old).unwrap()].clone();
        judge("of an earlier close".into(), &bad, true);
        without.0.remove(i);
    }
    judge("missing".into(), &without, false);
    println!("table: {} sound, {} error, {} wrong", count[0], count[1], count[2]);
}

/// The header, which redb's checksums cover in part only: each bit of its first 32 bytes, and
/// one of each byte of its two slots. In a closed store, in one without a table, and in one
/// that was killed.
#[test]
#[ignore]
fn header() {
    std::panic::set_hook(Box::new(|_| {}));
    let b = build();
    println!("header {}", deve_ledger::store::dmg_mode());
    let asks = asks(b.doc, b.next.clone());
    let (_, u0, u1, c1) = b.images.iter().find(|i| i.0 == "edit-first").unwrap();
    let mut bare = c1.clone();
    if let Some(i) = bare.0.iter().position(|f| f.0 == "ledger.sums") { bare.0.remove(i); }
    let before = answers(u0, None, &asks, false).together;
    let faults: Vec<(usize, u8)> = (0..32).flat_map(|at| (0..8).map(move |bit| (at, 1 << bit)))
        .chain((64..320).map(|at| (at, 1 << (at % 8)))).collect();
    for (state, image) in [("closed", c1), ("closed, no table", &bare), ("killed", u1)] {
        let sound = answers(image, None, &asks, false).together;
        let mut tally = Tally::default();
        let mut older = Vec::new();
        let mut one = |label: String, bad: &Image| {
            tally.faults += 1;
            let got = answers(bad, None, &asks, false);
            let again = restart(&{ let db = bad.put(); let _ = engine(&db).map(close); db });
            let all = || got.alone.iter().chain(&got.together).flatten().chain(&got.restarted).chain(&again);
            tally.panicked += usize::from(all().any(|o| matches!(o, Out::Panic(_))));
            let of = |want: &[Vec<Out>]| got.alone.iter().enumerate().all(|(i, g)| i + 1 == asks.len() || differs(g, &want[i]).is_none())
                && got.together.iter().enumerate().all(|(i, g)| differs(g, &want[i]).is_none());
            if all().all(|o| !matches!(o, Out::Answer(_))) { tally.error += 1 }
            else if of(&sound) { if all().any(|o| matches!(o, Out::Error(_))) { tally.error += 1 } else { tally.sound += 1 } }
            else if of(&before) { tally.stale += 1; older.push(label) }
            else { tally.wrong += 1; println!("  {state}: {label} wrong") }
        };
        for &(at, bit) in &faults {
            let mut bad = image.clone();
            bad.store()[at] ^= bit;
            one(format!("{at}:{bit:02x}"), &bad);
        }
        println!("header, {state}: {tally:?}, older at {older:?}");
        let mut bad = image.clone();
        let mut old = u0.clone();
        bad.store()[..BLOCK].copy_from_slice(&old.store()[..BLOCK]);
        tally = Tally::default();
        older = Vec::new();
        let mut one = |bad: &Image| {
            let got = answers(bad, None, &asks, false);
            let none = got.together.iter().flatten().all(|o| !matches!(o, Out::Answer(_)));
            println!("header, {state}: the block as before the last commit: {}", if none { "error" } else if got.together == before { "older" } else if got.together == sound { "sound" } else { "other" });
        };
        one(&bad);
    }
}

/// No table, and damage: the store is opened, and opened again. What the first attempt
/// leaves must not make the second one trust the file.
#[test]
#[ignore]
fn again() {
    std::panic::set_hook(Box::new(|_| {}));
    let b = build();
    println!("again {}", deve_ledger::store::dmg_mode());
    let asks = asks(b.doc, b.next.clone());
    let mut image = b.images.iter().find(|i| i.0 == "edit-first").unwrap().3.clone();
    let sound = answers(&image, None, &asks, false);
    if let Some(i) = image.0.iter().position(|f| f.0 == "ledger.sums") { image.0.remove(i); }
    let blocks = image.store().len() / BLOCK;
    let mut faults: Vec<(String, usize)> = Vec::new();
    for k in 1..blocks { for at in [40, 1500] { faults.push(("page".into(), k * BLOCK + at + k % 97)); } }
    for at in 12..32 { faults.push(("geometry".into(), at)); }
    for at in [9, 10, 40, 70, 130, 200, 260, 319] { faults.push(("rest of the header".into(), at)); }
    let mut tally: BTreeMap<(String, bool), [usize; 4]> = BTreeMap::new();
    for (what, at) in faults {
        let mut bad = image.clone();
        bad.store()[at] ^= 1 << (at % 8);
        let db = bad.put();
        let first = engine(&db).map(close).is_ok();
        let row = tally.entry((what.clone(), first)).or_default();
        row[0] += 1;
        match engine(&db) {
            Err(_) => row[1] += 1,
            Ok(mut e) => {
                let mut wrong = false;
                for (i, (_, ask)) in asks.iter().enumerate() {
                    if i + 1 == asks.len() { break; }
                    wrong |= differs(&put(&mut e, ask), &sound.together[i]).is_some();
                }
                let _ = close(e);
                row[if wrong { 3 } else { 2 }] += 1;
            }
        }
    }
    for ((what, first), [n, refused, right, wrong]) in tally {
        println!("{what}, first open {}: {n} faults; second open refused {refused}, no wrong answer {right}, wrong {wrong}", if first { "ok" } else { "refused" });
    }
}
