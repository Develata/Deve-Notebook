//! B6.2: `spike2-setup`, the corpus database and the import frame file
//! (`docs/work/1b-b6.md`, "The load", "Setup"). A separate process, so that
//! its buffers and JSON parsing stay out of the measured peak.
//!
//! # What it builds
//!
//! - **Grants:** one per person device, one per agent, and one per peer
//!   that imports a trace (the hot traces S1 and C2 at setup, the import
//!   traces at run time). The grants form one chain on the repository DAG.
//!   A peer's authors are its trace's agents.
//! - **Hot documents:** the long histories (S1, C2), converted to signed
//!   ops, and `hot_short` documents of 20–50 KiB with short histories.
//! - **Cold documents:** `cold_docs` documents of 2–50 KiB of text, sized
//!   log-uniformly. ASCII with about 1.5 % CJK and 0.5 % characters outside
//!   the BMP. Each is created by a creating move, written in 1–5 agent
//!   blocks, then given 0–20 small person edits.
//! - **The import frame file:** each import trace (S2, S3, C1, A1,
//!   automerge-paper; A2 is excluded) as its peer's creating move followed
//!   by its events, signed, with real hashed `OpId`s and parents.
//!
//! Every op is admitted through the store-backed validator, so the database
//! is exactly what the validator would produce. Every random choice comes
//! from the seed ([`super::rng`]).
//!
//! # Interpretations (conservative readings, reported)
//!
//! - "KB" in the document sizes is read as KiB (1,024 bytes), the larger
//!   reading. A document's size is its final visible UTF-8 bytes: the
//!   drawn size is exact after the blocks, and person edits keep it inside
//!   the bounds ([`gen_doc`]). Setup checks every generated document's size
//!   against the kernel's replica and reports the distribution
//!   ([`SizeStats`]).
//! - Outputs are one-shot: setup refuses an existing database or frame
//!   file, and reads and checks every trace before it creates either.
//! - The creating moves form one chain on the tree DAG (each move's parents
//!   are the tree frontier), so the tree kernel applies them in order; the
//!   import peers' moves all name the corpus's final tree frontier.
//!
//! # The import oracle
//!
//! For each import trace, setup replays the same signed events (hashed
//! `OpId`s) directly in an in-memory kernel and records the text in `meta`
//! (`import-text:<name>`), which the run compares with the host's replica.
//! It also compares the text with the trace's `endContent`:
//!
//! - **required** for a single-agent trace (S1, S2, S3, automerge-paper):
//!   no concurrency, so tie-breaks cannot differ. A mismatch fails setup;
//! - **expected** for C1 and C2 (`editing-traces` promises no concurrent
//!   same-position inserts): recorded, and a mismatch is a correctness
//!   failure the run reports;
//! - **reported** for every other trace (A1).

use super::frames::FrameWriter;
use super::ids::{self, Device, Repo, Signed, Writer};
use super::rng::Rng;
use super::store::{self, META, content_digest, hex, text_event};
use super::validate::{Decision, Event, Validator, verify};
use crate::args::Args;
use crate::convert::convert;
use crate::run::sha_for;
use crate::trace::TraceFile;
use anyhow::{Context, Result, bail};
use deve_crdt::text::{EgWalkerText, TextReplica, to_string};
use deve_ledger::State;
use deve_model::{
    ActorId, ActorKind, AuthorEntry, Caps, DocId, Frontier, Grant, NodeId, NodeKind, NodeRef, OpId,
    Payload, ProposalScope, Target, TextOp, TreeMove,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

/// The schema of the setup record in `meta` (`setup`).
pub const SETUP_SCHEMA: &str = "deve-proto-bench/b6-setup/v1";

/// The plan's hot traces.
pub const HOT_TRACES: [&str; 2] = ["S1", "C2"];
/// The plan's import traces (A2 excluded: its positions encode the
/// exporting tool's tie-break, B1).
pub const IMPORT_TRACES: [&str; 5] = ["S2", "S3", "C1", "A1", "automerge-paper"];

/// Setup's parameters. Every scale parameter is a flag with the plan's
/// value as default.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupParams {
    /// The seed of every random choice.
    pub seed: u64,
    /// Cold documents.
    pub cold_docs: usize,
    /// Smallest cold document, bytes.
    pub cold_min_bytes: usize,
    /// Largest cold document, bytes.
    pub cold_max_bytes: usize,
    /// Most agent blocks per document (at least 1).
    pub max_blocks: usize,
    /// Most person edits per document (at least 0).
    pub max_person_edits: usize,
    /// Hot documents from traces.
    pub hot_traces: Vec<String>,
    /// Hot documents with short histories.
    pub hot_short: usize,
    /// Smallest short hot document, bytes.
    pub hot_min_bytes: usize,
    /// Largest short hot document, bytes.
    pub hot_max_bytes: usize,
    /// Import traces for the frame file.
    pub imports: Vec<String>,
    /// People (person devices).
    pub people: usize,
    /// Agents.
    pub agents: usize,
}

impl Default for SetupParams {
    fn default() -> Self {
        Self {
            seed: 0xb6,
            cold_docs: 10_000,
            cold_min_bytes: 2 * 1024,
            cold_max_bytes: 50 * 1024,
            max_blocks: 5,
            max_person_edits: 20,
            hot_traces: HOT_TRACES.iter().map(ToString::to_string).collect(),
            hot_short: 6,
            hot_min_bytes: 20 * 1024,
            hot_max_bytes: 50 * 1024,
            imports: IMPORT_TRACES.iter().map(ToString::to_string).collect(),
            people: 4,
            agents: 8,
        }
    }
}

fn list(args: &Args, k: &str, default: &[String]) -> Vec<String> {
    args.get(k).map_or_else(
        || default.to_vec(),
        |s| {
            s.split(',')
                .filter(|x| !x.is_empty())
                .map(str::to_string)
                .collect()
        },
    )
}

impl SetupParams {
    /// The parameters from `--seed`, `--cold-docs`, `--cold-min-bytes`,
    /// `--cold-max-bytes`, `--max-blocks`, `--max-person-edits`,
    /// `--hot-traces`, `--hot-short`, `--hot-min-bytes`, `--hot-max-bytes`,
    /// `--imports`, `--people` and `--agents`. A list flag takes
    /// comma-separated names; an empty value means none.
    pub fn from_args(args: &Args) -> Result<Self> {
        let d = Self::default();
        let p = Self {
            seed: args.num("seed", d.seed)?,
            cold_docs: args.num("cold-docs", d.cold_docs)?,
            cold_min_bytes: args.num("cold-min-bytes", d.cold_min_bytes)?,
            cold_max_bytes: args.num("cold-max-bytes", d.cold_max_bytes)?,
            max_blocks: args.num("max-blocks", d.max_blocks)?,
            max_person_edits: args.num("max-person-edits", d.max_person_edits)?,
            hot_traces: list(args, "hot-traces", &d.hot_traces),
            hot_short: args.num("hot-short", d.hot_short)?,
            hot_min_bytes: args.num("hot-min-bytes", d.hot_min_bytes)?,
            hot_max_bytes: args.num("hot-max-bytes", d.hot_max_bytes)?,
            imports: list(args, "imports", &d.imports),
            people: args.num("people", d.people)?,
            agents: args.num("agents", d.agents)?,
        };
        if p.max_blocks == 0 || p.people == 0 || p.agents == 0 {
            bail!("--max-blocks, --people and --agents must be at least 1");
        }
        if p.cold_min_bytes == 0 || p.cold_min_bytes > p.cold_max_bytes {
            bail!("need 0 < --cold-min-bytes <= --cold-max-bytes");
        }
        if p.hot_min_bytes == 0 || p.hot_min_bytes > p.hot_max_bytes {
            bail!("need 0 < --hot-min-bytes <= --hot-max-bytes");
        }
        if p.imports.iter().any(|t| t == "A2") {
            bail!("A2 is excluded from spike 2 (docs/work/1b-b6.md)");
        }
        Ok(p)
    }
}

/// A client's identity as recorded: its label (from which its device seed
/// and actor are derived with the setup seed), actor and grant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientRecord {
    /// The label: `person-<i>`, `agent-<i>` or `peer-<trace>`.
    pub label: String,
    /// The actor, hex (for a peer, its first author).
    pub actor: String,
    /// The grant's `OpId`, hex.
    pub grant: String,
    /// Authors in the grant.
    pub authors: usize,
}

/// One endContent comparison.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Oracle {
    /// The trace name.
    pub trace: String,
    /// The trace file's SHA-256, checked against `traces.sha256`.
    pub sha256: String,
    /// Events (signed ops) converted.
    pub events: u64,
    /// Agents in the trace.
    pub agents: u64,
    /// `required`, `expected` or `reported` (module docs).
    pub end_content_rule: String,
    /// Whether the direct in-memory replay equals `endContent`.
    pub end_content_matched: bool,
    /// Characters of the replayed text.
    pub replay_chars: u64,
}

/// A hot document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotDoc {
    /// `trace:<name>` or `short-<i>`.
    pub label: String,
    /// Its `DocId`, hex.
    pub doc: String,
    /// Text ops at setup.
    pub ops: u64,
    /// Characters at setup.
    pub chars: u64,
    /// Visible UTF-8 bytes at setup.
    pub bytes: u64,
}

/// One import trace's section of the frame file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportSection {
    /// The trace name.
    pub name: String,
    /// The document its creating move creates, hex.
    pub doc: String,
    /// Byte offset of the section.
    pub offset: u64,
    /// Byte length.
    pub len: u64,
    /// Frames: the creating move and the events.
    pub frames: u64,
    /// The oracle.
    pub oracle: Oracle,
}

/// The setup record (`meta`, `setup`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupMeta {
    /// [`SETUP_SCHEMA`].
    pub schema: String,
    /// The parameters.
    pub params: SetupParams,
    /// Person devices.
    pub people: Vec<ClientRecord>,
    /// Agents.
    pub agents: Vec<ClientRecord>,
    /// Peers, one per hot or import trace.
    pub peers: Vec<ClientRecord>,
    /// Hot documents, traces first.
    pub hot: Vec<HotDoc>,
    /// The hot traces' endContent comparisons.
    pub hot_oracles: Vec<Oracle>,
    /// Cold documents (their IDs are in `meta`, `cold-docs`).
    pub cold_docs: u64,
    /// Cold text bytes in total: the documents' final visible UTF-8 bytes
    /// (each is in `meta`, `cold-sizes`, as `u32`s in `cold-docs` order).
    pub cold_bytes: u64,
    /// The cold documents' final sizes.
    pub cold_sizes: SizeStats,
    /// The short hot documents' sizes at setup.
    pub hot_short_sizes: SizeStats,
    /// Cold text ops in total.
    pub cold_ops: u64,
    /// Ops in the database.
    pub db_ops: u64,
    /// The import sections.
    pub imports: Vec<ImportSection>,
    /// The SHA-256 of the whole frame file, as written (B6 delta review 5).
    pub frames_sha256: String,
}

/// Lowercase-hex SHA-256 of a file, from `sha256sum` or `shasum -a 256`
/// (the allowed dependencies have no plain SHA-256). A missing tool is an
/// error, never a skipped check.
pub fn sha256_file(path: &Path) -> Result<String> {
    let tools: [(&str, &[&str]); 2] = [("sha256sum", &[]), ("shasum", &["-a", "256"])];
    for (tool, args) in tools {
        let Ok(out) = Command::new(tool).args(args).arg(path).output() else {
            continue;
        };
        if out.status.success() {
            let text = String::from_utf8(out.stdout)?;
            let h = text
                .split_whitespace()
                .next()
                .context("empty checksum output")?;
            return Ok(h.to_ascii_lowercase());
        }
    }
    bail!("no sha256sum or shasum to check {}", path.display())
}

/// Lowercase-hex SHA-256 of `bytes`, piped on stdin into `sha256sum` or
/// `shasum -a 256` (no new crate). A missing tool is an error.
pub fn sha256_bytes(bytes: &[u8]) -> Result<String> {
    sha256_stream(format_args!("{} bytes", bytes.len()), |input| {
        Ok(input.write_all(bytes)?)
    })
}

/// Hash a byte stream without retaining it in the caller's memory.
pub(crate) fn sha256_stream(
    description: impl std::fmt::Display,
    mut feed: impl FnMut(&mut dyn std::io::Write) -> Result<()>,
) -> Result<String> {
    use std::process::Stdio;
    let tools: [(&str, &[&str]); 2] = [("sha256sum", &[]), ("shasum", &["-a", "256"])];
    for (tool, args) in tools {
        let Ok(mut child) = Command::new(tool)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        let mut stdin = child.stdin.take().context("the hash tool's stdin")?;
        let fed = feed(&mut stdin);
        drop(stdin);
        let out = child.wait_with_output()?;
        fed?;
        if out.status.success() {
            let text = String::from_utf8(out.stdout)?;
            let h = text
                .split_whitespace()
                .next()
                .context("empty checksum output")?;
            return Ok(h.to_ascii_lowercase());
        }
    }
    bail!("no sha256sum or shasum to hash {description}")
}

/// The endContent rule of a trace (module docs).
fn rule(name: &str, agents: u64) -> &'static str {
    if agents <= 1 {
        "required"
    } else if name == "C1" || name == "C2" {
        "expected"
    } else {
        "reported"
    }
}

/// Reads and checks one trace file against the SHA file.
fn read_trace(trace_dir: &Path, sha_text: &str, name: &str) -> Result<(TraceFile, String)> {
    let file = format!("{name}.json");
    let path = trace_dir.join(&file);
    let want = sha_for(sha_text, &file)
        .with_context(|| format!("no entry for traces/{file} in the SHA file"))?;
    // One read: the bytes that are hashed are the bytes that are parsed.
    let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    let got = sha256_bytes(&bytes)?;
    if got != want.to_ascii_lowercase() {
        bail!("{}: SHA-256 {got}, expected {want}", path.display());
    }
    let json =
        std::str::from_utf8(&bytes).with_context(|| format!("{} is not UTF-8", path.display()))?;
    Ok((TraceFile::parse(json)?, got))
}

const ASCII: &[u8] = b"etaoinshrdlucmfwypvbgkjqxz      ,.\n";

/// One generated character: ASCII mostly, about 1.5 % CJK and 0.5 %
/// outside the BMP.
pub fn gen_char(rng: &mut Rng) -> char {
    let r = rng.below(1000);
    if r < 15 {
        char::from_u32(0x4e00 + rng.below(2000) as u32).expect("CJK range")
    } else if r < 20 {
        char::from_u32(0x1f600 + rng.below(0x50) as u32).expect("emoji range")
    } else {
        char::from(ASCII[rng.index(ASCII.len())])
    }
}

/// Generated text of exactly `bytes` UTF-8 bytes ([`gen_char`]); a
/// multibyte character that would overrun is replaced by an ASCII one.
pub fn gen_text(rng: &mut Rng, bytes: usize) -> String {
    let mut s = String::with_capacity(bytes);
    while s.len() < bytes {
        let mut c = gen_char(rng);
        if s.len() + c.len_utf8() > bytes {
            c = char::from(ASCII[rng.index(ASCII.len())]);
        }
        s.push(c);
    }
    s
}

/// The distribution of generated documents' final sizes (visible UTF-8
/// bytes), against the plan's bounds (B6 review 15).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizeStats {
    /// Documents.
    pub count: u64,
    /// The plan's lower bound, bytes.
    pub lo: u64,
    /// The plan's upper bound, bytes.
    pub hi: u64,
    /// The smallest.
    pub min: u64,
    /// Nearest-rank percentiles 5, 25, 50, 75, 95.
    pub p5_p25_p50_p75_p95: [u64; 5],
    /// The largest.
    pub max: u64,
    /// The sum.
    pub total: u64,
    /// Documents per range: [2, 4), [4, 8), [8, 16), [16, 32), [32, 51] KiB,
    /// boundaries in KiB.
    pub bands: Vec<(u64, u64, u64)>,
    /// Documents below `lo` or above `hi`.
    pub outside: u64,
}

impl SizeStats {
    /// The statistics of `sizes` against `[lo, hi]`.
    pub fn of(sizes: &[u64], lo: u64, hi: u64) -> Self {
        let mut s = sizes.to_vec();
        s.sort_unstable();
        let rank = |p: u64| {
            if s.is_empty() {
                0
            } else {
                s[((p * s.len() as u64).div_ceil(100).max(1) - 1) as usize]
            }
        };
        let bands = [(2, 4), (4, 8), (8, 16), (16, 32), (32, 51)]
            .iter()
            .map(|&(a, b)| {
                let n = s.iter().filter(|&&x| x >= a * 1024 && x < b * 1024).count() as u64;
                (a, b, n)
            })
            .collect();
        Self {
            count: s.len() as u64,
            lo,
            hi,
            min: s.first().copied().unwrap_or(0),
            p5_p25_p50_p75_p95: [rank(5), rank(25), rank(50), rank(75), rank(95)],
            max: s.last().copied().unwrap_or(0),
            total: s.iter().sum(),
            bands,
            outside: s.iter().filter(|&&x| x < lo || x > hi).count() as u64,
        }
    }
}

/// The device, actor and grant of every client, and the peers' grants.
struct Clients {
    people: Vec<Writer>,
    agents: Vec<Writer>,
    /// Per trace: the peer's device, grant, and its authors by agent index.
    peers: BTreeMap<String, (Writer, Vec<ActorId>)>,
}

/// A client's grant: TEXT, plus TREE for creators, plus UNDO_OWN.
fn client_grant(device: &Device, authors: &[ActorId], caps: u16, label: &str) -> Grant {
    let mut entries: Vec<AuthorEntry> = authors
        .iter()
        .map(|&actor| AuthorEntry {
            actor,
            kind: ActorKind::Person,
            label: String::new(),
        })
        .collect();
    entries.sort_by_key(|a| a.actor);
    Grant {
        grantee: device.key,
        authors: entries,
        main: true,
        proposals: ProposalScope::None,
        caps: Caps(caps),
        lease_term: 0,
        enrolment: None,
        label: label.to_string(),
    }
}

/// The trace author of agent `k` of `trace`.
pub fn trace_author(seed: u64, trace: &str, k: u64) -> ActorId {
    ids::actor(seed, &format!("trace-{trace}-agent-{k}"))
}

/// The writer of `label` with `grant`.
pub fn client(seed: u64, label: &str, grant: OpId) -> Writer {
    Writer {
        device: ids::device(seed, label),
        author: ids::actor(seed, label),
        grant,
    }
}

/// The agent index behind `convert`'s `ActorId::from_u64(agent)`.
fn agent_index(a: &ActorId) -> u64 {
    u64::from_be_bytes(a.0[24..].try_into().expect("8 bytes"))
}

/// Signs a converted trace's events for `doc` under `peer`: each event's
/// `OpId` becomes the hash of its body, and parents are rewritten in trace
/// order through the map from sequence IDs to hashed IDs. Authors become
/// [`trace_author`]s. Calls `emit` with each signed op in trace order.
fn sign_trace(
    repo: &Repo,
    peer: &Writer,
    authors: &[ActorId],
    doc: DocId,
    events: &[deve_model::TextEvent],
    mut emit: impl FnMut(Signed) -> Result<()>,
) -> Result<()> {
    let mut map: std::collections::HashMap<OpId, OpId> =
        std::collections::HashMap::with_capacity(events.len());
    for e in events {
        let parents: Frontier = e
            .text_parents
            .iter()
            .map(|p| map.get(p).copied().context("a parent later in trace order"))
            .collect::<Result<_>>()?;
        let payload = match &e.op {
            TextOp::Insert { pos, text } => Payload::Insert {
                pos: *pos,
                text: text.clone(),
            },
            TextOp::Delete { pos, len } => Payload::Delete {
                pos: *pos,
                len: *len,
            },
            other => bail!("a trace event that is not an insert or delete: {other:?}"),
        };
        let w = Writer {
            author: authors[agent_index(&e.author) as usize],
            ..peer.clone()
        };
        let s = w.text(repo, doc, e.intent, parents, payload);
        map.insert(e.id, s.id);
        emit(s)?;
    }
    Ok(())
}

/// The ingestion side of setup: pending frames, verified and admitted in
/// batches.
struct Ingest {
    repo: Repo,
    backend: SetupBackend,
    pending: Vec<Signed>,
    pending_bytes: usize,
    out: Vec<Decision<()>>,
    /// Generated documents awaiting the flush that admits their last op,
    /// with the UTF-8 bytes the generator's own model of the text holds.
    expect: Vec<(DocId, String, OpId)>,
}

enum SetupBackend {
    Prototype(Box<Validator<()>>),
    #[cfg(feature = "metrics")]
    Ledger(Box<super::production::SetupLedger>),
}

impl Ingest {
    /// Frames per transaction (a bound on setup's buffers, not a load
    /// parameter).
    const BATCH_FRAMES: usize = 8192;
    const BATCH_BYTES: usize = 16 << 20;

    fn push(&mut self, s: Signed) {
        self.pending_bytes += s.frame.len();
        self.pending.push(s);
    }

    fn full(&self) -> bool {
        self.pending.len() >= Self::BATCH_FRAMES || self.pending_bytes >= Self::BATCH_BYTES
    }

    /// Verifies the pending frames (in parallel; the order of admission is
    /// the pending order), admits them in one transaction, and evicts every
    /// resident replica except `keep`. Every op must be admitted.
    fn flush(&mut self, _stage: &str, keep: Option<DocId>) -> Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let pending = std::mem::take(&mut self.pending);
        self.pending_bytes = 0;
        #[cfg(not(feature = "metrics"))]
        let SetupBackend::Prototype(v) = &mut self.backend;
        #[cfg(feature = "metrics")]
        let v = match &mut self.backend {
            SetupBackend::Prototype(v) => v,
            SetupBackend::Ledger(ledger) => {
                ledger.ingest(_stage, &pending)?;
                for (doc, expected, head) in std::mem::take(&mut self.expect) {
                    ledger.check_doc(doc, &expected, &[head])?;
                }
                return Ok(());
            }
        };
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
        let per = pending.len().div_ceil(threads);
        let (repo, root) = (self.repo.id, self.repo.root_key());
        let verified: Vec<_> = std::thread::scope(|sc| {
            let hs: Vec<_> = pending
                .chunks(per)
                .map(|c| {
                    sc.spawn(move || {
                        c.iter()
                            .map(|s| verify(s.frame.clone(), &repo, &root, ()))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            hs.into_iter()
                .flat_map(|h| h.join().expect("verifier thread"))
                .collect()
        });
        let mut vs = Vec::with_capacity(verified.len());
        for (i, r) in verified.into_iter().enumerate() {
            vs.push(r.map_err(|e| anyhow::anyhow!("setup op {:?} refused: {e:?}", pending[i].id))?);
        }
        drop(pending);
        self.out.clear();
        let mut it = vs.into_iter();
        v.batch(|| it.next(), &mut self.out)?;
        if let Some(d) = self
            .out
            .iter()
            .find(|d| d.event != Event::New(State::Admitted))
        {
            bail!("setup op {:?} was not admitted: {:?}", d.id, d.event);
        }
        // The generator's model of each generated document must equal the
        // kernel's replica: the recorded sizes are the actual ones.
        for (d, expected, _) in std::mem::take(&mut self.expect) {
            let r = v.resident(&d).context("a generated document is resident")?;
            let text = to_string(&r.text.visible());
            if text != expected {
                bail!(
                    "generated document {} differs from the generator model",
                    hex(&d.0)
                );
            }
        }
        let evict: Vec<DocId> = v
            .residents()
            .copied()
            .filter(|d| Some(*d) != keep)
            .collect();
        for d in evict {
            v.evict(&d);
        }
        Ok(())
    }

    fn tree_heads(&self) -> Result<Frontier> {
        Ok(match &self.backend {
            SetupBackend::Prototype(v) => v.tree_frontier().iter().copied().collect(),
            #[cfg(feature = "metrics")]
            SetupBackend::Ledger(ledger) => ledger.heads(Target::Tree)?.into_iter().collect(),
        })
    }
}

/// One generated document's history: a creating move, agent blocks, then
/// person edits, as one chain (each op's parent is the one before it).
/// Returns the signed ops (move first), the final character count and the
/// final UTF-8 bytes.
///
/// **Sizes.** The blocks hold exactly `bytes` (each [`gen_text`] is exact),
/// which the caller draws in `[lo, hi]`. A person delete that would take the
/// document below `lo` bytes becomes an insert, and an insert that would
/// take it above `hi` becomes a delete, so the final size stays in
/// `[lo, hi]`; the generator keeps the text itself to know the bytes.
#[allow(clippy::too_many_arguments)]
fn gen_doc(
    rng: &mut Rng,
    repo: &Repo,
    agent: &Writer,
    people: &[Writer],
    tree_parents: Frontier,
    name: String,
    bytes: usize,
    (lo, hi): (usize, usize),
    max_blocks: usize,
    max_edits: usize,
) -> (Vec<Signed>, String) {
    let mv = agent.op(
        repo,
        Target::Tree,
        ids::intent(rng),
        tree_parents,
        [agent.grant].into_iter().collect(),
        Payload::Move(TreeMove {
            child: NodeRef::New(NodeKind::Doc),
            new_parent: NodeId::ROOT,
            name,
        }),
    );
    let doc = NodeId(mv.id.0);
    let mut ops = vec![mv];
    let mut tip = Frontier::root();
    let mut model: Vec<char> = Vec::with_capacity(bytes);
    let mut size = 0usize;
    let blocks = rng.range(1, max_blocks as u64) as usize;
    for b in 0..blocks {
        let share = bytes / blocks + usize::from(b < bytes % blocks);
        let text = gen_text(rng, share.max(1));
        let pos = rng.range(0, model.len() as u64) as usize;
        size += text.len();
        model.splice(pos..pos, text.chars());
        let s = agent.text(
            repo,
            doc,
            ids::intent(rng),
            tip,
            Payload::Insert {
                pos: pos as u32,
                text,
            },
        );
        tip = [s.id].into_iter().collect();
        ops.push(s);
    }
    for _ in 0..rng.range(0, max_edits as u64) {
        let p = &people[rng.index(people.len())];
        let want_delete = !model.is_empty() && rng.chance(0.4);
        // A delete: at most 20 characters, never below `lo` bytes.
        let delete = |rng: &mut Rng, model: &[char], size: usize| {
            let n = rng.range(1, 20.min(model.len() as u64)) as usize;
            let pos = rng.range(0, (model.len() - n) as u64) as usize;
            let gone: usize = model[pos..pos + n].iter().map(|c| c.len_utf8()).sum();
            (size - gone >= lo).then_some((pos, n, gone))
        };
        let mut payload = None;
        if want_delete && let Some((pos, n, gone)) = delete(rng, &model, size) {
            model.drain(pos..pos + n);
            size -= gone;
            payload = Some(Payload::Delete {
                pos: pos as u32,
                len: n as u32,
            });
        }
        if payload.is_none() {
            let n = rng.range(1, 20) as usize;
            let text = gen_text(rng, n);
            if size + text.len() <= hi {
                let pos = rng.range(0, model.len() as u64) as usize;
                size += text.len();
                model.splice(pos..pos, text.chars());
                payload = Some(Payload::Insert {
                    pos: pos as u32,
                    text,
                });
            } else if !model.is_empty()
                && let Some((pos, n, gone)) = delete(rng, &model, size)
            {
                model.drain(pos..pos + n);
                size -= gone;
                payload = Some(Payload::Delete {
                    pos: pos as u32,
                    len: n as u32,
                });
            }
        }
        let Some(payload) = payload else {
            continue;
        };
        let s = p.text(repo, doc, ids::intent(rng), tip, payload);
        tip = [s.id].into_iter().collect();
        ops.push(s);
    }
    debug_assert_eq!(size, model.iter().map(|c| c.len_utf8()).sum::<usize>());
    (ops, model.into_iter().collect())
}

/// Runs setup: writes the database at `db_path` and the frame file at
/// `frames_path`, reading traces from `trace_dir` checked against
/// `sha_file`. Returns the setup record and the content digest.
pub fn setup(
    params: &SetupParams,
    db_path: &Path,
    frames_path: &Path,
    trace_dir: &Path,
    sha_file: &Path,
) -> Result<(SetupMeta, [u8; 32])> {
    setup_with(params, db_path, frames_path, trace_dir, sha_file, false)
}

pub(crate) fn setup_with(
    params: &SetupParams,
    db_path: &Path,
    frames_path: &Path,
    trace_dir: &Path,
    sha_file: &Path,
    _production: bool,
) -> Result<(SetupMeta, [u8; 32])> {
    let t0 = Instant::now();
    let seed = params.seed;
    let sha_text = if params.hot_traces.is_empty() && params.imports.is_empty() {
        String::new()
    } else {
        std::fs::read_to_string(sha_file)
            .with_context(|| format!("reading {}", sha_file.display()))?
    };
    // One-shot outputs (B6 review 13): neither may exist, and every trace is
    // read and checked before anything is created.
    for p in [db_path, frames_path] {
        if p.exists() {
            bail!("{} exists: setup writes only new outputs", p.display());
        }
    }
    let mut traces: BTreeMap<String, (TraceFile, String)> = BTreeMap::new();
    for name in params.hot_traces.iter().chain(&params.imports) {
        if !traces.contains_key(name) {
            traces.insert(name.clone(), read_trace(trace_dir, &sha_text, name)?);
        }
    }
    let repo = Repo::from_seed(seed);
    let backend = match _production {
        #[cfg(feature = "metrics")]
        true => SetupBackend::Ledger(Box::new(super::production::SetupLedger::create(
            db_path, &repo,
        )?)),
        _ => SetupBackend::Prototype(Box::new(Validator::create(
            Arc::new(store::create(db_path)?),
            &repo.descriptor,
        )?)),
    };
    let mut ing = Ingest {
        backend,
        repo: repo.clone(),
        pending: Vec::new(),
        pending_bytes: 0,
        out: Vec::new(),
        expect: Vec::new(),
    };

    // The traces were parsed once above; the hot ones are signed below and
    // the imports go to the frame file. Peers are needed for their grants.

    // Grants: one chain on the repository DAG.
    let mut tip = Frontier::root();
    let mut grant =
        |label: &str, device: &Device, authors: &[ActorId], caps: u16, ing: &mut Ingest| {
            let s = ids::grant_op(
                &repo,
                tip.clone(),
                client_grant(device, authors, caps, label),
            );
            tip = [s.id].into_iter().collect();
            let id = s.id;
            ing.push(s);
            id
        };
    let mut people = Vec::new();
    let mut records_people = Vec::new();
    for i in 0..params.people {
        let label = format!("person-{i}");
        let w = client(seed, &label, OpId([0; 32]));
        let g = grant(
            &label,
            &w.device,
            &[w.author],
            Caps::TEXT | Caps::UNDO_OWN,
            &mut ing,
        );
        records_people.push(ClientRecord {
            label,
            actor: hex(&w.author.0),
            grant: hex(&g.0),
            authors: 1,
        });
        people.push(Writer { grant: g, ..w });
    }
    let mut agents = Vec::new();
    let mut records_agents = Vec::new();
    for i in 0..params.agents {
        let label = format!("agent-{i}");
        let w = client(seed, &label, OpId([0; 32]));
        let caps = Caps::TEXT | Caps::TREE | Caps::UNDO_OWN;
        let g = grant(&label, &w.device, &[w.author], caps, &mut ing);
        records_agents.push(ClientRecord {
            label,
            actor: hex(&w.author.0),
            grant: hex(&g.0),
            authors: 1,
        });
        agents.push(Writer { grant: g, ..w });
    }
    let mut clients = Clients {
        people,
        agents,
        peers: BTreeMap::new(),
    };
    let mut records_peers = Vec::new();
    for (name, (trace, _)) in &traces {
        let n_agents = convert(trace)?.stats.agents.max(1);
        let authors: Vec<ActorId> = (0..n_agents).map(|k| trace_author(seed, name, k)).collect();
        let label = format!("peer-{name}");
        let device = ids::device(seed, &label);
        let g = grant(&label, &device, &authors, Caps::TEXT | Caps::TREE, &mut ing);
        records_peers.push(ClientRecord {
            label,
            actor: hex(&authors[0].0),
            grant: hex(&g.0),
            authors: authors.len(),
        });
        let w = Writer {
            device,
            author: authors[0],
            grant: g,
        };
        clients.peers.insert(name.clone(), (w, authors));
    }
    ing.flush("root grants", None)?;
    eprintln!(
        "[setup] {} grants in {:.1} s",
        records_people.len() + records_agents.len() + records_peers.len(),
        t0.elapsed().as_secs_f64()
    );

    let mut hot = Vec::new();
    let mut hot_oracles = Vec::new();
    // Hot trace documents.
    for name in &params.hot_traces {
        let (trace, sha) = &traces[name];
        let conv = convert(trace)?;
        let (peer, authors) = &clients.peers[name];
        let mv = peer.op(
            &repo,
            Target::Tree,
            ids::intent(&mut Rng::derive(seed, &format!("move-{name}"))),
            ing.tree_heads()?,
            [peer.grant].into_iter().collect(),
            Payload::Move(TreeMove {
                child: NodeRef::New(NodeKind::Doc),
                new_parent: NodeId::ROOT,
                name: format!("hot-{name}.md"),
            }),
        );
        let doc = NodeId(mv.id.0);
        ing.push(mv);
        ing.flush(&format!("hot {name} creating move"), None)?;
        #[cfg(feature = "metrics")]
        let mut direct = matches!(ing.backend, SetupBackend::Ledger(_)).then(EgWalkerText::new);
        #[cfg(feature = "metrics")]
        let mut head = BTreeMap::<OpId, ()>::new();
        let stage = format!("hot {name} text");
        sign_trace(&repo, peer, authors, doc, &conv.events, |s| {
            #[cfg(feature = "metrics")]
            if let Some(direct) = &mut direct {
                direct.apply(&text_event(s.id, &s.op).context("hot trace text event")?)?;
                for p in s.op.parents.iter() {
                    head.remove(p);
                }
                head.insert(s.id, ());
            }
            ing.push(s);
            if ing.full() {
                ing.flush(&stage, Some(doc))?;
            }
            Ok(())
        })?;
        ing.flush(&stage, Some(doc))?;
        let (text, ops) = match &mut ing.backend {
            SetupBackend::Prototype(v) => {
                let r = v.evict(&doc).context("hot trace replica")?;
                (to_string(&r.text.visible()), u64::from(r.ops))
            }
            #[cfg(feature = "metrics")]
            SetupBackend::Ledger(ledger) => {
                let text = to_string(&direct.context("hot trace oracle")?.visible());
                ledger.check_doc(doc, &text, &head.into_keys().collect::<Vec<_>>())?;
                (text, conv.stats.events)
            }
        };
        let rule = rule(name, conv.stats.agents);
        let matched = text == trace.end_content;
        if rule == "required" && !matched {
            bail!("hot trace {name}: the replay differs from endContent (required)");
        }
        hot_oracles.push(Oracle {
            trace: name.clone(),
            sha256: sha.clone(),
            events: conv.stats.events,
            agents: conv.stats.agents,
            end_content_rule: rule.to_string(),
            end_content_matched: matched,
            replay_chars: text.chars().count() as u64,
        });
        hot.push(HotDoc {
            label: format!("trace:{name}"),
            doc: hex(&doc.0),
            ops,
            chars: text.chars().count() as u64,
            bytes: text.len() as u64,
        });
        eprintln!(
            "[setup] hot {name}: {} ops in {:.1} s",
            conv.stats.events,
            t0.elapsed().as_secs_f64()
        );
    }

    // Short hot documents, then cold documents: the same generator.
    let mut gen_rng = Rng::derive(seed, "corpus");
    let mut cold_ids: Vec<u8> = Vec::with_capacity(params.cold_docs * 32);
    let mut cold_sizes: Vec<u64> = Vec::with_capacity(params.cold_docs);
    let mut hot_sizes: Vec<u64> = Vec::new();
    let (mut cold_bytes, mut cold_ops) = (0u64, 0u64);
    let total = params.hot_short + params.cold_docs;
    // The creating moves form one chain: each names the move before it,
    // which is admitted earlier in the same or an earlier transaction.
    let mut tree_tip: Frontier = ing.tree_heads()?;
    for k in 0..total {
        let is_hot = k < params.hot_short;
        let (lo, hi) = if is_hot {
            (params.hot_min_bytes, params.hot_max_bytes)
        } else {
            (params.cold_min_bytes, params.cold_max_bytes)
        };
        let bytes = gen_rng.log_uniform(lo as f64, hi as f64 + 1.0).floor() as usize;
        let agent = &clients.agents[gen_rng.index(clients.agents.len())];
        let name = if is_hot {
            format!("hot-short-{k}.md")
        } else {
            format!("cold-{:05}.md", k - params.hot_short)
        };
        let (ops, text) = gen_doc(
            &mut gen_rng,
            &repo,
            agent,
            &clients.people,
            tree_tip.clone(),
            name,
            bytes,
            (lo, hi),
            params.max_blocks,
            params.max_person_edits,
        );
        let doc = NodeId(ops[0].id.0);
        let n_text = ops.len() as u64 - 1;
        let head = ops.last().expect("generated document has ops").id;
        let chars = text.chars().count() as u64;
        let final_bytes = text.len() as u64;
        tree_tip = [ops[0].id].into_iter().collect();
        for s in ops {
            ing.push(s);
        }
        ing.expect.push((doc, text, head));
        // Flush only between documents, so that a document is resident
        // until its last op; every flush evicts all replicas.
        if ing.full() {
            ing.flush("generated documents", None)?;
        }
        if is_hot {
            hot.push(HotDoc {
                label: format!("short-{k}"),
                doc: hex(&doc.0),
                ops: n_text,
                chars,
                bytes: final_bytes,
            });
            hot_sizes.push(final_bytes);
        } else {
            cold_ids.extend_from_slice(&doc.0);
            cold_sizes.push(final_bytes);
            cold_bytes += final_bytes;
            cold_ops += n_text;
        }
        if (k + 1) % 1000 == 0 {
            eprintln!(
                "[setup] {} of {total} generated documents in {:.1} s",
                k + 1,
                t0.elapsed().as_secs_f64()
            );
        }
    }

    ing.flush("generated documents", None)?;
    anyhow::ensure!(tree_tip == ing.tree_heads()?, "setup tree heads differ");

    // The import frame file and its oracle.
    let mut fw = FrameWriter::create(frames_path)?;
    let import_parents: Frontier = ing.tree_heads()?;
    let mut imports = Vec::new();
    let mut texts: Vec<(String, String)> = Vec::new();
    for name in &params.imports {
        let (trace, sha) = &traces[name];
        let conv = convert(trace)?;
        let (peer, authors) = &clients.peers[name];
        let mv = peer.op(
            &repo,
            Target::Tree,
            ids::intent(&mut Rng::derive(seed, &format!("move-{name}"))),
            import_parents.clone(),
            [peer.grant].into_iter().collect(),
            Payload::Move(TreeMove {
                child: NodeRef::New(NodeKind::Doc),
                new_parent: NodeId::ROOT,
                name: format!("import-{name}.md"),
            }),
        );
        let doc = NodeId(mv.id.0);
        let offset = fw.offset();
        fw.push(&mv.frame)?;
        let mut oracle = EgWalkerText::new();
        let mut frames = 1u64;
        sign_trace(&repo, peer, authors, doc, &conv.events, |s| {
            fw.push(&s.frame)?;
            let e = text_event(s.id, &s.op).context("a text op")?;
            oracle
                .apply(&e)
                .map_err(|e| anyhow::anyhow!("import oracle replay of {name}: {e}"))?;
            frames += 1;
            Ok(())
        })?;
        let text = to_string(&oracle.visible());
        let rule = rule(name, conv.stats.agents);
        let matched = text == trace.end_content;
        if rule == "required" && !matched {
            bail!("import {name}: the replay differs from endContent (required)");
        }
        imports.push(ImportSection {
            name: name.clone(),
            doc: hex(&doc.0),
            offset,
            len: fw.offset() - offset,
            frames,
            oracle: Oracle {
                trace: name.clone(),
                sha256: sha.clone(),
                events: conv.stats.events,
                agents: conv.stats.agents,
                end_content_rule: rule.to_string(),
                end_content_matched: matched,
                replay_chars: text.chars().count() as u64,
            },
        });
        texts.push((name.clone(), text));
        eprintln!(
            "[setup] import {name}: {frames} frames, endContent {} ({rule}), {:.1} s",
            if matched { "matches" } else { "differs" },
            t0.elapsed().as_secs_f64()
        );
    }
    fw.finish()?;
    drop(traces);
    let frames_sha256 = sha256_file(frames_path)?;

    let meta = SetupMeta {
        schema: SETUP_SCHEMA.to_string(),
        params: params.clone(),
        people: records_people,
        agents: records_agents,
        peers: records_peers,
        hot,
        hot_oracles,
        cold_docs: params.cold_docs as u64,
        cold_bytes,
        cold_sizes: SizeStats::of(
            &cold_sizes,
            params.cold_min_bytes as u64,
            params.cold_max_bytes as u64,
        ),
        hot_short_sizes: SizeStats::of(
            &hot_sizes,
            params.hot_min_bytes as u64,
            params.hot_max_bytes as u64,
        ),
        cold_ops,
        db_ops: match &ing.backend {
            SetupBackend::Prototype(v) => v.counts().admitted,
            #[cfg(feature = "metrics")]
            SetupBackend::Ledger(ledger) => ledger.admitted,
        },
        imports,
        frames_sha256,
    };
    let db = match ing.backend {
        SetupBackend::Prototype(v) => v.db().clone(),
        #[cfg(feature = "metrics")]
        SetupBackend::Ledger(ledger) => {
            let digest = ledger.finish(&meta, cold_ids, texts, frames_path)?;
            eprintln!(
                "[setup] production setup complete in {:.1} s",
                t0.elapsed().as_secs_f64()
            );
            return Ok((meta, digest));
        }
    };
    let txn = db.begin_write()?;
    {
        let mut m = txn.open_table(META)?;
        m.insert("setup", serde_json::to_vec(&meta)?.as_slice())?;
        m.insert("cold-docs", cold_ids.as_slice())?;
        let sizes: Vec<u8> = cold_sizes
            .iter()
            .flat_map(|&b| (b as u32).to_be_bytes())
            .collect();
        m.insert("cold-sizes", sizes.as_slice())?;
        for (name, text) in &texts {
            m.insert(format!("import-text:{name}").as_str(), text.as_bytes())?;
        }
    }
    txn.commit()?;
    let digest = content_digest(&db)?;
    eprintln!(
        "[setup] done in {:.1} s: {} ops, digest {}",
        t0.elapsed().as_secs_f64(),
        meta.db_ops,
        hex(&digest)
    );
    Ok((meta, digest))
}

/// Reads the setup record of a database.
pub fn read_meta(db: &redb::Database) -> Result<SetupMeta> {
    use redb::{ReadableDatabase, ReadableTable};
    let txn = db.begin_read()?;
    let m = txn.open_table(META)?;
    let v = m.get("setup")?.context("no setup record in meta")?;
    let meta: SetupMeta = serde_json::from_slice(v.value())?;
    if meta.schema != SETUP_SCHEMA {
        bail!("setup schema {}, expected {SETUP_SCHEMA}", meta.schema);
    }
    Ok(meta)
}

/// Parses a 32-byte hex ID.
pub fn parse_hex32(s: &str) -> Result<[u8; 32]> {
    if s.len() != 64 {
        bail!("bad hex id `{s}`");
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16)?;
    }
    Ok(out)
}

/// `deve-proto-bench spike2-setup [--out-dir DIR] [--db PATH] [--frames
/// PATH] [--trace-dir DIR] [--sha-file PATH] [scale flags]`.
pub fn cmd(args: &[String]) -> Result<()> {
    let args = Args::parse(args, &[])?;
    let params = SetupParams::from_args(&args)?;
    let out_dir = PathBuf::from(args.get("out-dir").unwrap_or("target/spike2"));
    std::fs::create_dir_all(&out_dir)?;
    let production = super::production_requested(&args)?;
    let db = args.get("db").map_or_else(
        || {
            out_dir.join(if production {
                "ledger.redb"
            } else {
                "spike2.redb"
            })
        },
        PathBuf::from,
    );
    let frames = args
        .get("frames")
        .map_or_else(|| out_dir.join("imports.frames"), PathBuf::from);
    let trace_dir = PathBuf::from(
        args.get("trace-dir")
            .unwrap_or("crates/deve-proto-bench/traces"),
    );
    let sha_file = args.get("sha-file").map_or_else(
        || {
            trace_dir
                .parent()
                .unwrap_or(Path::new("."))
                .join("traces.sha256")
        },
        PathBuf::from,
    );
    let (meta, digest) = setup_with(&params, &db, &frames, &trace_dir, &sha_file, production)?;
    let summary = serde_json::json!({
        "db": db.display().to_string(),
        "frames": frames.display().to_string(),
        "content_digest": hex(&digest),
        "db_ops": meta.db_ops,
        "cold_docs": meta.cold_docs,
        "cold_bytes": meta.cold_bytes,
        "cold_sizes": meta.cold_sizes,
        "hot_short_sizes": meta.hot_short_sizes,
        "hot": meta.hot,
        "hot_oracles": meta.hot_oracles,
        "imports": meta.imports,
    });
    println!("{}", serde_json::to_string_pretty(&summary)?);
    Ok(())
}
