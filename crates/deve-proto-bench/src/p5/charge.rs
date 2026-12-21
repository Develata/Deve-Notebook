use super::{
    fixture::*,
    run::{Case, Report, measure},
};
use crate::alloc_count as heap;
use anyhow::{Context, Result, ensure};
use deve_core::{At, Scope, ViewDelta};
use deve_ledger::store::{
    self, CommandSettlement, DeviceSignError, FramePlan, Prepared, ReceiptState, Settlement,
    codec::{Detail, RequestKey},
};
use deve_model::{
    request::{Command, EditInput},
    *,
};
use serde_json::{Value, json};
use std::num::NonZeroUsize;

pub(super) fn cases(smoke: bool) -> Vec<String> {
    let mut names = vec![];
    for n in if smoke {
        [4, 8, 16]
    } else {
        [1000, 10000, 100000]
    } {
        names.push(format!("hot-{n}"));
        names.push(format!("controls-{n}"));
    }
    for n in [1, 3, 10] {
        names.push(format!("branches-{n}"));
    }
    for n in if smoke { [6, 15] } else { [10000, 1000000] } {
        names.push(format!("tree-{n}"));
    }
    names
}
pub(super) fn run(case: Case) -> Result<Value> {
    let (kind, n) = case.name.split_once('-').unwrap();
    let n = n.parse::<usize>()?;
    if kind == "tree" {
        return tree(case, n);
    }
    let mut s = Setup::new(case, false)?;
    let branches = if kind == "branches" { n } else { 1 };
    let ops = if kind == "branches" {
        case.size(10000, 6)
    } else {
        n
    };
    if kind == "controls" {
        for i in 0..ops / 2 {
            let intent = IntentId::from_u64(10000000 + i as u64);
            let insert = s.writer.text(
                &s.repo,
                s.doc,
                intent,
                s.head.into_iter().collect(),
                ins(0, "x"),
            );
            s.head = Some(s.push(insert)?);
            s.text(Payload::Undo {
                target: IntentKey {
                    author: s.writer.author,
                    intent,
                },
            })?;
        }
    } else {
        s.history(ops)?;
    }
    s.flush()?;
    let head = s.head.unwrap();
    let judge = s.store.test_hot().iter().map(|x| x.1).sum::<u64>();
    let (replica, _, _) = s
        .store
        .metrics_reader()
        .load_judging(s.doc)?
        .context("missing judge")?;
    let estimate = replica.charge().context("charge overflow")?;
    let judge_sample = calibrate(replica, estimate)?;
    let reader = s.store.reader();
    let mut views = Vec::new();
    for i in 0..branches {
        let branch = BranchId([i as u8; 16]);
        let (view, _) = reader
            .at_cut(|cut| cut.text_view(s.doc, &[head].into(), branch))?
            .context("missing view")?;
        let bytes = view.charge().context("view overflow")?;
        views.push(calibrate(view, bytes)?);
    }
    drop(reader);
    let mut h = s.open(case, None)?;
    for i in 0..branches {
        h.read(BranchId([i as u8; 16]), &At::Tip)?;
    }
    let charges = h.e.test_cache_charges();
    ensure!(charges.entries.len() == branches + 1);
    h.e.take_view_work();
    let cmd = h.edit(head, false, EditInput::Splices(vec![splice(0, 0, "y")]));
    let (_, report) = h.committed(cmd)?;
    let updates = h.e.take_view_work().updates;
    ensure!(updates == branches as u64, "only {updates} updated");
    Ok(
        json!({"history":ops,"branches":branches,"judging":judge_sample,"views":views,
        "split":{"judging_bytes":judge,"view_bytes":charges.charged,"joint_bytes":charges.charged+judge as u128,
          "budget_bytes":case.judge+case.view},"updated":updates,"commit":report.value()}),
    )
}

fn freed<T>(value: T) -> usize {
    let before = heap::live_bytes();
    drop(std::hint::black_box(value));
    before.saturating_sub(heap::live_bytes())
}
fn calibrate<T>(value: T, estimate: u64) -> Result<Value> {
    let actual = freed(value);
    ensure!(actual > 0);
    Ok(json!({"charge_bytes":estimate,"freed_bytes":actual,"ratio":estimate as f64/actual as f64}))
}

fn tree(case: Case, n: usize) -> Result<Value> {
    let mut s = Setup::new(case, false)?;
    s.nodes(n, false)?;
    s.flush()?;
    // Before the engine opens: fewer trees are live than at the calibration
    // below, and two more scans of the tree log follow before any window.
    let judging = s.store.metrics_reader().load_judging_tree()?;
    ensure!(judging == *s.store.test_tree(), "not the judging tree");
    let judging_bytes = freed(judging);
    ensure!(judging_bytes > 0);
    let head = s.tree;
    let mut h = s.open(case, None)?;
    let reader = h.e.test_reader();
    let (view, _) = reader
        .at_cut(|c| c.tree_view(&[head].into(), MAIN))?
        .context("tree")?;
    let charge = h.e.test_cache_charges().resident.context("MAIN missing")?;
    let (maps, copies) = measure(|| (view.nodes(), view.nodes()));
    ensure!(maps.0.len() == n);
    let map_bytes = freed(maps);
    let size = calibrate(view, u64::try_from(charge)?)?;
    let limit = NonZeroUsize::new(case.size(4096, 4)).unwrap();
    let mut pages = Report::default();
    let mut cursor = None;
    let mut exported = 0;
    let export_start = std::time::Instant::now();
    loop {
        let (page, report) = measure(|| {
            h.e.tree_list(MAIN, &At::Tip, NodeId::ROOT, cursor.as_ref(), limit)
        });
        pages.merge(&report);
        let page = page?;
        exported += page.items.len();
        cursor = page.next;
        if cursor.is_none() {
            break;
        }
    }
    let wall = crate::p2d::ns(export_start.elapsed());
    let total = json!({"wall_ns":wall,"work":pages.value()["whole"]});
    ensure!(exported == n);
    let sub = h.e.subscribe(MAIN, Scope::Tree)?;
    let rename = base(head, 1);
    let target_intent = rename.intent;
    let (moved, visible) = h.committed(Command::TreeRename {
        node: h.doc,
        base: rename,
        name: "renamed",
    })?;
    ensure!(matches!(&sub.try_recv()?.views[0].delta,ViewDelta::Tree(v) if v.len()==1));
    let (undo, undo_time) = h.committed(Command::UndoIntent {
        base: base(moved, 2),
        target_author: h.writer.author,
        target_intent,
    })?;
    ensure!(matches!(&sub.try_recv()?.views[0].delta,ViewDelta::Tree(v) if v.len()==1));
    let same = h.writer.op(
        &h.repo,
        Target::Tree,
        IntentId::from_u64(3000000),
        [undo].into(),
        Frontier::root(),
        movement(NodeRef::Existing(h.doc), "doc"),
    );
    let (r, invisible) = h.signed(&[&same.frame])?;
    ensure!(r.state == ReceiptState::Committed);
    ensure!(matches!(&sub.try_recv()?.views[0].delta,ViewDelta::Tree(v) if v.is_empty()));
    let rollback = rollback(&mut h, same.id)?;
    Ok(
        json!({"nodes":n,"main":size,"judging":{"freed_bytes":judging_bytes},"two_map_control":copies.value(),"two_map_bytes":map_bytes,
        "export":total,"exported":exported,"page_limit":limit.get(),"tree_list":pages.value(),
        "move":visible.value(),"invisible_move":invisible.value(),"undo":undo_time.value(),"rollback":rollback}),
    )
}

// Like the engine's late rejection test, submit a plan no correct
// builder would produce. The second op deletes from an empty document.
struct Trial {
    ops: [Op; 2],
    key: [u8; 32],
}
impl FramePlan for Trial {
    fn frame_count(&self) -> usize {
        self.ops.len()
    }
    fn body(&self, index: usize) -> store::Result<Op> {
        Ok(self.ops[index].clone())
    }
    fn sign(&mut self, _: usize, body: &[u8]) -> Result<[u8; 64], DeviceSignError> {
        Ok(deve_ledger::sign_op(&self.key, body))
    }
}
pub(super) fn rollback(h: &mut Host, head: OpId) -> Result<Value> {
    let intent = IntentId::from_u64(4000000);
    let first = h.writer.op(
        &h.repo,
        Target::Tree,
        intent,
        [head].into(),
        Frontier::root(),
        movement(NodeRef::Existing(h.doc), "rollback"),
    );
    let late = h.writer.text(
        &h.repo,
        h.doc,
        intent,
        Frontier::root(),
        Payload::Delete { pos: 0, len: 1 },
    );
    let key = RequestKey {
        creating_key: h.writer.device.key,
        request_id: [91; 16],
    };
    let digest = crate::b3::sha256::digest(&[first.id.0, late.id.0].concat());
    let mut preview = None;
    let (result, report) = super::run::command(|| {
        h.e.settle_command(key, h.repo.id, digest, CLOCK, |cut| {
            let mut tree = cut.tree_view(&[head].into(), MAIN)?.expect("fixture tree");
            cut.preview_tree(&mut tree, first.id, &first.op)?
                .expect("valid Move");
            preview = Some(tree);
            Ok(Prepared::Plan {
                plan: Trial {
                    ops: [first.op, late.op],
                    key: h.writer.device.seed,
                },
                detail: Detail::None.into(),
            })
        })
    });
    report.check_command()?;
    let CommandSettlement::Settled {
        settlement: Settlement::Receipt(r),
        commit: None,
    } = result?
    else {
        anyhow::bail!("expected a rejection")
    };
    ensure!(
        matches!(&r.state,ReceiptState::Rejected{code,failing:Some(f)} if code=="OutOfRange"&&f.index==1),
        "unexpected {:?}",
        r.state
    );
    ensure!(report.restores == 1, "no tree restore");
    ensure!(
        h.e.test_reader()
            .at_cut(|cut| cut.heads(Target::Tree, MAIN))?
            == [head].into()
    );
    Ok(json!({"trial":report.value(),"preview_bytes":freed(preview),"failure":"OutOfRange"}))
}
