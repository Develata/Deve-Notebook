use super::{DB_NAME, SETUP_REPLICA_BYTES, clock, options};
use crate::b3::sha256;
use crate::spike2::corpus::{SetupMeta, parse_hex32, sha256_file};
use crate::spike2::frames::{ChunkReader, FrameWriter};
use crate::spike2::ids::{Repo, Signed};
use crate::spike2::store::hex;
use anyhow::{Context, Result, ensure};
use deve_ledger::store::Store;
use deve_ledger::{Response, State, op_id, parse_frame};
use deve_model::{BranchId, DocId, NodeId, NodeKind, OpId, Target};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize, Deserialize)]
pub(in crate::spike2) struct SetupFiles {
    pub meta: SetupMeta,
    pub cold: Vec<[u8; 32]>,
    pub cold_sizes: Vec<(u64, u64)>,
    pub oracles: Vec<(String, String)>,
    pub audit: serde_json::Value,
}

pub(in crate::spike2) struct SetupLedger {
    store: Store,
    directory: PathBuf,
    repo: Repo,
    journal: FrameWriter,
    docs: Vec<([u8; 32], u64, u64)>,
    pub admitted: u64,
}

pub(in crate::spike2) fn directory(db: &Path) -> Result<&Path> {
    ensure!(
        db.file_name().is_some_and(|name| name == DB_NAME),
        "production database must be named {DB_NAME}"
    );
    Ok(db
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new(".")))
}

pub(in crate::spike2) fn check_inputs(db: &Path, setup: &SetupFiles) -> Result<()> {
    let directory = directory(db)?;
    let db_sha = sha256_file(db)?;
    let frames_sha = sha256_file(&directory.join("ledger-setup.frames"))?;
    ensure!(
        setup.audit["setup"]["db_sha256"].as_str() == Some(&db_sha),
        "pristine database digest differs"
    );
    ensure!(
        setup.audit["setup"]["frames_sha256"].as_str() == Some(&frames_sha),
        "setup frame journal digest differs"
    );
    ensure!(
        setup.cold.len() == setup.cold_sizes.len(),
        "cold input sizes"
    );
    Ok(())
}

pub(in crate::spike2) fn read_setup(db: &Path) -> Result<SetupFiles> {
    read_setup_file(db)
}

/// The worker needs the corpus metadata and cold IDs. Oracle text is read
/// by the reporter, so skip those JSON values in the measured process.
pub(in crate::spike2) fn read_worker_setup(db: &Path) -> Result<(SetupMeta, Vec<[u8; 32]>)> {
    #[derive(Deserialize)]
    struct RunInputs {
        meta: SetupMeta,
        cold: Vec<[u8; 32]>,
    }
    let RunInputs { meta, cold } = read_setup_file(db)?;
    Ok((meta, cold))
}

fn read_setup_file<T: serde::de::DeserializeOwned>(db: &Path) -> Result<T> {
    let path = directory(db)?.join("ledger-setup.json");
    serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(&path)?))
        .with_context(|| format!("reading {}", path.display()))
}

impl SetupLedger {
    pub(in crate::spike2) fn create(db: &Path, repo: &Repo) -> Result<Self> {
        let directory = directory(db)?.to_owned();
        let journal = FrameWriter::create(&directory.join("ledger-setup.frames"))?;
        let store = Store::create(
            &directory,
            &repo.descriptor,
            repo.id,
            options(SETUP_REPLICA_BYTES),
            &clock,
        )?;
        ensure!(
            store.repo() == repo.id && store.root_key() == repo.root_key(),
            "setup descriptor binding"
        );
        Ok(Self {
            store,
            directory,
            repo: repo.clone(),
            journal,
            docs: Vec::new(),
            admitted: 0,
        })
    }

    pub(in crate::spike2) fn heads(&self, target: Target) -> Result<Vec<OpId>> {
        Ok(self.store.heads(target, BranchId::MAIN)?)
    }

    pub(in crate::spike2) fn check_doc(
        &mut self,
        doc: DocId,
        expected: &str,
        heads: &[OpId],
    ) -> Result<()> {
        self.docs.push((
            doc.0,
            expected.len() as u64,
            expected.chars().count() as u64,
        ));
        check_doc(&self.store, doc, expected, heads)
    }

    pub(in crate::spike2) fn ingest(&mut self, stage: &str, signed: &[Signed]) -> Result<()> {
        for batch in batches(signed, |signed| signed.frame.len()) {
            let frames: Vec<_> = batch.iter().map(|s| s.frame.as_slice()).collect();
            let answers = self.store.deliver_batch(&frames, &clock).with_context(|| {
                format!(
                    "{stage}: production delivery starting at frame {} ({:?})",
                    self.admitted, batch[0].id
                )
            })?;
            for (s, response) in batch.iter().zip(answers) {
                require_admitted(stage, self.admitted, s.id, response)?;
                check_kept(&self.store, s.id, &s.frame)
                    .with_context(|| format!("{stage}: {:?}", s.id))?;
                self.journal.push(&s.frame)?;
                self.admitted += 1;
            }
        }
        Ok(())
    }

    pub(in crate::spike2) fn finish(
        self,
        meta: &SetupMeta,
        cold_ids: Vec<u8>,
        oracles: Vec<(String, String)>,
        imports_file: &Path,
    ) -> Result<[u8; 32]> {
        let Self {
            store,
            directory,
            repo,
            journal,
            docs,
            admitted,
        } = self;
        let setup_frames = directory.join("ledger-setup.frames");
        journal.finish()?;
        let sha = sha256_file(&setup_frames)?;
        let cold: Vec<[u8; 32]> = cold_ids
            .chunks_exact(32)
            .map(|c| c.try_into().expect("32 bytes"))
            .collect();
        let cold_sizes = docs
            .iter()
            .skip(meta.hot.len())
            .zip(&cold)
            .map(|((doc, bytes, chars), id)| {
                ensure!(doc == id, "cold check order differs");
                Ok((*bytes, *chars))
            })
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            docs.len() == meta.hot.len() + cold.len() && cold_sizes.len() == cold.len(),
            "setup document count differs"
        );
        let tree_heads: Vec<_> = store
            .heads(Target::Tree, BranchId::MAIN)?
            .iter()
            .map(|id| hex(&id.0))
            .collect();
        let repo_heads: Vec<_> = store
            .heads(Target::Repository, BranchId::MAIN)?
            .iter()
            .map(|id| hex(&id.0))
            .collect();
        for imp in &meta.imports {
            ensure!(
                store.state(&OpId(parse_hex32(&imp.doc)?))?.is_none(),
                "setup contains import creating move {}",
                imp.name
            );
        }
        store.close()?;
        let db_sha = sha256_file(&directory.join(DB_NAME))?;
        let import_checks = check_imports(&directory, &repo, meta, &oracles, imports_file)?;
        let setup = SetupFiles {
            meta: meta.clone(),
            cold,
            cold_sizes,
            oracles,
            audit: serde_json::json!({
                "engine": "production schema-v1",
                "repo_pin": hex(&repo.id.0),
                "descriptor": { "root_key": hex(&repo.root_key().0), "nonce": hex(&repo.descriptor.nonce) },
                "setup": {
                    "frames": admitted, "frames_sha256": sha, "db_sha256": db_sha,
                    "grants": [&meta.people, &meta.agents, &meta.peers],
                    "original_signatures_and_op_ids_checked": admitted,
                    "doc_count": docs.len(), "tree_heads": tree_heads, "repo_heads": repo_heads,
                    "text_and_heads_checked": docs.len(),
                    "setup_replica_budget_bytes": SETUP_REPLICA_BYTES,
                },
                "imports": import_checks,
            }),
        };
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(directory.join("ledger-setup.json"))?;
        let mut out = std::io::BufWriter::new(file);
        serde_json::to_writer(&mut out, &setup)?;
        out.into_inner()?.sync_all()?;
        parse_hex32(&sha)
    }
}

pub(super) fn batches<T>(frames: &[T], len: impl Fn(&T) -> usize) -> impl Iterator<Item = &[T]> {
    let mut remaining = frames;
    std::iter::from_fn(move || {
        if remaining.is_empty() {
            return None;
        }
        let mut bytes = 0;
        let n = remaining
            .iter()
            .take(256)
            .take_while(|f| {
                bytes += len(f);
                bytes <= 4 << 20
            })
            .count()
            .max(1);
        let (batch, rest) = remaining.split_at(n);
        remaining = rest;
        Some(batch)
    })
}

pub(super) fn require_admitted(stage: &str, n: u64, id: OpId, response: Response) -> Result<()> {
    ensure!(
        response == Response::New(State::Admitted),
        "{stage}: frame {n} ({id:?}) production delivery returned {response}"
    );
    Ok(())
}

fn check_kept(store: &Store, id: OpId, frame: &[u8]) -> Result<()> {
    let split = parse_frame(frame)?;
    ensure!(
        op_id(split.body) == id && store.kept_signature(&id)?.as_ref() == Some(split.signature),
        "original frame ID or kept signature differs"
    );
    Ok(())
}

fn check_doc(store: &Store, doc: DocId, expected: &str, heads: &[OpId]) -> Result<()> {
    ensure!(
        store.node_kind(&doc)? == Some(NodeKind::Doc),
        "creating move for {doc:?}"
    );
    ensure!(
        store.heads(Target::Doc(doc), BranchId::MAIN)? == heads,
        "initial heads for {doc:?}"
    );
    ensure!(
        store.metrics_reader().text(doc)?.as_deref() == Some(expected),
        "visible text for {doc:?} differs from the setup oracle"
    );
    Ok(())
}

fn check_imports(
    directory: &Path,
    repo: &Repo,
    meta: &SetupMeta,
    oracles: &[(String, String)],
    file: &Path,
) -> Result<Vec<serde_json::Value>> {
    if meta.imports.is_empty() {
        return Ok(Vec::new());
    }
    // Verify through production delivery on an owned copy, preserving the
    // pristine store for the measured run.
    let copy = directory.join("import-precheck");
    std::fs::create_dir(&copy)?;
    std::fs::copy(directory.join(DB_NAME), copy.join(DB_NAME))?;
    let mut store = Store::open(&copy, repo.id, options(SETUP_REPLICA_BYTES), &clock)?;
    let mut out = Vec::new();
    let mut offset = 0;
    for (sec, (name, oracle)) in meta.imports.iter().zip(oracles) {
        ensure!(
            sec.offset == offset && sec.name == *name,
            "import offsets or oracle order"
        );
        let stage = format!("import {name} setup check");
        let mut source = ChunkReader::open(file, sec.offset, sec.len, 256)?;
        let doc = NodeId(parse_hex32(&sec.doc)?);
        let mut heads = std::collections::BTreeSet::new();
        let mut count = 0;
        use std::io::{Read, Seek, SeekFrom};
        let mut section_file = std::fs::File::open(file)?;
        section_file.seek(SeekFrom::Start(sec.offset))?;
        let digest = sha256::digest_reader(section_file.take(sec.len))?;
        while let Some(chunk) = source.next_chunk()? {
            for batch in batches(&chunk, Vec::len) {
                let frames: Vec<_> = batch.iter().map(Vec::as_slice).collect();
                let answers = store
                    .deliver_batch(&frames, &clock)
                    .with_context(|| format!("{stage}: delivery starting at frame {count}"))?;
                for (frame, response) in batch.iter().zip(answers) {
                    let split = parse_frame(frame)?;
                    let id = op_id(split.body);
                    require_admitted(&stage, count, id, response)?;
                    check_kept(&store, id, frame).with_context(|| format!("{stage}: {id:?}"))?;
                    if count == 0 {
                        ensure!(id.0 == doc.0, "{stage}: creating move ID");
                    } else {
                        let op = store.op(&id)?.context("admitted import op")?;
                        ensure!(
                            op.target == Target::Doc(doc),
                            "{stage}: frame {count} target"
                        );
                        for parent in op.parents.iter() {
                            heads.remove(parent);
                        }
                        heads.insert(id);
                    }
                    count += 1;
                }
            }
        }
        ensure!(
            count == sec.frames,
            "{stage}: {count} of {} frames",
            sec.frames
        );
        let heads: Vec<_> = heads.into_iter().collect();
        check_doc(&store, doc, oracle, &heads).with_context(|| stage.clone())?;
        out.push(serde_json::json!({
            "trace": name, "doc": sec.doc, "creating_move": sec.doc,
            "offset": sec.offset, "bytes": sec.len, "frames": count,
            "frames_sha256": hex(&digest), "trace_sha256": sec.oracle.sha256,
            "oracle_text_sha256": sha256::hex(oracle.as_bytes()),
            "original_signatures_and_op_ids_checked": count,
            "heads": heads.iter().map(|id| hex(&id.0)).collect::<Vec<_>>(),
            "visible_bytes": oracle.len(), "visible_chars": oracle.chars().count(),
            "text_matches_oracle": true,
        }));
        offset += sec.len;
        eprintln!("[setup] {stage}: {count} admitted, oracle matches");
    }
    ensure!(
        offset == std::fs::metadata(file)?.len(),
        "import frame file has extra bytes"
    );
    store.close()?;
    std::fs::remove_dir_all(copy)?;
    Ok(out)
}
