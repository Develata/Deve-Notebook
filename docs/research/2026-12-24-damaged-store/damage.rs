//! Scratch experiment: damaged store files, three ways to read them.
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

fn dump(e: &mut Engine) -> Out {
    let mut all = String::new();
    for t in TABLES {
        match store(e.test_store().table_rows(t)) {
            Out::Answer(a) => all += &a,
            bad => return bad,
        }
    }
    Out::Answer(all)
}

type Ask = Box<dyn Fn(&mut Engine) -> Out + Send + Sync>;

/// The questions, the last of which writes.
fn asks(doc: NodeId, next: Vec<u8>) -> Vec<(String, Ask)> {
    let mut asks: Vec<(String, Ask)> = vec![
        ("text".into(), Box::new(move |e| read(e.view_get(MAIN, &At::Tip, Scope::Document(doc), None, ALL)))),
        ("tree".into(), Box::new(|e| read(e.tree_list(MAIN, &At::Tip, NodeId::ROOT, None, ALL)))),
        ("grants".into(), Box::new(|e| read(e.identity_grants(&At::Tip, None, None, ALL)))),
        ("history".into(), Box::new(move |e| {
            read(e.history_list(MAIN, &At::Tip, doc, deve_core::HistoryFilter::default(), None, ALL))
        })),
    ];
    for t in TABLES {
        asks.push((format!("scan {t}"), Box::new(move |e| store(e.test_store().table_rows(t)))));
    }
    asks.push(("write".into(), Box::new(move |e| {
        match store(e.deliver_product_slice(&[&next], DeliverySliceLimits::default(), CLOCK).map(|r| r.responses)) {
            Out::Answer(a) => match dump(e) {
                Out::Answer(b) => Out::Answer(a + &b),
                bad => bad,
            },
            bad => bad,
        }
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

/// Every question on `image`, with `late` written into the file under the open store.
fn answers(image: &Image, late: Option<&Image>, asks: &[(String, Ask)]) -> Vec<Out> {
    let mut out = Vec::new();
    let start = || {
        let db = image.put();
        let e = engine(&db)?;
        if let Some(late) = late {
            use std::io::{Seek, SeekFrom, Write};
            let mut late = late.clone();
            let mut base = image.clone();
            let mut f = std::fs::OpenOptions::new().write(true).open(file(db.0.path())).unwrap();
            for (i, (a, b)) in base.store().chunks(BLOCK).zip(late.store().chunks(BLOCK)).enumerate() {
                if a != b {
                    f.seek(SeekFrom::Start((i * BLOCK) as u64)).unwrap();
                    f.write_all(b).unwrap();
                }
            }
        }
        Ok::<_, Out>((db, e))
    };
    let mut live = None;
    for (i, (_, ask)) in asks.iter().enumerate() {
        if live.is_none() || i + 1 == asks.len() {
            let old = live.take();
            let _ = catch_unwind(AssertUnwindSafe(|| drop(old)));
            match start() {
                Ok(l) => live = Some(l),
                Err(bad) => {
                    out.push(bad);
                    continue;
                }
            }
        }
        let e = &mut live.as_mut().unwrap().1;
        let got = catch_unwind(AssertUnwindSafe(|| ask(e))).unwrap_or_else(|p| Out::Panic(text(p)));
        if !matches!(got, Out::Answer(_)) {
            let old = live.take();
            let _ = catch_unwind(AssertUnwindSafe(|| drop(old)));
        }
        out.push(got);
    }
    let _ = catch_unwind(AssertUnwindSafe(|| drop(live)));
    out
}

#[derive(Default, Clone, Copy, Debug)]
struct Tally {
    faults: usize,
    sound: usize,
    error: usize,
    panic: usize,
    stale: usize,
    wrong: usize,
}

struct Case {
    asks: Vec<(String, Ask)>,
    sound: Vec<Out>,
    before: Vec<Out>,
}

impl Case {
    /// The worst answer over all questions decides a fault's class.
    fn judge(&self, tally: &mut Tally, label: &str, got: &[Out]) {
        tally.faults += 1;
        let mut worst = (0, String::new());
        for (i, g) in got.iter().enumerate() {
            let class = match g {
                g if *g == self.sound[i] => 0,
                Out::Error(_) => 1,
                Out::Panic(_) => 2,
                g if *g == self.before[i] => 3,
                Out::Answer(_) => 4,
            };
            if class > worst.0 {
                let what = match g {
                    Out::Answer(_) => String::new(),
                    Out::Error(e) | Out::Panic(e) => e.chars().take(110).collect(),
                };
                worst = (class, format!("{}: {what}", self.asks[i].0));
            }
        }
        match worst.0 {
            0 => tally.sound += 1,
            1 => tally.error += 1,
            2 => tally.panic += 1,
            3 => tally.stale += 1,
            _ => tally.wrong += 1,
        }
        if worst.0 > 0 && std::env::var_os("DMG_SHOW").is_some() {
            println!("  {label} class {} {}", worst.0, worst.1);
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
    let session = e.open_session(key("K")).unwrap();
    let mut n = 0u32;
    let mut go = |e: &mut Engine, r: &RequestV1<'_>| {
        n += 1;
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
    let (j, _) = go(&mut e, &request(edit(doc, &b, 902, "b")));
    let u1 = Image::take(db.0.path());
    drop(e);
    let c1 = Image::take(db.0.path());
    images.push(("edit", u0, u1, c1));
    let mut e = db.engine();
    let r0 = Image::take(db.0.path());
    let g1 = world().id("g1");
    let mut op = revoke(g1);
    op.intent = IntentId::from_u64(9900);
    let heads = e.test_store().table_rows("dag_log").unwrap().len();
    assert!(heads > 100);
    let got = deliver(&mut e, &signed(&op, "R"));
    println!("revocation: {got:?}");
    let r1 = Image::take(db.0.path());
    // one more edit, signed by hand, for the write question
    let mut op = self::op(&e, j);
    op.intent = IntentId::from_u64(9901);
    op.parents = [j].into();
    let next = signed(&op, "K");
    drop(e);
    images.push(("revocation", r0, r1, Image::take(db.0.path())));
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
    println!("mode {mode:?}");
    let only = std::env::var("DMG_ONLY").unwrap_or_default();
    for (name, u0, u1, c1) in &b.images {
        if !name.contains(only.as_str()) { continue; }
        for (state, image, lost_from, lost) in [
            ("clean ", c1, u0, differing(u0, u1).into_iter().filter(|i| !differing(u1, c1).contains(i)).collect::<Vec<_>>()),
            ("killed", u1, u0, differing(u0, u1)),
        ] {
            let case = Case {
                asks: asks(b.doc, b.next.clone()),
                sound: answers(image, None, &asks(b.doc, b.next.clone())),
                before: answers(u0, None, &asks(b.doc, b.next.clone())),
            };
            for (i, s) in case.sound.iter().enumerate() {
                assert!(matches!(s, Out::Answer(_)), "{}: {s:?}", case.asks[i].0);
            }
            for (i, (a, b)) in case.sound.iter().zip(answers(image, None, &case.asks)).enumerate() {
                assert!(*a == b, "{} does not repeat", case.asks[i].0);
            }
            for late in [false, true] {
                if late && state == "killed" { continue; }
                let ask = |bad: &Image| if late { answers(image, Some(bad), &case.asks) } else { answers(bad, None, &case.asks) };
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
    let sound = answers(c1, None, &asks(b.doc, b.next.clone()));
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
        let got = answers(&Image::take(db.0.path()), None, &asks(b.doc, b.next.clone()));
        println!("row loss {label}: text {}", match &got[0] {
            Out::Answer(_) if got[0] == sound[0] => "sound".into(),
            Out::Answer(_) => "WRONG".to_string(),
            bad => format!("{bad:?}"),
        });
    }
}
