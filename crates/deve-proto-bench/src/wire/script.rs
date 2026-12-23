//! A scripted client, for what the load reaches only by chance: a command
//! refused with `BaseConflict`, the rebase of the one that names it, and a redo
//! whose undo was refused. It sends its drafts through [`Connection::send`] to
//! the product host, one at a time, for the smoke test.

use super::{
    board::Board,
    client::{self, Connection, Run, Target},
    load::bounded,
    process::{self, Host, Layout},
};
use crate::spike2::{
    base::Feedback,
    corpus::parse_hex32,
    harness::RunParams,
    ids::Repo,
    load::{self, Action, Base, Draft, GenReport},
    shared::Class,
    worker,
};
use anyhow::{Context, Result};
use deve_model::{DocId, IntentId, IntentKey, NodeId, OpId, Payload};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::{Duration, Instant},
};

/// What the script's client saw.
#[derive(Debug)]
pub struct Scripted {
    /// Commands that committed.
    pub committed: u64,
    /// Answers the judged latencies take, and those they leave apart.
    pub answered: (usize, usize),
    /// Refused with `BaseConflict`, by its reason.
    pub conflicts: BTreeMap<String, u64>,
    /// Undos the host refused for having nothing to undo.
    pub empty_undo: u64,
    /// Redos not sent, their undo having been refused.
    pub redo_without_target: u64,
    /// Commands sent on the live heads, the one they named being refused.
    pub rebased: u64,
    /// Commands fitted to the length an earlier correction left.
    pub corrected: u64,
    /// Answers that would fail a run.
    pub findings: Vec<String>,
    /// The document as the host sends it at the end.
    pub text: String,
    /// The document as the committed commands make it.
    pub expected: String,
}

/// One client's commands, numbered from 1.
struct Script {
    connection: Connection,
    run: Run,
    report: GenReport,
    seq: u32,
}

impl Script {
    async fn send(&mut self, class: Class, base: Base<u32>, action: Action<u32>) -> Result<u32> {
        self.seq += 1;
        let now = Instant::now();
        let meta = load::stamp(now, now, self.seq, class, &mut self.report);
        let draft = Draft {
            hot: 0,
            intent: IntentId([self.seq.try_into()?; 16]),
            base,
            action,
            class,
            scheduled: now,
            woke: now,
            seq: self.seq,
        };
        self.connection.send(&self.run, meta, draft).await?;
        Ok(self.seq)
    }

    async fn insert(&mut self, base: Base<u32>, pos: u32, text: &str) -> Result<u32> {
        let text = text.to_string();
        let action = Action::Op(Payload::Insert { pos, text });
        self.send(Class::Keystroke, base, action).await
    }

    /// The last command's op, if it committed.
    fn committed(&self) -> Option<OpId> {
        self.connection.tip.as_ref().and_then(|head| head.id)
    }

    /// Waits for the push that makes `op` the document's head, and gives the
    /// version then published. The caller bounds the wait. A command that did
    /// not commit has no push to wait for: its caller's counts show it.
    async fn published(&mut self, op: Option<OpId>) -> Result<Vec<OpId>> {
        loop {
            let live = self.run.shared.hot[0]
                .lock()
                .expect("hot view")
                .current
                .frontier
                .clone();
            if op.is_none_or(|op| live.contains(&op)) {
                return Ok(live.to_vec());
            }
            let tick = tokio::time::sleep(Duration::from_millis(20));
            if let Some(event) = self.connection.host.client.event_or(tick).await? {
                self.connection.apply(&self.run, event, false).await?;
            }
        }
    }
}

async fn script(
    target: &Target,
    doc: DocId,
    run: impl FnOnce(Vec<OpId>, u32) -> Run,
) -> Result<Scripted> {
    let mut host = client::connect(target).await?;
    let window = host.limits.window_min_bytes;
    let mut watched = HashMap::new();
    let subscription = client::open(&mut host.client, &mut watched, 0, doc, window).await?;
    let opened = &watched[&subscription];
    let (heads, start) = (opened.heads.clone(), opened.text.to_string());
    let len = opened.text.len_chars() as u32;
    let mut s = Script {
        connection: Connection {
            index: 0,
            host,
            watched,
            feedback: Arc::new(Mutex::new(Feedback::default())),
            tip: None,
            tally: Default::default(),
        },
        run: run(heads.clone(), len),
        report: GenReport::default(),
        seq: 0,
    };

    // Splits the run that the next command deletes.
    s.insert(Base::Published(heads.clone().into()), 10, "ZZ")
        .await?;
    s.published(s.committed()).await?;
    let delete = Action::Op(Payload::Delete { pos: 8, len: 4 });
    let refused = s
        .send(Class::Keystroke, Base::Published(heads.into()), delete)
        .await?;
    // Named the refused one: on the live heads, its position fitted to them.
    let rebased = s.insert(Base::Own(refused), u32::MAX, "x").await?;
    // Named the rebased one: its position fitted to the length that one left.
    s.insert(Base::Own(rebased), u32::MAX, "y").await?;
    let live = s.published(s.committed()).await?;
    let target_of_nothing = IntentKey {
        author: s.connection.host.author,
        intent: IntentId([0xff; 16]),
    };
    let undo = Action::Op(Payload::Undo {
        target: target_of_nothing,
    });
    let nothing = s
        .send(Class::Undo, Base::Published(live.into()), undo)
        .await?;
    s.send(Class::Redo, Base::Own(nothing), Action::Redo(nothing))
        .await?;

    // On a connection of its own: a push still on its way to the first one
    // would reach a map that does not have its stream.
    let mut reader = client::connect(target).await?;
    let mut fresh = HashMap::new();
    let again = client::open(&mut reader.client, &mut fresh, 0, doc, window).await?;
    let cut = start.char_indices().nth(10).context("a short document")?.0;
    let expected = format!("{}ZZ{}xy", &start[..cut], &start[cut..]);
    let tally = s.connection.tally;
    let judged = tally.answered.iter().filter(|a| a.committed).count();
    Ok(Scripted {
        answered: (judged, tally.answered.len() - judged),
        committed: tally.committed,
        conflicts: tally.conflicts,
        empty_undo: tally.empty_undo,
        redo_without_target: tally.redo_without_target,
        rebased: tally.rebased,
        corrected: tally.corrected,
        findings: tally.findings,
        text: fresh[&again].text.to_string(),
        expected,
    })
}

/// Runs the script on a copy of the corpus in `work`, through the `deve` at
/// `host`, on the first hot document.
#[doc(hidden)]
pub fn scripted_refusals(corpus: &Path, work: &Path, host: &Path) -> Result<Scripted> {
    process::prepare(corpus, work)?;
    let setup = process::setup(corpus)?;
    let repo = Repo::from_seed(setup.meta.params.seed).id;
    let hot = setup.meta.hot.first().context("no hot document")?;
    let doc = NodeId(parse_hex32(&hot.doc)?);
    let layout = Layout::at(work);
    let mut host = Host::spawn(host, None, &layout, repo, &work.join("host.log"))?;
    let target = Target {
        socket: layout.await_socket(&mut host)?,
        repo,
        instance: layout.instance()?,
        author: process::host_writer(&setup.meta)?.author,
    };
    let seed = setup.meta.params.seed;
    let run = |heads: Vec<OpId>, len: u32| Run {
        shared: worker::start(&RunParams::plan(0), vec![(heads, len)], 1),
        board: Arc::new(Board::default()),
        hot: Arc::new(vec![doc]),
        repo,
        seed,
        done: Arc::new(AtomicBool::new(false)),
        tip: Default::default(),
        tip_reader: u16::MAX,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let seen = runtime.block_on(bounded(script(&target, doc, run)));
    host.stop()?;
    seen
}
