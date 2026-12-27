//! D114. A signed line of primary ops, followed by either a line of undos
//! or siblings from the same tip. The latter cannot inherit one another.
use super::{
    fixture::{CLOCK, MAIN, Setup, ins, movement},
    run::{Case, measure},
};
use anyhow::{Result, ensure};
use deve_crdt::{text::TextReplica, tree::TreeReplica};
use deve_ledger::store::{Options, Store};
use deve_model::{Frontier, IntentId, IntentKey, NodeId, NodeRef, Payload, Target};
use serde_json::{Value, json};

pub(super) const CASES: [&str; 4] = ["tree-line", "tree-fork", "text-line", "text-fork"];

pub(super) fn run(case: Case) -> Result<Value> {
    let n = case.size(12_000, 80);
    let mut s = Setup::new(case, false)?;
    let text = case.name.starts_with("text-");
    let fork = case.name.ends_with("-fork");
    let target = if text {
        Target::Doc(s.doc)
    } else {
        Target::Tree
    };
    let key = IntentKey {
        author: s.writer.author,
        intent: IntentId::from_u64(2),
    };
    let build = |s: &Setup, parents: Frontier, intent, payload| {
        if text {
            s.writer.text(&s.repo, s.doc, intent, parents, payload)
        } else {
            s.writer
                .op(&s.repo, target, intent, parents, Frontier::root(), payload)
        }
    };
    let mut parents = if text {
        Frontier::root()
    } else {
        [s.tree].into()
    };
    for _ in 0..n {
        let payload = if text {
            ins(0, "a")
        } else {
            movement(NodeRef::Existing(s.doc), "moved")
        };
        let op = build(&s, parents, key.intent, payload);
        parents = [s.push(op)?].into();
    }
    let mut heads = Vec::with_capacity(if fork { n } else { 1 });
    for i in 0..n {
        let undo = build(
            &s,
            parents.clone(),
            IntentId::from_u64(3 + i as u64),
            Payload::Undo { target: key },
        );
        let id = s.push(undo)?;
        if !fork {
            parents = [id].into();
        }
        if fork || i + 1 == n {
            heads.push(id);
        }
    }
    s.flush()?;
    s.store.close()?;
    heads.sort_unstable();

    // Open always loads the tree. A text first costs a replay when asked
    // for, so time just that replay.
    // A3 would keep an entry per question. The existing hooks count calls
    // without retaining the O(n²) diagnostic trace.
    let options = Options {
        replica_budget: case.judge,
        ..Options::default()
    };
    let (store, open) = measure(|| Store::open(&s.dir.0, s.repo.id, options, CLOCK));
    let mut store = store?;
    store.set_shadow_oracle(false);
    let load = if text {
        let (replica, report) = measure(|| store.test_load_text(s.doc));
        ensure!(replica?.visible().is_empty(), "undo left text on screen");
        report
    } else {
        let nodes = store.test_tree().nodes();
        ensure!(
            nodes.len() == 1
                && nodes
                    .get(&s.doc)
                    .is_some_and(|entry| entry.parent == NodeId::ROOT && entry.name == "doc"),
            "undo left a move in effect"
        );
        open
    };
    let c = load.counts();
    let frames = (2 * n + usize::from(!text)) as u64;
    ensure!(
        c.load_frame == frames && c.trusted_replay == frames,
        "expected {frames} replayed frames, read {} and replayed {}",
        c.load_frame,
        c.trusted_replay
    );
    ensure!(
        c.kernel_replay == 0 && c.stored_row_predicate == 0,
        "unexpected validation"
    );
    let mut actual = store.heads(target, MAIN)?;
    actual.sort_unstable();
    ensure!(actual == heads, "wrong frontier after reopen");
    store.close()?;
    Ok(
        json!({"ops": n, "undos": n, "heads": heads.len(), "frames": frames,
        "questions": c.replay_past_read, "load": load.value()}),
    )
}
