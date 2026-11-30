//! B6.2 tests (`docs/work/1b-b6.md`, B6.2): setup is deterministic, and
//! the import oracle holds. They need no fetched traces: the synthetic
//! traces are B1's hand-written fixtures, with a SHA file written here.

use deve_crdt::text::{TextReplica, to_string};
use deve_ledger::State;
use deve_model::NodeId;
use deve_proto_bench::spike2::corpus::{self, SetupParams, parse_hex32, read_meta, sha256_file};
use deve_proto_bench::spike2::frames::ChunkReader;
use deve_proto_bench::spike2::store::{self, META};
use deve_proto_bench::spike2::validate::{Decision, Event, Validator, verify};
use redb::{ReadableDatabase, ReadableTable};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A temporary directory with the two synthetic traces and their SHA file.
fn traces(dir: &Path) -> (PathBuf, PathBuf) {
    let tdir = dir.join("traces");
    std::fs::create_dir_all(&tdir).unwrap();
    let mut sha = String::new();
    for (name, fixture) in [
        ("syn-seq", include_str!("fixtures/sequential.json")),
        ("syn-conc", include_str!("fixtures/concurrent.json")),
    ] {
        let p = tdir.join(format!("{name}.json"));
        std::fs::write(&p, fixture).unwrap();
        sha.push_str(&format!(
            "{}  traces/{name}.json\n",
            sha256_file(&p).unwrap()
        ));
    }
    let sha_file = dir.join("traces.sha256");
    std::fs::write(&sha_file, sha).unwrap();
    (tdir, sha_file)
}

fn small(seed: u64) -> SetupParams {
    SetupParams {
        seed,
        cold_docs: 12,
        cold_min_bytes: 200,
        cold_max_bytes: 2_000,
        max_blocks: 3,
        max_person_edits: 4,
        hot_traces: vec!["syn-conc".into()],
        hot_short: 2,
        hot_min_bytes: 500,
        hot_max_bytes: 1_000,
        imports: vec!["syn-seq".into(), "syn-conc".into()],
        people: 2,
        agents: 3,
    }
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("deve-b6-setup-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn same_seed_same_database_digest() {
    let dir = tmp("det");
    let (tdir, sha) = traces(&dir);
    let run = |tag: &str, seed: u64| {
        let db = dir.join(format!("{tag}.redb"));
        let frames = dir.join(format!("{tag}.frames"));
        let (meta, digest) = corpus::setup(&small(seed), &db, &frames, &tdir, &sha).unwrap();
        (meta, digest, std::fs::read(&frames).unwrap())
    };
    let (m1, d1, f1) = run("a", 5);
    let (m2, d2, f2) = run("b", 5);
    let (_, d3, _) = run("c", 6);
    assert_eq!(d1, d2, "same seed and parameters, same content digest");
    assert_eq!(f1, f2, "same frame file");
    assert_eq!(m1, m2);
    assert_ne!(d1, d3, "another seed gives another corpus");
    assert_eq!(m1.cold_docs, 12);
    assert_eq!(m1.hot.len(), 3);
    // Final sizes (B6 review 15): the recorded ones are the documents' own
    // (setup checks them against the kernel), and stay inside the bounds.
    for s in [&m1.cold_sizes, &m1.hot_short_sizes] {
        assert_eq!(s.outside, 0, "{s:?}");
        assert!(s.min >= s.lo && s.max <= s.hi, "{s:?}");
    }
    assert_eq!(m1.cold_sizes.count, 12);
    assert_eq!(m1.cold_sizes.total, m1.cold_bytes);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn setup_refuses_an_existing_output() {
    let dir = tmp("oneshot");
    let (tdir, sha) = traces(&dir);
    let db = dir.join("db.redb");
    let frames = dir.join("imports.frames");
    let (_, digest) = corpus::setup(&small(4), &db, &frames, &tdir, &sha).unwrap();
    let again = corpus::setup(&small(4), &db, &frames, &tdir, &sha);
    assert!(again.is_err(), "a second setup to the same paths must fail");
    let other_frames = dir.join("other.frames");
    assert!(corpus::setup(&small(4), &db, &other_frames, &tdir, &sha).is_err());
    assert!(
        !other_frames.exists(),
        "nothing is created when the database exists"
    );
    let opened = store::open(&db).unwrap();
    assert_eq!(
        store::content_digest(&opened).unwrap(),
        digest,
        "the database is untouched"
    );
    drop(opened);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn imported_frames_replay_to_the_oracle_text() {
    let dir = tmp("oracle");
    let (tdir, sha) = traces(&dir);
    let db_path = dir.join("db.redb");
    let frames = dir.join("imports.frames");
    let (meta, _) = corpus::setup(&small(9), &db_path, &frames, &tdir, &sha).unwrap();
    let seq = &meta.imports[0];
    assert_eq!(seq.oracle.end_content_rule, "required");
    assert!(seq.oracle.end_content_matched);

    // Stream each section into the setup database, as the run's bulk path
    // does, and compare the host's replica with the stored oracle text.
    let db = Arc::new(store::open(&db_path).unwrap());
    let mut v: Validator<()> = Validator::open(db.clone()).unwrap();
    let (repo, root) = (v.repo(), v.root_key());
    for sec in &meta.imports {
        let mut r = ChunkReader::open(&frames, sec.offset, sec.len, 3).unwrap();
        let mut out: Vec<Decision<()>> = Vec::new();
        let mut n = 0;
        while let Some(chunk) = r.next_chunk().unwrap() {
            n += chunk.len() as u64;
            let mut it = chunk
                .into_iter()
                .map(|f| verify(f, &repo, &root, ()).unwrap());
            v.batch(|| it.next(), &mut out).unwrap();
        }
        assert_eq!(n, sec.frames);
        assert!(out.iter().all(|d| d.event == Event::New(State::Admitted)));
        let doc = NodeId(parse_hex32(&sec.doc).unwrap());
        let host = to_string(&v.resident(&doc).unwrap().text.visible());
        let txn = db.begin_read().unwrap();
        let m = txn.open_table(META).unwrap();
        let key = format!("import-text:{}", sec.name);
        let want = m.get(key.as_str()).unwrap().unwrap();
        assert_eq!(
            host.as_bytes(),
            want.value(),
            "{}: host text = oracle",
            sec.name
        );
    }
    assert_eq!(read_meta(&db).unwrap(), meta);
    drop(v);
    drop(db);
    std::fs::remove_dir_all(&dir).unwrap();
}
