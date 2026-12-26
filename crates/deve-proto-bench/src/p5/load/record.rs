//! One slot per planned request, filled by a commit or a recorded conflict.
use super::{Completion, Outcomes, Recorder};
use crate::p5::{keystroke, nv1};
use crate::{
    p2d::ns,
    spike2::{
        corpus::SetupMeta,
        harness::RunParams,
        production::plan,
        shared::{Class, Clock},
        writer::group,
    },
};
use anyhow::{Context, Result, ensure};
use deve_core::Point::{self, *};
use serde_json::{Value, json};

pub(in crate::p5) const PHASES: [Point; 15] = [
    SavepointAfter,
    ViewLoadBegin,
    ViewReplayBegin,
    AuthorizationBegin,
    CommandPreflightBegin,
    TrialBegin,
    SignBegin,
    JudgmentBegin,
    IndexAdmissionBegin,
    ReceiptBegin,
    CommitInfoBegin,
    CommitBegin,
    EventsBegin,
    SinceBegin,
    SinceNamedBegin,
];

pub(in crate::p5) struct Row {
    pub class: Class,
    pub scheduled: u64,
    pub hot: usize,
    pub latency: u64,
    /// From the schedule to the generator's wake.
    pub woke: u64,
    /// From the wake to the send, with the draft's construction.
    pub sent: u64,
    pub queue: u64,
    pub command: u64,
    pub returned: u64,
    pub viewer: u64,
    pub stale: bool,
    pub phases: [u64; PHASES.len()],
    pub reached: u16,
    pub whole: bool,
    pub guessed: bool,
    pub rebased: bool,
    pub build_ns: u64,
    pub replay_ns: u64,
    /// A whole edit may be refused before Diff. A reached phase may take zero ticks.
    pub diff_ran: bool,
    pub diff_ns: u64,
    pub refusal: Option<Box<str>>,
}

pub(super) struct Records {
    nv1: bool,
    extra: bool,
    answers: Vec<(usize, usize)>,
    rows: Vec<Vec<Row>>,
    imports: Vec<u64>,
    findings: Vec<Value>,
}

impl Records {
    pub fn new(meta: &SetupMeta, p: &RunParams, nv1: bool, extra: bool) -> Result<Self> {
        Self::from_plan(
            plan::planned(meta, p),
            p.people + p.agents,
            meta.imports.iter().map(|s| s.frames as usize).sum(),
            nv1,
            extra,
        )
    }
    fn from_plan(
        plan: Vec<plan::Planned>,
        clients: usize,
        frames: usize,
        nv1: bool,
        extra: bool,
    ) -> Result<Self> {
        let mut rows: Vec<Vec<Row>> = (0..clients).map(|_| vec![]).collect();
        for (i, client) in rows.iter_mut().enumerate() {
            client.reserve_exact(plan.iter().filter(|s| s.client as usize == i).count());
        }
        for step in plan {
            let client = &mut rows[step.client as usize];
            ensure!(client.len() + 1 == step.seq as usize, "non-sequential plan");
            client.push(Row {
                class: step.class,
                scheduled: step.scheduled_ns,
                hot: usize::MAX,
                latency: 0,
                woke: 0,
                sent: 0,
                queue: 0,
                command: 0,
                returned: 0,
                viewer: 0,
                stale: false,
                whole: false,
                guessed: false,
                rebased: false,
                build_ns: 0,
                replay_ns: 0,
                diff_ran: false,
                diff_ns: 0,
                refusal: None,
                phases: [0; PHASES.len()],
                reached: 0,
            });
        }

        Ok(Self {
            rows,
            answers: vec![(0, 0); clients],
            nv1,
            extra,
            imports: Vec::with_capacity(frames),
            findings: Vec::new(),
        })
    }
}

impl Recorder for Records {
    fn command(&mut self, c: Completion) -> Result<()> {
        let m = c.meta;
        let r = self
            .rows
            .get_mut(m.client as usize)
            .and_then(|rows| rows.get_mut((m.seq - 1) as usize))
            .context("extra command")?;
        ensure!(
            r.hot == usize::MAX && r.class == m.class && r.scheduled == c.scheduled_ns,
            "duplicate or misattributed command"
        );
        r.hot = c.hot;
        r.stale = c.stale;
        ensure!(
            c.finish.is_some() == c.refusal.is_none(),
            "viewer and answer disagree"
        );
        r.latency = c.finish.map_or(0, |end| ns(end - m.scheduled));
        if c.finding {
            self.findings.push(
                json!({"code":c.refusal, "class":group(m.class), "client":m.client,
                "seq":m.seq, "hot":c.hot, "scheduled_ns":c.scheduled_ns}),
            );
        }
        r.refusal = c.refusal.map(String::into_boxed_str);
        r.whole = c.whole;
        r.guessed = c.guessed;
        r.rebased = c.rebased;
        r.build_ns = c.build_ns;
        if r.stale && !matches!(m.class, Class::Undo | Class::Redo) {
            // The older version: the list from C's replica, and its names
            // when the answer needs them (D93).
            r.replay_ns = c
                .report
                .phase_ns(SinceBegin)
                .context("missing older version")?
                + c.report.phase_ns(SinceNamedBegin).unwrap_or(0);
        }
        r.diff_ran = c.report.counts().diff_calls != 0;
        r.diff_ns = [DiffTrimBegin, DiffSlideBegin, DiffReplayBegin]
            .into_iter()
            .filter_map(|p| c.report.phase_ns(p))
            .sum();
        r.woke = ns(m.woke - m.scheduled);
        r.sent = ns(m.sent - m.woke);
        r.queue = ns(c.start - m.sent);
        r.returned = ns(c.returned - m.scheduled);
        r.command = ns(c.returned - c.called);
        r.viewer = c.finish.map_or(0, |end| ns(end - c.returned));
        for (index, id) in PHASES.into_iter().enumerate() {
            if let Some(time) = c.report.phase_ns(id) {
                r.reached |= 1 << index;
                r.phases[index] = time;
            }
        }
        let (committed, refused) = &mut self.answers[m.client as usize];
        if std::mem::take(&mut self.extra) {
            *refused += 1;
        }
        if r.refusal.is_some() {
            *refused += 1;
            return Ok(());
        }
        *committed += 1;
        for id in [
            AuthorizationBegin,
            SignBegin,
            TrialBegin,
            CommitBegin,
            EventsBegin,
        ] {
            ensure!(c.report.phase_ns(id).is_some(), "missing {id:?}");
        }
        Ok(())
    }

    fn import(&mut self, latency: u64) {
        self.imports.push(latency);
    }

    fn finish(mut self, meta: &SetupMeta, clock: Clock, out: &Outcomes) -> Result<Value> {
        let warm = clock.rel_ns(clock.warm_end);
        let rows = || self.rows.iter().flatten();
        ensure!(
            rows().all(|r| r.hot < meta.hot.len()),
            "missing scheduled completion"
        );
        ensure!(
            self.imports.len()
                == meta
                    .imports
                    .iter()
                    .map(|i| i.frames as usize)
                    .sum::<usize>(),
            "missing peer frame"
        );
        let bytes = self
            .rows
            .iter()
            .map(|v| v.capacity() * size_of::<Row>())
            .sum::<usize>()
            + self.imports.capacity() * 8;
        let mut clients = json!({});
        ensure!(self.rows.len() == out.generators.len(), "missing client");
        for (i, (entries, g)) in self.rows.iter().zip(&out.generators).enumerate() {
            let (committed, refused) = self.answers[i];
            ensure!(
                g.client as usize == i
                    && g.sent as usize == committed + refused
                    && entries.len() == committed + refused,
                "client {i}: offered != committed + refused"
            );
            clients[&g.label] = json!({"offered":g.sent,"committed":committed,"refused":refused});
        }
        let mut scratch = Vec::with_capacity(rows().count());
        let mut value =
            keystroke::summarize(&self.rows, warm, meta, out, &mut self.imports, &mut scratch)?;
        nv1::summarize(&self.rows, warm, &mut scratch, &mut value, self.nv1)?;
        value["lag"] = nv1::lag(&self.rows, &mut scratch)?;
        let end = clock.rel_ns(clock.end);
        let past = |t: u64| t.saturating_sub(end);
        let returned = rows().map(|r| r.scheduled + r.returned).max().unwrap_or(0);
        let import = out.stream.iter().map(|s| s.completed_ns).max().unwrap_or(0);
        value["drain"] = json!({"last_command_return_ns":returned,"last_import_completion_ns":import,
            "request_past_window_ns":past(returned),"import_past_window_ns":past(import),
            "all_completed_past_window_ns":past(returned.max(import)),
            "note":"From the run's start. Past window is the drain after the schedule's end."});
        value["requests"] = json!(rows().count());
        value["clients"] = clients;
        value["findings"] = json!(self.findings);
        value["recorder"] = json!({"row_bytes":size_of::<Row>(),"sample_bytes":bytes,"scratch_bytes":scratch.capacity()*8,
            "reason_bytes":rows().filter_map(|r|r.refusal.as_ref()).map(|s|s.len()).sum::<usize>()});
        Ok(value)
    }
}

#[test]
fn a_reached_zero_tick_diff_is_still_a_sample() -> Result<()> {
    // Recorder only. Model a clock too coarse to separate begin and end.
    let plan = (1..=2)
        .map(|seq| plan::Planned {
            client: 0,
            seq,
            class: Class::AgentBlock,
            scheduled_ns: 0,
            signer: [0; 32],
            id: plan::request_id(182, 0, seq),
        })
        .collect();
    let mut records = Records::from_plan(plan, 1, 0, true, false)?;
    let row = &mut records.rows[0][1];
    row.whole = true;
    row.diff_ran = true;
    row.stale = true;
    let mut summary = json!({});
    nv1::summarize(&records.rows, 0, &mut vec![], &mut summary, true)?;
    assert_eq!(summary["diff"]["stop_reasons"]["one-sided"], 1);
    let diff = &summary["latency"]["stale"]["agent_block_whole"]["committed"]["phases"]["Diff"];
    assert_eq!(diff["count"], 1);
    assert_eq!(diff["sum_ns"], 0);
    Ok(())
}

#[cfg(test)]
#[path = "conflict.rs"]
mod conflict;
