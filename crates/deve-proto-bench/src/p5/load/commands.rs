//! Keep the generator open-loop. The single FIFO resolves a reference to
//! an earlier request before constructing the command that needs its ID.
use super::{
    Completion, Recorder,
    dispatch::Busy,
    offer::{self, Pending},
    viewer::Viewers,
};
use crate::{
    p2d::ns,
    p5::{fixture::MAIN, run},
    spike2::{
        base::{self, Feedback, Head, Origin},
        ids::Writer,
        load::{Action, Base},
        production::plan::request_id,
        shared::{Class, Shared},
    },
};
use anyhow::{Context, Result, bail, ensure};
use deve_core::{CommandAnswer, Engine, Session};
use deve_ledger::store::{CommandSettlement, ReceiptState, Settlement};
use deve_model::{
    DocId, OpId, RepoId,
    request::{CommandBase, RequestV1},
};
use serde::Serialize;
use std::{
    sync::{Arc, Mutex, atomic::Ordering},
    time::{Duration, Instant},
};

#[derive(Default, Serialize)]
pub(super) struct Bases {
    person_snapshot: u64,
    agent_stale_draw: u64,
    agent_warm_end: u64,
    agent_snapshot: u64,
    own_ready: u64,
    own_pending: u64,
    redo_target_pending: u64,
    previous_pending: u64,
    stale: u64,
    rebased: u64,
    corrected: u64,
    multi_head: u64,
}

pub(super) struct Client {
    pub writer: Writer,
    session: Session,
    tip: Option<Head>,
    previous: Option<Instant>,
    pub bases: Bases,
    pub feedback: Arc<Mutex<Feedback>>,
}

impl Client {
    pub fn open(e: &mut Engine, writer: Writer) -> Result<Self> {
        e.test_set_signer(Box::new(writer.device.clone()));
        let session = e.open_session(writer.device.key)?;
        ensure!(
            session.author() == Some(writer.author),
            "wrong session binding"
        );
        Ok(Self {
            writer,
            session,
            tip: None,
            previous: None,
            bases: Bases::default(),
            feedback: Arc::default(),
        })
    }
}

pub(super) struct Host<'a> {
    pub engine: &'a mut Engine,
    pub viewers: &'a mut Viewers,
    pub clients: &'a mut [Client],
    pub sh: &'a Shared,
    pub repo: RepoId,
    pub hot: &'a [DocId],
    pub skip: bool,
    /// The next keystroke names a version the store does not have, once.
    pub lose: bool,
    /// A pause before each command, for the test of a slow writer.
    pub slow: Option<Duration>,
    pub busy: Busy,
}

impl Host<'_> {
    pub fn execute(&mut self, pending: Pending, rec: &mut impl Recorder) -> Result<()> {
        if let Some(pause) = self.slow {
            std::thread::sleep(pause);
        }
        let start = Instant::now();
        let Pending {
            meta: m,
            mut draft,
            current,
            mut whole,
            mut build_ns,
        } = pending;
        let i = usize::from(m.client);
        let c = &mut self.clients[i];
        let h = draft.hot;
        let doc = self.hot[h];
        if c.previous.is_some_and(|r| r > m.scheduled) {
            c.bases.previous_pending += 1;
        }
        let live = self.sh.hot[h].lock().unwrap().current.clone();
        // A published base is counted by the class that drew it.
        let published = match draft.base {
            Base::Published(_) => Some(match m.class {
                Class::AgentBlock => &mut c.bases.agent_stale_draw,
                Class::LongBranch => &mut c.bases.agent_warm_end,
                Class::AgentEdit => &mut c.bases.agent_snapshot,
                _ => &mut c.bases.person_snapshot,
            }),
            _ => None,
        };
        if let Some(count) = published {
            *count += 1;
        }
        let based = base::based(c.tip.as_ref(), h, &draft.base, (&live.frontier, live.len))?;
        let rebased = based.origin == Origin::Rebased;
        match based.origin {
            Origin::Rebased => c.bases.rebased += 1,
            Origin::Own => {
                let Base::Own(seq) = draft.base else {
                    unreachable!("an own base names a command")
                };
                if base::head(c.tip.as_ref(), seq, h)?.returned > m.scheduled {
                    c.bases.own_pending += 1
                } else {
                    c.bases.own_ready += 1
                }
            }
            Origin::Published => {}
        }
        let mut parents = based.parents;
        let mut corrected = based.len;
        if m.class == Class::Keystroke && std::mem::take(&mut self.lose) {
            parents = [OpId([7; 32])].into();
        }
        // These bases are document heads or one own op. Each is contained.
        // No send-time estimate for an invalidated predecessor.
        let guessed = !rebased && !parents.iter().eq(current.iter());
        let behind = !parents.iter().eq(live.frontier.iter());
        if let Some(len) = corrected {
            if !rebased {
                c.bases.corrected += 1;
            }
            corrected = base::fit(&mut draft.action, len)?;
            if whole.is_some() {
                let (text, elapsed) = offer::build(&live, &draft.action, false);
                build_ns += elapsed;
                self.busy.redraft += elapsed;
                whole = Some(text);
            }
        }
        c.bases.multi_head += u64::from(parents.len() > 1);
        let base = CommandBase {
            branch: MAIN,
            base: parents,
            intent: draft.intent,
        };
        let mut target = None;
        if let Action::Redo(seq) = draft.action {
            let head = base::head(c.tip.as_ref(), seq, h)?;
            target = head.id;
            if head.returned > m.scheduled {
                c.bases.redo_target_pending += 1;
            }
        }
        let text = whole.as_ref().map(|w| w.text.as_str());
        let command = base::command(doc, base, &draft.action, target, text)?;
        self.engine
            .test_set_signer(Box::new(c.writer.device.clone()));
        let request = RequestV1::command(self.repo, c.writer.author, command)?;
        let rid = request_id(182, m.client, m.seq);
        let ((called, answer, returned), report) = run::command(|| {
            (
                Instant::now(),
                self.engine.command(&c.session, rid, &request),
                Instant::now(),
            )
        });
        self.busy.prepare += ns(called - start);
        self.busy.command += ns(returned - called);
        let answer = answer?;
        let CommandAnswer::Settled(CommandSettlement::Settled {
            settlement: Settlement::Receipt(r),
            commit,
        }) = answer
        else {
            bail!("client {i} request {}: {answer:?}", m.seq)
        };
        // The viewer comes first. No check of the answer may delay it.
        let mut finish = None;
        if let Some(commit) = &commit {
            finish =
                self.viewers
                    .apply(commit, Some(h), self.skip && m.class == Class::Keystroke)?;
            self.busy.apply += ns(returned.elapsed());
        }
        report.check_command()?;
        ensure!(
            r.digest == request.digest()
                && r.repo == self.repo
                && r.key.creating_key == c.session.key()
                && r.key.request_id == rid,
            "invalid receipt identity"
        );
        ensure!(
            report.counts().observations_without_counts == 0,
            "the shadow oracle ran inside the command"
        );
        // D90: a `BaseConflict` is an answer, and any other refusal fails the
        // run. It fails at the end, as a finding: the load goes on as after a
        // conflict, so its times are kept. Such a refusal can come before the
        // list and the diff.
        let conflict = |code: &str| code.strip_prefix("BaseConflict:").map(str::to_owned);
        let finding = matches!(&r.state, ReceiptState::Rejected { code, .. }
            if conflict(code).is_none_or(|reason| reason.is_empty()));
        let is_edit = !matches!(m.class, Class::Undo | Class::Redo);
        let stale = if is_edit {
            let listed = report.phase_ns(deve_core::Point::SinceBegin).is_some();
            ensure!(
                !behind || listed || finding,
                "stale base without the older version"
            );
            listed && behind
        } else {
            behind
        };
        c.bases.stale += u64::from(stale);
        if !finding || report.counts().diff_calls > 0 {
            check_diff(&report, whole.as_ref())?;
        }
        let refusal = match r.state {
            ReceiptState::Rejected { code, .. } => {
                ensure!(
                    commit.is_none()
                        && r.op_count == 0
                        && r.inline_ops.is_empty()
                        && (finding || r.detail_tag == 0x10)
                        && report.phase_ns(deve_core::Point::EventsBegin).is_none(),
                    "invalid receipt of {code}"
                );
                base::answered(
                    &mut c.tip,
                    &c.feedback,
                    m.class,
                    Head {
                        seq: m.seq,
                        hot: h,
                        id: None,
                        returned,
                        corrected: None,
                    },
                );
                Some(if finding {
                    code
                } else {
                    conflict(&code).context("a conflict")?
                })
            }
            ReceiptState::Committed => {
                ensure!(
                    r.op_count == 1 && r.inline_ops.len() == 1 && r.inline_ops[0].new,
                    "invalid receipt"
                );
                let commit = commit.context("missing commit info")?;
                let id = r.inline_ops[0].id;
                ensure!(
                    commit.admissions.len() == 1
                        && commit.admissions[0].id == id
                        && commit.admissions[0].target == deve_model::Target::Doc(doc)
                        && commit.admissions[0].branch == MAIN,
                    "wrong command admission"
                );
                let start = Instant::now();
                self.viewers.publish(self.engine, self.sh, h)?;
                self.busy.publish += ns(start.elapsed());
                base::answered(
                    &mut c.tip,
                    &c.feedback,
                    m.class,
                    Head {
                        seq: m.seq,
                        hot: h,
                        id: Some(id),
                        returned,
                        corrected,
                    },
                );
                None
            }
        };
        c.previous = Some(returned);
        rec.command(Completion {
            scheduled_ns: self.sh.clock.rel_ns(m.scheduled),
            meta: m,
            hot: h,
            start,
            called,
            returned,
            finish,
            refusal,
            finding,
            whole: whole.is_some(),
            build_ns,
            rebased,
            guessed,
            report,
            stale,
        })?;
        self.sh.resolved[i].fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

// The engine's point trace distinguishes every possible path here.
// Slide and replay rule out Equal. Trimming preserves the length delta,
// so Precheck is impossible for a <= 4096-byte insertion. Every other
// two-sided stop enters DiffMiddles and DiffSearch.
fn check_diff(report: &run::Report, whole: Option<&offer::Whole>) -> Result<()> {
    use deve_core::Point::*;
    ensure!(
        report.counts().diff_calls == u64::from(whole.is_some()),
        "wrong diff count"
    );
    if let Some(draft) = whole {
        ensure!(
            draft.length_delta <= super::D_MAX as usize
                && [DiffTrimBegin, DiffSlideBegin, DiffReplayBegin]
                    .into_iter()
                    .all(|id| report.phase_ns(id).is_some())
                && [DiffMiddlesBegin, DiffSearchBegin, DiffBacktrackBegin]
                    .into_iter()
                    .all(|id| report.phase_ns(id).is_none()),
            "diff stop is not one-sided"
        );
    }
    Ok(())
}
