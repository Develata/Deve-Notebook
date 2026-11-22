//! Trace to `TextEvent`s (`docs/work/1b.md`, B1 "Conversion").

use crate::trace::{TraceFile, TraceFormat};
use anyhow::{Context, Result, bail};
use deve_model::{ActorId, Frontier, IntentId, OpId, TextEvent, TextOp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// How event IDs are assigned. The kernel breaks ties between concurrent
/// inserts at the same position by `CharId`, that is by `OpId`, so the
/// scheme decides which side wins. `Trace` is the plan's rule; the others
/// exist to investigate tie-break differences against the tool that
/// produced a trace.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum IdScheme {
    /// `OpId::from_u64(seq)`, `seq` counting from 1 in trace order.
    #[default]
    Trace,
    /// Ordered by agent index first, then by `seq`.
    AgentAsc,
    /// Ordered by descending agent index first, then by `seq`.
    AgentDesc,
}

impl IdScheme {
    /// Parses the CLI spelling.
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "trace" => Ok(Self::Trace),
            "agent-asc" => Ok(Self::AgentAsc),
            "agent-desc" => Ok(Self::AgentDesc),
            other => bail!("unknown id scheme `{other}` (trace | agent-asc | agent-desc)"),
        }
    }

    /// The CLI spelling.
    pub fn name(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::AgentAsc => "agent-asc",
            Self::AgentDesc => "agent-desc",
        }
    }

    fn id(self, agent: u64, seq: u64) -> OpId {
        // `seq` stays far below 2^40 and agent indices below 2^24.
        OpId::from_u64(match self {
            Self::Trace => seq,
            Self::AgentAsc => (agent << 40) | seq,
            Self::AgentDesc => ((0x00FF_FFFF - agent.min(0x00FF_FFFF)) << 40) | seq,
        })
    }
}

/// Counts describing a converted trace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConvertStats {
    /// Transactions in the file.
    pub txns: u64,
    /// Patches in the file.
    pub patches: u64,
    /// Patches with no deletion and no insertion, which produce no event.
    pub noop_patches: u64,
    /// Patches that both delete and insert (two events each).
    pub replace_patches: u64,
    /// Events produced.
    pub events: u64,
    /// Insert events.
    pub inserts: u64,
    /// Delete events.
    pub deletes: u64,
    /// Transactions with no parent.
    pub root_txns: u64,
    /// Transactions with two or more parents.
    pub merge_txns: u64,
    /// Transactions that produced no event (they pass their parents on).
    pub empty_txns: u64,
    /// Highest agent index plus one (concurrent format) or 1 (sequential).
    pub agents: u64,
    /// Events whose parents equal the replica frontier at that point of the
    /// replay order.
    pub local_like_events: u64,
    /// The other events.
    pub merge_like_events: u64,
}

/// The events of a trace in replay order, with the local-like marker of
/// each.
pub struct Converted {
    /// Events in trace order, which is a causal order.
    pub events: Vec<TextEvent>,
    /// `is_local[i]`: the parents of `events[i]` equal the frontier of
    /// `events[..i]` (see [`locality`]).
    pub is_local: Vec<bool>,
    /// Counts.
    pub stats: ConvertStats,
}

/// Local-like marker per event, as a pure function of the event sequence.
///
/// The frontier starts empty. For each event, the event is local-like when
/// its `text_parents` equal the frontier of everything before it; then the
/// frontier becomes `(frontier - text_parents) + {id}`. Computing this in a
/// pre-pass keeps `Frontier` comparisons and allocation out of the timed
/// replay loop. A second root is merge-like, since its (empty) parents differ
/// from a non-empty frontier.
pub fn locality(events: &[TextEvent]) -> Vec<bool> {
    let mut frontier: BTreeSet<OpId> = BTreeSet::new();
    let mut out = Vec::with_capacity(events.len());
    for e in events {
        out.push(e.text_parents.iter().eq(frontier.iter()));
        for p in e.text_parents.iter() {
            frontier.remove(p);
        }
        frontier.insert(e.id);
    }
    out
}

/// Builder state for the events of one transaction.
struct TxnEmitter<'a> {
    events: &'a mut Vec<TextEvent>,
    seq: &'a mut u64,
    scheme: IdScheme,
    agent: u64,
    author: ActorId,
    /// The intent of every event of this transaction: a transaction is one
    /// user action, so it is one intent.
    intent: IntentId,
    /// Parents of the next event of this transaction.
    current: Frontier,
    /// The last event emitted by this transaction, if any.
    last: Option<OpId>,
}

impl TxnEmitter<'_> {
    fn push(&mut self, op: TextOp) {
        *self.seq += 1;
        let id = self.scheme.id(self.agent, *self.seq);
        self.events.push(TextEvent {
            id,
            author: self.author,
            intent: self.intent,
            // `take` moves the parents into the event; the next event's
            // parents are the one event just made.
            text_parents: std::mem::take(&mut self.current),
            auth_deps: Frontier::root(),
            op,
        });
        self.current = Frontier::from([id]);
        self.last = Some(id);
    }
}

/// Converts a parsed trace.
///
/// Each patch becomes one event, or two when it deletes and inserts (delete
/// first, then insert at the same position). The first event of a
/// transaction has as parents the last event of each parent transaction; a
/// transaction that produced no event passes its own parents' tips on, so a
/// child never loses an ancestor. Later events have the previous event as
/// their only parent. IDs count 1, 2, 3, ... in trace order; `author` is
/// `ActorId::from_u64(agent)`, or agent 0 for the sequential format.
pub fn convert(trace: &TraceFile) -> Result<Converted> {
    convert_with(trace, IdScheme::Trace)
}

/// [`convert`] with an explicit [`IdScheme`].
pub fn convert_with(trace: &TraceFile, scheme: IdScheme) -> Result<Converted> {
    let format = trace.format()?;
    if !trace.start_content.is_empty() {
        bail!("a non-empty startContent is not supported");
    }
    // `tips[t]`: the ops that stand for "the end of transaction t" as a
    // parent of a later event.
    let mut tips: Vec<Vec<OpId>> = Vec::with_capacity(trace.txns.len());
    let mut events: Vec<TextEvent> = Vec::new();
    let mut seq: u64 = 0;
    let mut st = ConvertStats {
        txns: trace.txns.len() as u64,
        patches: 0,
        noop_patches: 0,
        replace_patches: 0,
        events: 0,
        inserts: 0,
        deletes: 0,
        root_txns: 0,
        merge_txns: 0,
        empty_txns: 0,
        agents: 0,
        local_like_events: 0,
        merge_like_events: 0,
    };
    let mut max_agent: Option<u64> = None;

    for (t, txn) in trace.txns.iter().enumerate() {
        let parent_txns: Vec<usize> = match (format, &txn.parents) {
            (TraceFormat::Concurrent, Some(p)) => p.clone(),
            // `format()` has already checked that every txn has `parents`.
            (TraceFormat::Concurrent, None) => bail!("txn {t}: missing parents"),
            (TraceFormat::Sequential, _) => t.checked_sub(1).into_iter().collect(),
        };
        for &p in &parent_txns {
            if p >= t {
                bail!("txn {t}: parent index {p} does not point to an earlier transaction");
            }
        }
        let mut base: Vec<OpId> = parent_txns
            .iter()
            .flat_map(|&p| tips[p].iter().copied())
            .collect();
        base.sort();
        base.dedup();
        match parent_txns.len() {
            0 => st.root_txns += 1,
            1 => {}
            _ => st.merge_txns += 1,
        }
        let agent = txn.agent.unwrap_or(0);
        max_agent = Some(max_agent.map_or(agent, |m| m.max(agent)));

        let mut em = TxnEmitter {
            events: &mut events,
            seq: &mut seq,
            scheme,
            agent,
            author: ActorId::from_u64(agent),
            intent: IntentId::from_u64(t as u64),
            current: base.iter().copied().collect(),
            last: None,
        };
        for (k, patch) in txn.patches.iter().enumerate() {
            st.patches += 1;
            let to_u32 = |v: usize, what: &str| {
                u32::try_from(v).with_context(|| format!("txn {t} patch {k}: {what} {v} > u32"))
            };
            let pos = to_u32(patch.pos, "pos")?;
            let del = to_u32(patch.del, "del")?;
            let has_ins = !patch.ins.is_empty();
            if del == 0 && !has_ins {
                st.noop_patches += 1;
                continue;
            }
            if del > 0 && has_ins {
                st.replace_patches += 1;
            }
            if del > 0 {
                em.push(TextOp::Delete { pos, len: del });
                st.deletes += 1;
            }
            if has_ins {
                em.push(TextOp::Insert {
                    pos,
                    text: patch.ins.clone(),
                });
                st.inserts += 1;
            }
        }
        match em.last {
            Some(id) => tips.push(vec![id]),
            None => {
                st.empty_txns += 1;
                tips.push(base);
            }
        }
    }
    st.events = events.len() as u64;
    st.agents = match format {
        TraceFormat::Concurrent => max_agent.map_or(0, |m| m + 1),
        TraceFormat::Sequential => 1,
    };
    let is_local = locality(&events);
    st.local_like_events = is_local.iter().filter(|&&b| b).count() as u64;
    st.merge_like_events = st.events - st.local_like_events;
    Ok(Converted {
        events,
        is_local,
        stats: st,
    })
}
