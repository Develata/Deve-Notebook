//! Client work. The split is fixed before the clock starts, independent
//! of both content and timing draws and of writer interleaving.
use crate::{
    p2d::ns,
    spike2::{
        ids::Writer,
        load::{self, Action, Base, Ctx, Draft, GenReport},
        production::plan::Planned,
        rng::Rng,
        shared::{Class, Level, OpMeta, Snapshot},
    },
};
use deve_model::{OpId, Payload};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, mpsc::SyncSender},
    time::Instant,
};

pub(super) fn split(plan: &[Planned], clients: usize) -> Vec<BTreeSet<u32>> {
    let mut whole = vec![BTreeSet::new(); clients];
    for (class, label) in [
        (Class::AgentBlock, "p5-block"),
        (Class::LongBranch, "p5-long"),
    ] {
        let mut choices: Vec<_> = plan.iter().filter(|p| p.class == class).collect();
        Rng::derive(182, label).shuffle(&mut choices);
        for p in &choices[..choices.len() / 2] {
            whole[p.client as usize].insert(p.seq);
        }
    }
    whole
}

/// What a client learns after its send. Sequence 0 is no command.
#[derive(Default)]
pub(super) struct Feedback {
    /// The last refused command that a successor could name as its base.
    pub refused: u32,
    /// The last command whose length the writer corrected, and that length.
    pub corrected: Option<(u32, u32)>,
}

pub(super) struct Sender {
    pub tx: SyncSender<Pending>,
    pub whole: BTreeSet<u32>,
    pub feedback: Arc<Mutex<Feedback>>,
    /// Bytes of whole drafts sent and not yet taken by the writer.
    pub drafts: Arc<Level>,
    pub replace: bool,
}

pub(super) struct Whole {
    pub text: String,
    pub length_delta: usize,
}

pub(super) struct Pending {
    pub meta: OpMeta,
    pub draft: Draft<u32>,
    pub current: Arc<Vec<OpId>>,
    pub whole: Option<Whole>,
    pub build_ns: u64,
}

// Use scalar coordinates even for non-BMP text. Only the finished draft
// is flat. The snapshot shares its untouched nodes with the viewer.
pub(super) fn build(snapshot: &Snapshot, action: &Action<u32>, replace: bool) -> (Whole, u64) {
    let start = Instant::now();
    let Action::Op(Payload::Insert { pos, text }) = action else {
        unreachable!()
    };
    let base = snapshot.text.as_ref().expect("missing published text");
    let mut result = String::with_capacity(base.len_bytes() + text.len());
    let at = base.char_to_byte(*pos as usize);
    for chunk in base.chunks() {
        result.push_str(chunk);
    }
    if replace && !result.is_empty() {
        // Remove a scalar away from the insertion so trim cannot hide it.
        let index = if at < result.len() / 2 {
            base.len_chars() - 1
        } else {
            0
        };
        let removed = result.remove(base.char_to_byte(index));
        let offset = if index < *pos as usize {
            at - removed.len_utf8()
        } else {
            at
        };
        result.insert_str(offset, text);
    } else {
        result.insert_str(at, text);
    }
    let length_delta = result.chars().count().abs_diff(base.len_chars());
    (
        Whole {
            text: result,
            length_delta,
        },
        ns(start.elapsed()),
    )
}

impl load::Sender for Sender {
    type Head = u32;
    const SIGNED: bool = false;
    fn refresh(&self, head: Option<u32>) -> bool {
        // Only the refused command's own successors lose their view. A
        // successor that is already queued is the head by now, and the
        // writer rebases it.
        head.is_some_and(|seq| seq == self.feedback.lock().unwrap().refused)
    }
    fn corrected_len(&self, head: u32) -> Option<u32> {
        self.feedback
            .lock()
            .unwrap()
            .corrected
            .filter(|(seq, _)| *seq == head)
            .map(|(_, n)| n)
    }
    fn submit(
        &self,
        ctx: &Ctx,
        _: &Writer,
        mut draft: Draft<u32>,
        r: &mut GenReport,
    ) -> Option<u32> {
        let (whole, build_ns) = if self.whole.contains(&draft.seq) {
            let Base::Block(snapshot) = &draft.base else {
                unreachable!()
            };
            let (text, elapsed) = build(snapshot, &draft.action, self.replace);
            (Some(text), elapsed)
        } else {
            (None, 0)
        };
        // Do not pin a version in a blocked queue. A rebase uses the new
        // publication and the original insertion, never this old rope.
        if let Base::Block(snapshot) = &draft.base {
            draft.base = Base::Published(snapshot.frontier.clone());
        }
        let current = ctx.shared.hot[draft.hot]
            .lock()
            .unwrap()
            .current
            .frontier
            .clone();
        let meta = load::stamp(draft.scheduled, draft.woke, draft.seq, draft.class, r);
        ctx.shared.interactive_chan.up();
        if let Some(whole) = &whole {
            self.drafts.add(whole.text.len() as u64);
        }
        let sent = self.tx.send(Pending {
            meta,
            draft,
            current,
            whole,
            build_ns,
        });
        if sent.is_err() {
            // Keeps the first reason: a run that already failed closes
            // its channels too.
            let why = format!("{}: the request channel is closed", r.label);
            ctx.shared.fail(why.clone());
            r.incomplete = Some(why);
            return None;
        }
        Some(meta.seq)
    }
}

#[test]
fn whole_uses_the_published_version_and_scalar_offset() {
    let mut viewer = ropey::Rope::from_str("a😀中");
    let base = Snapshot {
        at: Instant::now(),
        len: 3,
        frontier: Arc::default(),
        text: Some(viewer.clone()),
    };
    viewer.insert(0, "later");
    let (draft, _) = build(
        &base,
        &Action::Op(Payload::Insert {
            pos: 2,
            text: "Ω".into(),
        }),
        false,
    );
    assert_eq!(draft.text, "a😀Ω中");
    assert_eq!(draft.length_delta, 1);
    assert_eq!(viewer, "latera😀中");
}
