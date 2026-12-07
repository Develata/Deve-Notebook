//! Opus reviewer scratch fuzz (not part of the artifact). Hunts panics in
//! `apply_admitted` under corrupt events and incorrect membership answers,
//! and soundness after `Ok` with an exact past.

mod common;

mod zz_opus {
    use super::common::replay_past::RefPast;
    use deve_crdt::testkit::{
        Rng, TextHistoryConfig, TextUndoConfig, TreeHistoryConfig, TreeUndoConfig,
        random_delivery_order, text_undo_history, tree_undo_history,
    };
    use deve_crdt::text::{EgWalkerText, TextReplica};
    use deve_crdt::tree::{MoveTree, TreeReplica};
    use deve_crdt::{LogCorrupt, ReplayPast};
    use deve_model::{
        Frontier, IntentKey, NodeId, NodeRef, OpId, TextEvent, TextOp, TreeEvent, TreeOp,
    };
    use std::panic::{AssertUnwindSafe, catch_unwind};

    struct Fuzzy {
        exact: RefPast,
        rng: Rng,
        mode: u64,
    }

    impl ReplayPast for Fuzzy {
        fn contains(&mut self, event: OpId, candidate: OpId) -> Result<bool, LogCorrupt> {
            let right = self.exact.in_past(event, candidate);
            Ok(match self.mode {
                0 => right,
                1 => {
                    if self.rng.below(100) < 5 {
                        !right
                    } else {
                        right
                    }
                }
                2 => {
                    if self.rng.below(100) < 30 {
                        !right
                    } else {
                        right
                    }
                }
                3 => true,
                4 => right || self.rng.below(100) < 20,
                _ => self.rng.below(2) == 0,
            })
        }
    }

    fn pick<T: Clone>(v: &[T], rng: &mut Rng) -> Option<T> {
        (!v.is_empty()).then(|| v[rng.below(v.len() as u64) as usize].clone())
    }

    fn subset(ids: &[OpId], rng: &mut Rng, max: u64) -> Vec<OpId> {
        let n = rng.below(max + 1);
        let mut out: Vec<OpId> = (0..n).filter_map(|_| pick(ids, rng)).collect();
        out.sort();
        out.dedup();
        out
    }

    fn mutate_text(e: &TextEvent, offered: &[TextEvent], rng: &mut Rng) -> TextEvent {
        let mut e = e.clone();
        let ids: Vec<OpId> = offered.iter().map(|x| x.id).collect();
        let controls: Vec<OpId> = offered
            .iter()
            .filter(|x| matches!(x.op, TextOp::Undo { .. } | TextOp::Revert { .. }))
            .map(|x| x.id)
            .collect();
        let keys: Vec<IntentKey> = offered
            .iter()
            .map(|x| IntentKey {
                author: x.author,
                intent: x.intent,
            })
            .collect();
        match rng.below(12) {
            0 => e.text_parents = subset(&ids, rng, 3).into_iter().collect(),
            1 | 2 => match &mut e.op {
                TextOp::Insert { pos, .. } => *pos = pos.saturating_add(rng.below(3) as u32),
                TextOp::Delete { pos, len } => {
                    if rng.below(2) == 0 {
                        *pos = pos.saturating_add(rng.below(3) as u32);
                    } else {
                        *len = len.saturating_add(rng.below(3) as u32);
                    }
                }
                _ => e.text_parents = subset(&ids, rng, 4).into_iter().collect(),
            },
            3 => {
                if let Some(k) = pick(&keys, rng) {
                    e.op = TextOp::Undo { target: k };
                }
            }
            4 => {
                let mut t = subset(&controls, rng, 3);
                if rng.below(4) == 0 {
                    t.extend(subset(&ids, rng, 2));
                    t.sort();
                    t.dedup();
                }
                e.op = TextOp::Revert { targets: t };
            }
            5 => {
                if let Some(id) = pick(&ids, rng) {
                    e.id = id;
                }
            }
            6 => {
                if let Some(p) = pick(&ids, rng) {
                    let mut f: Vec<OpId> = e.text_parents.iter().copied().collect();
                    f.push(p);
                    e.text_parents = f.into_iter().collect();
                }
            }
            7 => {
                let mut f: Vec<OpId> = e.text_parents.iter().copied().collect();
                if !f.is_empty() {
                    f.remove(rng.below(f.len() as u64) as usize);
                }
                e.text_parents = f.into_iter().collect();
            }
            8 => {
                e.op = TextOp::Delete {
                    pos: rng.below(6) as u32,
                    len: 1 + rng.below(4) as u32,
                }
            }
            9 => {
                e.op = TextOp::Insert {
                    pos: rng.below(8) as u32,
                    text: "zz".into(),
                }
            }
            _ => {
                // Parents: some other event's parents.
                if let Some(o) = pick(offered, rng) {
                    e.text_parents = o.text_parents.clone();
                }
            }
        }
        e
    }

    fn tally(r: &'static str) {
        static T: std::sync::Mutex<std::collections::BTreeMap<&'static str, u64>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
        *T.lock().unwrap().entry(r).or_default() += 1;
        if r == "__dump" {
            let t = T.lock().unwrap();
            let mut o = String::new();
            for (k, v) in t.iter() { o += &format!("{k}	{v}
"); }
            std::fs::write(std::env::var("ZZ_OUT").unwrap(), o).unwrap();
        }
    }

    fn quiet<R>(f: impl FnOnce() -> R) -> Result<R, String> {
        catch_unwind(AssertUnwindSafe(f)).map_err(|p| {
            p.downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default()
        })
    }

    fn text_case(seed: u64, mode: u64, mutate_pm: u64, maker: u64) -> Result<(u64, u64), String> {
        let mut rng = Rng::new(0x0b05_0000 + seed * 7 + mode);
        let cfg = TextUndoConfig {
            text: TextHistoryConfig {
                replicas: 2 + (seed % 3) as usize,
                steps: 25 + (seed % 30) as usize,
                ..TextHistoryConfig::default()
            },
            ..TextUndoConfig::default()
        };
        let events = text_undo_history(&mut rng, &cfg);
        let order = random_delivery_order(&events, &mut rng);
        let make = || match maker {
            0 => EgWalkerText::new(),
            1 => EgWalkerText::without_optimizations(),
            _ => EgWalkerText::with_node_capacity(true, 3),
        };
        let mut r = make();
        let mut past = Fuzzy {
            exact: RefPast::default(),
            rng: Rng::new(seed ^ 0xfeed),
            mode,
        };
        let mut offered: Vec<TextEvent> = Vec::new();
        let (mut oks, mut errs) = (0, 0);
        for &i in &order {
            let mut e = events[i].clone();
            if rng.below(1000) < mutate_pm {
                e = mutate_text(&e, &offered, &mut rng);
            }
            // Duplicate IDs keep the first event's parents in the reference.
            if !offered.iter().any(|o| o.id == e.id) {
                past.exact.add_text(&e);
            }
            let mut copy = r.clone();
            let res = quiet(|| copy.apply_admitted(&e, &mut past)).map_err(|m| {
                format!("PANIC entry seed {seed} mode {mode} maker {maker}: {m}; event {e:?}")
            })?;
            offered.push(e.clone());
            match res {
                Ok(()) => {
                    oks += 1;
                    r = copy;
                    if mode == 0 {
                        let r2 = r.clone();
                        let inv = quiet(move || {
                            let _ = (r2.visible(), r2.undone(), r2.control(), r2.stats());
                            r2.check_invariants()
                        })
                        .map_err(|m| {
                            format!("PANIC read seed {seed} maker {maker}: {m}; after {e:?}")
                        })?;
                        if let Err(msg) = inv {
                            return Err(format!("INVARIANT seed {seed} maker {maker} pm {mutate_pm}: {msg}; after {e:?}"));
                        }
                        // Ordinary apply of a few later events.
                        for &j in order.iter().rev().take(3) {
                            let mut r3 = r.clone();
                            let ev = events[j].clone();
                            quiet(move || {
                                let _ = r3.apply(&ev);
                            })
                            .map_err(|m| {
                                format!(
                                    "PANIC later apply seed {seed} maker {maker}: {m}; after {e:?}"
                                )
                            })?;
                        }
                    }
                }
                Err(err) => { errs += 1; tally(err.reason); }
            }
        }
        Ok((oks, errs))
    }

    #[test]
    fn zz_opus_text_fuzz() {
        let seeds: u64 = std::env::var("ZZ_SEEDS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(300);
        let mut failures = Vec::new();
        let (mut oks, mut errs) = (0, 0);
        for seed in 0..seeds {
            for mode in 0..6 {
                for (pm, maker) in [(0, 0), (100, 0), (300, 1), (150, 2)] {
                    match text_case(seed, mode, pm, maker) {
                        Ok((_, e)) if mode == 0 && pm == 0 && e != 0 => {
                            failures.push(format!("exact valid text refused seed {seed} maker {maker}"))
                        }
                        Ok((o, e)) => {
                            oks += o;
                            errs += e;
                        }
                        Err(m) => failures.push(m),
                    }
                }
            }
        }
        eprintln!("text ok {oks} err {errs} failures {}", failures.len());
        for f in failures.iter().take(8) {
            eprintln!("{f}\n");
        }
        tally("__dump");
        assert!(failures.is_empty());
    }

    fn mutate_tree(e: &TreeEvent, offered: &[TreeEvent], rng: &mut Rng) -> TreeEvent {
        let mut e = e.clone();
        let ids: Vec<OpId> = offered.iter().map(|x| x.id).collect();
        let controls: Vec<OpId> = offered
            .iter()
            .filter(|x| matches!(x.op, TreeOp::Undo { .. } | TreeOp::Revert { .. }))
            .map(|x| x.id)
            .collect();
        let nodes: Vec<NodeId> = offered
            .iter()
            .filter(|x| matches!(&x.op, TreeOp::Move(m) if matches!(m.child, NodeRef::New(_))))
            .map(|x| NodeId(x.id.0))
            .chain([NodeId::ROOT, NodeId::TRASH])
            .collect();
        let keys: Vec<IntentKey> = offered
            .iter()
            .map(|x| IntentKey {
                author: x.author,
                intent: x.intent,
            })
            .collect();
        match rng.below(9) {
            0 => e.parents = subset(&ids, rng, 3).into_iter().collect(),
            1 => {
                if let TreeOp::Move(m) = &mut e.op
                    && let Some(n) = pick(&nodes, rng)
                {
                    m.child = NodeRef::Existing(n);
                }
            }
            2 => {
                if let TreeOp::Move(m) = &mut e.op
                    && let Some(n) = pick(&nodes, rng)
                {
                    m.new_parent = n;
                }
            }
            3 => {
                if let Some(k) = pick(&keys, rng) {
                    e.op = TreeOp::Undo { target: k };
                }
            }
            4 => {
                let mut t = subset(&controls, rng, 3);
                if rng.below(4) == 0 {
                    t.extend(subset(&ids, rng, 2));
                    t.sort();
                    t.dedup();
                }
                e.op = TreeOp::Revert { targets: t };
            }
            5 => {
                if let Some(id) = pick(&ids, rng) {
                    e.id = id;
                }
            }
            6 => {
                if let Some(p) = pick(&ids, rng) {
                    let mut f: Vec<OpId> = e.parents.iter().copied().collect();
                    f.push(p);
                    e.parents = f.into_iter().collect();
                }
            }
            7 => {
                let mut f: Vec<OpId> = e.parents.iter().copied().collect();
                if !f.is_empty() {
                    f.remove(rng.below(f.len() as u64) as usize);
                }
                e.parents = f.into_iter().collect::<Frontier>();
            }
            _ => {
                if let Some(o) = pick(offered, rng) {
                    e.parents = o.parents.clone();
                }
            }
        }
        e
    }

    fn tree_case(seed: u64, mode: u64, mutate_pm: u64) -> Result<(u64, u64), String> {
        let mut rng = Rng::new(0x0b06_0000 + seed * 7 + mode);
        let cfg = TreeUndoConfig {
            tree: TreeHistoryConfig {
                steps: 30 + (seed % 30) as usize,
                ..TreeHistoryConfig::default()
            },
            ..TreeUndoConfig::default()
        };
        let events = tree_undo_history(&mut rng, &cfg);
        let order = random_delivery_order(&events, &mut rng);
        let mut r = MoveTree::default();
        let mut past = Fuzzy {
            exact: RefPast::default(),
            rng: Rng::new(seed ^ 0xbeef),
            mode,
        };
        let mut offered: Vec<TreeEvent> = Vec::new();
        let (mut oks, mut errs) = (0, 0);
        for &i in &order {
            let mut e = events[i].clone();
            if rng.below(1000) < mutate_pm {
                e = mutate_tree(&e, &offered, &mut rng);
            }
            if !offered.iter().any(|o| o.id == e.id) {
                past.exact.add_tree(&e);
            }
            let mut copy = r.clone();
            let res = quiet(|| copy.apply_admitted(&e, &mut past)).map_err(|m| {
                format!("PANIC tree entry seed {seed} mode {mode}: {m}; event {e:?}")
            })?;
            offered.push(e.clone());
            match res {
                Ok(()) => {
                    oks += 1;
                    r = copy;
                    if mode == 0 {
                        let r2 = r.clone();
                        quiet(move || {
                            let _ = (r2.nodes(), r2.undone(), r2.control());
                        })
                        .map_err(|m| format!("PANIC tree read seed {seed}: {m}; after {e:?}"))?;
                        for &j in order.iter().rev().take(3) {
                            let mut r3 = r.clone();
                            let ev = events[j].clone();
                            quiet(move || {
                                let _ = r3.apply(&ev);
                                let _ = (r3.nodes(), r3.undone(), r3.control());
                            })
                            .map_err(|m| {
                                format!("PANIC tree later apply seed {seed}: {m}; after {e:?}")
                            })?;
                        }
                    }
                }
                Err(err) => { errs += 1; tally(err.reason); }
            }
        }
        Ok((oks, errs))
    }

    #[test]
    fn zz_opus_tree_fuzz() {
        let seeds: u64 = std::env::var("ZZ_SEEDS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(300);
        let mut failures = Vec::new();
        let (mut oks, mut errs) = (0, 0);
        for seed in 0..seeds {
            for mode in 0..6 {
                for pm in [0, 100, 300] {
                    match tree_case(seed, mode, pm) {
                        Ok((_, e)) if mode == 0 && pm == 0 && e != 0 => {
                            failures.push(format!("exact valid tree refused seed {seed}"))
                        }
                        Ok((o, e)) => {
                            oks += o;
                            errs += e;
                        }
                        Err(m) => failures.push(m),
                    }
                }
            }
        }
        eprintln!("tree ok {oks} err {errs} failures {}", failures.len());
        for f in failures.iter().take(8) {
            eprintln!("{f}\n");
        }
        tally("__dump");
        assert!(failures.is_empty());
    }
}
