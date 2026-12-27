//! Moves into names already owned under this volume's comparison.
use super::*;
use std::{cell::Cell, io::Write, rc::Rc};

fn place(want: [&str; 3]) {
    let (_dir, mut e, w) = fixture();
    let fs = disk();
    let root = fs.location().unwrap();
    let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
    let start = ["a.md", "b.md", "c.md"];
    for name in start {
        put(&fs, name, name);
    }
    let folds = root.join("A.md").exists();
    names(&mut active, &mut e, NOW);
    let nodes = start.map(|name| id(&e, name));
    for (i, node) in nodes.into_iter().enumerate() {
        take(&mut active, &mut e, node);
        if want[i] != start[i] {
            shift(&mut e, &w, node, NodeId::ROOT, want[i], 2010 + i as u64);
        }
    }
    let heads = tree(&e).heads;
    let mut report = names(&mut active, &mut e, NOW + 1);
    let mut files = start.map(|name| {
        fs::OpenOptions::new()
            .append(true)
            .open(root.join(name))
            .unwrap()
    });
    let count = Rc::new(Cell::new(0));
    let steps = count.clone();
    let mut save = move || {
        let step = steps.get() + 1;
        assert!(step <= 64);
        for file in &mut files {
            write!(file, "/{step}").unwrap();
        }
        steps.set(step);
    };
    save();
    fs.at_transfer.replace(Some(Box::new(save)));
    let targets = active
        .project_names(&mut e, &mut report, Some(NOW + 2))
        .unwrap();
    fs.at_transfer.take();
    assert!(
        report.problems.is_empty(),
        "{want:?}: {:?}",
        report.problems
    );
    assert_eq!(targets.len(), 3, "{want:?}");
    let after = catalog(&active, &e);
    assert!(after.opens.is_empty() && after.old.is_empty(), "{want:?}");
    assert!(fs.list(Path::new(".deve/old")).unwrap().is_empty());
    let paths = after.paths();
    let suffix: String = (1..=count.get()).map(|i| format!("/{i}")).collect();
    for (i, node) in nodes.into_iter().enumerate() {
        let expected = format!("{}{suffix}", start[i]);
        let file = &paths[&node];
        let exact = !folds
            || want[i].eq_ignore_ascii_case(start[i])
            || want
                .iter()
                .filter(|n| n.eq_ignore_ascii_case(want[i]))
                .count()
                == 1;
        if exact {
            assert_eq!(file, Path::new(want[i]), "{want:?} {paths:?}");
        }
        assert_eq!(
            fs::read_to_string(root.join(file)).unwrap(),
            expected,
            "{want:?}"
        );
        take(&mut active, &mut e, node);
        assert_eq!(read(&e, node), expected, "{want:?}");
    }
    drop(active);
    let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
    let mut report = names(&mut active, &mut e, NOW + 10);
    active
        .project_names(&mut e, &mut report, Some(NOW + 10))
        .unwrap();
    assert!(report.problems.is_empty(), "{want:?}");
    assert_eq!(tree(&e).heads, heads, "{want:?}");
    assert_eq!(catalog(&active, &e).paths(), paths, "{want:?}");
}

#[test]
fn a_case_change_keeps_the_name_a_neighbour_wants() {
    place(["A.md", "a.md", "c.md"]);
}

#[test]
fn every_three_name_permutation_preserves_saves_during_each_move_and_sync() {
    // Six spellings taken three at a time. Include every cycle, chain,
    // case change and pair of distinct names sharing one directory slot.
    let leaves = ["a.md", "A.md", "b.md", "B.md", "c.md", "C.md"];
    let mut total = 0;
    for a in leaves {
        for b in leaves {
            for c in leaves {
                if a != b && a != c && b != c {
                    place([a, b, c]);
                    total += 1;
                }
            }
        }
    }
    assert_eq!(total, 120);
}

#[test]
fn a_parked_document_is_owned_until_it_reaches_a_free_name() {
    for identity in [true, false] {
        let (_dir, mut e, w) = fixture();
        let fs = disk();
        let root = fs.location().unwrap();
        let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
        let mut row = active.row.clone();
        row.identity = identity;
        active.set(&mut e, row).unwrap();
        put(&fs, "Plan.md", "base");
        names(&mut active, &mut e, NOW);
        let plan = id(&e, "Plan.md");
        take(&mut active, &mut e, plan);
        let mut handle = fs::OpenOptions::new()
            .append(true)
            .open(root.join("Plan.md"))
            .unwrap();
        shift(&mut e, &w, plan, NodeId::ROOT, "plan.md", 909);
        let place = tree(&e).nodes[&plan].at.clone();
        let via = fs.token().unwrap();
        // Start the two-step case change explicitly, even on volumes
        // on which a single rename would have been enough.
        let hop = outgoing::transfers::Rename {
            node: plan,
            from: "Plan.md".into(),
            to: "plan.md".into(),
            location: Destination {
                at: place.clone(),
                chosen_for: place,
            },
            via: Some(via),
        };
        hop.start(&active, &mut e).unwrap();
        let old = e
            .reader()
            .folder(|v| v.get::<Old>((active.id, via)))
            .unwrap();
        assert_eq!(
            old.map(|o| (o.doc, o.expected)),
            Some((plan, Fingerprint::of(b"base")))
        );
        assert!(
            publish::Inventory::load(&fs, &e, active.id)
                .unwrap()
                .old(plan)
                .is_empty()
        );
        assert!(matches!(
            publish::Displaced::read(&e, active.id, via),
            Err(Error::Stale)
        ));
        assert!(catalog(&active, &e).old.is_empty());
        drop(active);
        handle.write_all(b" plus a late save").unwrap();
        handle.sync_all().unwrap();
        drop(handle);
        put(&fs, "Plan.md", "other");
        if !root.join("plan.md").exists() {
            put(&fs, "plan.md", "another");
        }
        let occupied = fs::read(root.join("plan.md")).unwrap();
        let alias = names::spelling::proposals(plan, NodeKind::Doc, "plan.md", false)
            .nth(1)
            .unwrap();
        put(&fs, &alias, "taken too");
        let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
        let mut report = scan(&mut active, &mut e, NOW + 1, 100).unwrap();
        assert!(report.problems.is_empty(), "{:?}", report.problems);
        let files = catalog(&active, &e);
        assert!(files.opens.is_empty() && files.old.is_empty());
        assert!(fs.list(Path::new(".deve/old")).unwrap().is_empty());
        let path = files.paths()[&plan].clone();
        assert!(path.to_str().unwrap().starts_with("plan ("), "{path:?}");
        assert_eq!(
            fs::read(root.join(&path)).unwrap(),
            b"base plus a late save"
        );
        assert_eq!(fs::read(root.join(&alias)).unwrap(), b"taken too");
        assert_eq!(fs::read(root.join("Plan.md")).unwrap(), b"other");
        assert_eq!(fs::read(root.join("plan.md")).unwrap(), occupied);
        assert_eq!(tree(&e).nodes[&plan].at.name, "plan.md");
        take(&mut active, &mut e, plan);
        assert_eq!(read(&e, plan), "base plus a late save");
        active
            .project_names(&mut e, &mut report, Some(NOW + 1))
            .unwrap();
        drop(active);
        let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
        names(&mut active, &mut e, NOW + 2);
        assert_eq!(catalog(&active, &e).paths()[&plan], path);
        assert_eq!(read(&e, plan), "base plus a late save");
    }
}

#[test]
fn a_last_second_occupant_does_not_take_the_document_even_after_a_kill() {
    for crash in [false, true] {
        let (_dir, mut e, w) = fixture();
        let fs = disk();
        let root = fs.location().unwrap();
        let mut active = Bound::attach(&fs, &mut e, |_| {}).unwrap();
        let mut row = active.row.clone();
        row.identity = false;
        active.set(&mut e, row).unwrap();
        put(&fs, "a.md", "initial");
        names(&mut active, &mut e, NOW);
        let doc = id(&e, "a.md");
        take(&mut active, &mut e, doc);
        shift(&mut e, &w, doc, NodeId::ROOT, "target.md", 4110);
        let mut report = names(&mut active, &mut e, NOW + 1);
        let target = root.join("target.md");
        fs.before_rename(Path::new("target.md"), move |_| {
            fs::write(target, "stranger").unwrap();
        });
        put(&fs, "a.md", "new save");
        let mut run = || {
            active
                .project_names(&mut e, &mut report, Some(NOW + 2))
                .unwrap()
        };
        let actual = if crash {
            renames::interrupt(&fs, 0, || {
                run();
            });
            let Some(Publish::Rename { to, via: None }) =
                Snapshot::read(&e, active.id, doc).unwrap().open
            else {
                panic!("missing target")
            };
            assert_eq!(to.chosen_for.name, "target.md");
            PathBuf::from(to.at.name)
        } else {
            let targets = run();
            assert_eq!(targets.len(), 1);
            assert_eq!(targets[0].to.at.name, targets[0].path.to_str().unwrap());
            targets[0].path.clone()
        };
        assert_ne!(actual, Path::new("target.md"));
        assert_eq!(fs::read(root.join(&actual)).unwrap(), b"new save");
        drop(active);
        let mut active = Bound::start(&fs, &mut e, |_| {}).unwrap();
        names(&mut active, &mut e, NOW + 3);
        assert!(catalog(&active, &e).opens.is_empty());
        assert_eq!(catalog(&active, &e).paths()[&doc], actual);
        assert_eq!(tree(&e).nodes[&doc].at.name, "target.md");
        assert_eq!(fs::read(root.join("target.md")).unwrap(), b"stranger");
        take(&mut active, &mut e, doc);
        assert_eq!(read(&e, doc), "new save");
    }
}
