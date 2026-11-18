use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if !p.is_null() {
            let n = LIVE.fetch_add(l.size(), Relaxed) + l.size();
            PEAK.fetch_max(n, Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l);
        LIVE.fetch_sub(l.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = System.realloc(p, l, n);
        if !q.is_null() {
            if n >= l.size() {
                let c = LIVE.fetch_add(n - l.size(), Relaxed) + (n - l.size());
                PEAK.fetch_max(c, Relaxed);
            } else {
                LIVE.fetch_sub(l.size() - n, Relaxed);
            }
        }
        q
    }
}
#[global_allocator]
static A: Counting = Counting;

fn live() -> usize {
    LIVE.load(Relaxed)
}
fn reset_peak() {
    PEAK.store(LIVE.load(Relaxed), Relaxed);
}
fn peak() -> usize {
    PEAK.load(Relaxed)
}
fn kib(x: usize) -> f64 {
    x as f64 / 1024.0
}
fn rss_mib() -> f64 {
    let o = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout)
        .trim()
        .parse::<f64>()
        .unwrap_or(0.0)
        / 1024.0
}

type Edit = (usize, usize, String);
fn load_trace(path: &str) -> Vec<Edit> {
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    v.as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let a = e.as_array().unwrap();
            (
                a[0].as_u64().unwrap() as usize,
                a[1].as_u64().unwrap() as usize,
                a.get(2).and_then(|x| x.as_str()).unwrap_or("").to_string(),
            )
        })
        .collect()
}
fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn report(
    name: &str,
    apply_ms: f64,
    live_after_apply: usize,
    peak_apply: usize,
    sizes: &[(&str, usize)],
    load_ms: f64,
    live_after_load: usize,
    peak_load: usize,
    extra: &str,
) {
    println!("== {name}");
    println!("apply(one commit/txn per edit): {apply_ms:.0} ms; live heap after apply {:.0} KiB; peak during apply {:.0} KiB", kib(live_after_apply), kib(peak_apply));
    for (k, s) in sizes {
        println!("size {k}: {s} bytes");
    }
    println!("load(median of 5): {load_ms:.2} ms; live heap after load {:.0} KiB; peak during load {:.0} KiB", kib(live_after_load), kib(peak_load));
    if !extra.is_empty() {
        println!("{extra}");
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let lib = args[1].as_str();
    let edits = load_trace(&args[2]);
    let n = edits.len();
    println!("trace edits: {n}");
    let base = live();
    match lib {
        "loro" => {
            use loro::*;
            reset_peak();
            let t = Instant::now();
            let doc = LoroDoc::new();
            doc.set_peer_id(1).unwrap();
            let text = doc.get_text("t");
            let mut mid: Option<Frontiers> = None;
            for (i, (pos, del, ins)) in edits.iter().enumerate() {
                if *del > 0 {
                    text.delete(*pos, *del).unwrap();
                }
                if !ins.is_empty() {
                    text.insert(*pos, ins).unwrap();
                }
                doc.commit();
                if i == n / 2 {
                    mid = Some(doc.oplog_frontiers());
                }
            }
            let apply_ms = t.elapsed().as_secs_f64() * 1000.0;
            let la = live() - base;
            let pa = peak() - base;
            let len = text.len_unicode();
            let snap = doc.export(ExportMode::Snapshot).unwrap();
            let upd = doc.export(ExportMode::all_updates()).unwrap();
            let shallow = doc
                .export(ExportMode::shallow_snapshot(&doc.oplog_frontiers()))
                .unwrap();
            let state_only = doc.export(ExportMode::state_only(None)).unwrap();
            let mut ld = vec![];
            let mut lal = 0;
            let mut pl = 0;
            for _ in 0..5 {
                let b = live();
                reset_peak();
                let t = Instant::now();
                let d2 = LoroDoc::from_snapshot(&snap).unwrap();
                ld.push(t.elapsed().as_secs_f64() * 1000.0);
                lal = live() - b;
                pl = peak() - b;
                drop(d2);
            }
            // warm: load, then one local edit + commit
            let b = live();
            let d2 = LoroDoc::from_snapshot(&snap).unwrap();
            let t2 = d2.get_text("t");
            t2.insert(0, "x").unwrap();
            d2.commit();
            let warm = live() - b;
            // time travel
            let tt = Instant::now();
            let b2 = live();
            reset_peak();
            d2.checkout(&mid.clone().unwrap()).unwrap();
            let s_mid = d2.get_text("t").to_string();
            let tt_ms = tt.elapsed().as_secs_f64() * 1000.0;
            let tt_live = live() - b2;
            let tt_peak = peak() - b2;
            // fork_at on full-history doc
            let tf = Instant::now();
            let f = doc.fork_at(&mid.clone().unwrap()).unwrap();
            let fl = f.get_text("t").len_unicode();
            let tf_ms = tf.elapsed().as_secs_f64() * 1000.0;
            // load from shallow
            let b3 = live();
            let ts = Instant::now();
            let ds = LoroDoc::from_snapshot(&shallow).unwrap();
            let sh_ms = ts.elapsed().as_secs_f64() * 1000.0;
            let sh_live = live() - b3;
            let nchanges = doc.len_changes(); let nops = doc.len_ops();
            let st = LoroDoc::from_snapshot(&state_only).unwrap();
            let attr_full = doc.get_text("t").get_editor_at_unicode_pos(1000);
            let attr_shallow = ds.get_text("t").get_editor_at_unicode_pos(1000);
            let attr_state = st.get_text("t").get_editor_at_unicode_pos(1000);
            println!("loro changes={nchanges} ops={nops}; editor@1000 full={attr_full:?} shallow={attr_shallow:?} state_only={attr_state:?}; state_only is_shallow={}", st.is_shallow());
            let extra = format!("final len {len}; after load+1 edit warm heap {:.0} KiB; checkout(mid) {tt_ms:.1} ms (len {}), heap +{:.0} KiB, peak +{:.0} KiB; fork_at(mid) {tf_ms:.1} ms (len {fl}); shallow load {sh_ms:.2} ms heap {:.0} KiB (shallow={})", kib(warm), s_mid.chars().count(), kib(tt_live), kib(tt_peak), kib(sh_live), ds.is_shallow());
            report(
                "loro 1.18.0",
                apply_ms,
                la,
                pa,
                &[
                    ("snapshot", snap.len()),
                    ("updates(all)", upd.len()),
                    ("shallow-snapshot@head", shallow.len()),
                    ("state-only", state_only.len()),
                ],
                median(ld),
                lal,
                pl,
                &extra,
            );
        }
        "automerge" => {
            use automerge::{transaction::Transactable, AutoCommit, ObjType, ReadDoc, ROOT};
            reset_peak();
            let t = Instant::now();
            let mut doc = AutoCommit::new();
            let obj = doc.put_object(ROOT, "t", ObjType::Text).unwrap();
            let mut mid = None;
            for (i, (pos, del, ins)) in edits.iter().enumerate() {
                doc.splice_text(&obj, *pos, *del as isize, ins).unwrap();
                doc.commit();
                if i == n / 2 {
                    mid = Some(doc.get_heads());
                }
            }
            let apply_ms = t.elapsed().as_secs_f64() * 1000.0;
            let la = live() - base;
            let pa = peak() - base;
            let len = doc.length(&obj);
            let saved = doc.save();
            let saved_nc = doc.clone().save_nocompress();
            let mut ld = vec![];
            let mut lal = 0;
            let mut pl = 0;
            for _ in 0..5 {
                let b = live();
                reset_peak();
                let t = Instant::now();
                let d2 = AutoCommit::load(&saved).unwrap();
                ld.push(t.elapsed().as_secs_f64() * 1000.0);
                lal = live() - b;
                pl = peak() - b;
                drop(d2);
            }
            let tt = Instant::now();
            let b2 = live();
            let s_mid = doc.text_at(&obj, &mid.clone().unwrap()).unwrap();
            let tt_ms = tt.elapsed().as_secs_f64() * 1000.0;
            let tf = Instant::now();
            let f = doc.fork_at(&mid.clone().unwrap()).unwrap();
            let tf_ms = tf.elapsed().as_secs_f64() * 1000.0;
            let _ = f;
            let extra = format!("final len {len}; text_at(mid) {tt_ms:.1} ms (len {}), heap delta {:.0} KiB; fork_at(mid) {tf_ms:.1} ms; changes={}", s_mid.chars().count(), kib(live().saturating_sub(b2)), doc.get_changes(&[]).len());
            report(
                "automerge 0.12.0",
                apply_ms,
                la,
                pa,
                &[
                    ("save (compressed)", saved.len()),
                    ("save_nocompress", saved_nc.len()),
                ],
                median(ld),
                lal,
                pl,
                &extra,
            );
        }
        "yrs" => {
            use yrs::{
                updates::decoder::Decode, Doc, GetString, Options, ReadTxn, StateVector, Text,
                Transact, Update,
            };
            for gc in [true, false] {
                reset_peak();
                let b0 = live();
                let t = Instant::now();
                let mut opts = Options::default();
                opts.skip_gc = !gc;
                let doc = Doc::with_options(opts);
                let text = doc.get_or_insert_text("t");
                for (pos, del, ins) in edits.iter() {
                    let mut txn = doc.transact_mut();
                    if *del > 0 {
                        text.remove_range(&mut txn, *pos as u32, *del as u32);
                    }
                    if !ins.is_empty() {
                        text.insert(&mut txn, *pos as u32, ins);
                    }
                }
                let apply_ms = t.elapsed().as_secs_f64() * 1000.0;
                let la = live() - b0;
                let pa = peak() - b0;
                let txn = doc.transact();
                let upd = txn.encode_state_as_update_v1(&StateVector::default());
                let upd2 = txn.encode_state_as_update_v2(&StateVector::default());
                let len = text.get_string(&txn).chars().count();
                drop(txn);
                let mut ld = vec![];
                let mut lal = 0;
                let mut pl = 0;
                for _ in 0..5 {
                    let b = live();
                    reset_peak();
                    let t = Instant::now();
                    let d2 = Doc::new();
                    let _t2 = d2.get_or_insert_text("t");
                    d2.transact_mut()
                        .apply_update(Update::decode_v1(&upd).unwrap())
                        .unwrap();
                    ld.push(t.elapsed().as_secs_f64() * 1000.0);
                    lal = live() - b;
                    pl = peak() - b;
                    drop(d2);
                }
                report(
                    &format!("yrs 0.28.1 (skip_gc={})", !gc),
                    apply_ms,
                    la,
                    pa,
                    &[("update_v1", upd.len()), ("update_v2", upd2.len())],
                    median(ld),
                    lal,
                    pl,
                    &format!("final len {len}"),
                );
            }
        }
        "dt" => {
            use diamond_types::list::encoding::*;
            use diamond_types::list::*;
            reset_peak();
            let t = Instant::now();
            let mut oplog = ListOpLog::new();
            let mut branch = ListBranch::new();
            let a = oplog.get_or_create_agent_id("a");
            let mut mid = None;
            for (i, (pos, del, ins)) in edits.iter().enumerate() {
                if *del > 0 {
                    branch.delete_without_content(&mut oplog, a, *pos..*pos + *del);
                }
                if !ins.is_empty() {
                    branch.insert(&mut oplog, a, *pos, ins);
                }
                if i == n / 2 {
                    mid = Some(oplog.local_frontier());
                }
            }
            let apply_ms = t.elapsed().as_secs_f64() * 1000.0;
            let la = live() - base;
            let pa = peak() - base;
            let len = branch.len();
            let full = oplog.encode(&ENCODE_FULL);
            let patch = oplog.encode(&ENCODE_PATCH);
            let mut ld = vec![];
            let mut lal = 0;
            let mut pl = 0;
            for _ in 0..5 {
                let b = live();
                reset_peak();
                let t = Instant::now();
                let o2 = ListOpLog::load_from(&full).unwrap();
                let br = ListBranch::new_at_tip(&o2); // replay to materialise text
                ld.push(t.elapsed().as_secs_f64() * 1000.0);
                lal = live() - b;
                pl = peak() - b;
                drop(br);
                drop(o2);
            }
            let tt = Instant::now();
            let bm = oplog.checkout(mid.clone().unwrap().as_ref());
            let tt_ms = tt.elapsed().as_secs_f64() * 1000.0;
            let extra = format!(
                "final len {len}; checkout(mid) {tt_ms:.1} ms (len {})",
                bm.len()
            );
            report(
                "diamond-types master (2.0.0 unpublished, git 2026-09-02)",
                apply_ms,
                la,
                pa,
                &[
                    ("encode ENCODE_FULL (lz4 inserted content)", full.len()),
                    ("encode ENCODE_PATCH", patch.len()),
                ],
                median(ld),
                lal,
                pl,
                &extra,
            );
        }
        _ => panic!("unknown"),
    }
    println!("process RSS at end: {:.0} MiB", rss_mib());
}
