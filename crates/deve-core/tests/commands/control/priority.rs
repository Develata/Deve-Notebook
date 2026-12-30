use super::*;

fn store(caps: u16, term: u64) -> Db {
    let mut g = grant(120, term, [world().id("g1")].into());
    let Payload::Grant(ref mut data) = g.payload else {
        panic!()
    };
    data.caps = Caps(caps);
    Db::new(&[
        fixture("g1"),
        signed(&g, "R"),
        fixture("c0"),
        fixture("t0"),
        fixture("uP"),
    ])
}
fn missing(b: CommandBase) -> [(RequestV1<'static>, Code); 2] {
    [
        (undo(b.clone(), 999), Code::EmptyUndo),
        (redo(b, [OpId::from_u64(999)]), Code::InvalidRevert),
    ]
}
fn both() -> [RequestV1<'static>; 2] {
    let u = world().id("uP");
    [undo(at(77, [world().id("t0")]), 7), redo(at(78, [u]), [u])]
}
pub(super) fn no_grant() -> Detail {
    Detail::SigningRefused {
        reason: SigningReason::NoGrant,
        candidates: vec![],
    }
}
#[test]
fn containment() {
    let db = Db::host();
    let mut e = db.engine();
    for (i, (r, _)) in missing(at(77, [world().id("t0"), OpId::from_u64(998)]))
        .iter()
        .enumerate()
    {
        reject(&mut e, i as u8, r, Code::UnknownBase, Detail::None);
    }
    assert_eq!(e.test_command_reads().intents, 0);
}
#[test]
fn target() {
    let db = store(Caps::TEXT, 0);
    let mut e = db.engine();
    for (i, (r, code)) in missing(at(77, [world().id("t0")])).iter().enumerate() {
        reject(&mut e, i as u8, r, *code, Detail::None);
    }
    assert_eq!(e.test_command_reads().grants, 0);
}

#[test]
fn redo_checks_every_target_before_authorization() {
    let db = store(Caps::TEXT, 0);
    let mut e = db.engine();
    let u = world().id("uP");
    let bad = OpId([0xff; 32]);
    assert!(u < bad); // Redo traverses the set in ID order.
    let b = at(78, [u]);
    reject(
        &mut e,
        1,
        &redo(b.clone(), [u, bad]),
        Code::InvalidRevert,
        Detail::None,
    );
    assert_eq!(e.test_command_reads().grants, 0);
    reject(
        &mut e,
        2,
        &redo(b, [u]),
        Code::SigningRefusedNoGrant,
        no_grant(),
    );
}

#[test]
fn authorization() {
    let db = store(Caps::TREE, 0);
    let mut e = db.engine();
    trash(&mut e, 4, doc(), at(76, [world().id("c0")]));
    e.test_set_chunk_bound(1);
    let before = e.test_command_reads();
    for (i, r) in both().iter().enumerate() {
        reject(&mut e, i as u8, r, Code::SigningRefusedNoGrant, no_grant());
    }
    let reads = e.test_command_reads();
    assert_eq!(reads.previews, before.previews);
    assert_eq!(reads.heads, before.heads);
}
#[test]
fn g9() {
    let db = store(Caps::ALL_V1, 0);
    let mut e = db.engine();
    trash(&mut e, 4, doc(), at(76, [world().id("c0")]));
    e.test_set_chunk_bound(280);
    let before = e.test_command_reads();
    for (i, r) in both().iter().enumerate() {
        reject(
            &mut e,
            i as u8,
            r,
            Code::BaseNotRepresentable,
            Detail::BaseNotRepresentable {
                dag: Target::Doc(doc()),
                exact_parent_count: 1,
                required_bytes: [317, 305][i],
                limit: 280,
            },
        );
    }
    assert_eq!(e.test_command_reads().previews, before.previews);
    assert_eq!(
        e.test_command_reads().materializations,
        before.materializations
    );
}
#[test]
fn g9_every_body_before_any_preview() {
    let db = Db::host();
    let mut e = db.engine();
    let d = make(&mut e, 1, base(90), NodeId::ROOT, "n");
    let p = write(&mut e, 2, d, at(90, [OpId(d.0)]), 0, 0, "p");
    let mut concurrent = op(&e, p);
    concurrent.payload = Payload::Insert {
        pos: 0,
        text: "q".into(),
    };
    let q = admit(&mut e, &signed(&concurrent, "K"));
    let r = undo(at(91, [p, q]), 90);
    for (n, limit, dag, count, bytes) in [
        (4, 250, Target::Tree, 1, 253),
        (5, 300, Target::Doc(d), 2, 317),
    ] {
        e.test_set_chunk_bound(limit);
        reject(
            &mut e,
            n,
            &r,
            Code::BaseNotRepresentable,
            Detail::BaseNotRepresentable {
                dag,
                exact_parent_count: count,
                required_bytes: bytes,
                limit: limit as u64,
            },
        );
    }
    assert_eq!(e.test_command_reads().previews, 0);
}

#[test]
fn redo_checks_every_body_before_preview_and_keeps_the_refusal() {
    let db = Db::host();
    let mut e = db.engine();
    let (d, p) = multi::created(&mut e);
    let original = read(&mut e, MAIN, d).1;
    let flags = [(Target::Tree, true), (Target::Doc(d), true)];
    let r = undo(at(101, [p]), 100);
    let u = apply(&mut e, 3, &r, &flags);
    let redo = redo(at(102, next(&e, &r, &u)), ids(&u));

    // The tree Revert fits in 241 bytes. The DocId costs another 32.
    e.test_set_chunk_bound(272);
    let before = e.test_command_reads();
    let refusal = reject(
        &mut e,
        4,
        &redo,
        Code::BaseNotRepresentable,
        Detail::BaseNotRepresentable {
            dag: Target::Doc(d),
            exact_parent_count: 1,
            required_bytes: 273,
            limit: 272,
        },
    );
    assert_eq!(e.test_command_reads().previews, before.previews);

    let mut e = db.reopen(e);
    e.test_set_chunk_bound(273);
    let before = signatures();
    assert_eq!(receipt(run(&mut e, req("K", 4), &redo)), refusal);
    assert_eq!(signatures(), before);
    assert_eq!(e.test_command_reads().grants, 0);
    assert!(root_named(&mut e, "new").is_empty());
    assert!(read(&mut e, MAIN, d).1.text.is_empty());

    apply(&mut e, 5, &redo, &flags);
    assert_eq!(root_named(&mut e, "new")[0].id, d);
    assert_eq!(read(&mut e, MAIN, d).1, original);
}

#[test]
fn clock() {
    let db = store(Caps::ALL_V1, 90);
    let mut e = db.engine();
    let tree = trash(&mut e, 4, doc(), at(76, [world().id("c0")]));
    let u = world().id("uP");
    for (i, r) in both().iter().enumerate() {
        let k = req("K", i as u8);
        e.test_set_clock(Box::new(|| None));
        let before = signatures();
        assert_eq!(
            run(&mut e, k, r),
            CommandSettlement::Unrecorded(Code::ClockUnavailable)
        );
        absent(&e, k, r);
        assert_eq!(signatures(), before);
        assert_eq!(e.test_command_reads().previews, 0);
        e.test_set_clock(Box::new(|| Some(1000)));
        reject(
            &mut e,
            i as u8,
            r,
            Code::BaseConflictMovedToTrash,
            Detail::BaseConflict(BaseConflict {
                doc: doc(),
                base: vec![[world().id("t0"), u][i]],
                current: multi::sorted([u, tree]),
                text_heads: vec![u],
                tree_heads: vec![tree],
                conflict: Conflict::MovedToTrash(doc()),
            }),
        );
    }
}

#[test]
fn preview() {
    // The first document is live. Both others are dead. No text
    // preview may have run, even for the live one.
    for redoing in [false, true] {
        let db = Db::host();
        let mut e = db.engine();
        let mut docs = Vec::new();
        for n in 1..=3 {
            let name = format!("doc{n}");
            let d = make(&mut e, n, base(n.into()), NodeId::ROOT, &name);
            docs.push((d, name, n));
        }
        docs.sort();
        let mut heads = Vec::new();
        for &(d, _, n) in &docs {
            heads.push(write(&mut e, 10 + n, d, at(99, [OpId(d.0)]), 0, 0, "x"));
        }
        if redoing {
            let flags = docs
                .iter()
                .map(|&(d, _, _)| (Target::Doc(d), true))
                .collect::<Vec<_>>();
            heads = ids(&apply(
                &mut e,
                15,
                &undo(at(100, heads.iter().copied().collect::<Frontier>()), 99),
                &flags,
            ));
        }
        let d = docs[1].0;
        let make_req = |b| {
            if redoing {
                redo(b, heads.iter().copied())
            } else {
                undo(b, 99)
            }
        };
        let b = |extra: Option<OpId>| {
            at(
                101,
                heads.iter().copied().chain(extra).collect::<Frontier>(),
            )
        };
        let last = OpId(docs.iter().find(|v| v.2 == 3).unwrap().0.0);
        let t = trash(&mut e, 16, docs[2].0, at(103, [last]));
        let trash_head = trash(&mut e, 17, d, at(104, [t]));
        let start = e.test_command_reads();
        let mut base_ids = heads.clone();
        base_ids.sort();
        reject(
            &mut e,
            18,
            &make_req(b(None)),
            Code::BaseConflictMovedToTrash,
            Detail::BaseConflict(BaseConflict {
                doc: d,
                base: base_ids,
                current: multi::sorted([heads[1], trash_head]),
                text_heads: vec![heads[1]],
                tree_heads: vec![trash_head],
                conflict: Conflict::MovedToTrash(d),
            }),
        );
        let at_trash = pos(NodeId::TRASH, &docs[1].1);
        reject(
            &mut e,
            19,
            &make_req(b(Some(trash_head))),
            Code::TargetTrashed,
            Detail::TreePositions(vec![TreePositions {
                node: d,
                base: at_trash.clone(),
                current: at_trash,
            }]),
        );
        assert_eq!(e.test_command_reads().previews, start.previews);
        assert_eq!(
            e.test_command_reads().materializations,
            start.materializations + 1
        );
        // Filter both placement moves for this document. The same DAG
        // now fails earlier in raw order with no position.
        let untrash = one(&apply(
            &mut e,
            20,
            &undo(at(105, [trash_head]), 104),
            &[(Target::Tree, true)],
        ));
        apply(
            &mut e,
            21,
            &undo(at(106, [untrash]), docs[1].2.into()),
            &[(Target::Tree, true)],
        );
        let start = e.test_command_reads();
        reject(
            &mut e,
            22,
            &make_req(b(None)),
            Code::TargetUnplaced,
            Detail::TreePositions(vec![TreePositions {
                node: d,
                base: pos(NodeId::ROOT, &docs[1].1),
                current: None,
            }]),
        );
        assert_eq!(e.test_command_reads().previews, start.previews);
        assert_eq!(
            e.test_command_reads().materializations,
            start.materializations + 1
        );
    }
}
