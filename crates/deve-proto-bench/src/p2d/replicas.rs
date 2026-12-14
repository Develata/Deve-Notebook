use super::fixture::{Stream, digest, ingest, options};
use super::{distribution, note_uptime, ns, required};
use crate::alloc_count as heap;
use crate::args::Args;
use crate::spike2::corpus::sha256_bytes;
use crate::spike2::ids::Signed;
use crate::spike2::store::hex;
use anyhow::{Result, ensure};
use deve_crdt::tree::TreeReplica;
use deve_ledger::store::{
    Counters, CrashEvent, JudgingReplica, LoadProfile, ReceiptState, Settlement, Store,
    codec::RequestKey, with_crash_observer,
};
use deve_ledger::{Response, State};
use deve_model::{
    Frontier, IntentKey, NodeId, NodeRef, OpId, Payload, Target, TreeMove, request::RequestV1,
};
use serde_json::{Value, json};
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::Instant;

const SIZES: [usize; 3] = [1_000, 10_000, 100_000];
const H4_SAMPLES: usize = 5;

fn move_doc(doc: OpId, name: &str) -> Payload {
    Payload::Move(TreeMove {
        child: NodeRef::Existing(NodeId(doc.0)),
        new_parent: NodeId::ROOT,
        name: name.into(),
    })
}

fn store(path: &Path, stream: &Stream, budget: u64) -> Result<Store> {
    std::fs::create_dir(path)?;
    let mut store = Store::create(
        path,
        &stream.descriptor,
        stream.pin,
        options(budget),
        &|| None,
    )?;
    store.set_shadow_oracle(false);
    Ok(store)
}

fn a3(c: &Counters, rows: u64, hits: u64) -> Result<()> {
    ensure!(
        [
            c.stage_reruns,
            c.walk_visits,
            c.stored_row_predicates,
            c.kernel_replay,
            c.kernel_past_walk_steps,
            c.kernel_judgments,
            c.judgment_kernel_walk_steps,
            c.judgment_kernel_oracle_steps
        ] == [0; 8]
    );
    ensure!(
        (c.replica_load_frames, c.trusted_replay, c.hot_hits) == (rows, rows, hits),
        "replica counts {:?}, expected rows {rows} hits {hits}",
        counters(c)
    );
    ensure!(c.judgments.iter().all(|j| j.dependency_frames.len() <= 1
        && j.dependency_frames.iter().all(|id| j.grant == Some(*id))));
    Ok(())
}

fn counters(c: &Counters) -> Value {
    json!({
        "stage_reruns":c.stage_reruns,"walk_visits":c.walk_visits,
        "stored_row_predicates":c.stored_row_predicates,"kernel_replay":c.kernel_replay,
        "kernel_judgments_in_load":c.kernel_judgments,"kernel_past_walk_steps_in_load":c.kernel_past_walk_steps,
        "judgment_kernel_walk_steps":c.judgment_kernel_walk_steps,"judgment_kernel_oracle_steps":c.judgment_kernel_oracle_steps,
        "judgment_kernel_questions":c.judgment_kernel_questions,"judgment_kernel_index_reads":c.judgment_kernel_index_reads,
        "question_work":c.kernel_questions.iter().map(|q| json!({
            "event":hex(&q.event.0),"candidate":hex(&q.candidate.0),"index_op_rows":q.work.op_rows,"index_node_rows":q.work.node_rows,
        })).collect::<Vec<_>>(),
        "rows_scanned":c.replica_load_frames,"trusted_replay":c.trusted_replay,"hot_hits":c.hot_hits,
        "judged":c.judgments.iter().map(|j| json!({
            "op":hex(&j.op.0),"grant":j.grant.map(|id| hex(&id.0)),
            "dependency_frames":j.dependency_frames.iter().map(|id| hex(&id.0)).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "replay_past_questions":c.replay_past_questions,"replay_past_index_reads":c.replay_past_index_reads,"wake_ups":c.wake_ups
    })
}

fn profile(p: &LoadProfile) -> Value {
    json!({
        "log_range_ns":ns(p.log_range),"scan_and_row_checks_ns":ns(p.log_range.saturating_sub(p.decode + p.materialization + p.index)),
        "decode_ns":ns(p.decode),"index_ns":ns(p.index),"materialize_without_index_ns":ns(p.materialization),
        "index_questions":p.questions,"index_reads":p.index_reads,
    })
}

fn append(
    store: &mut Store,
    f: &Signed,
    rows: u64,
    hits: u64,
) -> Result<(u64, LoadProfile, Counters)> {
    store.set_a3_counting(true);
    store.take_a3_counters();
    note_uptime("profiled append");
    let start = Instant::now();
    let (answer, profile) = store.metrics_profile_append(&f.frame, &|| None)?;
    let elapsed = ns(start.elapsed());
    let c = store.take_a3_counters();
    store.set_a3_counting(false);
    ensure!(
        answer == Response::New(State::Admitted),
        "fixture append: {answer:?}"
    );
    a3(&c, rows, hits)?;
    Ok((elapsed, profile, c))
}

pub(super) fn h4(args: &Args) -> Result<Value> {
    let dir = required(args, "work-dir")?;
    std::fs::create_dir(dir)?;
    let mut samples = Vec::new();
    for n in SIZES {
        let mut stream = Stream::new();
        let grant = stream.grant();
        let doc = stream.doc(grant.id, None);
        let other = stream.doc(grant.id, Some(doc.id));
        let (g, a, b) = (grant.id, doc.id, other.id);
        let mut history = vec![grant, doc, other];
        let mut head = None;
        for _ in 0..n {
            let auth = if head.is_none() {
                [a, g].into()
            } else {
                Frontier::root()
            };
            let text = stream.edit(a, g, head.into_iter().collect(), auth);
            head = Some(text.id);
            history.push(text);
        }
        let base_sha = digest(&history)?;
        let first = stream.edit(a, g, [head.unwrap()].into(), Frontier::root());
        let next = stream.edit(a, g, [first.id].into(), Frontier::root());
        let evict = stream.edit(b, g, Frontier::root(), [b, g].into());
        let [a_coef, b_coef, c_coef, d_coef] = JudgingReplica::COEFFICIENTS;
        let budget = (n as u64 + 2) * (a_coef + b_coef + c_coef) + d_coef;
        let seed = dir.join(format!("{n}-seed"));
        let (prime, prefix) = history.split_last().unwrap();
        let mut setup = store(&seed, &stream, budget)?;
        ingest(&mut setup, prefix)?;
        setup.close()?;
        for (case, config) in [
            ("budget_zero", 0),
            ("forced_miss", budget),
            ("warm_hit", budget),
            ("evicted", budget),
        ] {
            let (mut primary, mut follow_up) = (Vec::new(), Vec::new());
            for trial in 0..H4_SAMPLES {
                let path = dir.join(format!("{n}-{case}-{trial}"));
                std::fs::create_dir(&path)?;
                std::fs::copy(
                    seed.join(super::store_cut::DB),
                    path.join(super::store_cut::DB),
                )?;
                let mut store = Store::open(&path, stream.pin, options(config), &|| None)?;
                store.set_shadow_oracle(false);
                // Every case starts at exactly n appends. This untimed append
                // installs the hot replica on a new handle where budget permits.
                ingest(&mut store, std::slice::from_ref(prime))?;
                let a_doc = NodeId(a.0);
                let is_hot = |store: &Store| store.test_hot().iter().any(|(doc, _)| *doc == a_doc);
                ensure!(is_hot(&store) == (config > 0));
                if case == "forced_miss" {
                    ensure!(store.metrics_take_replica(a_doc)?.is_some());
                }
                if case == "evicted" {
                    ingest(&mut store, std::slice::from_ref(&evict))?;
                    ensure!(!is_hot(&store) && store.test_hot()[0].0 == NodeId(b.0));
                }
                let hit = u64::from(case == "warm_hit");
                ensure!(is_hot(&store) == (hit == 1));
                eprintln!("[H4] n={n} {case}, trial {trial}, first");
                primary.push(append(&mut store, &first, n as u64 * (1 - hit), hit)?);
                if case == "evicted" {
                    ensure!(is_hot(&store));
                    eprintln!("[H4] n={n} {case}, trial {trial}, next");
                    follow_up.push(append(&mut store, &next, 0, 1)?);
                }
                store.close()?;
                std::fs::remove_dir_all(path)?;
            }
            samples.push(json!({"n":n,"case":case,"access":"first","input_sha256":base_sha,
                "append_sha256":sha256_bytes(&first.frame)?,"evict_frame_sha256":if case == "evicted" {Some(sha256_bytes(&evict.frame)?)} else {None},
                "replica_budget":config,"measurements":h4_distribution(&primary)}));
            if case == "evicted" {
                samples.push(json!({"n":n+1,"case":case,"access":"next","input_sha256":base_sha,
                    "prior_append_sha256":sha256_bytes(&first.frame)?,"append_sha256":sha256_bytes(&next.frame)?,
                    "replica_budget":config,"measurements":h4_distribution(&follow_up)}));
            }
        }
        std::fs::remove_dir_all(seed)?;
    }
    Ok(
        json!({"label":"verified","cache":"fresh copy and redb handle per trial, primed by an untimed append before setting judging residency; OS cache retained","samples":samples}),
    )
}

fn h4_distribution(samples: &[(u64, LoadProfile, Counters)]) -> Value {
    let append: Vec<_> = samples.iter().map(|(elapsed, _, _)| *elapsed).collect();
    let profiles: Vec<_> = samples.iter().map(|(_, p, _)| profile(p)).collect();
    let loads: serde_json::Map<_, _> = profiles[0]
        .as_object()
        .unwrap()
        .keys()
        .map(|key| {
            let values: Vec<_> = profiles.iter().map(|p| p[key].as_u64().unwrap()).collect();
            (key.clone(), distribution(&values))
        })
        .collect();
    let trials: Vec<_> = samples
        .iter()
        .zip(profiles)
        .map(|((elapsed, _, c), p)| json!({"append_ns":elapsed,"load":p,"a3":counters(c)}))
        .collect();
    json!({"append_ns":distribution(&append),"load":loads,"trials":trials})
}

fn tree_history(n: usize) -> (Stream, Vec<Signed>) {
    let mut stream = Stream::new();
    let g = stream.grant();
    let first = stream.doc(g.id, None);
    let (grant, doc) = (g.id, first.id);
    let mut frames = vec![g, first];
    for _ in 1..n {
        let f = stream.op(
            Target::Tree,
            Some(grant),
            [frames.last().unwrap().id].into(),
            Frontier::root(),
            move_doc(doc, "doc-1"),
        );
        frames.push(f);
    }
    (stream, frames)
}

fn tree_replay_history(n: usize) -> (Stream, Vec<Signed>) {
    let (mut stream, mut frames) = tree_history(1);
    let (grant, doc) = (frames[0].id, frames[1].id);
    let moved = stream.op(
        Target::Tree,
        Some(grant),
        [doc].into(),
        Frontier::root(),
        move_doc(doc, "moved.md"),
    );
    let undone = stream.op(
        Target::Tree,
        Some(grant),
        [moved.id].into(),
        Frontier::root(),
        undo(&moved),
    );
    let target = undone.id;
    frames.extend([moved, undone]);
    for _ in 0..n - 4 {
        let f = stream.op(
            Target::Tree,
            Some(grant),
            [frames.last().unwrap().id].into(),
            Frontier::root(),
            move_doc(doc, "doc-1"),
        );
        frames.push(f);
    }
    let revert = stream.op(
        Target::Tree,
        Some(grant),
        [frames.last().unwrap().id].into(),
        Frontier::root(),
        Payload::Revert {
            targets: vec![target],
        },
    );
    frames.push(revert);
    (stream, frames)
}

fn undo(s: &Signed) -> Payload {
    Payload::Undo {
        target: IntentKey {
            author: s.op.author,
            intent: s.op.intent,
        },
    }
}

pub(super) fn a1(args: &Args) -> Result<Value> {
    let dir = required(args, "work-dir")?;
    std::fs::create_dir(dir)?;
    let mut samples = Vec::new();
    for n in SIZES {
        let (mut stream, mut history) = tree_history(2);
        let (grant, doc) = (history[0].id, history[1].id);
        let moved = history.last().unwrap();
        let undone = stream.op(
            Target::Tree,
            Some(grant),
            [moved.id].into(),
            Frontier::root(),
            undo(moved),
        );
        let target = undone.id;
        history.push(undone);
        for _ in 0..n {
            let f = stream.op(
                Target::Tree,
                Some(grant),
                [history.last().unwrap().id].into(),
                Frontier::root(),
                move_doc(doc, "doc-1"),
            );
            history.push(f);
        }
        let revert = stream.op(
            Target::Tree,
            Some(grant),
            [history.last().unwrap().id].into(),
            Frontier::root(),
            Payload::Revert {
                targets: vec![target],
            },
        );
        let path = dir.join(format!("chain-{n}"));
        let mut store = store(&path, &stream, u64::MAX)?;
        ingest(&mut store, &history)?;
        let (elapsed, _, c) = append(&mut store, &revert, 0, 0)?;
        ensure!(
            c.judgment_kernel_questions == 1
                && c.judgment_kernel_index_reads == 2
                && c.kernel_questions[0].candidate == target
        );
        samples.push(a1_sample(
            "tree_revert_old_undo",
            n,
            &history,
            &revert,
            elapsed,
            &c,
        )?);
        store.close()?;
    }
    let (mut stream, mut history) = tree_history(1);
    let (grant, doc) = (history[0].id, history[1].id);
    let first = stream.edit(doc, grant, Frontier::root(), [doc, grant].into());
    let sibling = stream.op(
        Target::Doc(NodeId(doc.0)),
        Some(grant),
        Frontier::root(),
        [doc, grant].into(),
        Payload::Insert {
            pos: 0,
            text: "y".into(),
        },
    );
    let twin = Stream::same_intent(sibling, &first);
    let f = stream.op(
        Target::Doc(NodeId(doc.0)),
        Some(grant),
        [first.id].into(),
        Frontier::root(),
        undo(&first),
    );
    history.extend([first, twin]);
    let mut cover = store(&dir.join("text-cover"), &stream, u64::MAX)?;
    ingest(&mut cover, &history)?;
    let (elapsed, _, c) = append(&mut cover, &f, 0, 1)?;
    ensure!(c.judgment_kernel_questions == 2);
    samples.push(a1_sample("text_undo_cover", 2, &history, &f, elapsed, &c)?);
    cover.close()?;

    let (mut stream, mut history) = tree_history(1);
    let (grant, root) = (history[0].id, history[1].id);
    let left = stream.doc(grant, Some(root));
    let right = stream.doc(grant, Some(root));
    let left_id = left.id;
    let merged = stream.op(
        Target::Tree,
        Some(grant),
        [left.id, right.id].into(),
        Frontier::root(),
        move_doc(left_id, "left.md"),
    );
    let f = stream.op(
        Target::Tree,
        Some(grant),
        [merged.id].into(),
        Frontier::root(),
        move_doc(left_id, "left2.md"),
    );
    history.extend([left, right, merged]);
    let mut v4 = store(&dir.join("tree-v4"), &stream, u64::MAX)?;
    ingest(&mut v4, &history)?;
    let (elapsed, _, c) = append(&mut v4, &f, 0, 0)?;
    ensure!(c.judgment_kernel_questions == 1 && c.kernel_questions[0].candidate == left_id);
    samples.push(a1_sample("tree_v4_fork", 4, &history, &f, elapsed, &c)?);
    v4.close()?;
    Ok(
        json!({"label":"verified","cache":"same handle after warm setup, OS cache retained","samples":samples}),
    )
}

fn a1_sample(
    shape: &str,
    n: usize,
    history: &[Signed],
    f: &Signed,
    elapsed: u64,
    c: &Counters,
) -> Result<Value> {
    Ok(
        json!({"shape":shape,"n":n,"history_input_ops":history.len(),"history_sha256":digest(history)?,
        "append_sha256":sha256_bytes(&f.frame)?,"append_ns":distribution(&[elapsed]),"a3":counters(c)}),
    )
}

pub(super) fn m2(args: &Args) -> Result<Value> {
    let dir = required(args, "work-dir")?;
    std::fs::create_dir(dir)?;
    let mut cases = Vec::new();
    for case in [
        "reject_before_apply",
        "invisible_move_then_reject",
        "wake_tree_then_waiting",
        "commit",
    ] {
        cases.push(m2_case(dir, case)?);
    }
    let mut trees = Vec::new();
    for n in SIZES {
        let (stream, history) = tree_replay_history(n);
        let path = dir.join(format!("tree-{n}"));
        let mut s = store(&path, &stream, 0)?;
        ingest(&mut s, &history)?;
        s.close()?;
        let input = digest(&history)?;
        drop(history);
        note_uptime("M2 tree reopen and replay");
        heap::reset_peak();
        let config = deve_ledger::store::Options {
            a3_counting: true,
            ..options(0)
        };
        let (s, p) = Store::metrics_profile_tree_open(&path, stream.pin, config, &|| None)?;
        let peak = heap::peak_bytes();
        let c = s.take_a3_counters();
        a3(&c, n as u64, 0)?;
        let entries = s.test_tree().replayed_entries();
        ensure!(
            entries >= n as u64 && p.questions > 0 && p.index_reads > 0,
            "M2 scale replay lacks its control work: {entries} entries, {} questions",
            p.questions
        );
        trees.push(json!({"tree_events":n,"frames_sha256":input,"profile":profile(&p),
            "end_to_end_open_ns":distribution(&[ns(p.elapsed)]),"peak_heap_bytes":peak,"replayed_entries":entries,"a3":counters(&c)}));
        s.close()?;
    }
    Ok(
        json!({"label":"verified","cache":"warm trial replicas, fresh redb open for tree scale, OS cache retained",
        "clone_observation":{"label":"inferred","basis":"Source scan of Store's trial, rollback and restore paths (store/mod.rs, settlement.rs, hot.rs and engine.rs) finds transfers, drops and cold replays of replicas, with no whole-replica clone call. MoveTree and EgWalkerText do implement Clone. There is no runtime clone counter."},
        "cases":cases,"tree_replays":trees,"run_peak_heap_bytes":heap::run_peak_bytes()}),
    )
}

fn m2_case(dir: &Path, case: &str) -> Result<Value> {
    let (mut stream, mut history) = tree_history(1);
    let (grant, doc) = (history[0].id, history[1].id);
    let text = stream.edit(doc, grant, Frontier::root(), [doc, grant].into());
    let head = text.id;
    history.push(text);
    let mut s = store(&dir.join(case), &stream, u64::MAX)?;
    ingest(&mut s, &history)?;
    let trigger = stream.edit(doc, grant, [head].into(), Frontier::root());
    let parked = stream.op(
        Target::Tree,
        Some(grant),
        [doc].into(),
        [trigger.id].into(),
        move_doc(doc, "moved.md"),
    );
    let invisible = stream.op(
        Target::Tree,
        Some(grant),
        [doc].into(),
        Frontier::root(),
        move_doc(doc, "doc-1"),
    );
    let absent = stream.edit(doc, grant, [trigger.id].into(), Frontier::root());
    let waits = stream.edit(doc, grant, [absent.id].into(), Frontier::root());
    if case == "wake_tree_then_waiting" {
        let parked_answer = s.deliver(&parked.frame, &|| None)?;
        ensure!(
            parked_answer == Response::New(State::Parked),
            "parked move: {parked_answer:?}"
        );
    }
    let input: Vec<&[u8]> = match case {
        "reject_before_apply" => vec![b"bad"],
        "invisible_move_then_reject" => vec![&invisible.frame, &trigger.frame, b"bad"],
        "wake_tree_then_waiting" => vec![&trigger.frame, &waits.frame],
        "commit" => vec![&invisible.frame, &trigger.frame],
        _ => unreachable!(),
    };
    let digest_request = RequestV1::signed_entry(stream.pin, &input)?.digest();
    let key = RequestKey {
        creating_key: trigger.op.signer,
        request_id: [11; 16],
    };
    let before = s.test_tree().nodes();
    ensure!(s.test_hot().len() == 1);
    let restores = Rc::new(Cell::new(0));
    let hook = restores.clone();
    s.set_a3_counting(true);
    note_uptime(case);
    let now = Instant::now();
    let result = with_crash_observer(
        move |e| {
            if matches!(
                e,
                CrashEvent::Barrier {
                    site: "restore_tree",
                    phase: "install",
                    ..
                }
            ) {
                hook.set(hook.get() + 1);
            }
        },
        false,
        || s.settle_signed_entry(key, stream.pin, digest_request, &input, &|| None),
    )?;
    let elapsed = ns(now.elapsed());
    let c = s.take_a3_counters();
    s.set_a3_counting(false);
    let rollback = matches!(
        case,
        "invisible_move_then_reject" | "wake_tree_then_waiting"
    );
    match case {
        "wake_tree_then_waiting" => {
            ensure!(
                result
                    == Settlement::Waiting {
                        missing: vec![absent.id]
                    }
            );
            ensure!(s.state(&parked.id)? == Some(State::Parked) && c.wake_ups == 1);
        }
        "commit" => {
            ensure!(matches!(result, Settlement::Receipt(r) if r.state == ReceiptState::Committed))
        }
        _ => ensure!(
            matches!(result, Settlement::Receipt(r) if matches!(r.state, ReceiptState::Rejected { .. }))
        ),
    }
    ensure!(s.test_tree().nodes() == before);
    ensure!(restores.get() == u64::from(rollback));
    ensure!(s.test_hot().is_empty() == rollback);
    a3(
        &c,
        u64::from(rollback),
        u64::from(case != "reject_before_apply"),
    )?;
    let after = stream.edit(
        doc,
        grant,
        [if case == "commit" { trigger.id } else { head }].into(),
        Frontier::root(),
    );
    let (_, _, reload) = append(&mut s, &after, u64::from(rollback), u64::from(!rollback))?;
    s.close()?;
    Ok(
        json!({"case":case,"history_sha256":digest(&history)?,"request_digest":hex(&digest_request),
        "next_frame_sha256":sha256_bytes(&after.frame)?,"parked_move_sha256":if case == "wake_tree_then_waiting" {Some(sha256_bytes(&parked.frame)?)} else {None},
        "settlement_ns":distribution(&[elapsed]),"clone_count_inferred":0,"clone_bytes_inferred":0,
        "text_replicas_dropped":u64::from(rollback),"text_replicas_reloaded":u64::from(rollback),
        "tree_replays":restores.get(),"tree_rows_replayed":c.trusted_replay,"settle_counters":counters(&c),"next_counters":counters(&reload)}),
    )
}
